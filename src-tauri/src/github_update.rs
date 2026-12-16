use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::fs::File as AsyncFile;
use tokio::io::AsyncWriteExt;

pub const GITHUB_REPO: &str = "minhkhang-ly/ljrui-drop";
const GITHUB_LATEST_API: &str =
    "https://api.github.com/repos/minhkhang-ly/ljrui-drop/releases/latest";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GithubUpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_name: String,
    pub release_notes: String,
    pub release_url: String,
    pub published_at: Option<String>,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: Option<u64>,
    pub expected_sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GithubUpdateProgress {
    pub downloaded: u64,
    pub total: u64,
    pub percent: f64,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GithubAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    html_url: String,
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

pub fn parse_semver_tuple(raw: &str) -> Option<(u64, u64, u64)> {
    let cleaned = raw.trim().trim_start_matches(['v', 'V']);
    let core = cleaned.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major: u64 = parts.next()?.parse().ok()?;
    let minor: u64 = parts.next().unwrap_or("0").parse().ok()?;
    let patch: u64 = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver_tuple(current), parse_semver_tuple(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

/// Extracts the first 64-character hex SHA-256 digest from a checksum file or release notes body.
pub fn extract_sha256_from_text(text: &str) -> Option<String> {
    for token in text.split(|c: char| !c.is_ascii_hexdigit()) {
        if token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(token.to_ascii_lowercase());
        }
    }
    None
}

/// Restricts update downloads strictly to official GitHub HTTPS release hosts.
pub fn is_allowed_github_download_url(url: &str) -> bool {
    let trimmed = url.trim();
    let Some(rest) = trimmed.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        host.as_str(),
        "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
    )
}

fn build_http_client(current_version: &str) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!("LjruiDrop/{}", current_version))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| format!("Không thể khởi tạo HTTP client: {}", e))
}

fn current_os_key() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macos"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "linux"
    }
}

pub(crate) fn select_update_asset_for_os<'a>(
    assets: &'a [GithubAsset],
    os: &str,
) -> Option<&'a GithubAsset> {
    match os {
        "windows" => assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("ljruidrop.exe"))
            .or_else(|| {
                assets.iter().find(|a| {
                    let lower = a.name.to_ascii_lowercase();
                    lower.ends_with(".exe")
                        && !lower.contains("setup")
                        && !lower.contains("installer")
                })
            }),
        "macos" => assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("LjruiDrop-macOS.dmg"))
            .or_else(|| {
                assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".dmg"))
            }),
        "linux" => assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case("LjruiDrop-Linux.AppImage"))
            .or_else(|| {
                assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".appimage"))
            })
            .or_else(|| {
                assets
                    .iter()
                    .find(|a| a.name.to_ascii_lowercase().ends_with(".deb"))
            }),
        _ => None,
    }
}

pub(crate) fn select_update_asset_for_current_os(assets: &[GithubAsset]) -> Option<&GithubAsset> {
    select_update_asset_for_os(assets, current_os_key())
}

pub(crate) fn select_sha256_asset_for_binary<'a>(
    assets: &'a [GithubAsset],
    binary_name: Option<&str>,
) -> Option<&'a GithubAsset> {
    if let Some(bin) = binary_name {
        let exact_sha = format!("{}.sha256", bin);
        if let Some(found) = assets
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&exact_sha))
        {
            return Some(found);
        }
        let bin_lower = bin.to_ascii_lowercase();
        if let Some(found) = assets.iter().find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.ends_with(".sha256") && lower.contains(&bin_lower)
        }) {
            return Some(found);
        }
    }
    None
}

pub async fn check_latest_release(current_version: &str) -> Result<GithubUpdateInfo, String> {
    let client = build_http_client(current_version)?;
    let resp = client
        .get(GITHUB_LATEST_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Không thể kết nối GitHub Releases: {}", e))?;

    if resp.status().as_u16() == 404 {
        return Ok(GithubUpdateInfo {
            current_version: current_version.to_string(),
            latest_version: current_version.to_string(),
            has_update: false,
            release_name: format!("v{}", current_version),
            release_notes: "Chưa có bản phát hành (Release) nào trên GitHub.".to_string(),
            release_url: format!("https://github.com/{}/releases", GITHUB_REPO),
            published_at: None,
            download_url: None,
            asset_name: None,
            asset_size: None,
            expected_sha256: None,
        });
    }

    if !resp.status().is_success() {
        return Err(format!("GitHub API trả về mã lỗi HTTP {}", resp.status()));
    }

    let release: GithubRelease = resp
        .json()
        .await
        .map_err(|e| format!("Lỗi đọc dữ liệu GitHub Release: {}", e))?;

    let latest_version = release
        .tag_name
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_string();
    let has_update = is_newer_version(current_version, &latest_version);

    let target_asset = select_update_asset_for_current_os(&release.assets);

    let sha_asset = select_sha256_asset_for_binary(
        &release.assets,
        target_asset.map(|a| a.name.as_str()),
    );

    let mut expected_sha256 = None;
    if let Some(sa) = sha_asset {
        if sa.size <= 64 * 1024 && is_allowed_github_download_url(&sa.browser_download_url) {
            if let Ok(r) = client.get(&sa.browser_download_url).send().await {
                if let Ok(txt) = r.text().await {
                    expected_sha256 = extract_sha256_from_text(&txt);
                }
            }
        }
    }
    if expected_sha256.is_none() {
        if let Some(body) = &release.body {
            expected_sha256 = extract_sha256_from_text(body);
        }
    }

    Ok(GithubUpdateInfo {
        current_version: current_version.to_string(),
        latest_version: latest_version.clone(),
        has_update,
        release_name: release
            .name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("LjruiDrop v{}", latest_version)),
        release_notes: release.body.unwrap_or_default(),
        release_url: release.html_url,
        published_at: release.published_at,
        download_url: target_asset.map(|a| a.browser_download_url.clone()),
        asset_name: target_asset.map(|a| a.name.clone()),
        asset_size: target_asset.map(|a| a.size),
        expected_sha256,
    })
}

fn sanitize_update_filename(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    if cleaned.is_empty() {
        "ljruidrop.update.bin".to_string()
    } else {
        cleaned
    }
}

fn infer_asset_name<'a>(asset_name: Option<&'a str>, download_url: &'a str) -> String {
    if let Some(name) = asset_name.map(str::trim).filter(|s| !s.is_empty()) {
        return sanitize_update_filename(name);
    }
    let from_url = download_url
        .split('?')
        .next()
        .unwrap_or(download_url)
        .rsplit('/')
        .next()
        .unwrap_or("");
    sanitize_update_filename(from_url)
}

fn resolve_staged_update_path(app_data_dir: &Path, resolved_asset_name: &str) -> PathBuf {
    let lower = resolved_asset_name.to_ascii_lowercase();
    if lower.ends_with(".exe") {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(parent) = exe.parent() {
                let candidate = parent.join("ljruidrop.update.exe");
                if fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&candidate)
                    .is_ok()
                {
                    let _ = fs::remove_file(&candidate);
                    return candidate;
                }
            }
        }
        let _ = fs::create_dir_all(app_data_dir);
        return app_data_dir.join("ljruidrop.update.exe");
    }

    let updates_dir = app_data_dir.join("updates");
    let _ = fs::create_dir_all(&updates_dir);
    updates_dir.join(resolved_asset_name)
}

fn validate_downloaded_magic(resolved_asset_name: &str, magic: &[u8], downloaded: u64) -> Result<(), String> {
    let lower = resolved_asset_name.to_ascii_lowercase();
    if lower.ends_with(".exe") {
        if !magic.starts_with(b"MZ") || downloaded < 1024 * 100 {
            return Err("Tệp tải về không phải binary Windows (.exe) hợp lệ".to_string());
        }
    } else if lower.ends_with(".appimage") {
        if !magic.starts_with(b"\x7fELF") || downloaded < 1024 * 100 {
            return Err("Tệp tải về không phải gói Linux AppImage hợp lệ".to_string());
        }
    } else if lower.ends_with(".deb") {
        if !magic.starts_with(b"!<arch>") || downloaded < 1024 * 10 {
            return Err("Tệp tải về không phải gói Debian (.deb) hợp lệ".to_string());
        }
    } else if lower.ends_with(".dmg") {
        if downloaded < 1024 * 100 || magic.starts_with(b"<") {
            return Err("Tệp tải về không phải ảnh đĩa macOS (.dmg) hợp lệ".to_string());
        }
    } else if downloaded < 1024 || magic.starts_with(b"<") {
        return Err("Tệp cập nhật tải về không hợp lệ".to_string());
    }
    Ok(())
}

pub async fn download_and_verify_update<F>(
    download_url: &str,
    asset_name: Option<&str>,
    expected_sha256: Option<&str>,
    current_version: &str,
    app_data_dir: &Path,
    mut on_progress: F,
) -> Result<(String, String), String>
where
    F: FnMut(GithubUpdateProgress),
{
    if !is_allowed_github_download_url(download_url) {
        return Err("Đường dẫn tải cập nhật không thuộc tên miền GitHub hợp lệ".to_string());
    }

    let resolved_name = infer_asset_name(asset_name, download_url);
    let client = build_http_client(current_version)?;
    let mut resp = client
        .get(download_url)
        .send()
        .await
        .map_err(|e| format!("Lỗi tải bản cập nhật: {}", e))?;

    if !resp.status().is_success() {
        return Err(format!("Tải bản cập nhật thất bại (HTTP {})", resp.status()));
    }

    let total = resp.content_length().unwrap_or(0);
    let staged_path = resolve_staged_update_path(app_data_dir, &resolved_name);
    let mut file = AsyncFile::create(&staged_path)
        .await
        .map_err(|e| format!("Không thể tạo tệp tạm cập nhật: {}", e))?;

    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut magic = Vec::with_capacity(8);
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Lỗi đọc luồng tải cập nhật: {}", e))?
    {
        if magic.len() < 8 {
            let need = 8 - magic.len();
            magic.extend_from_slice(&chunk[..need.min(chunk.len())]);
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("Lỗi ghi tệp cập nhật: {}", e))?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;

        if last_emit.elapsed() >= Duration::from_millis(100) {
            last_emit = Instant::now();
            let percent = if total > 0 {
                ((downloaded as f64 / total as f64) * 100.0).min(100.0)
            } else {
                0.0
            };
            on_progress(GithubUpdateProgress {
                downloaded,
                total,
                percent,
            });
        }
    }

    file.flush()
        .await
        .map_err(|e| format!("Lỗi flush tệp cập nhật: {}", e))?;
    drop(file);

    on_progress(GithubUpdateProgress {
        downloaded,
        total: total.max(downloaded),
        percent: 100.0,
    });

    if let Err(msg) = validate_downloaded_magic(&resolved_name, &magic, downloaded) {
        let _ = fs::remove_file(&staged_path);
        return Err(msg);
    }

    let computed_sha256 = hex::encode(hasher.finalize());
    if let Some(exp) = expected_sha256.filter(|s| !s.trim().is_empty()) {
        if !computed_sha256.eq_ignore_ascii_case(exp.trim()) {
            let _ = fs::remove_file(&staged_path);
            return Err(format!(
                "Sai lệch mã băm SHA-256! Mong đợi {} nhưng nhận được {}",
                exp.trim(),
                computed_sha256
            ));
        }
    }

    Ok((staged_path.to_string_lossy().to_string(), computed_sha256))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert!(is_newer_version("1.3.0", "1.4.0"));
        assert!(is_newer_version("1.4.0", "v1.4.1"));
        assert!(is_newer_version("1.4.0", "v2.0.0-beta.1"));
        assert!(!is_newer_version("1.4.0", "1.4.0"));
        assert!(!is_newer_version("1.4.0", "v1.3.9"));
        assert!(!is_newer_version("1.4.0", "not-a-version"));
    }

    #[test]
    fn sha256_extraction_and_github_url_allowlist() {
        let digest = "a".repeat(64);
        let body = format!("Release v1.4.0\nSHA-256: `{}`  ljruidrop.exe\n", digest);
        assert_eq!(extract_sha256_from_text(&body), Some(digest));
        assert_eq!(extract_sha256_from_text("no hash here 123456"), None);

        assert!(is_allowed_github_download_url(
            "https://github.com/minhkhang-ly/ljrui-drop/releases/download/v1.4.0/ljruidrop.exe"
        ));
        assert!(is_allowed_github_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/foo"
        ));
        assert!(!is_allowed_github_download_url(
            "http://github.com/minhkhang-ly/ljrui-drop/releases/download/v1.4.0/ljruidrop.exe"
        ));
        assert!(!is_allowed_github_download_url(
            "https://evil.example.com/ljruidrop.exe"
        ));
    }

    #[test]
    fn select_update_asset_matches_windows_macos_linux_and_sha256() {
        let assets = vec![
            GithubAsset {
                name: "LjruiDrop-Setup.exe".into(),
                size: 100,
                browser_download_url: "https://github.com/a/b/LjruiDrop-Setup.exe".into(),
            },
            GithubAsset {
                name: "ljruidrop.exe".into(),
                size: 200,
                browser_download_url: "https://github.com/a/b/ljruidrop.exe".into(),
            },
            GithubAsset {
                name: "ljruidrop.exe.sha256".into(),
                size: 80,
                browser_download_url: "https://github.com/a/b/ljruidrop.exe.sha256".into(),
            },
            GithubAsset {
                name: "LjruiDrop-macOS.dmg".into(),
                size: 300,
                browser_download_url: "https://github.com/a/b/LjruiDrop-macOS.dmg".into(),
            },
            GithubAsset {
                name: "LjruiDrop-macOS.dmg.sha256".into(),
                size: 85,
                browser_download_url: "https://github.com/a/b/LjruiDrop-macOS.dmg.sha256".into(),
            },
            GithubAsset {
                name: "LjruiDrop-Linux.AppImage".into(),
                size: 400,
                browser_download_url: "https://github.com/a/b/LjruiDrop-Linux.AppImage".into(),
            },
            GithubAsset {
                name: "LjruiDrop-Linux.AppImage.sha256".into(),
                size: 90,
                browser_download_url: "https://github.com/a/b/LjruiDrop-Linux.AppImage.sha256".into(),
            },
            GithubAsset {
                name: "LjruiDrop-Linux.deb".into(),
                size: 350,
                browser_download_url: "https://github.com/a/b/LjruiDrop-Linux.deb".into(),
            },
        ];

        assert_eq!(
            select_update_asset_for_os(&assets, "windows").map(|a| a.name.as_str()),
            Some("ljruidrop.exe")
        );
        assert_eq!(
            select_update_asset_for_os(&assets, "macos").map(|a| a.name.as_str()),
            Some("LjruiDrop-macOS.dmg")
        );
        assert_eq!(
            select_update_asset_for_os(&assets, "linux").map(|a| a.name.as_str()),
            Some("LjruiDrop-Linux.AppImage")
        );

        assert_eq!(
            select_sha256_asset_for_binary(&assets, Some("LjruiDrop-macOS.dmg"))
                .map(|a| a.name.as_str()),
            Some("LjruiDrop-macOS.dmg.sha256")
        );
        assert_eq!(
            select_sha256_asset_for_binary(&assets, Some("LjruiDrop-Linux.AppImage"))
                .map(|a| a.name.as_str()),
            Some("LjruiDrop-Linux.AppImage.sha256")
        );
        assert_eq!(
            select_sha256_asset_for_binary(&assets, Some("LjruiDrop-Linux.deb"))
                .map(|a| a.name.as_str()),
            None
        );

        let setup_only = vec![GithubAsset {
            name: "LjruiDrop_1.4.1_x64-setup.exe".into(),
            size: 100,
            browser_download_url: "https://github.com/a/b/setup.exe".into(),
        }];
        assert!(select_update_asset_for_os(&setup_only, "windows").is_none());
    }
}
