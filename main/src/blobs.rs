//! Байты файлов ядра (проекта, чата, личных): S3-совместимое хранилище
//! (адрес и ключи задаёт админ в env; на стендах — RustFS: образы MinIO больше
//! не раздаются) или папка на диске,
//! если S3 не задан (локальный `make run`, тесты). Структуру файлов (папки,
//! имена, секреты адресов) держит БД (`chat/files.rs`); здесь — только
//! объекты по ключу. Ключи хранилища есть только у ядра: станции ходят к
//! файлам через ядро.

use std::path::PathBuf;

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

/// Хранилище объектов.
#[derive(Debug, Clone)]
pub enum Blobs {
    /// Папка на диске (S3 не задан).
    Fs(PathBuf),
    S3(S3),
}

/// S3-совместимое хранилище: path-style адреса (`<url>/<bucket>/<key>`),
/// подпись AWS Signature V4.
#[derive(Debug, Clone)]
pub struct S3 {
    pub url: String,
    pub bucket: String,
    pub region: String,
    pub access_key: String,
    pub secret_key: String,
    client: reqwest::Client,
}

fn env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

impl Blobs {
    /// S3 из env (`AGA_S3_URL`, `AGA_S3_BUCKET`, `AGA_S3_ACCESS_KEY`,
    /// `AGA_S3_SECRET_KEY`, `AGA_S3_REGION`), иначе папка `files/` рядом с БД.
    pub fn from_env(db_path: &str) -> Self {
        match (
            env("AGA_S3_URL"),
            env("AGA_S3_ACCESS_KEY"),
            env("AGA_S3_SECRET_KEY"),
        ) {
            (Some(url), Some(access_key), Some(secret_key)) => Blobs::S3(S3::new(
                &url,
                &env("AGA_S3_BUCKET").unwrap_or_else(|| "aga".into()),
                &env("AGA_S3_REGION").unwrap_or_else(|| "us-east-1".into()),
                &access_key,
                &secret_key,
            )),
            _ => Blobs::Fs(
                std::path::Path::new(db_path)
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."))
                    .join("files"),
            ),
        }
    }

    /// Подготовить хранилище: папку или бакет S3 (уже есть — не ошибка).
    pub async fn ensure_ready(&self) -> Result<(), String> {
        match self {
            Blobs::Fs(root) => std::fs::create_dir_all(root).map_err(|e| e.to_string()),
            Blobs::S3(s3) => s3.ensure_bucket().await,
        }
    }

    pub async fn put(&self, key: &str, bytes: Vec<u8>, content_type: &str) -> Result<(), String> {
        match self {
            Blobs::Fs(root) => {
                let path = root.join(key);
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                }
                tokio::fs::write(path, bytes)
                    .await
                    .map_err(|e| e.to_string())
            }
            Blobs::S3(s3) => s3.put(key, bytes, content_type).await,
        }
    }

    /// Объект по ключу; нет — None.
    pub async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        match self {
            Blobs::Fs(root) => match tokio::fs::read(root.join(key)).await {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.to_string()),
            },
            Blobs::S3(s3) => s3.get(key).await,
        }
    }

    /// Удалить объект; уже нет — не ошибка.
    pub async fn delete(&self, key: &str) -> Result<(), String> {
        match self {
            Blobs::Fs(root) => match tokio::fs::remove_file(root.join(key)).await {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            },
            Blobs::S3(s3) => s3.delete(key).await,
        }
    }
}

fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC принимает ключ любой длины");
    mac.update(data.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// URI-кодирование сегментов пути по правилам SigV4 (`/` сохраняется).
fn uri_encode_path(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

impl S3 {
    pub fn new(url: &str, bucket: &str, region: &str, access_key: &str, secret_key: &str) -> Self {
        Self {
            url: url.trim_end_matches('/').to_string(),
            bucket: bucket.to_string(),
            region: region.to_string(),
            access_key: access_key.to_string(),
            secret_key: secret_key.to_string(),
            client: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(300))
                .build()
                .expect("reqwest client"),
        }
    }

    /// Заголовок Authorization по SigV4 для запроса без query.
    fn authorization(
        &self,
        method: &str,
        host: &str,
        path: &str,
        payload_hash: &str,
        amz_date: &str,
    ) -> String {
        let date = &amz_date[..8];
        let canonical = format!(
            "{method}\n{path}\n\nhost:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n\n\
             host;x-amz-content-sha256;x-amz-date\n{payload_hash}"
        );
        let scope = format!("{date}/{}/s3/aws4_request", self.region);
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
            sha256_hex(canonical.as_bytes())
        );
        let k_date = hmac(format!("AWS4{}", self.secret_key).as_bytes(), date);
        let k_region = hmac(&k_date, &self.region);
        let k_service = hmac(&k_region, "s3");
        let k_signing = hmac(&k_service, "aws4_request");
        let signature = hex(&hmac(&k_signing, &to_sign));
        format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, \
             SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature={signature}",
            self.access_key
        )
    }

    /// Подписанный запрос к `path` (path-style: `/<bucket>[/<key>]`).
    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Vec<u8>,
    ) -> Result<reqwest::Response, String> {
        let url = url::Url::parse(&self.url).map_err(|e| format!("AGA_S3_URL: {e}"))?;
        let host = match (url.host_str(), url.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_string(),
            _ => return Err("AGA_S3_URL без хоста".into()),
        };
        let path = uri_encode_path(path);
        let payload_hash = sha256_hex(&body);
        let amz_date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let auth = self.authorization(method.as_str(), &host, &path, &payload_hash, &amz_date);
        self.client
            .request(method, format!("{}{path}", self.url))
            .header("x-amz-content-sha256", payload_hash)
            .header("x-amz-date", amz_date)
            .header("authorization", auth)
            .body(body)
            .send()
            .await
            .map_err(|e| format!("S3: {e}"))
    }

    async fn ensure_bucket(&self) -> Result<(), String> {
        let resp = self
            .send(
                reqwest::Method::PUT,
                &format!("/{}", self.bucket),
                Vec::new(),
            )
            .await?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if status.is_success() || text.contains("BucketAlreadyOwnedByYou") {
            Ok(())
        } else {
            Err(format!("S3 бакет {}: {status} {text}", self.bucket))
        }
    }

    async fn put(&self, key: &str, bytes: Vec<u8>, _content_type: &str) -> Result<(), String> {
        let path = format!("/{}/{key}", self.bucket);
        let resp = self
            .send(reqwest::Method::PUT, &path, bytes.clone())
            .await?;
        if resp.status().is_success() {
            return Ok(());
        }
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        // Хранилище поднялось позже ядра — бакета ещё нет: заводим и повторяем.
        if !text.contains("NoSuchBucket") {
            return Err(format!("S3 PUT {key}: {status} {text}"));
        }
        self.ensure_bucket().await?;
        let resp = self.send(reqwest::Method::PUT, &path, bytes).await?;
        if resp.status().is_success() {
            return Ok(());
        }
        let status = resp.status();
        Err(format!(
            "S3 PUT {key}: {status} {}",
            resp.text().await.unwrap_or_default()
        ))
    }

    async fn get(&self, key: &str) -> Result<Option<Vec<u8>>, String> {
        let resp = self
            .send(
                reqwest::Method::GET,
                &format!("/{}/{key}", self.bucket),
                Vec::new(),
            )
            .await?;
        match resp.status() {
            s if s.is_success() => Ok(Some(
                resp.bytes().await.map_err(|e| e.to_string())?.to_vec(),
            )),
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            s => Err(format!(
                "S3 GET {key}: {s} {}",
                resp.text().await.unwrap_or_default()
            )),
        }
    }

    async fn delete(&self, key: &str) -> Result<(), String> {
        let path = format!("/{}/{key}", self.bucket);
        let resp = self
            .send(reqwest::Method::DELETE, &path, Vec::new())
            .await?;
        match resp.status() {
            s if s.is_success() || s == reqwest::StatusCode::NOT_FOUND => Ok(()),
            s => Err(format!(
                "S3 DELETE {key}: {s} {}",
                resp.text().await.unwrap_or_default()
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Пример подписи GET из документации AWS SigV4 (examplebucket, test.txt):
    /// ключ подписи и строка для подписи считаются по тем же правилам.
    #[test]
    fn sigv4_signing_key_matches_aws_example() {
        // Документированный пример производного ключа подписи AWS
        // (secret wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY, 20120215, us-east-1, iam).
        let k_date = hmac(b"AWS4wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", "20120215");
        let k_region = hmac(&k_date, "us-east-1");
        let k_service = hmac(&k_region, "iam");
        let k_signing = hmac(&k_service, "aws4_request");
        assert_eq!(
            hex(&k_signing),
            "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d"
        );
    }

    #[test]
    fn path_is_uri_encoded_except_slashes() {
        assert_eq!(uri_encode_path("/aga/a b/ф.txt"), "/aga/a%20b/%D1%84.txt");
    }

    #[tokio::test]
    async fn fs_blobs_store_and_return_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = Blobs::Fs(dir.path().join("files"));
        blobs.ensure_ready().await.unwrap();
        blobs
            .put("a/b", b"hello".to_vec(), "text/plain")
            .await
            .unwrap();
        assert_eq!(
            blobs.get("a/b").await.unwrap().as_deref(),
            Some(&b"hello"[..])
        );
        assert_eq!(blobs.get("a/none").await.unwrap(), None);
        // Удалённого нет; удалить ещё раз — не ошибка.
        blobs.delete("a/b").await.unwrap();
        blobs.delete("a/b").await.unwrap();
        assert_eq!(blobs.get("a/b").await.unwrap(), None);
    }

    /// Живая проверка на S3-совместимом сервере (как на стендах — RustFS):
    /// `make test-station` — против S3 стенда (адрес и ключи — в env).
    #[tokio::test]
    #[ignore]
    async fn s3_live_stores_and_returns_bytes() {
        let url =
            std::env::var("AGA_TEST_S3_URL").unwrap_or_else(|_| "http://127.0.0.1:19000".into());
        let key = std::env::var("AGA_S3_ACCESS_KEY").unwrap_or_else(|_| "aga".into());
        let secret = std::env::var("AGA_S3_SECRET_KEY").unwrap_or_else(|_| "aga-secret".into());
        let s3 = Blobs::S3(S3::new(&url, "aga-test", "us-east-1", &key, &secret));
        s3.ensure_ready().await.unwrap();
        s3.ensure_ready().await.unwrap();
        s3.put("k/1", b"bytes".to_vec(), "application/octet-stream")
            .await
            .unwrap();
        assert_eq!(s3.get("k/1").await.unwrap().as_deref(), Some(&b"bytes"[..]));
        assert_eq!(s3.get("k/none").await.unwrap(), None);
        s3.delete("k/1").await.unwrap();
        s3.delete("k/1").await.unwrap();
        assert_eq!(s3.get("k/1").await.unwrap(), None);
    }
}
