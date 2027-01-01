//! Git проектов в ядре. Ядро хранит bare-репозиторий проекта (`<корень>/<id>.git`,
//! корень — env `AGA_GIT_ROOT` или `git/` рядом с БД) и раздаёт его станциям по
//! smart HTTP (`git http-backend`, см. `server/git.rs`): станции клонируют,
//! тянут и пушат только туда. Внешний репозиторий (GitHub и т.п.) —
//! необязательный адрес проекта: отправку туда и подтягивание оттуда делает
//! админ, ключ к нему хранит ядро и на станции не отдаёт.
//!
//! # Проект — имя, git в ядре
//!
//! Проект создаётся с именем (уникально — 409, пустое — 400) и командой, без
//! git: проект может состоять только из файлов и чатов. git-репозиторий заводит
//! только админ (`POST /projects/:id/git`, иначе 403, уже есть — 409): bare
//! `<AGA_GIT_ROOT или git/ рядом с БД>/<id>.git`, ветка по умолчанию main.
//! Станции ходят в него по smart HTTP: `GET/POST /git/<id>.git/...` — CGI `git
//! http-backend` (тело — потоком, лимита тела нет), мимо гейта SSO: вход —
//! доступ команды агента (`Authorization: Bearer`, таблица `station_tokens`):
//! рантайм выдаёт его в `place()` на время команды (не дольше предела команды +
//! 60 с) от имени пользователя агента и отзывает, когда место команды отброшено
//! (`Placement.revoke`, `OnDrop`); при старте рантайм отзывает доступы своих
//! агентов. Без доступа — 401. Клонировать и тянуть может любой (видимость
//! открытая), пушить — активный член команды проекта или глобальный админ, а
//! бот-админ — в проект чата, где его попросили (`access::can_write_from_station`);
//! репозиторий проекта настроек станциям закрыт; отказ — `403
//! text/plain`, git показывает его агенту строкой `remote: …`. В команду доступ
//! попадает окружением (`scope::station_command` c `CoreAccess`): `AGA_URL`,
//! `AGA_TOKEN` и `http.<AGA_URL>/git/.extraHeader` — во внешние репозитории
//! токен не уходит; адрес ядра для станций — env рантайма
//! `AGA_STATION_CORE_URL` (нет — доступа нет). Агент узнаёт git проекта чата из
//! заметки рантайма в системном промпте (`Agent::with_note`). Внешний
//! репозиторий — `projects.external_url`/`external_key` (ключ write-only:
//! наружу только `has_external_key`, в PATCH нет поля — оставить, `""` —
//! удалить; адрес на другом сервере или протоколе без нового ключа — прежний
//! сбрасывается, чтобы не уйти чужому серверу): `PATCH /projects/:id/external`,
//! `POST .../external/push` и `.../external/pull` `{branch}` — только админ;
//! адрес проверяет `ws_ops::validate_git_url` (мусор — 400; токен в адресе —
//! 400 с причиной: адрес видят все; у старых записей наружу он без токена —
//! `git_host::public_url`), ветку — `git_host::valid_branch`. Подтягивание —
//! только перемоткой вперёд (разошлись — 409 с причиной), в пустой репозиторий
//! — ветка целиком и становится веткой по умолчанию; сбой git — 502 с причиной
//! текстом (`AppError::Text`). SSH-ключ проекта — временным файлом 0600 на
//! операцию, токен http(s) — basic-авторизацией. `GET /projects/:id/git` —
//! ветка по умолчанию и ветки с последним коммитом (любой участник; без git —
//! 404). Переименовывает проект только админ (`PATCH /projects/:id {name}`;
//! занято — 409). То же — ветки, отправку и подтягивание — для проекта своего
//! чата делает по просьбе бот-админ, а в чате настроек — для любого
//! (`runtime/external.rs`); обычные агенты о внешнем репозитории не знают.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use tokio::process::Command;

use crate::platform::Project;

/// Предел времени git-операции ядра с внешним репозиторием: зависший сервер
/// не должен держать запрос админа бесконечно.
const GIT_TIMEOUT: Duration = Duration::from_secs(120);

/// Хранилище git-репозиториев проектов.
#[derive(Debug, Clone)]
pub struct GitHost {
    root: PathBuf,
}

/// Внешний репозиторий проекта: адрес и ключ к нему. Ключ — приватный
/// SSH-ключ (адрес ssh/`user@host:path`) или токен (адрес http(s): уходит
/// паролем basic-авторизации).
#[derive(Debug, Clone, Copy)]
pub struct External<'a> {
    pub url: &'a str,
    pub key: Option<&'a str>,
}

/// Почему проект не может обменяться веткой с внешним репозиторием.
#[derive(Debug, PartialEq, thiserror::Error)]
pub enum NotReady {
    #[error("недопустимое имя ветки: {0}")]
    BadBranch(String),
    #[error("у проекта нет git-репозитория в ядре")]
    NoGit,
    #[error("у проекта не задан адрес внешнего репозитория")]
    NoExternal,
}

impl<'a> External<'a> {
    /// Внешний репозиторий проекта; нет его или git в ядре — причина.
    pub fn of(project: &'a Project) -> Result<Self, NotReady> {
        if !project.has_git {
            return Err(NotReady::NoGit);
        }
        Ok(Self {
            url: project
                .external_url
                .as_deref()
                .ok_or(NotReady::NoExternal)?,
            key: project.external_key.as_deref(),
        })
    }
}

/// Имя ветки годится для обмена (`valid_branch`), иначе — причина.
pub fn check_branch(name: &str) -> Result<(), NotReady> {
    if valid_branch(name) {
        Ok(())
    } else {
        Err(NotReady::BadBranch(name.to_string()))
    }
}

/// Сбой операции с внешним репозиторием: причина уходит админу текстом.
#[derive(Debug, thiserror::Error)]
pub enum GitError {
    /// Подтягивание не перематывает ветку вперёд: ветки разошлись.
    #[error("{0}")]
    NotFastForward(String),
    #[error("{0}")]
    Failed(String),
}

/// Ветка репозитория проекта и её последний коммит.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Branch {
    pub name: String,
    /// Короткий sha последнего коммита.
    pub commit: String,
    pub subject: String,
    pub author: String,
    /// Дата коммита (ISO 8601).
    pub date: String,
}

/// Части адреса со схемой: схема, данные входа (до `@`), хост с портом и
/// остальное. Не `схема://…` — None.
fn url_parts(url: &str) -> Option<(&str, Option<&str>, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    Some(match authority.rsplit_once('@') {
        Some((login, host)) => (scheme, Some(login), host, path),
        None => (scheme, None, authority, path),
    })
}

/// Адрес для показа — без пароля и токена: адрес внешнего репозитория видят
/// все участники. Имя пользователя остаётся только у ssh (`git@`): в http(s)
/// на его месте часто стоит токен.
pub fn public_url(url: &str) -> String {
    let Some((scheme, Some(login), host, path)) = url_parts(url) else {
        return url.to_string();
    };
    let user = login.split(':').next().unwrap_or_default();
    if scheme.to_ascii_lowercase().starts_with("http") || user.is_empty() {
        format!("{scheme}://{host}{path}")
    } else {
        format!("{scheme}://{user}@{host}{path}")
    }
}

/// Куда уходит ключ при обмене с этим адресом: протокол и хост. Поменялось —
/// прежний ключ для нового адреса не годится. Путь на диске — без хоста.
pub fn key_target(url: &str) -> (String, String) {
    if let Some((scheme, _, host, _)) = url_parts(url) {
        return (scheme.to_ascii_lowercase(), host.to_ascii_lowercase());
    }
    match url.split_once(':') {
        // scp-форма `user@host:path` — тот же ssh.
        Some((login, _)) if !url.starts_with('/') => {
            let host = login.rsplit('@').next().unwrap_or(login);
            ("ssh".into(), host.to_ascii_lowercase())
        }
        _ => ("file".into(), String::new()),
    }
}

impl GitHost {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Корень репозиториев: env `AGA_GIT_ROOT`, иначе `git/` рядом с БД.
    pub fn from_env(db_path: &str) -> Self {
        let root = std::env::var("AGA_GIT_ROOT")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(db_path)
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join("git")
            });
        Self::new(root)
    }

    /// Абсолютный корень (для `GIT_PROJECT_ROOT` http-backend).
    pub fn root(&self) -> PathBuf {
        std::path::absolute(&self.root).unwrap_or_else(|_| self.root.clone())
    }

    /// Имя репозитория проекта в адресе и на диске.
    pub fn repo_name(project_id: i64) -> String {
        format!("{project_id}.git")
    }

    pub fn repo_path(&self, project_id: i64) -> PathBuf {
        self.root().join(Self::repo_name(project_id))
    }

    /// Завести пустой bare-репозиторий проекта (ветка по умолчанию — main).
    /// Пуш по HTTP включён явно: `http-backend` иначе пускает его только с
    /// `REMOTE_USER`, а права проверяет ядро до запуска backend'а.
    pub async fn create(&self, project_id: i64) -> Result<(), GitError> {
        std::fs::create_dir_all(self.root())
            .map_err(|e| GitError::Failed(format!("корень git {}: {e}", self.root().display())))?;
        let path = self.repo_path(project_id);
        let path_str = path.to_string_lossy().to_string();
        git(
            &["init", "-q", "--bare", "-b", "main", &path_str],
            &[],
            None,
        )
        .await?;
        git_in(&path, &["config", "http.receivepack", "true"], &[]).await?;
        Ok(())
    }

    /// Положить в пустой репозиторий проекта первый коммит с файлами (сид).
    pub async fn seed_files(
        &self,
        project_id: i64,
        files: &[(&str, &str)],
    ) -> Result<(), GitError> {
        let work = std::env::temp_dir().join(format!("aga-seed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&work).map_err(|e| GitError::Failed(e.to_string()))?;
        for (name, content) in files {
            let file = work.join(name);
            if let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| GitError::Failed(e.to_string()))?;
            }
            std::fs::write(file, content).map_err(|e| GitError::Failed(e.to_string()))?;
        }
        let result = async {
            git_in(&work, &["init", "-q", "-b", "main"], &[]).await?;
            git_in(&work, &["add", "-A"], &[]).await?;
            git_in(
                &work,
                &[
                    "-c",
                    "user.name=aga",
                    "-c",
                    "user.email=aga@localhost",
                    "commit",
                    "-q",
                    "-m",
                    "init",
                ],
                &[],
            )
            .await?;
            let repo = self.repo_path(project_id).to_string_lossy().to_string();
            git_in(&work, &["push", "-q", &repo, "HEAD:refs/heads/main"], &[]).await
        }
        .await;
        let _ = std::fs::remove_dir_all(&work);
        result.map(|_| ())
    }

    /// Завести в репозитории проекта ветку от main с коммитами (сид): автор,
    /// сообщение и правка в виде `git diff`.
    pub async fn seed_branch(
        &self,
        project_id: i64,
        branch: &str,
        commits: &[(&str, &str, &str)],
    ) -> Result<(), GitError> {
        let failed = |e: std::io::Error| GitError::Failed(e.to_string());
        let work = std::env::temp_dir().join(format!("aga-seed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&work).map_err(failed)?;
        let result = async {
            let repo = self.repo_path(project_id).to_string_lossy().to_string();
            git_in(&work, &["clone", "-q", &repo, "."], &[]).await?;
            git_in(&work, &["checkout", "-q", "-b", branch], &[]).await?;
            for (author, message, patch) in commits {
                std::fs::write(work.join(".git/seed.patch"), patch).map_err(failed)?;
                git_in(&work, &["apply", "--index", ".git/seed.patch"], &[]).await?;
                let name = format!("user.name={author}");
                let email = format!("user.email={author}@localhost");
                let commit = ["-c", &name, "-c", &email, "commit", "-q", "-m", message];
                git_in(&work, &commit, &[]).await?;
            }
            git_in(&work, &["push", "-q", "origin", branch], &[]).await
        }
        .await;
        let _ = std::fs::remove_dir_all(&work);
        result.map(|_| ())
    }

    /// Ветки репозитория проекта, недавние — первыми, и ветка по умолчанию.
    pub async fn branches(&self, project_id: i64) -> Result<(String, Vec<Branch>), GitError> {
        let repo = self.repo_path(project_id);
        let head = git_in(&repo, &["symbolic-ref", "--short", "HEAD"], &[]).await?;
        let out = git_in(
            &repo,
            &[
                "for-each-ref",
                "--sort=-committerdate",
                "--format=%(refname:lstrip=2)%1f%(objectname:short)%1f%(authorname)%1f\
                 %(committerdate:iso-strict)%1f%(contents:subject)",
                "refs/heads",
            ],
            &[],
        )
        .await?;
        let branches = out
            .lines()
            .filter_map(|line| {
                let mut parts = line.splitn(5, '\u{1f}').map(str::to_string);
                Some(Branch {
                    name: parts.next()?,
                    commit: parts.next()?,
                    author: parts.next()?,
                    date: parts.next()?,
                    subject: parts.next()?,
                })
            })
            .collect();
        Ok((head.trim().to_string(), branches))
    }

    /// Отправить ветку репозитория проекта во внешний репозиторий.
    pub async fn push_external(
        &self,
        project_id: i64,
        external: External<'_>,
        branch: &str,
    ) -> Result<(), GitError> {
        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        let access = self.access(external)?;
        git_in(
            &self.repo_path(project_id),
            &["push", "-q", "--", external.url, &refspec],
            &access.env,
        )
        .await?;
        Ok(())
    }

    /// Ветки внешнего репозитория: имя и полный sha последнего коммита.
    pub async fn external_branches(
        &self,
        external: External<'_>,
    ) -> Result<Vec<(String, String)>, GitError> {
        let access = self.access(external)?;
        let args = ["ls-remote", "--heads", "--", external.url];
        let out = git(&args, &access.env, None).await?;
        Ok(out
            .lines()
            .filter_map(|line| {
                let (sha, name) = line.split_once('\t')?;
                let name = name.strip_prefix("refs/heads/")?;
                Some((name.to_string(), sha.to_string()))
            })
            .collect())
    }

    /// Подтянуть ветку `branch` из внешнего репозитория в ветку `into`
    /// репозитория проекта (обычно ту же; другое имя — чтобы свести
    /// разошедшиеся ветки на станции) — только перемоткой вперёд: разошедшиеся
    /// ветки не сливаются, админ видит причину. Пустой репозиторий проекта
    /// получает ветку целиком, и если ветки по умолчанию ещё нет, по умолчанию
    /// становится она.
    pub async fn pull_external(
        &self,
        project_id: i64,
        external: External<'_>,
        branch: &str,
        into: &str,
    ) -> Result<(), GitError> {
        let repo = self.repo_path(project_id);
        let remote_ref = format!("refs/heads/{branch}");
        let access = self.access(external)?;
        let args = ["fetch", "-q", "--", external.url, &remote_ref];
        git_in(&repo, &args, &access.env).await?;
        drop(access);
        let fetched = git_in(&repo, &["rev-parse", "FETCH_HEAD"], &[]).await?;
        let fetched = fetched.trim();
        let local_ref = format!("refs/heads/{into}");
        let local = git_in(&repo, &["rev-parse", "--verify", "-q", &local_ref], &[])
            .await
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(local) = &local {
            // Общей истории нет — git выходит с кодом 1: это тоже «разошлись».
            let base = git_in(&repo, &["merge-base", local, fetched], &[]).await;
            if base.unwrap_or_default().trim() != local {
                return Err(GitError::NotFastForward(format!(
                    "ветка {into} разошлась с внешним репозиторием: подтягивание без \
                     перемотки вперёд не делается — сведите ветки и повторите"
                )));
            }
        }
        let old = local.unwrap_or_default();
        git_in(&repo, &["update-ref", &local_ref, fetched, &old], &[]).await?;
        // Пустой репозиторий: HEAD указывает на несуществующую main — клон
        // взял бы пустое дерево. Ветка по умолчанию — подтянутая.
        let head = git_in(&repo, &["symbolic-ref", "HEAD"], &[]).await?;
        if git_in(&repo, &["rev-parse", "--verify", "-q", head.trim()], &[])
            .await
            .is_err()
        {
            git_in(&repo, &["symbolic-ref", "HEAD", &local_ref], &[]).await?;
        }
        Ok(())
    }

    /// Доступ git к внешнему репозиторию по ключу: токен — заголовком
    /// basic-авторизации для этого адреса, SSH-ключ — временным файлом (0600).
    /// Без ключа — как есть. Держи значение, пока git работает.
    fn access(&self, external: External<'_>) -> Result<ExternalAccess, GitError> {
        let mut access = ExternalAccess {
            env: vec![("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())],
            key_file: None,
        };
        let Some(key) = external.key.filter(|k| !k.trim().is_empty()) else {
            return Ok(access);
        };
        let mut set = |name: &str, value: String| access.env.push((name.to_string(), value));
        let url = external.url;
        if url.starts_with("http://") || url.starts_with("https://") {
            let basic =
                base64::engine::general_purpose::STANDARD.encode(format!("aga:{}", key.trim()));
            set("GIT_CONFIG_COUNT", "1".to_string());
            set("GIT_CONFIG_KEY_0", format!("http.{url}.extraHeader"));
            set(
                "GIT_CONFIG_VALUE_0",
                format!("Authorization: Basic {basic}"),
            );
            return Ok(access);
        }
        let keys = self.root().join(".keys");
        std::fs::create_dir_all(&keys).map_err(|e| GitError::Failed(e.to_string()))?;
        let file = keys.join(uuid::Uuid::new_v4().to_string());
        let known = keys.join("known_hosts");
        set(
            "GIT_SSH_COMMAND",
            format!(
                "ssh -i {} -o IdentitiesOnly=yes -o BatchMode=yes \
                 -o StrictHostKeyChecking=accept-new -o UserKnownHostsFile={}",
                crate::shell::quote(&file.to_string_lossy()),
                crate::shell::quote(&known.to_string_lossy())
            ),
        );
        // Сначала — в значение: недописанный файл тоже удалит `Drop`.
        let file = access.key_file.insert(file);
        write_private(file, &format!("{}\n", key.trim_end()))
            .map_err(|e| GitError::Failed(format!("ключ внешнего репозитория: {e}")))?;
        Ok(access)
    }
}

/// Доступ к внешнему репозиторию на одну операцию git: её окружение и файл
/// SSH-ключа. Файл удаляется вместе со значением — и когда операцию бросили на
/// полпути (админ закрыл страницу).
struct ExternalAccess {
    env: Vec<(String, String)>,
    key_file: Option<PathBuf>,
}

impl Drop for ExternalAccess {
    fn drop(&mut self) {
        if let Some(file) = &self.key_file {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Файл только для владельца (ключ не должен читаться другими).
fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(content.as_bytes())
}

/// Имя ветки, которое можно подставить в refspec: без пробелов, `..`,
/// управляющих символов и спецсимволов refspec; не начинается с `-` и `/`.
pub fn valid_branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.ends_with(".lock")
        && !name.contains("..")
        && !name.contains("//")
        && !name.contains("@{")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
}

/// git с аргументами: stdout при успехе, иначе stderr причиной.
async fn git(
    args: &[&str],
    env: &[(String, String)],
    dir: Option<&Path>,
) -> Result<String, GitError> {
    let mut cmd = Command::new("git");
    if let Some(dir) = dir {
        cmd.arg("-C").arg(dir);
    }
    cmd.args(args)
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(GIT_TIMEOUT, cmd.output())
        .await
        .map_err(|_| {
            GitError::Failed(format!(
                "git {}: дольше {} с",
                args.join(" "),
                GIT_TIMEOUT.as_secs()
            ))
        })?
        .map_err(|e| GitError::Failed(format!("git не запустился: {e}")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(GitError::Failed(if err.is_empty() {
            format!("git {} завершился с ошибкой", args.first().unwrap_or(&""))
        } else {
            err
        }))
    }
}

async fn git_in(dir: &Path, args: &[&str], env: &[(String, String)]) -> Result<String, GitError> {
    git(args, env, Some(dir)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_url_has_no_password_or_token() {
        for (url, shown) in [
            ("https://github.com/a/b.git", "https://github.com/a/b.git"),
            (
                "https://me:tok@github.com/a/b.git",
                "https://github.com/a/b.git",
            ),
            (
                "https://tok@github.com/a/b.git",
                "https://github.com/a/b.git",
            ),
            (
                "HTTPS://tok@github.com/a@b.git",
                "HTTPS://github.com/a@b.git",
            ),
            ("ssh://git@host:22/a/b.git", "ssh://git@host:22/a/b.git"),
            ("ssh://git:pw@host/a/b.git", "ssh://git@host/a/b.git"),
            ("git@github.com:a/b.git", "git@github.com:a/b.git"),
            ("/srv/repo@v1", "/srv/repo@v1"),
        ] {
            assert_eq!(public_url(url), shown);
        }
    }

    #[test]
    fn key_target_is_protocol_and_host() {
        let same = |a: &str, b: &str| key_target(a) == key_target(b);
        assert!(same("https://h.com/a.git", "https://H.com/b.git"));
        assert!(same("git@h.com:a/b.git", "ssh://git@h.com/c.git"));
        assert!(!same("https://h.com/a.git", "https://evil.com/a.git"));
        // Токен не должен уйти открытым текстом, а SSH-ключ — паролем.
        assert!(!same("https://h.com/a.git", "http://h.com/a.git"));
        assert!(!same("git@h.com:a/b.git", "https://h.com/a/b.git"));
    }

    #[tokio::test]
    async fn branches_without_common_history_have_diverged() {
        let dir = tempfile::tempdir().unwrap();
        let host = GitHost::new(dir.path());
        for (id, text) in [(1, "наш"), (2, "их")] {
            host.create(id).await.unwrap();
            host.seed_files(id, &[("a.txt", text)]).await.unwrap();
        }
        let theirs = host.repo_path(2).to_string_lossy().to_string();
        let external = External {
            url: &theirs,
            key: None,
        };
        let pulled = host.pull_external(1, external, "main", "main").await;
        assert!(
            matches!(pulled, Err(GitError::NotFastForward(_))),
            "{pulled:?}"
        );
    }

    #[tokio::test]
    async fn ssh_key_file_is_removed_even_when_operation_is_dropped_midway() {
        use futures_util::FutureExt;
        let dir = tempfile::tempdir().unwrap();
        let host = GitHost::new(dir.path());
        let external = External {
            url: "ssh://git@127.0.0.1:1/a.git",
            key: Some("KEY"),
        };
        let key_files = || {
            let files = std::fs::read_dir(dir.path().join(".keys")).unwrap();
            files
                .filter(|f| f.as_ref().unwrap().file_name() != "known_hosts")
                .count()
        };
        let mut operation = Box::pin(host.external_branches(external));
        assert!(operation.as_mut().now_or_never().is_none(), "git уже вышел");
        assert_eq!(key_files(), 1);
        drop(operation);
        assert_eq!(key_files(), 0);
        // И после обычного конца — здесь это отказ в соединении.
        assert!(host.external_branches(external).await.is_err());
        assert_eq!(key_files(), 0);
    }

    #[test]
    fn branch_names_safe_for_refspec_only() {
        for ok in ["main", "feature/auth", "release-1.2", "a_b"] {
            assert!(valid_branch(ok), "{ok}");
        }
        for bad in [
            "", "-x", "/a", "a/", "a..b", "a b", "a:b", "a~1", "x.lock", "a@{1}", ".hidden",
        ] {
            assert!(!valid_branch(bad), "{bad}");
        }
    }
}
