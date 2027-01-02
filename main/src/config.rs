use serde::{Deserialize, Serialize};

/// Конфигурация ядра: локальный вход (логин/пароль из БД), опциональные SSO и
/// Centrifugo. Агенты, LLM и MCP — в БД, их настраивают через API. Секреты можно
/// не писать в файл, а дать окружением (`with_secrets`): в кластере они приходят из Secret.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Config {
    /// Локальный вход: своя страница входа с логином и паролем (учётки в БД).
    #[serde(default)]
    pub auth: AuthConfig,
    #[serde(default)]
    pub sso: Option<SsoConfig>,
    /// Centrifugo: реальное время (websocket) для чата. Не задан — чат без
    /// автообновления (клиент деградирует молча, /connection-jwt/ — 404).
    #[serde(default)]
    pub centrifuge: Option<CentrifugeConfig>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthConfig {
    /// Локальный вход по логину/паролю. По умолчанию включён; выключен — API
    /// работает под аноним-суперпользователем (локальный режим разработки).
    #[serde(default = "default_true")]
    pub local: bool,
}

fn default_true() -> bool {
    true
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self { local: true }
    }
}

#[derive(Debug, Default, Clone, Deserialize, Serialize)]
pub struct SsoConfig {
    /// Если включено — API принимает Bearer-токены и сопоставляет `sub` с chat_user.
    #[serde(default)]
    pub enabled: bool,
    /// Проверка подписи JWT против JWKS (Keycloak `/protocol/openid-connect/certs`).
    #[serde(default)]
    pub jwks_url: Option<String>,
    /// Адрес authorize-эндпоинта Keycloak (для `/auth/login`).
    #[serde(default)]
    pub authorize_url: Option<String>,
    /// Адрес token-эндпоинта Keycloak (для `/auth/callback`).
    #[serde(default)]
    pub token_url: Option<String>,
    /// Адрес end-session эндпоинта Keycloak (для `/auth/logout`).
    #[serde(default)]
    pub end_session_url: Option<String>,
    /// Идентификатор клиента aga в Keycloak.
    #[serde(default)]
    pub client_id: Option<String>,
    /// Секрет клиента aga в Keycloak.
    #[serde(default)]
    pub client_secret: Option<String>,
    /// Список пользователей realm (Admin API Keycloak,
    /// `/admin/realms/<realm>/users`). Задан — ядро подтягивает пользователей
    /// realm в aga, даже ни разу не входивших (учётки агентов без пароля);
    /// токен — client credentials клиента aga (роль `view-users`).
    #[serde(default)]
    pub users_url: Option<String>,
}

/// Centrifugo-сервер (реальное время для чата). Подключение ядра к его
/// HTTP API для публикации; общий канал для всех аутентифицированных.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CentrifugeConfig {
    /// Адрес HTTP API Centrifugo (например `http://centrifugo:8000`).
    pub api_url: String,
    /// Ключ API Centrifugo (`CENTRIFUGO_API_KEY`) — для публикации сообщений.
    #[serde(default)]
    pub api_key: String,
    /// HMAC-секрет Centrifugo (`CENTRIFUGO_TOKEN_HMAC_SECRET_KEY`) — для
    /// подписи connection-JWT, который выдаёт ядро аутентифицированным.
    #[serde(default)]
    pub secret: String,
    /// Единственный общий канал обновлений чата.
    #[serde(default = "default_channel")]
    pub channel: String,
}

pub(crate) fn default_channel() -> String {
    "common".to_string()
}

/// Настройки агента на прогон — собираются из БД (`runtime::resolve_agent`).
#[derive(Debug, Clone)]
pub struct RoleConfig {
    pub prompt: String,
    pub max_iterations: u32,
    pub llm: LlmConfig,
    /// MCP-серверы агента (каталог `mcp_servers`); инструменты подключаются
    /// на прогон, только в нативном режиме.
    pub mcp_servers: Vec<crate::platform::McpServer>,
}

#[derive(Debug, Clone)]
pub struct LlmConfig {
    /// Модель из подключения к LLM (своей у агента нет).
    pub model: Option<String>,
    pub temperature: f32,
    /// Адрес API подключения к LLM. Отсутствует — LLM не выбрана, запуск не пройдёт.
    pub api_url: Option<String>,
    /// Ключ доступа подключения; отсутствует — запросы без ключа.
    pub api_key: Option<String>,
    /// Нативный function calling (`tools` в API). false — запасной текстовый
    /// режим: команды из блоков ```bash, вопрос — `[ASK_HUMAN]`.
    pub native_tools: bool,
    /// Предел токенов ответа из подключения; None — `llm::DEFAULT_MAX_TOKENS`.
    pub max_tokens: Option<i64>,
}

impl Config {
    pub fn load(path: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let content = std::fs::read_to_string(path)?;
        let config: Config = serde_yaml::from_str(&content)?;
        Ok(config.with_secrets(|name| std::env::var(name).ok())?)
    }

    /// Секреты из окружения: заданные важнее файла. Centrifugo без них — ошибка
    /// запуска: с пустым секретом любой выписал бы себе доступ к чужим чатам.
    fn with_secrets(mut self, env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let env = |name| env(name).filter(|value| !value.is_empty());
        if let Some(sso) = self.sso.as_mut() {
            sso.client_secret = env("AGA_SSO_CLIENT_SECRET").or(sso.client_secret.take());
        }
        if let Some(centrifuge) = self.centrifuge.as_mut() {
            for (name, value) in [
                ("AGA_CENTRIFUGO_API_KEY", &mut centrifuge.api_key),
                ("AGA_CENTRIFUGO_SECRET", &mut centrifuge.secret),
            ] {
                if let Some(given) = env(name) {
                    *value = given;
                }
                if value.is_empty() {
                    return Err(format!("Centrifugo настроен, но {name} не задан"));
                }
            }
        }
        Ok(self)
    }

    /// JWKS включённого SSO. SSO выключен — `Ok(None)`. Включён без `jwks_url` —
    /// ошибка запуска: молча открыть анонимный доступ вместо SSO нельзя.
    pub fn sso_jwks_url(&self) -> Result<Option<&str>, String> {
        match self.enabled_sso() {
            None => Ok(None),
            Some(sso) => match sso.jwks_url.as_deref().map(str::trim) {
                Some(url) if !url.is_empty() => Ok(Some(url)),
                _ => Err("SSO включён, но sso.jwks_url не задан — запуск без проверки токенов недопустим".into()),
            },
        }
    }

    /// Включён ли локальный вход (логин/пароль из БД).
    pub fn local_auth_enabled(&self) -> bool {
        self.auth.local
    }

    /// SSO (Keycloak), если он включён: по умолчанию — нет.
    pub fn enabled_sso(&self) -> Option<&SsoConfig> {
        self.sso.as_ref().filter(|s| s.enabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_tmp(content: &str) -> std::path::PathBuf {
        let path = crate::testing::temp_path("aga_cfg_test");
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn config_loads_without_roles_and_ignores_unknown_keys() {
        // Роли из прежнего roles.yaml сервер больше не читает: конфиг загружает
        // только SSO, а посторонние ключи (roles:) игнорируются serde.
        let yaml = r#"
roles:
  app-deployer:
    prompt: p
    allowed_commands: ["echo"]
    max_iterations: 1
    llm:
      temperature: 0.7
sso:
  enabled: false
"#;
        let path = write_tmp(yaml);
        let config = Config::load(path.to_str().unwrap()).unwrap();
        std::fs::remove_file(&path).ok();
        assert!(config.sso.is_some());
        // Без auth-блока локальный вход включён по умолчанию.
        assert!(config.local_auth_enabled());
    }

    /// Конфиг из `yaml` с окружением `env`.
    fn with_env(yaml: &str, env: &[(&str, &str)]) -> Result<Config, String> {
        let config: Config = serde_yaml::from_str(yaml).unwrap();
        config.with_secrets(|name| {
            let found = env.iter().find(|(key, _)| *key == name);
            found.map(|(_, value)| value.to_string())
        })
    }

    const NO_SECRETS: &str = r#"
centrifuge: {api_url: "http://centrifugo:8000"}
sso: {enabled: true, jwks_url: "http://kc/certs"}
"#;

    #[test]
    fn secrets_come_from_env_when_file_has_none() {
        let env = [
            ("AGA_CENTRIFUGO_API_KEY", "key"),
            ("AGA_CENTRIFUGO_SECRET", "hmac"),
            ("AGA_SSO_CLIENT_SECRET", "client"),
        ];
        let config = with_env(NO_SECRETS, &env).unwrap();
        let centrifuge = config.centrifuge.unwrap();
        assert_eq!(centrifuge.api_key, "key");
        assert_eq!(centrifuge.secret, "hmac");
        assert_eq!(config.sso.unwrap().client_secret.unwrap(), "client");
    }

    #[test]
    fn secrets_from_file_stay_when_env_is_empty() {
        let yaml = r#"
centrifuge: {api_url: "http://centrifugo:8000", api_key: key, secret: hmac}
sso: {client_secret: client}
"#;
        let env = [
            ("AGA_CENTRIFUGO_API_KEY", ""),
            ("AGA_SSO_CLIENT_SECRET", ""),
        ];
        let config = with_env(yaml, &env).unwrap();
        assert_eq!(config.centrifuge.unwrap().api_key, "key");
        assert_eq!(config.sso.unwrap().client_secret.unwrap(), "client");
    }

    #[test]
    fn centrifugo_without_secret_does_not_start() {
        let env = [("AGA_CENTRIFUGO_API_KEY", "key")];
        let refused = with_env(NO_SECRETS, &env).unwrap_err();
        assert!(refused.contains("AGA_CENTRIFUGO_SECRET"), "{refused}");
    }

    fn sso(enabled: bool, jwks_url: Option<&str>) -> Config {
        Config {
            auth: AuthConfig { local: false },
            sso: Some(SsoConfig {
                enabled,
                jwks_url: jwks_url.map(str::to_string),
                authorize_url: None,
                token_url: None,
                end_session_url: None,
                client_id: None,
                client_secret: None,
                users_url: None,
            }),
            centrifuge: None,
        }
    }

    #[test]
    fn enabled_sso_without_jwks_fails_closed() {
        assert!(sso(true, None).sso_jwks_url().is_err());
        assert!(sso(true, Some("  ")).sso_jwks_url().is_err());
        assert_eq!(
            sso(true, Some("http://kc/certs")).sso_jwks_url(),
            Ok(Some("http://kc/certs"))
        );
        // Выключенный или отсутствующий SSO — локальный режим без токенов.
        assert_eq!(sso(false, None).sso_jwks_url(), Ok(None));
        let none = Config {
            auth: AuthConfig { local: false },
            sso: None,
            centrifuge: None,
        };
        assert_eq!(none.sso_jwks_url(), Ok(None));
    }
}
