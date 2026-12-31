//! Файлы ядра: структура (области, папки, имена, секреты адресов) — здесь,
//! байты — в хранилище (`blobs.rs`) по ключу `<секрет области>/<секрет файла>`.
//!
//! Областей три: файлы проекта, файлы чата (корневого — нити делят файлы со
//! своим корнем; файл чата лежит в папке своего сообщения) и личные файлы
//! пользователя. У области, каждой папки и файла — секретная часть адреса:
//! адрес `/f/<область>/<имя>~<секрет>/...` знает только тот, кому его
//! показали, — угадать его нельзя. Отдельный файл не удаляют: под тем же именем он
//! перезаписывается (секрет и адрес остаются прежними). Файлы чата удаляются
//! вместе с ним (`archive.rs`).
//!
//! Файл чата загружается до отправки сообщения (`upload`, таблица
//! `chat_uploads`) и попадает в папку `m<id>` вместе с ним, одной транзакцией.
//! Загруженный, но не отправленный среди файлов чата не виден. Копия сообщения
//! в родителе нити делит байты с оригиналом: у её файлов тот же секрет.
//!
//! Запись голоса, чей текст уже в сообщении, помечена (`voice_files`,
//! `FileEntry::voice`): людям она — файл как файл, агенту не показывается ни в
//! контексте, ни в списке файлов чата. Помечает отправитель (`NewMessage::voices`):
//! только он знает, что расшифровка дошла до текста.

use super::*;
use serde::{Deserialize, Serialize};
use sqlx::{Row, SqliteConnection};

/// Область файлов: проект, чат (корневой) или пользователь.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileArea {
    Project(i64),
    Chat(i64),
    User(i64),
}

impl FileArea {
    fn kind(&self) -> &'static str {
        match self {
            FileArea::Project(_) => "project",
            FileArea::Chat(_) => "chat",
            FileArea::User(_) => "user",
        }
    }

    fn owner(&self) -> i64 {
        match self {
            FileArea::Project(id) | FileArea::Chat(id) | FileArea::User(id) => *id,
        }
    }

    /// Буква области в адресе.
    fn letter(&self) -> char {
        match self {
            FileArea::Project(_) => 'p',
            FileArea::Chat(_) => 'c',
            FileArea::User(_) => 'u',
        }
    }

    fn from_db(kind: &str, owner: i64) -> Option<Self> {
        match kind {
            "project" => Some(FileArea::Project(owner)),
            "chat" => Some(FileArea::Chat(owner)),
            "user" => Some(FileArea::User(owner)),
            _ => None,
        }
    }
}

/// Файл или папка: имя, адрес с секретной частью, размер.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FileEntry {
    #[serde(skip)]
    pub id: i64,
    pub name: String,
    /// Путь от корня области (без секретов): `docs/readme.md`.
    pub path: String,
    pub is_dir: bool,
    pub size: i64,
    pub content_type: String,
    /// Адрес с секретной частью (`/f/...`): кто знает адрес, тот читает.
    pub address: String,
    /// Сообщение, к которому прикреплён файл (файлы чата).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<i64>,
    /// Запись голоса, чей текст уже в сообщении: агенту не показывается.
    #[serde(skip)]
    pub voice: bool,
    #[serde(skip)]
    pub blob_key: String,
}

/// Файл, загруженный к ещё не отправленному сообщению.
#[derive(Debug, Clone, Serialize)]
pub struct Upload {
    /// С ним файл прикрепляют к сообщению (`NewMessage::uploads`).
    pub id: i64,
    pub name: String,
    #[serde(skip)]
    pub blob_key: String,
}

/// Что лежит по адресу.
#[derive(Debug, Clone)]
pub enum Resolved {
    Dir {
        entry: Option<FileEntry>,
        children: Vec<FileEntry>,
    },
    File(FileEntry),
}

/// Отказ в работе с файлами: текст уходит человеку или агенту.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("недопустимый путь: {0}")]
    BadPath(String),
    #[error("не найдено: {0}")]
    NotFound(String),
    #[error("{0} — папка, а не файл")]
    IsDir(String),
    #[error("{0} — файл, а не папка")]
    NotDir(String),
    #[error("база данных: {0}")]
    Db(#[from] sqlx::Error),
}

fn new_secret() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// Сегменты пути от корня области: без пустых, `.`, `..`, `~`, `\` и
/// управляющих символов (`~` разделяет имя и секрет в адресе).
pub fn split_path(path: &str) -> Result<Vec<String>, FileError> {
    let trimmed = path.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for seg in trimmed.split('/') {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || seg.len() > 255
            || seg.chars().any(|c| c == '~' || c == '\\' || c.is_control())
        {
            return Err(FileError::BadPath(path.to_string()));
        }
        out.push(seg.to_string());
    }
    Ok(out)
}

/// Сегмент адреса: имя (с процентным кодированием) и секрет.
fn address_segment(name: &str, secret: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    format!("{out}~{secret}")
}

/// Адрес корня области с секретом `secret`.
fn root_address(area: FileArea, secret: &str) -> String {
    format!("/f/{}{}~{secret}", area.letter(), area.owner())
}

/// Папка сообщения `m<id>` в файлах корневого чата.
async fn message_dir(
    db: &mut SqliteConnection,
    root_chat_id: i64,
    message_id: i64,
) -> Result<i64, sqlx::Error> {
    let dir = sqlx::query(
        "INSERT INTO file_nodes (area_kind, area_id, name, is_dir, secret) \
         VALUES ('chat', ?, ?, 1, ?)",
    )
    .bind(root_chat_id)
    .bind(format!("m{message_id}"))
    .bind(new_secret())
    .execute(db)
    .await?;
    Ok(dir.last_insert_rowid())
}

/// Прикрепить к новому сообщению файлы, которые его автор загрузил в этот чат;
/// `voices` из них — записи голоса, чей текст уже в сообщении. Чужой, прикреплённый
/// раньше или неизвестный — false: отменяет вызывающий.
pub(super) async fn attach_uploads(
    db: &mut SqliteConnection,
    root_chat_id: i64,
    message_id: i64,
    author_id: i64,
    uploads: &[i64],
    voices: &[i64],
) -> Result<bool, sqlx::Error> {
    if uploads.is_empty() {
        return Ok(true);
    }
    let dir = message_dir(db, root_chat_id, message_id).await?;
    let mut names: Vec<String> = Vec::new();
    for upload in uploads {
        let taken: Option<(String, String, i64, String)> = sqlx::query_as(
            "DELETE FROM chat_uploads WHERE id = ? AND chat_id = ? AND user_id = ? \
             RETURNING name, secret, size, content_type",
        )
        .bind(upload)
        .bind(root_chat_id)
        .bind(author_id)
        .fetch_optional(&mut *db)
        .await?;
        let Some((name, secret, size, content_type)) = taken else {
            return Ok(false);
        };
        if voices.contains(upload) {
            sqlx::query("INSERT INTO voice_files (secret) VALUES (?)")
                .bind(&secret)
                .execute(&mut *db)
                .await?;
        }
        let name = free_name(&name, &names);
        sqlx::query(
            "INSERT INTO file_nodes (area_kind, area_id, parent_id, name, is_dir, secret, size, \
             content_type, message_id, updated_by) VALUES ('chat', ?, ?, ?, 0, ?, ?, ?, ?, ?)",
        )
        .bind(root_chat_id)
        .bind(dir)
        .bind(&name)
        .bind(secret)
        .bind(size)
        .bind(content_type)
        .bind(message_id)
        .bind(author_id)
        .execute(&mut *db)
        .await?;
        names.push(name);
    }
    Ok(true)
}

/// Имя, которого среди `taken` ещё нет: `image.png` → `image-2.png`. Снимки из
/// буфера обмена все называются одинаково.
fn free_name(name: &str, taken: &[String]) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    std::iter::once(name.to_string())
        .chain((2..).map(|n| format!("{stem}-{n}{ext}")))
        .find(|name| !taken.contains(name))
        .expect("номера не кончаются")
}

/// Файлы сообщений `originals` — и у их копии `copy` в том же корневом чате:
/// секрет файла прежний, значит и байты те же.
pub(super) async fn copy_files(
    db: &mut SqliteConnection,
    root_chat_id: i64,
    originals: &[i64],
    copy: i64,
) -> Result<(), sqlx::Error> {
    let mut files: Vec<(i64, String)> = Vec::new();
    for original in originals {
        let of_message =
            sqlx::query_as("SELECT id, name FROM file_nodes WHERE message_id = ? ORDER BY id");
        files.extend(of_message.bind(original).fetch_all(&mut *db).await?);
    }
    if files.is_empty() {
        return Ok(());
    }
    let dir = message_dir(db, root_chat_id, copy).await?;
    let mut names: Vec<String> = Vec::new();
    for (id, name) in files {
        let name = free_name(&name, &names);
        sqlx::query(
            "INSERT INTO file_nodes (area_kind, area_id, parent_id, name, is_dir, secret, size, \
             content_type, message_id, updated_by) \
             SELECT area_kind, area_id, ?, ?, is_dir, secret, size, content_type, ?, updated_by \
             FROM file_nodes WHERE id = ?",
        )
        .bind(dir)
        .bind(&name)
        .bind(copy)
        .bind(id)
        .execute(&mut *db)
        .await?;
        names.push(name);
    }
    Ok(())
}

impl ChatStore {
    /// Секрет области (заводится при первом обращении).
    pub(super) async fn area_secret(&self, area: FileArea) -> Result<String, sqlx::Error> {
        sqlx::query("INSERT OR IGNORE INTO file_areas (kind, owner_id, secret) VALUES (?, ?, ?)")
            .bind(area.kind())
            .bind(area.owner())
            .bind(new_secret())
            .execute(&self.pool)
            .await?;
        sqlx::query_scalar("SELECT secret FROM file_areas WHERE kind = ? AND owner_id = ?")
            .bind(area.kind())
            .bind(area.owner())
            .fetch_one(&self.pool)
            .await
    }

    /// Адрес корня области: `/f/<буква><id>~<секрет>`.
    pub async fn area_address(&self, area: FileArea) -> Result<String, sqlx::Error> {
        Ok(root_address(area, &self.area_secret(area).await?))
    }

    /// Дети папки (`parent` 0 — корень области), с путями и адресами.
    async fn children(
        &self,
        area: FileArea,
        parent: i64,
        parent_path: &str,
        parent_address: &str,
    ) -> Result<Vec<FileEntry>, sqlx::Error> {
        let area_secret = self.area_secret(area).await?;
        let rows = sqlx::query(
            "SELECT id, name, is_dir, secret, size, content_type, message_id, \
             secret IN (SELECT secret FROM voice_files) AS voice FROM file_nodes \
             WHERE area_kind = ? AND area_id = ? AND parent_id = ? ORDER BY is_dir DESC, name",
        )
        .bind(area.kind())
        .bind(area.owner())
        .bind(parent)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let name: String = r.get("name");
                let secret: String = r.get("secret");
                let path = if parent_path.is_empty() {
                    name.clone()
                } else {
                    format!("{parent_path}/{name}")
                };
                let address = format!("{parent_address}/{}", address_segment(&name, &secret));
                FileEntry {
                    id: r.get("id"),
                    name,
                    path,
                    is_dir: r.get("is_dir"),
                    size: r.get("size"),
                    content_type: r.get("content_type"),
                    address,
                    message_id: r.get("message_id"),
                    voice: r.get("voice"),
                    blob_key: format!("{area_secret}/{secret}"),
                }
            })
            .collect())
    }

    /// Узел по пути от корня области (без секретов): None — нет такого.
    pub async fn file_at(
        &self,
        area: FileArea,
        path: &str,
    ) -> Result<Option<FileEntry>, FileError> {
        let segments = split_path(path)?;
        let mut parent = 0;
        let mut parent_path = String::new();
        let mut parent_address = self.area_address(area).await?;
        let mut found = None;
        for seg in &segments {
            let children = self
                .children(area, parent, &parent_path, &parent_address)
                .await?;
            let Some(child) = children.into_iter().find(|c| &c.name == seg) else {
                return Ok(None);
            };
            parent = child.id;
            parent_path = child.path.clone();
            parent_address = child.address.clone();
            found = Some(child);
        }
        Ok(found)
    }

    /// Содержимое папки по пути (пусто — корень области) или сам файл.
    pub async fn list_files(&self, area: FileArea, path: &str) -> Result<Resolved, FileError> {
        if split_path(path)?.is_empty() {
            let address = self.area_address(area).await?;
            return Ok(Resolved::Dir {
                entry: None,
                children: self.children(area, 0, "", &address).await?,
            });
        }
        match self.file_at(area, path).await? {
            None => Err(FileError::NotFound(path.to_string())),
            Some(entry) if entry.is_dir => {
                let children = self
                    .children(area, entry.id, &entry.path, &entry.address)
                    .await?;
                Ok(Resolved::Dir {
                    entry: Some(entry),
                    children,
                })
            }
            Some(entry) => Ok(Resolved::File(entry)),
        }
    }

    /// Записать файл по пути: недостающие папки создаются, файл под тем же
    /// именем перезаписывается (секрет и адрес прежние). Возвращает запись —
    /// байты кладёт вызывающий по `blob_key`.
    pub async fn write_file(
        &self,
        area: FileArea,
        path: &str,
        size: i64,
        content_type: &str,
        user_id: i64,
    ) -> Result<FileEntry, FileError> {
        let segments = split_path(path)?;
        let Some((file_name, dirs)) = segments.split_last() else {
            return Err(FileError::BadPath(path.to_string()));
        };
        let mut parent = 0;
        let mut walked = Vec::new();
        for dir in dirs {
            walked.push(dir.clone());
            let here = walked.join("/");
            let existing = self.file_at(area, &here).await?;
            parent = match existing {
                Some(e) if e.is_dir => e.id,
                Some(_) => return Err(FileError::NotDir(here)),
                None => {
                    sqlx::query(
                        "INSERT INTO file_nodes (area_kind, area_id, parent_id, name, is_dir, secret, updated_by) \
                         VALUES (?, ?, ?, ?, 1, ?, ?)",
                    )
                    .bind(area.kind())
                    .bind(area.owner())
                    .bind(parent)
                    .bind(dir)
                    .bind(new_secret())
                    .bind(user_id)
                    .execute(&self.pool)
                    .await?
                    .last_insert_rowid()
                }
            };
        }
        match self.file_at(area, path).await? {
            Some(e) if e.is_dir => return Err(FileError::IsDir(path.to_string())),
            Some(e) => {
                sqlx::query(
                    "UPDATE file_nodes SET size = ?, content_type = ?, updated_by = ?, \
                     updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                )
                .bind(size)
                .bind(content_type)
                .bind(user_id)
                .bind(e.id)
                .execute(&self.pool)
                .await?;
            }
            None => {
                sqlx::query(
                    "INSERT INTO file_nodes (area_kind, area_id, parent_id, name, is_dir, secret, size, \
                     content_type, updated_by) VALUES (?, ?, ?, ?, 0, ?, ?, ?, ?)",
                )
                .bind(area.kind())
                .bind(area.owner())
                .bind(parent)
                .bind(file_name)
                .bind(new_secret())
                .bind(size)
                .bind(content_type)
                .bind(user_id)
                .execute(&self.pool)
                .await?;
            }
        }
        self.file_at(area, path)
            .await?
            .ok_or_else(|| FileError::NotFound(path.to_string()))
    }

    /// Записать файл, загруженный к будущему сообщению `user_id` в чате с
    /// корнем `root_chat_id`; байты кладёт вызывающий по `blob_key`.
    pub async fn upload(
        &self,
        root_chat_id: i64,
        user_id: i64,
        name: &str,
        size: i64,
        content_type: &str,
    ) -> Result<Upload, sqlx::Error> {
        let area_secret = self.area_secret(FileArea::Chat(root_chat_id)).await?;
        let secret = new_secret();
        let id = sqlx::query(
            "INSERT INTO chat_uploads (chat_id, user_id, name, secret, size, content_type) \
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(root_chat_id)
        .bind(user_id)
        .bind(name)
        .bind(&secret)
        .bind(size)
        .bind(content_type)
        .execute(&self.pool)
        .await?
        .last_insert_rowid();
        Ok(Upload {
            id,
            name: name.to_string(),
            blob_key: format!("{area_secret}/{secret}"),
        })
    }

    /// Файл, который `user_id` загрузил в чат с корнем `root_chat_id` и ещё не
    /// отправил. Чужой, отправленный или неизвестный — None.
    pub async fn get_upload(
        &self,
        root_chat_id: i64,
        user_id: i64,
        id: i64,
    ) -> Result<Option<Upload>, sqlx::Error> {
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT name, secret FROM chat_uploads WHERE id = ? AND chat_id = ? AND user_id = ?",
        )
        .bind(id)
        .bind(root_chat_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some((name, secret)) = row else {
            return Ok(None);
        };
        let area_secret = self.area_secret(FileArea::Chat(root_chat_id)).await?;
        Ok(Some(Upload {
            id,
            name,
            blob_key: format!("{area_secret}/{secret}"),
        }))
    }

    /// Файлы чата: всё, что прикреплено к сообщениям корневого чата и его нитей.
    pub async fn chat_files(&self, root_chat_id: i64) -> Result<Vec<FileEntry>, sqlx::Error> {
        self.attached("f.area_id = ?", root_chat_id).await
    }

    /// Файлы, прикреплённые к сообщениям самого чата или нити.
    pub(super) async fn files_in_chat(&self, chat_id: i64) -> Result<Vec<FileEntry>, sqlx::Error> {
        let of_chat = "f.message_id IN (SELECT id FROM messages WHERE chat_id = ?)";
        self.attached(of_chat, chat_id).await
    }

    pub(super) async fn message_files(&self, message: i64) -> Result<Vec<FileEntry>, sqlx::Error> {
        self.attached("f.message_id = ?", message).await
    }

    /// Прикреплённые к сообщениям файлы по условию, в порядке прикрепления.
    async fn attached(&self, filter: &str, id: i64) -> Result<Vec<FileEntry>, sqlx::Error> {
        let rows = sqlx::query(&format!(
            "SELECT f.*, d.name AS dir, d.secret AS dir_secret, a.secret AS area_secret, \
             f.secret IN (SELECT secret FROM voice_files) AS voice \
             FROM file_nodes f JOIN file_nodes d ON d.id = f.parent_id \
             JOIN file_areas a ON a.kind = f.area_kind AND a.owner_id = f.area_id \
             WHERE f.area_kind = 'chat' AND f.is_dir = 0 AND {filter} ORDER BY f.id"
        ))
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let entry = |r: &sqlx::sqlite::SqliteRow| {
            let (name, secret): (String, String) = (r.get("name"), r.get("secret"));
            let (dir, dir_secret): (String, String) = (r.get("dir"), r.get("dir_secret"));
            let area_secret: String = r.get("area_secret");
            let area = FileArea::Chat(r.get("area_id"));
            FileEntry {
                id: r.get("id"),
                path: format!("{dir}/{name}"),
                is_dir: false,
                size: r.get("size"),
                content_type: r.get("content_type"),
                address: format!(
                    "{}/{}/{}",
                    root_address(area, &area_secret),
                    address_segment(&dir, &dir_secret),
                    address_segment(&name, &secret)
                ),
                message_id: r.get("message_id"),
                voice: r.get("voice"),
                blob_key: format!("{area_secret}/{secret}"),
                name,
            }
        };
        Ok(rows.iter().map(entry).collect())
    }

    /// Разобрать адрес `/f/...` (без префикса `/f/`, сегменты уже
    /// раскодированы): область по секрету, дальше — имя и секрет каждого
    /// сегмента. Неверная секретная часть где угодно — None.
    pub async fn resolve_address(
        &self,
        segments: &[String],
    ) -> Result<Option<Resolved>, sqlx::Error> {
        let Some((first, rest)) = segments.split_first() else {
            return Ok(None);
        };
        let Some((head, secret)) = first.split_once('~') else {
            return Ok(None);
        };
        let row: Option<(String, i64)> =
            sqlx::query_as("SELECT kind, owner_id FROM file_areas WHERE secret = ?")
                .bind(secret)
                .fetch_optional(&self.pool)
                .await?;
        let Some((kind, owner_id)) = row else {
            return Ok(None);
        };
        let Some(area) = FileArea::from_db(&kind, owner_id) else {
            return Ok(None);
        };
        if head != format!("{}{}", area.letter(), area.owner()) {
            return Ok(None);
        }
        let mut parent = 0;
        let mut parent_path = String::new();
        let mut parent_address = self.area_address(area).await?;
        let mut current: Option<FileEntry> = None;
        for seg in rest {
            if current.as_ref().is_some_and(|c| !c.is_dir) {
                return Ok(None);
            }
            let Some((name, secret)) = seg.rsplit_once('~') else {
                return Ok(None);
            };
            let children = self
                .children(area, parent, &parent_path, &parent_address)
                .await?;
            let Some(child) = children
                .into_iter()
                .find(|c| c.name == name && c.blob_key.ends_with(&format!("/{secret}")))
            else {
                return Ok(None);
            };
            parent = child.id;
            parent_path = child.path.clone();
            parent_address = child.address.clone();
            current = Some(child);
        }
        Ok(Some(match current {
            Some(entry) if !entry.is_dir => Resolved::File(entry),
            entry => Resolved::Dir {
                children: self
                    .children(area, parent, &parent_path, &parent_address)
                    .await?,
                entry,
            },
        }))
    }
}
