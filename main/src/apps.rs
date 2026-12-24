//! # Публикация приложений
//!
//! Приложение, запущенное на станции, снаружи не видно. Агент-админ по просьбе
//! публикует его (`publish_app`, `runtime/apps.rs`): в БД появляется запись
//! «имя субдомена → станция и порт» (`platform/publications.rs`), и ядро по
//! хосту запроса проксирует его в под станции (`server/apps.rs`). Кластер при
//! этом не меняется: ingress один раз отдаёт ядру все хосты зоны `*.<зона>`,
//! прав на маршруты у ядра нет.
//!
//! Здесь — зона публикаций (`AGA_APPS_URL`, например `http://app.localhost` или
//! `https://apps.example.com`): адрес публикации по имени и имя по хосту
//! запроса. Зона одна на стенд. Всё, что внутри зоны, — приложения: API ядра по
//! её хостам не отвечает, поэтому зону можно открыть наружу, не открывая ага.

use url::{Host, Url};

const DEFAULT_URL: &str = "http://app.localhost";

/// Зона публикаций: её хост и то, как она выглядит снаружи (схема и порт).
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    scheme: String,
    host: String,
    port: Option<u16>,
}

impl Zone {
    /// Зона из `AGA_APPS_URL`; не задана — `http://app.localhost`.
    pub fn from_env() -> Result<Self, String> {
        let url = std::env::var("AGA_APPS_URL").unwrap_or_default();
        match url.trim() {
            "" => Self::parse(DEFAULT_URL),
            url => Self::parse(url),
        }
    }

    pub fn parse(url: &str) -> Result<Self, String> {
        let bad =
            |why: &str| format!("AGA_APPS_URL={url}: {why} (пример: https://apps.example.com)");
        let parsed = Url::parse(url).map_err(|e| bad(&e.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(bad("нужен http или https"));
        }
        // У IP-адреса субдоменов нет.
        let Some(Host::Domain(host)) = parsed.host() else {
            return Err(bad("нужен домен"));
        };
        if parsed.path() != "/" || parsed.query().is_some() || parsed.fragment().is_some() {
            return Err(bad("нужен адрес без пути"));
        }
        Ok(Self {
            scheme: parsed.scheme().to_string(),
            host: host.to_string(),
            port: parsed.port(),
        })
    }

    pub fn scheme(&self) -> &str {
        &self.scheme
    }

    /// Ссылка на публикацию.
    pub fn link(&self, name: &str) -> String {
        let port = self.port.map(|p| format!(":{p}")).unwrap_or_default();
        format!("{}://{name}.{}{port}", self.scheme, self.host)
    }

    /// Ссылки зоны открываются только на машине стенда: `*.localhost` браузер
    /// ведёт на свою машину, у человека извне это его собственный компьютер.
    pub fn local_only(&self) -> bool {
        self.host == "localhost" || self.host.ends_with(".localhost")
    }

    /// Имя публикации по хосту запроса (`Host`, возможно с портом). None — хост
    /// вне зоны; сам хост зоны — пустое имя: публикации под ним нет, но и API
    /// ядра там не отвечает.
    pub fn name_in(&self, host: &str) -> Option<String> {
        let host = host.rsplit_once(':').map_or(host, |(host, _)| host);
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let rest = host.strip_suffix(&self.host)?;
        match rest {
            "" => Some(String::new()),
            rest => rest.strip_suffix('.').map(str::to_string),
        }
    }
}

/// Имя субдомена — одна метка DNS. Имя из просьбы берётся как есть, поэтому
/// непригодное отклоняется, а не исправляется молча.
pub fn check_name(name: &str) -> Result<(), String> {
    let ok = (1..=63).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "имя `{name}` не годится для субдомена: нужны строчные латинские буквы, цифры и \
             дефис внутри, до 63 знаков"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(url: &str) -> Zone {
        Zone::parse(url).unwrap()
    }

    #[test]
    fn link_is_subdomain_of_the_zone() {
        assert_eq!(
            zone("http://app.localhost").link("shop-demo"),
            "http://shop-demo.app.localhost"
        );
        assert_eq!(
            zone("http://app.localhost:8088/").link("shop"),
            "http://shop.app.localhost:8088"
        );
        assert_eq!(
            zone("https://apps.example.com").link("shop"),
            "https://shop.apps.example.com"
        );
    }

    #[test]
    fn name_is_taken_from_the_request_host() {
        let zone = zone("http://app.localhost");
        let name = |host| zone.name_in(host);
        assert_eq!(name("shop.app.localhost").as_deref(), Some("shop"));
        assert_eq!(name("Shop.App.Localhost:80").as_deref(), Some("shop"));
        assert_eq!(name("a.b.app.localhost").as_deref(), Some("a.b"));
        assert_eq!(name("app.localhost").as_deref(), Some(""));
        for outside in [
            "api.localhost",
            "dev.localhost",
            "myapp.localhost",
            "10.0.0.1:8080",
            "",
        ] {
            assert_eq!(name(outside), None, "{outside}");
        }
    }

    #[test]
    fn zone_address_with_garbage_is_refused() {
        for url in [
            "apps.example.com",
            "ftp://apps.example.com",
            "http://10.0.0.1",
            "http://a.com/x",
        ] {
            assert!(Zone::parse(url).is_err(), "{url}");
        }
    }

    #[test]
    fn name_unfit_for_subdomain_is_refused_with_reason() {
        for name in ["shop", "shop-demo", "v2", "7", &"a".repeat(63)] {
            assert_eq!(check_name(name), Ok(()), "{name}");
        }
        for name in [
            "",
            "Shop",
            "магазин",
            "a.b",
            "a_b",
            "-a",
            "a-",
            "a b",
            &"a".repeat(64),
        ] {
            let reason = check_name(name).unwrap_err();
            assert!(reason.contains("строчные латинские буквы"), "{reason}");
        }
    }
}
