use anyhow::{Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

pub const GITHUB_REPO: &str = "qiudaomao/tChat";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub html_url: String,
    pub download_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

pub fn current_target_triple() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "aarch64-unknown-linux-gnu"
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
    )))]
    {
        "unknown"
    }
}

pub async fn fetch_latest_release() -> Result<ReleaseInfo> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent(format!("tchat/{CURRENT_VERSION}"))
        .build()?;

    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("Failed to contact GitHub Releases API")?;

    if !resp.status().is_success() {
        anyhow::bail!("GitHub API returned HTTP {}", resp.status().as_u16());
    }

    let release: GithubRelease = resp.json().await?;
    let target = current_target_triple();
    let matched = find_matching_asset(&release.assets, target);

    Ok(ReleaseInfo {
        tag_name: release.tag_name,
        html_url: release.html_url,
        download_url: matched.map(|a| a.browser_download_url.clone()),
    })
}

/// Returns `Ok(Some(release))` if a newer GitHub release is available than `CURRENT_VERSION`.
pub async fn check_for_update() -> Result<Option<ReleaseInfo>> {
    let latest = fetch_latest_release().await?;
    if is_newer_version(&latest.tag_name, CURRENT_VERSION) {
        Ok(Some(latest))
    } else {
        Ok(None)
    }
}

/// Download the latest release tarball for the current platform and atomically replace the running binary.
pub async fn perform_self_update() -> Result<String> {
    let latest = fetch_latest_release().await?;
    if !is_newer_version(&latest.tag_name, CURRENT_VERSION) {
        return Ok(format!(
            "Already up to date (v{CURRENT_VERSION}, latest is {}).",
            latest.tag_name
        ));
    }

    let target = current_target_triple();
    let download_url = latest.download_url.clone().with_context(|| {
        format!(
            "No prebuilt asset found for target `{target}` in release {}. See {}",
            latest.tag_name, latest.html_url
        )
    })?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(format!("tchat/{CURRENT_VERSION}"))
        .build()?;

    let resp = client.get(&download_url).send().await?;
    if !resp.status().is_success() {
        anyhow::bail!(
            "Failed to download release asset (HTTP {}): {download_url}",
            resp.status().as_u16()
        );
    }

    let archive_bytes = resp.bytes().await?;
    let work_dir = std::env::temp_dir().join(format!("tchat-update-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&work_dir)?;

    let install_res = install_archive_bytes(&work_dir, &archive_bytes);
    let _ = fs::remove_dir_all(&work_dir);
    install_res?;

    Ok(format!(
        "Updated tChat from v{CURRENT_VERSION} to {}. Restart tChat to use the new version.",
        latest.tag_name
    ))
}

fn install_archive_bytes(work_dir: &PathBuf, archive_bytes: &[u8]) -> Result<()> {
    let archive_path = work_dir.join("release.tar.gz");
    fs::write(&archive_path, archive_bytes)?;

    let status = Command::new("tar")
        .args(["-xzf"])
        .arg(&archive_path)
        .arg("-C")
        .arg(work_dir)
        .status()
        .context("Failed to run `tar` to extract release archive")?;

    if !status.success() {
        anyhow::bail!("`tar` failed with exit status {status}");
    }

    let extracted_bin = find_extracted_binary(work_dir)
        .context("Could not find `tchat` binary inside release archive")?;

    let current_exe = std::env::current_exe()
        .context("Failed to locate current executable")?
        .canonicalize()
        .context("Failed to canonicalize current executable path")?;

    let parent = current_exe
        .parent()
        .context("Current executable has no parent directory")?;
    let staged_path = parent.join(format!(".tchat.update.{}", std::process::id()));

    fs::copy(&extracted_bin, &staged_path).with_context(|| {
        format!(
            "Failed to stage updated binary to {} (check write permissions)",
            staged_path.display()
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&staged_path, fs::Permissions::from_mode(0o755));
    }

    fs::rename(&staged_path, &current_exe).with_context(|| {
        let _ = fs::remove_file(&staged_path);
        format!("Failed to replace binary at {}", current_exe.display())
    })?;

    Ok(())
}

fn find_extracted_binary(dir: &PathBuf) -> Option<PathBuf> {
    let direct = dir.join("tchat");
    if direct.is_file() {
        return Some(direct);
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let nested = p.join("tchat");
                if nested.is_file() {
                    return Some(nested);
                }
            }
        }
    }
    None
}

fn find_matching_asset<'a>(assets: &'a [GithubAsset], target: &str) -> Option<&'a GithubAsset> {
    assets
        .iter()
        .find(|a| a.name.contains(target) && a.name.ends_with(".tar.gz"))
}

pub fn is_newer_version(latest_tag: &str, current: &str) -> bool {
    match (parse_semver(latest_tag), parse_semver(current)) {
        (Some(l), Some(c)) => l > c,
        _ => latest_tag.trim_start_matches('v') != current.trim_start_matches('v'),
    }
}

fn parse_semver(s: &str) -> Option<(u64, u64, u64)> {
    let cleaned = s.trim().trim_start_matches('v');
    let core = cleaned.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_correctly() {
        assert!(is_newer_version("v0.2.0", "0.1.0"));
        assert!(is_newer_version("v0.1.1", "0.1.0"));
        assert!(is_newer_version("v1.0.0", "0.9.9"));
        assert!(!is_newer_version("v0.1.0", "0.1.0"));
        assert!(!is_newer_version("v0.0.9", "0.1.0"));
    }

    #[test]
    fn matches_platform_tarball_asset() {
        let assets = vec![
            GithubAsset {
                name: "tchat-v0.1.0-x86_64-unknown-linux-gnu.tar.gz".into(),
                browser_download_url: "https://example.com/linux".into(),
            },
            GithubAsset {
                name: "tchat-v0.1.0-aarch64-apple-darwin.tar.gz".into(),
                browser_download_url: "https://example.com/mac".into(),
            },
        ];
        let matched = find_matching_asset(&assets, "aarch64-apple-darwin").unwrap();
        assert_eq!(matched.browser_download_url, "https://example.com/mac");
    }
}
