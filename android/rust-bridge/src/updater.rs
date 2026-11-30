use anyhow::{anyhow, bail, Context, Result};
use reqwest::blocking::Client;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MANIFEST_URL: &str =
    "https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/latest.json";
const APK_PREFIX: &str = "https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/";
const EXPECTED_APP_ID: &str = "com.dikaofcx.dcode";
const EXPECTED_CHANNEL: &str = "beta";
const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
const MAX_APK_BYTES: u64 = 100 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
static TEMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temporary_apk_path(cache_dir: &Path, version_code: u32) -> PathBuf {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let attempt = TEMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    cache_dir.join(format!(
        "dcode-beta-{}-{}-{}-{}.apk.part",
        version_code,
        std::process::id(),
        timestamp,
        attempt
    ))
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct UpdateManifest {
    pub app_id: String,
    pub channel: String,
    pub version_name: String,
    pub version_code: u32,
    pub min_sdk: u32,
    pub apk_url: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    Available(UpdateManifest),
    UpToDate,
    Incompatible,
}

fn validate_apk_url(value: &str) -> Result<Url> {
    if !value.starts_with(APK_PREFIX) {
        bail!("APK URL is not in the permitted release directory");
    }
    let url = Url::parse(value).context("Invalid APK URL")?;
    if url.scheme() != "https"
        || url.host_str() != Some("raw.githubusercontent.com")
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.as_str().starts_with(APK_PREFIX)
    {
        bail!("APK URL is not in the permitted release directory");
    }
    Ok(url)
}

impl UpdateManifest {
    fn validate(&self) -> Result<()> {
        if self.app_id != EXPECTED_APP_ID {
            bail!("Manifest app ID does not match this application");
        }
        if self.channel != EXPECTED_CHANNEL {
            bail!("Manifest channel does not match this build");
        }
        if self.version_code == 0 {
            bail!("Manifest version code must be positive");
        }
        if self.min_sdk == 0 {
            bail!("Manifest minimum SDK must be positive");
        }
        if self.version_name.trim().is_empty() {
            bail!("Manifest version name is empty");
        }
        if self.sha256.len() != 64 || !self.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("Manifest SHA-256 must contain exactly 64 hexadecimal characters");
        }
        if self.size_bytes == 0 || self.size_bytes > MAX_APK_BYTES {
            bail!("Manifest APK size is outside the permitted range");
        }
        validate_apk_url(&self.apk_url)?;
        Ok(())
    }
}

/// Fetch and validate the fixed beta manifest URL. The URL and host are not
/// caller-controlled in production; the private helper is injectable for tests.
pub fn check_update(installed_version_code: u32, api_level: u32) -> Result<UpdateCheck> {
    check_update_at(
        installed_version_code,
        api_level,
        MANIFEST_URL,
        "raw.githubusercontent.com",
        "https",
        REQUEST_TIMEOUT,
    )
}

fn check_update_at(
    installed_version_code: u32,
    api_level: u32,
    manifest_url: &str,
    expected_host: &str,
    expected_scheme: &str,
    timeout: Duration,
) -> Result<UpdateCheck> {
    let endpoint = Url::parse(manifest_url).context("Invalid update manifest URL")?;
    if endpoint.host_str() != Some(expected_host) || endpoint.scheme() != expected_scheme {
        bail!("Manifest URL is not in the trusted release location");
    }
    let client = Client::builder()
        .timeout(timeout)
        .build()
        .context("Could not initialize updater network client")?;
    let response = client
        .get(endpoint)
        .send()
        .context("Could not fetch update manifest")?;
    if response.url().host_str() != Some(expected_host)
        || response.url().scheme() != expected_scheme
    {
        bail!("Manifest response redirected outside the trusted host");
    }
    if !response.status().is_success() {
        bail!("Update manifest request failed");
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_MANIFEST_BYTES as u64)
    {
        bail!("Update manifest exceeds the size limit");
    }
    let mut bytes = Vec::new();
    response
        .take((MAX_MANIFEST_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .context("Could not read update manifest")?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        bail!("Update manifest exceeds the size limit");
    }
    let manifest: UpdateManifest =
        serde_json::from_slice(&bytes).context("Invalid update manifest")?;
    manifest.validate()?;
    if manifest.version_code <= installed_version_code {
        return Ok(UpdateCheck::UpToDate);
    }
    if manifest.min_sdk > api_level {
        return Ok(UpdateCheck::Incompatible);
    }
    Ok(UpdateCheck::Available(manifest))
}

/// Download a validated release to the caller's cache directory, verify its
/// exact declared length and SHA-256, and atomically publish its stable path.
pub fn download_update(manifest: &UpdateManifest, cache_dir: &Path) -> Result<PathBuf> {
    manifest.validate()?;
    fs::create_dir_all(cache_dir).context("Could not create update cache directory")?;
    let final_path = cache_dir.join(format!("dcode-beta-{}.apk", manifest.version_code));
    let part_path = temporary_apk_path(cache_dir, manifest.version_code);
    let result = (|| -> Result<()> {
        let client = Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .context("Could not initialize updater network client")?;
        let mut response = client
            .get(validate_apk_url(&manifest.apk_url)?)
            .send()
            .context("Could not download update")?;
        if response.url().host_str() != Some("raw.githubusercontent.com")
            || response.url().scheme() != "https"
        {
            bail!("APK response redirected outside the trusted host");
        }
        if !response.status().is_success() {
            bail!("APK download request failed");
        }
        if response
            .content_length()
            .is_some_and(|size| size > MAX_APK_BYTES || size > manifest.size_bytes)
        {
            bail!("APK exceeds the permitted size");
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part_path)
            .context("Could not create temporary APK file")?;
        let mut hasher = Sha256::new();
        let mut total = 0u64;
        let mut buffer = [0u8; 16 * 1024];
        loop {
            let count = response
                .read(&mut buffer)
                .context("Could not read APK response")?;
            if count == 0 {
                break;
            }
            total = total
                .checked_add(count as u64)
                .ok_or_else(|| anyhow!("APK size overflow"))?;
            if total > MAX_APK_BYTES || total > manifest.size_bytes {
                bail!("APK exceeds the permitted size");
            }
            file.write_all(&buffer[..count])
                .context("Could not write temporary APK file")?;
            hasher.update(&buffer[..count]);
        }
        if total != manifest.size_bytes {
            bail!("Downloaded APK size does not match the manifest");
        }
        let actual_hash: String = hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if !actual_hash.eq_ignore_ascii_case(&manifest.sha256) {
            bail!("Downloaded APK hash does not match the manifest");
        }
        file.flush().context("Could not flush temporary APK file")?;
        file.sync_all()
            .context("Could not sync temporary APK file")?;
        drop(file);
        fs::rename(&part_path, &final_path).context("Could not publish verified APK")?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part_path);
    }
    result?;
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serve_manifest(
        status: &str,
        body: Vec<u8>,
        delay: Duration,
    ) -> (String, std::thread::JoinHandle<()>) {
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let status = status.to_owned();
        let worker = std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let mut request = [0u8; 1024];
            let _ = stream.read(&mut request);
            std::thread::sleep(delay);
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        });
        (format!("http://{address}/latest.json"), worker)
    }

    fn check_local(url: &str, installed: u32, api: u32, timeout: Duration) -> Result<UpdateCheck> {
        check_update_at(installed, api, url, "127.0.0.1", "http", timeout)
    }

    fn valid_manifest() -> UpdateManifest {
        UpdateManifest {
            app_id: EXPECTED_APP_ID.to_owned(),
            channel: EXPECTED_CHANNEL.to_owned(),
            version_name: "1.2.3".to_owned(),
            version_code: 12,
            min_sdk: 23,
            apk_url: format!("{APK_PREFIX}dcode-beta.apk"),
            sha256: "a".repeat(64),
            size_bytes: 1024,
        }
    }

    #[test]
    fn accepts_valid_manifest_and_rejects_bad_fields() {
        assert!(valid_manifest().validate().is_ok());
        let mut manifest = valid_manifest();
        manifest.app_id = "other.application".to_owned();
        assert!(manifest.validate().is_err());
        let mut manifest = valid_manifest();
        manifest.sha256 = "not-a-hash".to_owned();
        assert!(manifest.validate().is_err());
        let mut manifest = valid_manifest();
        manifest.size_bytes = MAX_APK_BYTES + 1;
        assert!(manifest.validate().is_err());
        let mut manifest = valid_manifest();
        manifest.version_code = 0;
        assert!(manifest.validate().is_err());
    }

    #[test]
    fn fetches_and_classifies_a_valid_manifest_response() {
        let mut manifest = valid_manifest();
        manifest.version_name = "0.4.0-beta.test".to_owned();
        manifest.version_code = 17;
        let (url, worker) = serve_manifest(
            "200 OK",
            serde_json::to_vec(&manifest).unwrap(),
            Duration::ZERO,
        );
        assert_eq!(
            check_local(&url, 16, 36, Duration::from_secs(2)).unwrap(),
            UpdateCheck::Available(manifest.clone())
        );
        worker.join().unwrap();

        let (url, worker) = serve_manifest(
            "200 OK",
            serde_json::to_vec(&manifest).unwrap(),
            Duration::ZERO,
        );
        assert_eq!(
            check_local(&url, 17, 36, Duration::from_secs(2)).unwrap(),
            UpdateCheck::UpToDate
        );
        worker.join().unwrap();

        let mut unsupported = manifest;
        unsupported.min_sdk = 37;
        let (url, worker) = serve_manifest(
            "200 OK",
            serde_json::to_vec(&unsupported).unwrap(),
            Duration::ZERO,
        );
        assert_eq!(
            check_local(&url, 16, 36, Duration::from_secs(2)).unwrap(),
            UpdateCheck::Incompatible
        );
        worker.join().unwrap();
    }

    #[test]
    fn fetch_reports_http_parse_and_timeout_failures() {
        let (url, worker) =
            serve_manifest("503 Service Unavailable", b"{}".to_vec(), Duration::ZERO);
        assert!(check_local(&url, 16, 36, Duration::from_secs(2)).is_err());
        worker.join().unwrap();

        let (url, worker) = serve_manifest("200 OK", b"not-json".to_vec(), Duration::ZERO);
        assert!(check_local(&url, 16, 36, Duration::from_secs(2)).is_err());
        worker.join().unwrap();

        let (url, worker) = serve_manifest("200 OK", b"{}".to_vec(), Duration::from_millis(150));
        assert!(check_local(&url, 16, 36, Duration::from_millis(30)).is_err());
        worker.join().unwrap();
    }

    #[test]
    fn apk_url_allowlist_is_exact_and_https_only() {
        assert!(validate_apk_url(&format!("{APK_PREFIX}release.apk")).is_ok());
        for url in [
            "http://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/a.apk",
            "https://raw.githubusercontent.com.evil.test/dikaofcx/dcode/beta/artifacts/android/a.apk",
            "https://github.com/dikaofcx/dcode/beta/artifacts/android/a.apk",
            "https://raw.githubusercontent.com/dikaofcx/dcode/main/artifacts/android/a.apk",
            "https://raw.githubusercontent.com/dikaofcx/dcode/beta/artifacts/android/../secret.apk",
        ] {
            assert!(validate_apk_url(url).is_err(), "unexpectedly allowed {url}");
        }
    }

    #[test]
    fn update_requires_strictly_greater_version_and_compatible_sdk() {
        let manifest = valid_manifest();
        assert!(manifest.version_code > 11);
        assert!(!(manifest.version_code > 12));
        assert!(!(manifest.version_code > 13));
        assert!(manifest.min_sdk <= 23);
        assert!(!(manifest.min_sdk <= 22));
    }

    #[test]
    fn sha256_behavior_matches_known_digest() {
        let digest: String = Sha256::digest(b"abc")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let expected = digest.to_ascii_uppercase();
        assert!(digest.eq_ignore_ascii_case(&expected));
    }

    #[test]
    fn temporary_download_paths_are_unique_for_same_version() {
        let cache_dir = Path::new("/tmp/dcode-update-test");
        let first = temporary_apk_path(cache_dir, 12);
        let second = temporary_apk_path(cache_dir, 12);
        assert_ne!(first, second);
        assert_ne!(first, cache_dir.join("dcode-beta-12.apk.part"));
    }
}
