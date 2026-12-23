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
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;

use super::{can_write_project, current_user, AppError, AppState};
use crate::chat::files::{split_path, FileError};
use crate::chat::{FileArea, FileEntry, Resolved};

#[derive(Deserialize)]
pub struct PathQuery {
    #[serde(default)]
    pub path: String,
}

#[derive(Deserialize)]
pub struct NameQuery {
    pub name: String,
}

fn text(code: StatusCode, body: impl Into<String>) -> Response {
    (
        code,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        format!("{}\n", body.into()),
    )
        .into_response()
}

fn file_error(e: FileError) -> AppError {
    match e {
        FileError::BadPath(_) | FileError::IsDir(_) | FileError::NotDir(_) => {
            AppError::Text(StatusCode::BAD_REQUEST, e.to_string())
        }
        FileError::NotFound(_) => AppError::Text(StatusCode::NOT_FOUND, e.to_string()),
        FileError::Db(e) => AppError::internal(e),
    }
}

/// В файлы замороженного проекта ничего не загружается (409 с причиной).
async fn refuse_frozen_project(state: &AppState, project_id: i64) -> Result<(), AppError> {
    match state.platform.get_project(project_id).await? {
        Some(p) => super::projects::refuse_frozen(&p),
        None => Ok(()),
    }
}

/// Корневой чат (нити делят файлы со своим корнем).
async fn root_chat(state: &AppState, chat_id: i64) -> Result<i64, AppError> {
    let chat = state
        .chat_store
        .get_chat(chat_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(chat.root_id)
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
    let entry = state
        .chat_store
        .write_file(
            area,
            path,
            bytes.len() as i64,
            &content_type,
            user_id,
            message_id,
        )
        .await
        .map_err(file_error)?;
    state
        .files
        .put(&entry.blob_key, bytes.to_vec(), &content_type)
        .await
        .map_err(|e| AppError::internal(format!("хранилище файлов: {e}")))?;
    Ok(entry)
}

// === Люди: по правам ===

/// Область из пути запроса и проверка чтения: проект и чат — любой
/// участник; личные — только сам пользователь (чужие — 404, их не видно).
async fn readable_area(
    state: &AppState,
    user_id: i64,
    area: &str,
    owner: i64,
) -> Result<FileArea, AppError> {
    match area {
        "project" => {
            state
                .platform
                .get_project(owner)
                .await?
                .ok_or(StatusCode::NOT_FOUND)?;
            Ok(FileArea::Project(owner))
        }
        "chat" => Ok(FileArea::Chat(root_chat(state, owner).await?)),
        "user" if owner == user_id => Ok(FileArea::User(owner)),
        _ => Err(StatusCode::NOT_FOUND.into()),
    }
}

/// Папка (с адресами детей) или запись файла.
pub(super) async fn list_files(
    State(state): State<AppState>,
    Path((area, owner)): Path<(String, i64)>,
    Query(q): Query<PathQuery>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let area = readable_area(&state, user_id, &area, owner).await?;
    if let FileArea::Chat(root) = area {
        // Файлы чата — все прикреплённые к сообщениям корня и нитей.
        let files = state.chat_store.chat_files(root).await?;
        return Ok(Json(listing("", None, files)));
    }
    match state
        .chat_store
        .list_files(area, &q.path)
        .await
        .map_err(file_error)?
    {
        Resolved::Dir { entry, children } => {
            let address = match entry {
                Some(e) => e.address,
                None => state.chat_store.area_address(area).await?,
            };
            Ok(Json(listing(&q.path, Some(address), children)))
        }
        Resolved::File(entry) => Ok(Json(serde_json::to_value(entry).unwrap_or_default())),
    }
}

/// Загрузить файл по пути (тело — байты файла): в проект — член команды, в
/// свои личные — сам пользователь. Тот же путь — перезапись.
pub(super) async fn put_file(
    State(state): State<AppState>,
    Path((area, owner)): Path<(String, i64)>,
    Query(q): Query<PathQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<FileEntry>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let area = readable_area(&state, user_id, &area, owner).await?;
    if let FileArea::Project(id) = area {
        refuse_frozen_project(&state, id).await?;
    }
    let area = match area {
        FileArea::Project(id) if can_write_project(&state, id, user_id).await => {
            FileArea::Project(id)
        }
        FileArea::User(id) if state.chat_store.is_active(user_id).await? => FileArea::User(id),
        // Файлы чата прикрепляют к сообщению (`PUT /messages/:id/files`).
        FileArea::Chat(_) => return Err(StatusCode::BAD_REQUEST.into()),
        _ => return Err(StatusCode::FORBIDDEN.into()),
    };
    Ok(Json(
        store(&state, area, &q.path, body, user_id, None).await?,
    ))
}

/// Прикрепить файл к своему сообщению: автор сообщения, который может
/// писать в чат. Файл ложится в файлы корневого чата, в папку сообщения.
pub(super) async fn attach_file(
    State(state): State<AppState>,
    Path(message_id): Path<i64>,
    Query(q): Query<NameQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<FileEntry>, AppError> {
    let user_id = current_user(&state, &headers).await?;
    let message = state
        .chat_store
        .get_message(message_id)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    if message.author_id != user_id || !super::can_write(&state, message.chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    attach(&state, message.chat_id, message_id, &q.name, body, user_id).await
}

async fn attach(
    state: &AppState,
    chat_id: i64,
    message_id: i64,
    name: &str,
    body: Bytes,
    user_id: i64,
) -> Result<Json<FileEntry>, AppError> {
    let segments = split_path(name).map_err(file_error)?;
    let [name] = segments.as_slice() else {
        return Err(AppError::Text(
            StatusCode::BAD_REQUEST,
            "имя файла — без папок".into(),
        ));
    };
    let root = root_chat(state, chat_id).await?;
    let path = format!("m{message_id}/{name}");
    let entry = store(
        state,
        FileArea::Chat(root),
        &path,
        body,
        user_id,
        Some(message_id),
    )
    .await?;
    state
        .centrifuge
        .publish_message(chat_id, message_id, user_id)
        .await;
    Ok(Json(entry))
}

// === Адрес с секретной частью: без входа ===

/// `GET /f/...`: файл — байтами, папка — списком с адресами. Неверная
/// секретная часть — 404, как будто ничего нет.
pub(super) async fn by_address(
    State(state): State<AppState>,
    Path(path): Path<String>,
) -> Result<Response, AppError> {
    let Some(segments) = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect::<Option<Vec<_>>>()
    else {
        return Err(StatusCode::NOT_FOUND.into());
    };
    match state.chat_store.resolve_address(&segments).await? {
        None => Err(StatusCode::NOT_FOUND.into()),
        Some(Resolved::Dir { entry, children }) => {
            let address = entry.as_ref().map(|e| e.address.clone());
            let path = entry.map(|e| e.path).unwrap_or_default();
            Ok(Json(listing(&path, address, children)).into_response())
        }
        Some(Resolved::File(entry)) => download(&state, &entry).await,
    }
}

/// Процентное декодирование сегмента пути (UTF-8); битая кодировка — None.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

async fn download(state: &AppState, entry: &FileEntry) -> Result<Response, AppError> {
    let bytes = state
        .files
        .get(&entry.blob_key)
        .await
        .map_err(|e| AppError::internal(format!("хранилище файлов: {e}")))?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok((
        [
            (header::CONTENT_TYPE, entry.content_type.clone()),
            (
                header::CONTENT_DISPOSITION,
                format!(
                    "inline; filename*=UTF-8''{}",
                    url::form_urlencoded::byte_serialize(entry.name.as_bytes()).collect::<String>()
                ),
            ),
        ],
        bytes,
    )
        .into_response())
}

// === Станция: доступ команды агента, обычные пути ===

/// Пользователь и чат доступа команды; без доступа — 401 текстом.
async fn station_access(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<(i64, Option<i64>), AppError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .unwrap_or("");
    match state.chat_store.station_token(token).await {
        Ok(Some(access)) => Ok(access),
        _ => Err(AppError::Text(
            StatusCode::UNAUTHORIZED,
            "нужен доступ команды агента на станции (AGA_TOKEN): он выдаётся на время команды"
                .into(),
        )),
    }
}

/// Область станции: `project` — проект чата агента, `chat` — его чат,
/// `me` — личные файлы пользователя агента.
async fn station_area(
    state: &AppState,
    area: &str,
    user_id: i64,
    chat_id: Option<i64>,
) -> Result<FileArea, AppError> {
    let no_chat = || AppError::Text(StatusCode::NOT_FOUND, "команда идёт не из чата".into());
    match area {
        "me" => Ok(FileArea::User(user_id)),
        "project" => {
            let chat_id = chat_id.ok_or_else(no_chat)?;
            match state.chat_store.project_id_for_chat(chat_id).await {
                Ok(Some(project)) => Ok(FileArea::Project(project)),
                _ => Err(AppError::Text(
                    StatusCode::NOT_FOUND,
                    "у чата нет проекта — файлов проекта нет".into(),
                )),
            }
        }
        "chat" => {
            let chat_id = chat_id.ok_or_else(no_chat)?;
            root_chat(state, chat_id).await.map(FileArea::Chat)
        }
        other => Err(AppError::Text(
            StatusCode::NOT_FOUND,
            format!("нет области файлов `{other}`: project, chat или me"),
        )),
    }
}

/// Строка списка для станции: папка — с `/` на конце, файл — с размером.
fn station_line(e: &FileEntry) -> String {
    if e.is_dir {
        format!("{}/", e.name)
    } else {
        format!("{}\t{}", e.name, e.size)
    }
}

/// `GET /station/files/:area?path=`: папка — список строками, файл — байты.
pub(super) async fn station_get(
    State(state): State<AppState>,
    Path(area): Path<String>,
    Query(q): Query<PathQuery>,
    headers: HeaderMap,
) -> Response {
    let (user_id, chat_id) = match station_access(&state, &headers).await {
        Ok(a) => a,
        Err(e) => return e.into_response(),
    };
    let area = match station_area(&state, &area, user_id, chat_id).await {
        Ok(a) => a,
        Err(e) => return e.into_response(),
    };
    let resolved = if let FileArea::Chat(root) = area {
        if split_path(&q.path).map(|s| s.is_empty()).unwrap_or(false) {
            match state.chat_store.chat_files(root).await {
                Ok(files) => Ok(Resolved::Dir {
                    entry: None,
                    children: files,
                }),
                Err(e) => Err(FileError::Db(e)),
            }
        } else {
            state.chat_store.list_files(area, &q.path).await
        }
    } else {
        state.chat_store.list_files(area, &q.path).await
    };
    match resolved {
        Ok(Resolved::Dir { children, .. }) => text(
            StatusCode::OK,
            children
                .iter()
                .map(station_line)
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Ok(Resolved::File(entry)) => download(&state, &entry)
            .await
            .unwrap_or_else(|e| e.into_response()),
        Err(e) => file_error(e).into_response(),
    }
}

/// `PUT /station/files/:area?path=`: записать файл. Проект — член команды
/// проекта, `me` — свои личные; в файлы чата — только `attach`.
pub(super) async fn station_put(
    State(state): State<AppState>,
    Path(area): Path<String>,
    Query(q): Query<PathQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (user_id, chat_id) = match station_access(&state, &headers).await {
        Ok(a) => a,
        Err(e) => return e.into_response(),
    };
    let area = match station_area(&state, &area, user_id, chat_id).await {
        Ok(a) => a,
        Err(e) => return e.into_response(),
    };
    if let FileArea::Project(id) = area {
        if let Err(e) = refuse_frozen_project(&state, id).await {
            return e.into_response();
        }
    }
    let allowed = match area {
        FileArea::Project(id) => can_write_project(&state, id, user_id).await,
        FileArea::User(_) => state.chat_store.is_active(user_id).await.unwrap_or(false),
        FileArea::Chat(_) => {
            return text(
                StatusCode::BAD_REQUEST,
                "в файлы чата файл попадает только с сообщением: aga chat attach <файл>",
            )
        }
    };
    if !allowed {
        let name = state
            .chat_store
            .get_user(user_id)
            .await
            .ok()
            .flatten()
            .map(|u| u.name)
            .unwrap_or_default();
        return text(
            StatusCode::FORBIDDEN,
            format!("запись запрещена: @{name} не в команде проекта"),
        );
    }
    match store(&state, area, &q.path, body, user_id, None).await {
        Ok(entry) => text(
            StatusCode::OK,
            format!("записано: {} ({} байт)", entry.path, entry.size),
        ),
        Err(e) => e.into_response(),
    }
}

/// `POST /station/attach?name=`: новое сообщение пользователя агента в его
/// чате с прикреплённым файлом (тело — байты файла).
pub(super) async fn station_attach(
    State(state): State<AppState>,
    Query(q): Query<NameQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (user_id, chat_id) = match station_access(&state, &headers).await {
        Ok(a) => a,
        Err(e) => return e.into_response(),
    };
    let Some(chat_id) = chat_id else {
        return text(StatusCode::NOT_FOUND, "команда идёт не из чата");
    };
    if !super::can_write(&state, chat_id, user_id).await {
        return text(StatusCode::FORBIDDEN, "в этот чат писать нельзя");
    }
    if let Err(e) = split_path(&q.name) {
        return file_error(e).into_response();
    }
    let message = match state
        .chat_store
        .send_message_with_origin(
            chat_id,
            user_id,
            &format!("📎 {}", q.name),
            "",
            None,
            None,
            "agent",
        )
        .await
    {
        Ok(Some(m)) => m,
        Ok(None) => return text(StatusCode::FORBIDDEN, "в этот чат писать нельзя"),
        Err(e) => return AppError::internal(e).into_response(),
    };
    match attach(&state, chat_id, message.id, &q.name, body, user_id).await {
        Ok(Json(entry)) => text(
            StatusCode::OK,
            format!("прикреплено к сообщению #{}: {}", message.id, entry.name),
        ),
        Err(e) => e.into_response(),
    }
}
