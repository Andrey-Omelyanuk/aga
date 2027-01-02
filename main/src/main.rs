mod access;
mod agent;
mod apps;
mod auth;
mod blobs;
mod centrifuge;
mod chat;
mod cluster;
mod config;
mod context;
mod db;
mod git_changes;
mod git_host;
mod llm;
mod mcp;
mod names;
mod narration;
mod platform;
mod project_files;
mod runtime;
mod scope;
mod seed;
mod server;
mod settings_project;
mod shell;
mod speech;
mod spoken;
mod sso_users;
mod station_list;
#[cfg(test)]
mod testing;
mod trace;
mod workstation;
mod ws_ops;

use std::env;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

/// Скачать JWKS-документ по URL (тело — JSON).
async fn fetch_jwks(url: &str) -> Result<String, reqwest::Error> {
    reqwest::get(url).await?.text().await
}

/// Как часто перечитывать JWKS (сек). Keycloak пересоздаёт ключ подписи при
/// рестарте/переимпорте realm — ядро живёт дольше и без перечитывания
/// отвергло бы все свежие токены (SSO-петля входа).
const JWKS_REFRESH_SECS: u64 = 300;

/// Подготовить хранилище файлов (бакет). Стенд поднимает ядро и S3
/// одновременно, поэтому пробуем, пока S3 не ответит.
async fn prepare_files(files: blobs::Blobs) {
    while let Err(e) = files.ensure_ready().await {
        tracing::warn!("хранилище файлов не готово: {e}");
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    tracing::info!("Хранилище файлов готово");
}

/// Фоновая задача: периодически тянет JWKS заново и подменяет верификатор.
/// Сбой не фатален — оставляем прежний ключ и логируем.
async fn refresh_jwks_loop(url: String, verifier: Arc<RwLock<Option<auth::JwtVerifier>>>) {
    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(JWKS_REFRESH_SECS));
    // Первый тик срабатывает сразу — пропускаем, JWKS уже загружен при старте.
    ticker.tick().await;
    loop {
        ticker.tick().await;
        match fetch_jwks(&url).await {
            Ok(jwks) => match auth::JwtVerifier::from_jwks_json(&jwks) {
                Ok(fresh) => {
                    *verifier.write().await = Some(fresh);
                    tracing::info!("JWKS обновлён из {url}");
                }
                Err(e) => tracing::warn!("Не удалось разобрать обновлённый JWKS из {url}: {e}"),
            },
            Err(e) => tracing::warn!("Не удалось обновить JWKS из {url}: {e}"),
        }
    }
}

/// Режимы одного бинаря: HTTP-сервер ядра (`aga`), восстановление тестового
/// набора (`aga seed`), агент-рантайм (`aga agent`) — отдельный процесс, подписанный на
/// Centrifugo, — и разовые команды владельца кластера: забыть удалённую станцию
/// (`aga forget-station ws-4`) и снять бан с того, кому его снять некому
/// (`aga unban bob`).
#[derive(Debug, PartialEq, Eq)]
pub enum RunMode {
    Server,
    Seed,
    Agent,
    ForgetStation,
    Unban,
}

pub fn mode_from_args(args: &[String]) -> RunMode {
    match args.get(1).map(String::as_str) {
        Some("seed") => RunMode::Seed,
        Some("agent") => RunMode::Agent,
        Some("forget-station") => RunMode::ForgetStation,
        Some("unban") => RunMode::Unban,
        _ => RunMode::Server,
    }
}

/// `aga seed` стирает ВСЮ БД (все таблицы) — без явного `--yes` не запускается:
/// случайный запуск в стенде с живыми данными необратим.
pub fn seed_confirmed(args: &[String]) -> bool {
    args.iter().skip(2).any(|a| a == "--yes")
}

/// `aga unban <логин>`: забанен единственный админ — в самой aga снять бан некому.
async fn unban(db_path: &str, login: &str) -> Result<String, Box<dyn std::error::Error>> {
    let chats = chat::ChatStore::new(db_path).await?;
    let found = chats.find_user_by_name(login).await?;
    let user = found.ok_or_else(|| format!("пользователя {login} нет"))?;
    if !user.banned {
        return Ok(format!("{login} не забанен"));
    }
    chats.unban(user.id).await?;
    Ok(format!("бан с {login} снят: пароль прежний"))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Инициализация логирования
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    // Путь к БД читаем до конфига: seed и agent-режим живут по своим путям.
    let db_path = env::var("AGA_DB_PATH").unwrap_or_else(|_| "./data/trace.db".to_string());

    let args: Vec<String> = std::env::args().collect();
    let mode = mode_from_args(&args);
    match mode {
        // `aga seed --yes` — стереть БД и восстановить тестовый набор (seed.rs).
        RunMode::Seed => {
            if !seed_confirmed(&args) {
                return Err(format!(
                    "aga seed стирает всю БД ({db_path}) и кладёт тестовый набор — \
                     запустите `aga seed --yes`, если это и нужно"
                )
                .into());
            }
            return seed::seed(&db_path).await;
        }
        // `aga agent` — агент-рантайм: отдельный процесс без HTTP-сервера
        // (см. runtime.rs).
        // Начатые запуски при остановке обрываются: следующий старт отметит их
        // прерванными, а новых сообщений за время ожидания не потеряется.
        RunMode::Agent => {
            return tokio::select! {
                result = runtime::agent_main(&db_path) => result,
                _ = terminated() => Ok(()),
            };
        }
        RunMode::ForgetStation => {
            let station = args.get(2).ok_or("aga forget-station ws-<номер>")?;
            let platform = platform::PlatformStore::new(&db_path).await?;
            let chats = chat::ChatStore::new(&db_path).await?;
            let done = station_list::forget(&platform, &chats, station).await;
            println!("{}", done.map_err(|e| e.to_string())?);
            return Ok(());
        }
        RunMode::Unban => {
            let login = args.get(2).ok_or("aga unban <логин>")?;
            println!("{}", unban(&db_path, login).await?);
            return Ok(());
        }
        RunMode::Server => {}
    }

    // Загружаем конфигурацию из переменных окружения
    let config_path =
        env::var("AGA_CONFIG_PATH").unwrap_or_else(|_| "./config/roles.yaml".to_string());

    tracing::info!("Загрузка конфигурации из {}", config_path);
    let config = config::Config::load(&config_path)?;

    // Centrifugo (реальное время для чата). Не задан — клиент-заглушка: чат без
    // автообновления, /connection-jwt/ отдаёт 404.
    let centrifuge = match config.centrifuge.as_ref() {
        Some(cfg) => {
            tracing::info!(
                "Centrifugo: api_url={} channel={}",
                cfg.api_url,
                cfg.channel
            );
            centrifuge::CentrifugeClient::from_config(cfg)
        }
        None => {
            tracing::warn!("Centrifugo не настроен — чат без автообновления");
            centrifuge::CentrifugeClient::disabled()
        }
    };

    tracing::info!("Инициализация базы данных: {}", db_path);
    let platform = platform::PlatformStore::new(&db_path).await?;
    tracing::info!("PlatformStore ok");
    let trace_store = trace::TraceStore::new(&db_path).await?;
    tracing::info!("TraceStore ok");

    tracing::info!("Инициализация модели чата: {}", db_path);
    let chat_store = chat::ChatStore::new(&db_path).await?;
    tracing::info!("ChatStore ok");

    // До первого запроса: чатов вне проектов дальше нет.
    let git = git_host::GitHost::from_env(&db_path);
    settings_project::ensure(&platform, &chat_store).await?;

    // Локальный вход (логин/пароль из БД) — по умолчанию включён. Секрет
    // подписи токенов хранится в БД (генерируется при первом старте).
    let local_auth = if config.local_auth_enabled() {
        tracing::info!("Локальный вход включён (учётки в БД)");
        Some(auth::LocalAuth::new(chat_store.local_auth_secret().await?))
    } else {
        None
    };

    // Верификатор JWT против JWKS (опциональный SSO). Включён без jwks_url —
    // запуск запрещён (fail-closed, см. Config::sso_jwks_url). Обёрнут в
    // RwLock — фоновая задача refresh_jwks_loop периодически подменяет его
    // свежим JWKS (Keycloak меняет ключ подписи при переимпорте realm).
    let jwks_url = config
        .sso_jwks_url()
        .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?
        .map(str::to_string);
    let (sso_verifier, sso_jwks_url) = match jwks_url {
        Some(url) => {
            // Keycloak стенда стартует дольше ядра — тянем JWKS
            // с ретраями, чтобы ядро не поднялось без SSO и не открыло
            // анонимный доступ. Без JWKS при включённом SSO запуск запрещён.
            tracing::info!("Загрузка JWKS из {}", url);
            const ATTEMPTS: u32 = 30;
            let mut fetched: Option<String> = None;
            for attempt in 1..=ATTEMPTS {
                match fetch_jwks(&url).await {
                    Ok(jwks) => {
                        fetched = Some(jwks);
                        break;
                    }
                    Err(e) => {
                        if attempt == ATTEMPTS {
                            tracing::error!("Не удалось загрузить JWKS из {url}: {e}");
                        } else {
                            tracing::warn!(
                                "JWKS из {url} пока недоступен: {e}; попытка {attempt}/{ATTEMPTS}"
                            );
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        }
                    }
                }
            }
            let jwks = fetched.ok_or_else(|| -> Box<dyn std::error::Error> {
                format!("SSO включён, но JWKS из {url} недоступен — запуск без SSO недопустим")
                    .into()
            })?;
            let verifier = auth::JwtVerifier::from_jwks_json(&jwks)
                .map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            (Some(verifier), Some(url))
        }
        None => (None, None),
    };
    let sso_verifier = Arc::new(RwLock::new(sso_verifier));
    if let Some(url) = sso_jwks_url {
        tokio::spawn(refresh_jwks_loop(url, sso_verifier.clone()));
    }

    // Origin веб-клиента (front/): CORS-источник и адрес возврата токена после SSO.
    let front_url =
        env::var("AGA_FRONT_URL").unwrap_or_else(|_| "http://dev.localhost".to_string());
    tracing::info!("Frontend origin: {}", front_url);

    let cluster = cluster::Cluster::from_env();
    tracing::info!(
        "Workstations: kubectl={} namespace={}",
        cluster.kubectl,
        cluster.namespace
    );
    tokio::spawn(station_list::keep(cluster.clone(), chat_store.clone()));

    // Зона публикаций: запросы к её хостам идут в приложения на станциях.
    let apps_zone = apps::Zone::from_env()?;
    tracing::info!("Публикации приложений: {}", apps_zone.link("<имя>"));

    // Создаём состояние приложения
    // Хранилище файлов: S3 из env или папка рядом с БД. Недоступно —
    // ядро работает, файлы отвечают ошибкой, пока хранилище не поднимется.
    let files = blobs::Blobs::from_env(&db_path);
    tokio::spawn(prepare_files(files.clone()));
    if local_auth.is_none() && config.enabled_sso().is_none() {
        tracing::warn!(
            "Ни локальный вход, ни SSO не включены — API работает под аноним-суперпользователем"
        );
    }
    let state = server::AppState {
        config,
        platform,
        trace_store,
        chat_store,
        cluster,
        centrifuge,
        sso_verifier,
        local_auth,
        front_url,
        git,
        files,
        local_speech: speech::SpeechService::local_from_env(),
        local_narrator: narration::Narrator::local_from_env(),
        apps_zone,
        station_host: cluster::Cluster::pod_host,
    };

    // Создаём роутер
    let app = server::create_router(state);

    // Запускаем сервер
    let port = env::var("PORT").unwrap_or_else(|_| "8080".to_string());
    let addr = format!("0.0.0.0:{port}");
    tracing::info!("Запуск HTTP сервера на {}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            terminated().await;
            tokio::spawn(async {
                tokio::time::sleep(SHUTDOWN_GRACE).await;
                tracing::warn!("Запросы не завершились за {SHUTDOWN_GRACE:?} — выходим");
                std::process::exit(0);
            });
        })
        .await?;

    Ok(())
}

/// Сколько HTTP-сервер дослуживает начатые запросы после SIGTERM — меньше
/// срока остановки пода (30 с).
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// Ждёт SIGTERM (остановка пода). В контейнере процесс — PID 1: без
/// обработчика сигнал игнорируется, и под висит до SIGKILL.
async fn terminated() {
    use tokio::signal::unix::{signal, SignalKind};
    match signal(SignalKind::terminate()) {
        Ok(mut stream) => {
            stream.recv().await;
            tracing::info!("SIGTERM — останавливаемся");
        }
        Err(e) => {
            tracing::warn!("Обработчик SIGTERM не установлен: {e}");
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(rest: &[&str]) -> Vec<String> {
        std::iter::once("aga".to_string())
            .chain(rest.iter().map(|s| s.to_string()))
            .collect()
    }

    #[test]
    fn agent_arg_selects_runtime_not_http_server() {
        assert_eq!(mode_from_args(&args(&["agent"])), RunMode::Agent);
    }

    #[test]
    fn no_arg_selects_http_server() {
        assert_eq!(mode_from_args(&args(&[])), RunMode::Server);
    }

    #[test]
    fn seed_arg_selects_seed() {
        assert_eq!(mode_from_args(&args(&["seed"])), RunMode::Seed);
    }

    #[tokio::test]
    async fn cluster_owner_unbans_the_only_admin() {
        assert_eq!(mode_from_args(&args(&["unban", "boss"])), RunMode::Unban);
        let db = testing::temp_db();
        let chats = chat::ChatStore::new(&db).await.unwrap();
        let hash = auth::hash_password("boss-pass");
        chats.insert_local_user("boss", true, &hash).await.unwrap();
        for _ in 0..chat::MAX_FAILED_LOGINS {
            chats.start_login("boss").await.unwrap();
        }
        let login = || auth::authenticate_local(&chats, "boss", "boss-pass");
        assert!(matches!(login().await.unwrap(), auth::LocalLogin::Banned));
        assert!(unban(&db, "nobody").await.is_err());
        unban(&db, "boss").await.unwrap();
        assert!(matches!(login().await.unwrap(), auth::LocalLogin::User(_)));
    }

    #[test]
    fn seed_requires_explicit_yes() {
        assert!(!seed_confirmed(&args(&["seed"])));
        assert!(!seed_confirmed(&args(&["seed", "yes"])));
        assert!(seed_confirmed(&args(&["seed", "--yes"])));
    }
}
