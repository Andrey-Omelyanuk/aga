//! Файлы ядра: проекта, чата и личные. Байты — в хранилище (`blobs.rs`),
//! структура и секреты адресов — в БД (`chat/files.rs`).
//!
//! Три входа:
//! - люди (SSO) — по правам: файлы проекта читают все, пишут члены его
//!   команды; файлы чата — прикреплённые к сообщениям, прикрепляет тот, кто
//!   может писать в чат; личные — только сам пользователь;
//! - адрес с секретной частью (`/f/...`) — без входа: кто знает адрес файла,
//!   скачивает его, адрес папки — видит её содержимое; неверный секрет — 404;
//! - станция (доступ команды агента, `/station/...`) — обычными путями без
//!   секретов, с правами пользователя агента; ключей хранилища у станции нет.
//!
//! Отдельный файл не удаляют: под тем же именем он перезаписывается. Файлы чата
//! удаляются вместе с ним, и адреса их больше не открываются.
//!
//! # Файлы ядра
//!
//! Байты — в хранилище по ключу `<секрет области>/<секрет файла>` (S3:
//! path-style, SigV4, бакет `AGA_S3_BUCKET` заводится при старте и при первом
//! `NoSuchBucket`; без `AGA_S3_URL`/ключей — папка `files/` рядом с БД).
//! Структура — `file_areas` (вид, владелец, секрет области), `file_nodes`
//! (дерево: `parent_id` 0 — корень, имя уникально в папке, свой секрет, размер,
//! тип по расширению, `message_id` у вложений) и `chat_uploads` (загружено, но
//! не отправлено).
//!
//! Адрес — `/f/<p|c|u><id>~<секрет>/<имя>~<секрет>/...` (имя — процентное
//! кодирование): публичный роут без входа — файл байтами, целиком или частью
//! (`Range`), по мере чтения из хранилища; папка — JSON со списком и адресами
//! детей; неверный секрет на любом уровне — 404.
//!
//! Права по входу: `GET/PUT /files/:area/:owner?path=` — проект читает любой,
//! пишет активный член команды (или глобальный админ); `user` — только сам
//! (чужие — 404); `chat` — список вложений корневого чата (PUT — 400: файл чата
//! приходит с сообщением), закрытого чата — только тому, кто его видит (404).
//!
//! `PUT /chats/:id/files?name=` — файл к сообщению, которое ещё не отправлено:
//! ответ несёт `id`, его передают в `POST /chats/:id/messages` (`files`), и файл
//! ложится в `m<id>/` области корневого чата вместе с сообщением. `files` есть
//! у самого сообщения — в детали чата и в событии. Прикрепить файл к уже
//! отправленному нельзя: агент работает и его не увидит.
//!
//! Голос — такой же файл к будущему сообщению. `POST
//! /chats/:id/files/:upload_id/transcript` отдаёт его расшифровку (`text`), её
//! делает подключение, выбранное на странице «LLM», а пока его нет — локальный
//! сервис (`speech.rs`); в сообщение её кладёт веб-клиент и там же называет
//! запись в `voices`: агенту она уже не нужна. Нет ни того, ни
//! другого или локальный не запущен — 409, сервис отказал — 502, речи не
//! слышно — 422, причина — текстом. Чужой или уже отправленный файл — 404.
//! Обращения и команды в тексте уже набраны (`spoken.rs`): `@имя` и `/сокращение`;
//! `?into_empty=true` (поле ввода пустое) — ещё и `#конец`.
//!
//! Станция: `GET/PUT /station/files/:area?path=` (`project` — проект чата агента,
//! `chat`, `me`; список — строками без секретов, у `chat` с путём `m<id>/<имя>` и
//! без записей голоса, чей текст в сообщении; файл — байтами) и `POST /station/attach?name=` (сообщение пользователя агента
//! с файлом в его чате, `origin=agent`) по доступу команды —
//! `station_tokens.chat_id` знает чат агента. `POST /station/transcribe?name=` —
//! расшифровка файла из тела тем же сервисом, что и голос: строка на слово,
//! `<начало> <конец> <слово>` в секундах; без речи — пусто; файл нигде не
//! остаётся. CLI `aga` (образ станции) ходит туда curl'ом.
//!
//! Роута удаления нет, то же имя — перезапись (секрет и адрес прежние).
//! Лимит загрузки — 200 МБ.

use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};

use super::chat::visible_chat;
use super::projects::{refuse_frozen, visible_project};
use super::{can_write, can_write_from_station, can_write_project};
use super::{AppError, AppState, Found, Station, User};
use crate::chat::files::split_path;
use crate::chat::{Chat, FileArea, FileEntry, NewMessage, Resolved, Upload};
use crate::platform::CapabilityKind;
use crate::speech::{SpeechError, SpeechService, Spoken};
use crate::spoken::{self, Known};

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

/// Положить байты файла в хранилище.
pub(super) async fn put_blob(state: &AppState, key: &str, bytes: Bytes) -> Result<(), AppError> {
    let put = state.files.put(key, bytes).await;
    put.map_err(|e| AppError::internal(format!("хранилище файлов: {e}")))
}

/// Загрузить файл по пути: в проект — член его команды (замороженный не
/// меняется), в личные — сам пользователь. Тот же путь — перезапись. В файлы
/// чата файл попадает только с сообщением. Со станции (`station`) права — у
/// команды агента.
async fn upload(
    state: &AppState,
    area: FileArea,
    path: &str,
    bytes: Bytes,
    user_id: i64,
    station: Option<&Station>,
) -> Result<FileEntry, AppError> {
    let allowed = match area {
        FileArea::Project(id) => {
            refuse_frozen(&state.platform.get_project(id).await.found()?)?;
            match station {
                Some(station) => can_write_from_station(state, id, station).await,
                None => can_write_project(state, id, user_id).await,
            }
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
    let content_type = crate::project_files::mime_for(path);
    let size = bytes.len() as i64;
    let entry = state
        .chat_store
        .write_file(area, path, size, &content_type, user_id)
        .await?;
    put_blob(state, &entry.blob_key, bytes).await?;
    Ok(entry)
}

// === Люди: по правам ===

/// Папка (с адресами детей) или запись файла. Файлы проекта и его чатов видит
/// любой участник, проекта настроек и закрытого чата — тот, кто видит их самих, личные — только сам
/// пользователь (чужие — 404, их не видно).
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
    match kind {
        "chat" => drop(visible_chat(state, owner, user_id).await?),
        "project" => drop(visible_project(state, owner, user_id).await?),
        _ => {}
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
    Ok(Json(
        upload(&state, area, &q.path, body, user_id, None).await?,
    ))
}

/// Загрузить файл к сообщению, которое ещё не отправлено, — тому, кто может
/// писать в чат. Прикрепляет его `POST /chats/:id/messages` по `id` из ответа.
pub(super) async fn upload_to_chat(
    User(user_id): User,
    State(state): State<AppState>,
    Path(chat_id): Path<i64>,
    Query(q): Query<NameQuery>,
    body: Bytes,
) -> Result<Json<Upload>, AppError> {
    if !can_write(&state, chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let name = file_name(&q.name)?;
    Ok(Json(
        chat_upload(&state, chat_id, &name, body, user_id).await?,
    ))
}

#[derive(Deserialize)]
pub struct TranscriptQuery {
    /// Поле ввода пустое: текст станет началом сообщения.
    #[serde(default)]
    into_empty: bool,
}

#[derive(Serialize)]
pub struct Transcript {
    pub text: String,
}

/// Расшифровать голос, загруженный к ещё не отправленному сообщению, — тому,
/// кто его загрузил.
pub(super) async fn transcribe_upload(
    User(user_id): User,
    State(state): State<AppState>,
    Path((chat_id, upload_id)): Path<(i64, i64)>,
    Query(TranscriptQuery { into_empty }): Query<TranscriptQuery>,
) -> Result<Json<Transcript>, AppError> {
    if !can_write(&state, chat_id, user_id).await {
        return Err(StatusCode::FORBIDDEN.into());
    }
    let chat = state.chat_store.get_chat(chat_id).await.found()?;
    let upload = state
        .chat_store
        .get_upload(chat.root_id, user_id, upload_id)
        .await;
    let upload = upload.found()?;
    let transcriber = Transcriber::of(&state).await?;
    let storage = |e: String| AppError::internal(format!("хранилище файлов: {e}"));
    let stored = state.files.get(&upload.blob_key, None).await;
    let audio: Vec<Bytes> = stored
        .map_err(storage)?
        .ok_or(StatusCode::NOT_FOUND)?
        .try_collect()
        .await
        .map_err(|e| storage(e.to_string()))?;
    let (known, hint) = known_in(&state, &chat).await?;
    let service = &transcriber.service;
    let transcribed = service.transcribe(&upload.name, audio.concat(), &hint);
    let text = transcribed.await.map_err(|e| transcriber.failure(e))?;
    if text.is_empty() {
        let reason = "речи в записи не слышно".to_string();
        return Err(AppError::Text(StatusCode::UNPROCESSABLE_ENTITY, reason));
    }
    let text = spoken::as_typed(&text, &known, into_empty);
    Ok(Json(Transcript { text }))
}

/// Кого и что можно назвать голосом в этом чате и подсказка об этом сервису
/// распознавания. Сервис бывает внешним, поэтому в подсказке не все пользователи,
/// а только команды проекта. В закрытом чате звать некого.
async fn known_in(state: &AppState, chat: &Chat) -> Result<(Known, String), AppError> {
    let shortcuts = state
        .platform
        .list_capabilities(CapabilityKind::Shortcut, false)
        .await?;
    let shortcuts = shortcuts.into_iter().map(|s| s.name).collect();
    let mut known = Known {
        people: Vec::new(),
        shortcuts,
    };
    let mut team = Vec::new();
    if let Some(project_id) = chat.project_id.filter(|_| !chat.is_private) {
        let project = state.platform.get_project(project_id).await.found()?;
        let mut members = Vec::new();
        for team_id in project.team_ids {
            members.extend(state.platform.get_team(team_id).await.found()?.members);
        }
        for user in state.chat_store.list_users().await? {
            if user.active {
                if members.contains(&user.id) {
                    team.push(user.name.clone());
                }
                known.people.push(user.name);
            }
        }
    }
    let hint = spoken::hint(&team, &known.shortcuts);
    Ok((known, hint))
}

/// Чем расшифровывать речь: сервис, выбранный админом, а без него — локальный.
struct Transcriber {
    service: SpeechService,
    is_local: bool,
}

impl Transcriber {
    async fn of(state: &AppState) -> Result<Self, AppError> {
        let chosen = state.platform.speech_llm().await?.map(SpeechService::from);
        let is_local = chosen.is_none();
        let service = chosen.or_else(|| state.local_speech.clone());
        let service = service.ok_or_else(|| {
            let reason = "распознавание речи не настроено: админ выбирает его на странице «LLM»";
            AppError::Text(StatusCode::CONFLICT, reason.into())
        })?;
        Ok(Self { service, is_local })
    }

    /// Причина отказа. Ответ сервиса — только в лог: в нём бывает часть ключа.
    fn failure(&self, e: SpeechError) -> AppError {
        tracing::error!("распознавание речи ({}): {e}", self.service.url);
        let (code, reason) = match e {
            SpeechError::Unreachable(_) if self.is_local => (
                StatusCode::CONFLICT,
                "локальное распознавание речи не запущено: админ запускает его \
                 (`make speech-up`) или выбирает сервис на странице «LLM»",
            ),
            SpeechError::Untimed => (
                StatusCode::BAD_GATEWAY,
                "сервис распознавания речи не отдаёт время слов: админ выбирает \
                 другой на странице «LLM»",
            ),
            _ => (
                StatusCode::BAD_GATEWAY,
                "сервис распознавания речи не ответил или отказал: причину админ \
                 видит в логе ядра",
            ),
        };
        AppError::Text(code, reason.into())
    }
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

async fn chat_upload(
    state: &AppState,
    chat_id: i64,
    name: &str,
    body: Bytes,
    user_id: i64,
) -> Result<Upload, AppError> {
    let root = state.chat_store.get_chat(chat_id).await.found()?.root_id;
    let content_type = crate::project_files::mime_for(name);
    let size = body.len() as i64;
    let upload = state
        .chat_store
        .upload(root, user_id, name, size, &content_type)
        .await?;
    put_blob(state, &upload.blob_key, body).await?;
    Ok(upload)
}

// === Адрес с секретной частью: без входа ===

/// `GET /f/...`: файл — байтами (по `Range` — только запрошенная часть: так
/// браузер перематывает видео), папка — списком с адресами. Неверная секретная
/// часть — 404, как будто ничего нет.
pub(super) async fn by_address(
    State(state): State<AppState>,
    Path(path): Path<String>,
    headers: HeaderMap,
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
        Resolved::File(entry) => {
            let range = headers.get(header::RANGE).and_then(|r| r.to_str().ok());
            download(&state, &entry, range).await
        }
    }
}

async fn download(
    state: &AppState,
    entry: &FileEntry,
    range: Option<&str>,
) -> Result<Response, AppError> {
    let size = entry.size as u64;
    let part = range.map_or(Part::Whole, |r| requested_part(r, size));
    let (status, range, length, content_range) = match part {
        Part::Whole => (StatusCode::OK, None, size, None),
        Part::Range(first, last) => (
            StatusCode::PARTIAL_CONTENT,
            Some(first..=last),
            last - first + 1,
            Some(format!("bytes {first}-{last}/{size}")),
        ),
        Part::Outside => {
            let headers = [(header::CONTENT_RANGE, format!("bytes */{size}"))];
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response());
        }
    };
    let bytes = state
        .files
        .get(&entry.blob_key, range)
        .await
        .map_err(|e| AppError::internal(format!("хранилище файлов: {e}")))?
        .ok_or(StatusCode::NOT_FOUND)?;
    let name: String = url::form_urlencoded::byte_serialize(entry.name.as_bytes()).collect();
    let headers = [
        (header::CONTENT_TYPE, entry.content_type.clone()),
        (header::CONTENT_LENGTH, length.to_string()),
        (header::ACCEPT_RANGES, "bytes".into()),
        (
            header::CONTENT_DISPOSITION,
            format!("inline; filename*=UTF-8''{name}"),
        ),
    ];
    let content_range = content_range.map(|r| [(header::CONTENT_RANGE, r)]);
    let body = Body::from_stream(bytes);
    Ok((status, headers, content_range, body).into_response())
}

/// Что из файла просят заголовком `Range`.
#[derive(Debug, PartialEq)]
enum Part {
    Whole,
    /// Байты от первого до последнего включительно.
    Range(u64, u64),
    /// Такой части в файле нет.
    Outside,
}

/// Разобрать `Range` для файла размером `size`. Непонятный заголовок и
/// несколько частей сразу — весь файл: так разрешает HTTP.
fn requested_part(range: &str, size: u64) -> Part {
    let bounds = range.strip_prefix("bytes=").and_then(|r| r.split_once('-'));
    let Some((first, last)) = bounds.map(|(a, b)| (a.trim(), b.trim())) else {
        return Part::Whole;
    };
    let (first, last) = match (first.parse::<u64>(), last.parse::<u64>()) {
        // Последние `n` байт.
        (Err(_), Ok(n)) if first.is_empty() && n > 0 => (size.saturating_sub(n), size),
        (Err(_), Ok(0)) if first.is_empty() => return Part::Outside,
        (Ok(first), Err(_)) if last.is_empty() => (first, size),
        (Ok(first), Ok(last)) if first <= last => (first, last),
        _ => return Part::Whole,
    };
    if first >= size {
        return Part::Outside;
    }
    Part::Range(first, last.min(size - 1))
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
            // Корень файлов чата — без папок: чтобы скачать файл, нужен путь.
            let whole_chat = matches!(area, FileArea::Chat(_)) && q.path.is_empty();
            let line = |e: &FileEntry| match e.is_dir {
                true => format!("{}/\n", e.name),
                false if whole_chat => format!("{}\t{}\n", e.path, e.size),
                false => format!("{}\t{}\n", e.name, e.size),
            };
            Ok(children
                .iter()
                .filter(|e| !e.voice)
                .map(line)
                .collect::<String>()
                .into_response())
        }
        Resolved::File(entry) => download(&state, &entry, None).await,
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
    let entry = upload(&state, area, &q.path, body, station.user_id, Some(&station)).await?;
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
    let upload = chat_upload(&state, chat_id, &name, body, user_id).await?;
    let text = format!("📎 {name}");
    let message = NewMessage {
        by_agent: true,
        uploads: &[upload.id],
        ..text.as_str().into()
    };
    let sent = state.chat_store.send_message(chat_id, user_id, message);
    let message = sent.await?.ok_or_else(denied)?;
    state
        .centrifuge
        .publish_message(&state.chat_store, &message)
        .await;
    let id = message.id;
    Ok(format!(
        "прикреплено к сообщению #{id}: chat:m{id}/{name}\n"
    ))
}

/// Расшифровать файл со станции (тело — его байты): строка на слово со временем.
pub(super) async fn station_transcribe(
    _: Station,
    State(state): State<AppState>,
    Query(q): Query<NameQuery>,
    body: Bytes,
) -> Result<String, AppError> {
    let name = file_name(&q.name)?;
    let transcriber = Transcriber::of(&state).await?;
    let heard = transcriber.service.transcribe_timed(&name, body.to_vec());
    let spoken = heard.await.map_err(|e| transcriber.failure(e))?;
    let line = |s: Spoken| format!("{:.2} {:.2} {}\n", s.start, s.end, s.text);
    Ok(spoken.into_iter().map(line).collect())
}
