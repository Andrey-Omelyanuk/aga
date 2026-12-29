//! Байты файлов ядра (проекта, чата, личных): S3-совместимое хранилище
//! (адрес и ключи задаёт админ в env; на стендах — RustFS: образы MinIO больше
//! не раздаются) или папка на диске,
//! если S3 не задан (локальный `make run`, тесты). Структуру файлов (папки,
//! имена, секреты адресов) держит БД (`chat/files.rs`); здесь — только
//! объекты по ключу. Ключи хранилища есть только у ядра: станции ходят к
//! файлам через ядро.

use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream::{BoxStream, StreamExt, TryStreamExt};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

/// Байты объекта по мере чтения: видео целиком в памяти не держим.
pub type BlobStream = BoxStream<'static, std::io::Result<Bytes>>;

/// Сколько читать с диска за раз.
const CHUNK_BYTES: u64 = 64 * 1024;
/// Предел одной отдачи объекта. Больше обычного: человек смотрит видео, и
/// браузер читает его не быстрее, чем показывает.
const GET_TIMEOUT: Duration = Duration::from_secs(60 * 60);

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

    pub async fn put(&self, key: &str, bytes: Bytes) -> Result<(), String> {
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
            Blobs::S3(s3) => s3.put(key, bytes).await,
        }
    }

    /// Объект по ключу — целиком или только байты `range`; нет — None.
    pub async fn get(
        &self,
        key: &str,
        range: Option<RangeInclusive<u64>>,
    ) -> Result<Option<BlobStream>, String> {
        match self {
            Blobs::Fs(root) => match read_file(root.join(key), range).await {
                Ok(stream) => Ok(Some(stream)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.to_string()),
            },
            Blobs::S3(s3) => s3.get(key, range).await,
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

async fn read_file(
    path: PathBuf,
    range: Option<RangeInclusive<u64>>,
) -> std::io::Result<BlobStream> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = tokio::fs::File::open(path).await?;
    let (start, left) = range.map_or((0, u64::MAX), |r| (*r.start(), r.end() - r.start() + 1));
    file.seek(std::io::SeekFrom::Start(start)).await?;
    let chunks = futures_util::stream::try_unfold(file.take(left), |mut file| async move {
        let mut chunk = Vec::new();
        let read = (&mut file)
            .take(CHUNK_BYTES)
            .read_to_end(&mut chunk)
            .await?;
        Ok((read > 0).then(|| (Bytes::from(chunk), file)))
    });
    Ok(chunks.boxed())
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
                .timeout(Duration::from_secs(300))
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
    fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Bytes,
    ) -> Result<reqwest::RequestBuilder, String> {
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
        Ok(self
            .client
            .request(method, format!("{}{path}", self.url))
            .header("x-amz-content-sha256", payload_hash)
            .header("x-amz-date", amz_date)
            .header("authorization", auth)
            .body(body))
    }

    async fn put_object(&self, path: &str, body: Bytes) -> Result<reqwest::Response, String> {
        let request = self.request(reqwest::Method::PUT, path, body)?;
        request.send().await.map_err(|e| format!("S3: {e}"))
    }

    async fn ensure_bucket(&self) -> Result<(), String> {
        let resp = self
            .put_object(&format!("/{}", self.bucket), Bytes::new())
            .await?;
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        if status.is_success() || text.contains("BucketAlreadyOwnedByYou") {
            Ok(())
        } else {
            Err(format!("S3 бакет {}: {status} {text}", self.bucket))
        }
    }

    async fn put(&self, key: &str, bytes: Bytes) -> Result<(), String> {
        match self.put_once(key, bytes.clone()).await {
            // Хранилище поднялось позже ядра — бакета ещё нет: заводим и повторяем.
            Err(e) if e.contains("NoSuchBucket") => {
                self.ensure_bucket().await?;
                self.put_once(key, bytes).await
            }
            done => done,
        }
    }

    async fn put_once(&self, key: &str, bytes: Bytes) -> Result<(), String> {
        let path = format!("/{}/{key}", self.bucket);
        let resp = self.put_object(&path, bytes).await?;
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let text = resp.text().await.unwrap_or_default();
        Err(format!("S3 PUT {key}: {status} {text}"))
    }

    async fn get(
        &self,
        key: &str,
        range: Option<RangeInclusive<u64>>,
    ) -> Result<Option<BlobStream>, String> {
        use reqwest::StatusCode;
        let path = format!("/{}/{key}", self.bucket);
        let mut request = self
            .request(reqwest::Method::GET, &path, Bytes::new())?
            .timeout(GET_TIMEOUT);
        // Не 206 на запрос части — хранилище отдало бы не те байты.
        let mut expected = StatusCode::OK;
        if let Some(range) = range {
            request = request.header("range", format!("bytes={}-{}", range.start(), range.end()));
            expected = StatusCode::PARTIAL_CONTENT;
        }
        let resp = request.send().await.map_err(|e| format!("S3: {e}"))?;
        match resp.status() {
            s if s == expected => Ok(Some(
                resp.bytes_stream().map_err(std::io::Error::other).boxed(),
            )),
            StatusCode::NOT_FOUND => Ok(None),
            s => Err(format!(
                "S3 GET {key}: {s} {}",
                resp.text().await.unwrap_or_default()
            )),
        }
    }

    async fn delete(&self, key: &str) -> Result<(), String> {
        let path = format!("/{}/{key}", self.bucket);
        let request = self.request(reqwest::Method::DELETE, &path, Bytes::new())?;
        let resp = request.send().await.map_err(|e| format!("S3: {e}"))?;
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

    /// Прочитать объект или его часть целиком.
    async fn read(blobs: &Blobs, key: &str, range: Option<RangeInclusive<u64>>) -> Option<Vec<u8>> {
        let stream = blobs.get(key, range).await.unwrap()?;
        let chunks: Vec<Bytes> = stream.try_collect().await.unwrap();
        Some(chunks.concat())
    }

    async fn stores_and_returns_whole_and_part(blobs: &Blobs) {
        blobs.put("a/b", Bytes::from("hello")).await.unwrap();
        assert_eq!(read(blobs, "a/b", None).await.unwrap(), b"hello");
        assert_eq!(read(blobs, "a/b", Some(1..=3)).await.unwrap(), b"ell");
        assert_eq!(read(blobs, "a/none", None).await, None);
        assert_eq!(read(blobs, "a/none", Some(0..=1)).await, None);
        // Удалённого нет; удалить ещё раз — не ошибка.
        blobs.delete("a/b").await.unwrap();
        blobs.delete("a/b").await.unwrap();
        assert_eq!(read(blobs, "a/b", None).await, None);
    }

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
        stores_and_returns_whole_and_part(&blobs).await;
        // Больше одного куска чтения.
        let big = vec![7; CHUNK_BYTES as usize * 2 + 1];
        blobs.put("big", big.clone().into()).await.unwrap();
        assert_eq!(read(&blobs, "big", None).await.unwrap(), big);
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
        stores_and_returns_whole_and_part(&s3).await;
    }
}
