// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};
use semver::Version;
use tracing::info;
use crate::utils::version::UpdateChannel;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateResult {
    pub has_update: bool,
    pub latest_version: String,
    pub release_date: String,
    pub current_version: String,
    /// Raw installer template from the server; empty means the API did not
    /// provide an auto-update URL.
    pub installer_template: String,
    /// Download page URL from the server; empty when unavailable.
    pub download_url: String,
    pub error: Option<String>,
}

pub async fn check_update(current_version_str: &str, channel: UpdateChannel) -> Result<UpdateResult, String> {
    let current_version_str = current_version_str.to_string();

    let release_data = tokio::task::spawn_blocking(move || {
        crate::api::common::wslui_latest_version(channel)
    }).await.map_err(|e| format!("Task panicked: {}", e))?;

    let release_data = match release_data {
        Ok(data) => data,
        Err(e) => {
            if e == "RequestTimeOut" {
                return Err("RequestTimeOut".to_string());
            }
            return Err(e);
        }
    };

    let latest_version_str = release_data.version;

    // Version comparison
    let current_v_clean = current_version_str.trim_start_matches('v');
    let latest_v_clean = latest_version_str.trim_start_matches('v');

    let current = Version::parse(current_v_clean)
        .map_err(|e| format!("Failed to parse current version {}: {}", current_version_str, e))?;
    let latest = Version::parse(latest_v_clean)
        .map_err(|e| format!("Failed to parse latest version {}: {}", latest_version_str, e))?;

    info!("Update check: current={}, latest={}", current_version_str, latest_version_str);

    Ok(UpdateResult {
        has_update: latest > current,
        latest_version: latest_version_str,
        release_date: release_data.release_date,
        current_version: current_version_str,
        installer_template: release_data.installer,
        download_url: release_data.download_url,
        error: None,
    })
}

/// Resolve the installer download URL from a server-provided template.
///
/// The template may contain `{version}` and `{arch}` placeholders. Only HTTPS
/// URLs whose host is in the allowlist are accepted.
pub fn resolve_installer_url(template: &str, version: &str, arch: &str) -> Result<String, String> {
    if template.trim().is_empty() {
        return Err("installer template is empty".into());
    }

    let ver = version.trim().trim_start_matches('v');
    if ver.is_empty()
        || !ver
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
    {
        return Err("invalid version string".into());
    }
    if arch != "x64" && arch != "arm64" {
        return Err("unsupported architecture".into());
    }

    let url = template
        .replace("{version}", ver)
        .replace("{arch}", arch);

    let rest = url
        .strip_prefix("https://")
        .ok_or("installer URL must use HTTPS")?;
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    const ALLOWED_HOSTS: &[&str] = &["wslui.com", "github.com", "objects.githubusercontent.com"];
    if !ALLOWED_HOSTS
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{}", h)))
    {
        return Err(format!("installer host not allowed: {}", host));
    }

    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::resolve_installer_url;

    const TEMPLATE: &str =
        "https://cdn2.wslui.com/releases/download/v{version}/WSLDashboard.{version}.Setup.{arch}.exe";

    #[test]
    fn resolves_version_and_arch() {
        let url = resolve_installer_url(TEMPLATE, "0.13.0", "x64").unwrap();
        assert_eq!(
            url,
            "https://cdn2.wslui.com/releases/download/v0.13.0/WSLDashboard.0.13.0.Setup.x64.exe"
        );
    }

    #[test]
    fn does_not_duplicate_v_prefix() {
        let url = resolve_installer_url(TEMPLATE, "v0.13.0", "arm64").unwrap();
        assert!(url.contains("/v0.13.0/"));
        assert!(!url.contains("vv0.13.0"));
    }

    #[test]
    fn rejects_invalid_inputs() {
        assert!(resolve_installer_url("", "0.13.0", "x64").is_err());
        assert!(resolve_installer_url(TEMPLATE, "0.13.0", "x86").is_err());
        assert!(
            resolve_installer_url("http://cdn2.wslui.com/x.exe", "0.13.0", "x64").is_err()
        );
        assert!(
            resolve_installer_url("https://evil.com/x.exe", "0.13.0", "x64").is_err()
        );
        assert!(resolve_installer_url(TEMPLATE, "0.13.0 with space", "x64").is_err());
        assert!(resolve_installer_url(TEMPLATE, "../0.13.0", "x64").is_err());
        assert!(resolve_installer_url(TEMPLATE, "0.13.0/..", "x64").is_err());
    }

    #[test]
    fn allows_subdomains_only() {
        assert!(
            resolve_installer_url("https://dl.wslui.com/x.exe", "0.13.0", "x64").is_ok()
        );
        assert!(
            resolve_installer_url("https://evil-wslui.com/x.exe", "0.13.0", "x64").is_err()
        );
        assert!(
            resolve_installer_url("https://notgithub.com/x.exe", "0.13.0", "x64").is_err()
        );
        assert!(
            resolve_installer_url("https://wslui.com.evil.com/x.exe", "0.13.0", "x64").is_err()
        );
    }
}
