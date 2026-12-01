// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

//! Installer download / verification / elevated launch for self-update.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tracing::{info, warn};

pub struct DownloadOutcome {
    pub path: PathBuf,
    pub bytes: u64,
}

pub struct UpdateProgress {
    pub percent: u8,
    pub size_text: String,
    pub speed_text: String,
}

fn installer_file_name(version: &str, arch: &str) -> String {
    format!(
        "WSLDashboard.{}.Setup.{}.exe",
        version.trim_start_matches('v'),
        arch
    )
}

pub async fn download_installer<F>(
    url: &str,
    version: &str,
    arch: &str,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<DownloadOutcome, String>
where
    F: FnMut(UpdateProgress) + Send + 'static,
{
    let final_path = std::env::temp_dir().join(installer_file_name(version, arch));
    let part_path = final_path.with_extension("exe.part");
    let _ = tokio::fs::remove_file(&part_path).await;

    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(60))
        .timeout(std::time::Duration::from_secs(300))
        .user_agent(crate::utils::system_info::user_agent())
        .build()
        .map_err(|e| e.to_string())?;

    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("network: {}", e))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }

    let total = resp.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(&part_path)
        .await
        .map_err(|e| e.to_string())?;

    let mut downloaded: u64 = 0;
    let mut last_percent: i32 = -1;
    let start = Instant::now();
    let mut stream = resp.bytes_stream();

    while let Some(chunk) = stream.next().await {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err("cancelled".into());
        }
        let chunk = chunk.map_err(|e| format!("network: {}", e))?;
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        downloaded += chunk.len() as u64;

        if total > 0 {
            let percent = ((downloaded * 100) / total).min(100) as i32;
            if percent != last_percent {
                last_percent = percent;
                on_progress(UpdateProgress {
                    percent: percent as u8,
                    size_text: format!("{} / {}", format_mb(downloaded), format_mb(total)),
                    speed_text: format!("{:.1} MB/s", mb_per_sec(downloaded, start.elapsed())),
                });
            }
        }
    }

    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);

    tokio::fs::rename(&part_path, &final_path)
        .await
        .map_err(|e| e.to_string())?;

    Ok(DownloadOutcome {
        path: final_path,
        bytes: downloaded,
    })
}

pub async fn validate_installer(path: &Path, bytes: u64) -> Result<(), String> {
    if bytes < 1_000_000 {
        return Err(format!("installer too small: {} bytes", bytes));
    }
    let mut f = tokio::fs::File::open(path).await.map_err(|e| e.to_string())?;
    let mut header = [0u8; 2];
    tokio::io::AsyncReadExt::read_exact(&mut f, &mut header)
        .await
        .map_err(|e| e.to_string())?;
    if &header != b"MZ" {
        let _ = tokio::fs::remove_file(path).await;
        return Err("not a PE executable".into());
    }
    Ok(())
}

pub fn launch_silent_install(installer: &Path) -> Result<(), String> {
    let log_path = std::env::temp_dir().join("wsldashboard_update.log");
    let log_arg = format!("/LOG=\"{}\"", log_path.display());

    crate::utils::system::run_command_with_elevation(
        &installer.display().to_string(),
        vec![
            "/VERYSILENT".to_string(),
            "/SUPPRESSMSGBOXES".to_string(),
            "/NORESTART".to_string(),
            "/CLOSEAPPLICATIONS".to_string(),
            "/UPDATE".to_string(),
            log_arg,
        ],
    )
}

/// Inno Setup always places `uninsNNN.exe` next to the installed application exe.
fn exe_dir_has_uninstaller() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };

    entries.flatten().any(|entry| {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            return false;
        };
        let lower = name.to_ascii_lowercase();
        lower.starts_with("unins") && lower.ends_with(".exe")
    })
}

/// Current installers always install per-machine. A portable copy has no
/// `unins*.exe` next to the executable, so its presence means the app was
/// installed by the setup package.
pub fn is_packaged_install() -> bool {
    exe_dir_has_uninstaller()
}

/// Remove stale installers from %TEMP%:
/// - `WSLDashboard.*.Setup.*.exe` older than 7 days
/// - `WSLDashboard.*.Setup.*.exe.part` older than 1 day
pub fn cleanup_stale_installers() {
    let dir = std::env::temp_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("WSLDashboard.") || !name.contains(".Setup.") {
            continue;
        }

        let max_age = if name.ends_with(".exe.part") {
            std::time::Duration::from_secs(24 * 60 * 60)
        } else if name.ends_with(".exe") {
            std::time::Duration::from_secs(7 * 24 * 60 * 60)
        } else {
            continue;
        };

        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        if modified.elapsed().map(|age| age > max_age).unwrap_or(false) {
            if let Err(e) = std::fs::remove_file(&path) {
                warn!("update_installer: failed to remove {}: {}", path.display(), e);
            } else {
                info!("update_installer: removed stale {}", path.display());
            }
        }
    }
}

fn format_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

fn mb_per_sec(bytes: u64, elapsed: std::time::Duration) -> f64 {
    let secs = elapsed.as_secs_f64();
    if secs <= 0.0 {
        return 0.0;
    }
    bytes as f64 / 1_048_576.0 / secs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes() {
        assert_eq!(format_mb(1_048_576), "1.0 MB");
        assert_eq!(format_mb(0), "0.0 MB");
    }
}
