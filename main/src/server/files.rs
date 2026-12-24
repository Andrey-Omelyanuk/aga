//! Файлы ядра: проекта, чата и личные. Байты — в хранилище (`blobs.rs`),
//! структура и секреты адресов — в БД (`chat/files.rs`).
//!
//! Три входа:
//! - люди (SSO) — по правам: файлы проекта читают все, пишут члены его
//!   команды; файлы чата — прикреплённые к сообщениям, прикрепляет автор
//!   сообщения, если может писать в чат; личные — только сам пользователь;
//! - адрес с секретной частью (`/f/...`) — без входа: кто знает адрес файла,
//!   скачивает его, адрес папки — видит её содержимое; неверный секрет — 404;
//! - станция (доступ команды агента, `/station/...`) — обычными путями без
//!   секретов, с правами пользователя агента; ключей хранилища у станции нет.
//!
//! Удаления нет: файл под тем же именем перезаписывается.
//!
//! # Файлы ядра
//!
//! Байты — в хранилище по ключу `<секрет области>/<секрет файла>` (S3:
//! path-style, SigV4, бакет `AGA_S3_BUCKET` заводится при старте и при первом
//! `NoSuchBucket`; без `AGA_S3_URL`/ключей — папка `files/` рядом с БД).
//! Структура — `file_areas` (вид, владелец, секрет области) и `file_nodes`
//! (дерево: `parent_id` 0 — корень, имя уникально в папке, свой секрет, размер,
//! тип по расширению, `message_id` у вложений). Адрес —
//! `/f/<p|c|u><id>~<секрет>/<имя>~<секрет>/...` (имя — процентное кодирование):
//! публичный роут без входа — файл байтами, папка — JSON со списком и адресами
//! детей; неверный секрет на любом уровне — 404. Права по входу: `GET/PUT
//! /files/:area/:owner?path=` — проект читает любой, пишет активный член
//! команды (или глобальный админ); `user` — только сам (чужие — 404); `chat` —
//! список вложений корневого чата (PUT — 400: файл чата приходит с сообщением).
//! `PUT /messages/:id/files?name=` — автор сообщения, который может писать в
//! чат; файл ложится в `m<id>/` области корневого чата, деталь чата отдаёт
//! `messages[].files`. Станция: `GET/PUT /station/files/:area?path=` (`project`
//! — проект чата агента, `chat`, `me`; список — строками без секретов, файл —
//! байтами) и `POST /station/attach?name=` (сообщение пользователя агента с
//! файлом в его чате, `origin=agent`) по доступу команды —
//! `station_tokens.chat_id` знает чат агента. CLI `aga` (образ станции) ходит
//! туда curl'ом. Удаления нет (роута нет), то же имя — перезапись (секрет и
//! адрес прежние). Лимит загрузки — 200 МБ.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;

use super::projects::refuse_frozen;
use super::{can_write, can_write_project, AppError, AppState, Found, Station, User};
use crate::chat::files::split_path;
use crate::chat::{FileArea, FileEntry, NewMessage, Resolved};

#[derive(Deserialize)]
pub struct PathQuery {
    #[serde(default)]
    pub path: String,
}

#[derive(Deserialize)]
pub struct NameQuery {
    pub name: String,
}

/// Область по её виду в адресе. Нити делят файлы со своим корневым чатом.
async fn area_of(state: &AppState, kind: &str, owner: i64) -> Result<FileArea, AppError> {
    match kind {
        "project" => Ok(FileArea::Project(
            state.platform.get_project(owner).await.found()?.id,
        )),
        "chat" => Ok(FileArea::Chat(
            state.chat_store.get_chat(owner).await.found()?.root_id,
        )),
        "user" => Ok(FileArea::User(owner)),
        _ => Err(StatusCode::NOT_FOUND.into()),
    }
}

/// Папка или файл области. Корень файлов чата — все прикреплённые к сообщениям
/// корневого чата и нитей, без папок.
async fn resolve(state: &AppState, area: FileArea, path: &str) -> Result<Resolved, AppError> {
    match area {
        FileArea::Chat(root) if split_path(path)?.is_empty() => Ok(Resolved::Dir {
            entry: None,
            children: state.chat_store.chat_files(root).await?,
        }),
        _ => Ok(state.chat_store.list_files(area, path).await?),
    }
}

/// Ответ со списком папки.
fn listing(path: &str, address: Option<String>, children: Vec<FileEntry>) -> serde_json::Value {
    serde_json::json!({ "path": path, "address": address, "entries": children })
}

/// Записать байты: запись в БД, потом объект в хранилище.
async fn store(
    state: &AppState,
    area: FileArea,
    path: &str,
    bytes: Bytes,
    user_id: i64,
    message_id: Option<i64>,
) -> Result<FileEntry, AppError> {
    let content_type = crate::project_files::mime_for(path);
    let size = bytes.len() as i64;
    let entry = state
        .chat_store
        .write_file(area, path, size, &content_type, user_id, message_id)
        .await?;
    state
        .files
        .put(&entry.blob_key, bytes.to_vec())
        .await
        .map_err(|e| AppError::internal(format!("хранилище файлов: {e}")))?;
    Ok(entry)
}

/// Загрузить файл по пути: в проект — член его команды (замороженный не
/// меняется), в личные — сам пользователь. Тот же путь — перезапись. В файлы
/// чата файл попадает только с сообщением.
async fn upload(
    state: &AppState,
    area: FileArea,
    path: &str,
    bytes: Bytes,
    user_id: i64,
) -> Result<FileEntry, AppError> {
    let allowed = match area {
        FileArea::Project(id) => {
            refuse_frozen(&state.platform.get_project(id).await.found()?)?;
            can_write_project(state, id, user_id).await
        }
        FileArea::User(_) => state.chat_store.is_active(user_id).await?,
        FileArea::Chat(_) => {
            let reason = "в файлы чата файл попадает только с сообщением: aga chat attach <файл>";
            return Err(AppError::Text(StatusCode::BAD_REQUEST, reason.into()));
        }
    };
    if !allowed {
        let name = state.chat_store.user_name(user_id).await?;
        let reason = format!("запись запрещена: @{name} не в команде проекта или деактивирован");
        return Err(AppError::Text(StatusCode::FORBIDDEN, reason));
    }
    store(state, area, path, bytes, user_id, None).await
}

// === Люди: по правам ===

/// Папка (с адресами детей) или запись файла. Файлы проекта и чата видит любой
/// участник, личные — только сам пользователь (чужие — 404, их не видно).
pub(super) async fn list_files(
    User(user_id): User,
    State(state): State<AppState>,
    Path((kind, owner)): Path<(String, i64)>,
    Query(q): Query<PathQuery>,
) -> Result<Json<serde_json::Value>, AppError> {
    let area = own_area(&state, &kind, owner, user_id).await?;
    match resolve(&state, area, &q.path).await? {
        Resolved::Dir { entry, children } => {
            let address = match (entry, area) {
                (Some(dir), _) => Some(dir.address),
                (None, FileArea::Chat(_)) => None,
                (None, _) => Some(state.chat_store.area_address(area).await?),
            };
            Ok(Json(listing(&q.path, address, children)))
        }
        Resolved::File(entry) => Ok(Json(serde_json::to_value(entry).unwrap_or_default())),
    }
}

async fn own_area(
    state: &AppState,
    kind: &str,
    owner: i64,
    user_id: i64,
) -> Result<FileArea, AppError> {
    if kind == "user" && owner != user_id {
        return Err(StatusCode::NOT_FOUND.into());
    }
    area_of(state, kind, owner).await
}

/// Загрузить файл (тело — байты файла), см. `upload`.
pub(super) async fn put_file(
    User(user_id): User,
    State(state): State<AppState>,
    Path((kind, owner)): Path<(String, i64)>,
    Query(q): Query<PathQuery>,
    body: Bytes,
) -> Result<Json<FileEntry>, AppError> {
    let area = own_area(&state, &kind, owner, user_id).await?;
    Ok(Json(upload(&state, area, &q.path, body, user_id).await?))
}

/// Прикрепить файл к своему сообщению: автор сообщения, который может
/// писать в чат. Файл ложится в файлы корневого чата, в папку сообщения.
pub(super) async fn attach_file(
    User(user_id): User,
    State(state): State<AppState>,
    Path(message_id): Path<i64>,
    Query(q): Query<NameQuery>,
    body: Bytes,
) -> Result<Json<FileEntry>, AppError> {
    let message = state.chat_store.get_message(message_id).await.found()?;
    if message.author_id != user_id || !can_write(&state, message.chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let name = file_name(&q.name)?;
    let entry = attach(&state, message.chat_id, message_id, &name, body, user_id).await?;
    Ok(Json(entry))
}

/// Имя прикрепляемого файла: одно, без папок.
fn file_name(name: &str) -> Result<String, AppError> {
    match split_path(name)?.as_slice() {
        [name] => Ok(name.to_string()),
        _ => Err(AppError::Text(
            StatusCode::BAD_REQUEST,
            "имя файла — без папок".into(),
        )),
    }
}

async fn attach(
    state: &AppState,
    chat_id: i64,
    message_id: i64,
    name: &str,
    body: Bytes,
    user_id: i64,
) -> Result<FileEntry, AppError> {
    let area = area_of(state, "chat", chat_id).await?;
    let path = format!("m{message_id}/{name}");
    let entry = store(state, area, &path, body, user_id, Some(message_id)).await?;
    let events = &state.centrifuge;
    events.publish_lifecycle("file_attached", chat_id).await;
    Ok(entry)
}

// === Адрес с секретной частью: без входа ===

/// `GET /f/...`: файл — байтами, папка — списком с адресами. Неверная
/// секретная часть — 404, как будто ничего нет.
pub(super) async fn by_address(
    State(state): State<AppState>,
    Path(path): Path<String>,
) -> Result<Response, AppError> {
    let segments: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    match state.chat_store.resolve_address(&segments).await.found()? {
        Resolved::Dir { entry, children } => {
            let (path, address) = entry.map(|e| (e.path, e.address)).unzip();
            Ok(Json(listing(&path.unwrap_or_default(), address, children)).into_response())
        }
        Resolved::File(entry) => download(&state, &entry).await,
    }
}

async fn download(state: &AppState, entry: &FileEntry) -> Result<Response, AppError> {
    let bytes = state
        .files
        .get(&entry.blob_key)
        .await
        .map_err(|e| AppError::internal(format!("хранилище файлов: {e}")))?
        .ok_or(StatusCode::NOT_FOUND)?;
    let name: String = url::form_urlencoded::byte_serialize(entry.name.as_bytes()).collect();
    let headers = [
        (header::CONTENT_TYPE, entry.content_type.clone()),
        (
            header::CONTENT_DISPOSITION,
            format!("inline; filename*=UTF-8''{name}"),
        ),
    ];
    Ok((headers, bytes).into_response())
}

// === Станция: доступ команды агента, обычные пути ===

/// Область станции: `project` — проект чата агента, `chat` — его чат,
/// `me` — личные файлы пользователя агента.
async fn station_area(
    state: &AppState,
    area: &str,
    station: &Station,
) -> Result<FileArea, AppError> {
    match area {
        "me" => Ok(FileArea::User(station.user_id)),
        "chat" => area_of(state, "chat", station.chat_id).await,
        "project" => Ok(FileArea::Project(station.project(state).await?.id)),
        other => Err(AppError::Text(
            StatusCode::NOT_FOUND,
            format!("нет области файлов `{other}`: project, chat или me"),
        )),
    }
}

/// `GET /station/files/:area?path=`: папка — список строками (папка — с `/` на
/// конце, файл — с размером), файл — байты.
pub(super) async fn station_get(
    station: Station,
    State(state): State<AppState>,
    Path(area): Path<String>,
    Query(q): Query<PathQuery>,
) -> Result<Response, AppError> {
    let area = station_area(&state, &area, &station).await?;
    match resolve(&state, area, &q.path).await? {
        Resolved::Dir { children, .. } => {
            let line = |e: &FileEntry| match e.is_dir {
                true => format!("{}/\n", e.name),
                false => format!("{}\t{}\n", e.name, e.size),
            };
            Ok(children
                .iter()
                .map(line)
                .collect::<String>()
                .into_response())
        }
        Resolved::File(entry) => download(&state, &entry).await,
    }
}

/// `PUT /station/files/:area?path=`: записать файл, см. `upload`.
pub(super) async fn station_put(
    station: Station,
    State(state): State<AppState>,
    Path(area): Path<String>,
    Query(q): Query<PathQuery>,
    body: Bytes,
) -> Result<String, AppError> {
    let area = station_area(&state, &area, &station).await?;
    let entry = upload(&state, area, &q.path, body, station.user_id).await?;
    Ok(format!("записано: {} ({} байт)\n", entry.path, entry.size))
}

/// `POST /station/attach?name=`: новое сообщение пользователя агента в его
/// чате с прикреплённым файлом (тело — байты файла).
pub(super) async fn station_attach(
    Station { user_id, chat_id }: Station,
    State(state): State<AppState>,
    Query(q): Query<NameQuery>,
    body: Bytes,
) -> Result<String, AppError> {
    let denied = || AppError::Text(StatusCode::FORBIDDEN, "в этот чат писать нельзя".into());
    if !can_write(&state, chat_id, user_id).await {
        return Err(denied());
    }
    let name = file_name(&q.name)?;
    let text = format!("📎 {name}");
    let message = NewMessage {
        by_agent: true,
        ..text.as_str().into()
    };
    let sent = state.chat_store.send_message(chat_id, user_id, message);
    let message = sent.await?.ok_or_else(denied)?;
    let id = message.id;
    attach(&state, chat_id, id, &name, body, user_id).await?;
    state.centrifuge.publish_message(&message).await;
    Ok(format!("прикреплено к сообщению #{id}: {name}\n"))
}
