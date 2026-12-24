//! Файлы ядра: структура (области, папки, имена, секреты адресов) — здесь,
//! байты — в хранилище (`blobs.rs`) по ключу `<секрет области>/<секрет файла>`.
//!
//! Областей три: файлы проекта, файлы чата (корневого — нити делят файлы со
//! своим корнем; файл чата лежит в папке своего сообщения) и личные файлы
//! пользователя. У области, каждой папки и файла — секретная часть адреса:
//! адрес `/f/<область>/<имя>~<секрет>/...` знает только тот, кому его
//! показали, — угадать его нельзя. Удаления нет: файл под тем же именем
//! перезаписывается (секрет и адрес остаются прежними). Исключение — файлы
//! чатов, которых больше нет (`delete_files_of_deleted_chats`).

use super::*;
use serde::Serialize;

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
#[derive(Debug, Clone, Serialize, PartialEq)]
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

impl ChatStore {
    /// Секрет области (заводится при первом обращении).
    async fn area_secret(&self, area: FileArea) -> Result<String, sqlx::Error> {
        sqlx::query("INSERT OR IGNORE INTO file_areas (kind, owner_id, secret) VALUES (?, ?, ?)")
            .bind(area.kind())
            .bind(area.owner())
            .bind(new_secret())
            .execute(&self.pool)
            .await?;
        let row = sqlx::query("SELECT secret FROM file_areas WHERE kind = ? AND owner_id = ?")
            .bind(area.kind())
            .bind(area.owner())
            .fetch_one(&self.pool)
            .await?;
        Ok(row.get("secret"))
    }

    /// Адрес корня области: `/f/<буква><id>~<секрет>`.
    pub async fn area_address(&self, area: FileArea) -> Result<String, sqlx::Error> {
        let secret = self.area_secret(area).await?;
        Ok(format!("/f/{}{}~{secret}", area.letter(), area.owner()))
    }

    fn entry_from_row(
        r: &sqlx::sqlite::SqliteRow,
        path: String,
        address: String,
        area_secret: &str,
    ) -> FileEntry {
        let secret: String = r.get("secret");
        FileEntry {
            id: r.get("id"),
            name: r.get("name"),
            path,
            is_dir: r.get::<i64, _>("is_dir") != 0,
            size: r.get("size"),
            content_type: r.get("content_type"),
            address,
            message_id: r.get("message_id"),
            blob_key: format!("{area_secret}/{secret}"),
        }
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
            "SELECT id, name, is_dir, secret, size, content_type, message_id FROM file_nodes \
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
                Self::entry_from_row(r, path, address, &area_secret)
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
        message_id: Option<i64>,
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
                     content_type, message_id, updated_by) VALUES (?, ?, ?, ?, 0, ?, ?, ?, ?, ?)",
                )
                .bind(area.kind())
                .bind(area.owner())
                .bind(parent)
                .bind(file_name)
                .bind(new_secret())
                .bind(size)
                .bind(content_type)
                .bind(message_id)
                .bind(user_id)
                .execute(&self.pool)
                .await?;
            }
        }
        self.file_at(area, path)
            .await?
            .ok_or_else(|| FileError::NotFound(path.to_string()))
    }

    /// Файлы чата: всё, что прикреплено к сообщениям корневого чата и его
    /// нитей (папки сообщений раскрыты).
    pub async fn chat_files(&self, root_chat_id: i64) -> Result<Vec<FileEntry>, sqlx::Error> {
        let area = FileArea::Chat(root_chat_id);
        let address = self.area_address(area).await?;
        let mut out = Vec::new();
        for dir in self.children(area, 0, "", &address).await? {
            if dir.is_dir {
                out.extend(
                    self.children(area, dir.id, &dir.path, &dir.address)
                        .await?
                        .into_iter()
                        .filter(|f| !f.is_dir),
                );
            }
        }
        Ok(out)
    }

    /// Удалить файлы чатов, которых больше нет: сначала байты, потом записи —
    /// сбой хранилища оставляет записи, и следующий запуск повторит. id чатов
    /// не повторяются (AUTOINCREMENT) — чужие файлы под удаление не попадут.
    pub async fn delete_files_of_deleted_chats(
        &self,
        blobs: &crate::blobs::Blobs,
    ) -> Result<(), String> {
        const GONE: &str = "NOT IN (SELECT id FROM chats)";
        let keys = sqlx::query(&format!(
            "SELECT a.secret || '/' || n.secret AS blob_key FROM file_nodes n \
             JOIN file_areas a ON a.kind = n.area_kind AND a.owner_id = n.area_id \
             WHERE n.is_dir = 0 AND n.area_kind = 'chat' AND n.area_id {GONE}"
        ))
        .fetch_all(&self.pool)
        .await
        .map_err(|e| e.to_string())?;
        for row in &keys {
            blobs.delete(row.get("blob_key")).await?;
        }
        for sql in [
            format!("DELETE FROM file_nodes WHERE area_kind = 'chat' AND area_id {GONE}"),
            format!("DELETE FROM file_areas WHERE kind = 'chat' AND owner_id {GONE}"),
        ] {
            sqlx::query(&sql)
                .execute(&self.pool)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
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
        let row = sqlx::query("SELECT kind, owner_id FROM file_areas WHERE secret = ?")
            .bind(secret)
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else { return Ok(None) };
        let Some(area) = FileArea::from_db(&row.get::<String, _>("kind"), row.get("owner_id"))
        else {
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
