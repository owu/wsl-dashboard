// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only


use tracing::{info, warn, trace};







#[cfg(windows)]

pub fn get_startup_dir() -> Result<std::path::PathBuf, Box<dyn std::error::Error + Send + Sync>> {
    let path = dirs::data_dir()
        .ok_or("Could not find AppData directory")?
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("Startup");
    Ok(path)
}







// Sets the dashboard itself to start automatically on Windows logon using the registry (HKCU).
// If start_minimized is true, adds /silent parameter to the command line.
// Fallbacks to VBS in Startup folder if registry access is denied.
pub async fn set_dashboard_autostart(enable: bool, start_minimized: bool) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let exe_path = std::env::current_exe()?;
    let path_str = exe_path.to_str().ok_or("Invalid executable path")?;
    let run_subkey = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    let value_name = "WSLDashboard";

    if enable {
        let command = if start_minimized {
            format!("\"{}\" /silent", path_str)
        } else {
            format!("\"{}\"", path_str)
        };
        
        // 1. Check if it's already set to the same value to avoid redundant writes
        if let Some(current_val) = crate::utils::registry::read_reg_string_ext(windows::Win32::System::Registry::HKEY_CURRENT_USER, run_subkey, value_name) {
            if current_val == command {
                trace!("Dashboard autostart is already correctly set in registry, skipping write.");
                return Ok(());
            }
        }

        info!("Enabling dashboard autostart in registry: {}", command);
        // Try native registry first
        match crate::utils::registry::write_reg_string(windows::Win32::System::Registry::HKEY_CURRENT_USER, run_subkey, value_name, &command) {
            Ok(_) => {
                info!("Dashboard autostart set in registry.");
                Ok(())
            }
            Err(e) => {
                warn!("Registry autostart failed ({})", e);
                Err(e.into())
            }
        }
    } else {
        info!("Disabling dashboard autostart in registry...");
        // Delete registry value (no-op if not exists, errors are best-effort)
        let _ = crate::utils::registry::delete_reg_value(windows::Win32::System::Registry::HKEY_CURRENT_USER, run_subkey, value_name);

        info!("Dashboard autostart disabled.");
        Ok(())
    }
}




pub fn check_autostart_valid(start_minimized: bool) -> Result<bool, Box<dyn std::error::Error + Send + Sync>> {
    let exe_path = std::env::current_exe()?;
    let path_str = exe_path.to_str().ok_or("Invalid executable path")?;
    let run_subkey = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    let value_name = "WSLDashboard";

    let target_command = if start_minimized {
        format!("\"{}\" /silent", path_str)
    } else {
        format!("\"{}\"", path_str)
    };

    if let Some(current_val) = crate::utils::registry::read_reg_string_ext(windows::Win32::System::Registry::HKEY_CURRENT_USER, run_subkey, value_name) {
        Ok(current_val == target_command)
    } else {
        Ok(false)
    }
}

// Automatically repairs the registry autostart path if the software has been moved (portable mode).
// - If autostart is enabled, updates the registry with current path (and /silent if start_minimized)
// - If autostart is disabled, removes the registry entry if it exists
//
// The scheduled task action path is repaired separately by `spawn_task_path_repair`,
// which runs in the background after the main window is shown.
pub async fn repair_autostart_path(autostart_enabled: bool, start_minimized: bool) {
    // 1. Repair registry autostart
    if autostart_enabled {
        // Only log and update if something actually changed
        match check_autostart_valid(start_minimized) {
            Ok(true) => {
                // Path is valid, do nothing
            }
            _ => {
                info!("System check: Autostart is enabled but path is invalid or missing, updating...");
                if let Err(e) = set_dashboard_autostart(true, start_minimized).await {
                    warn!("Failed to repair autostart path: {}", e);
                }
            }
        }
    } else {
        // If autostart is disabled in config, ensure entries are removed
        info!("System check: Autostart is disabled, ensuring entry is removed...");
        let _ = set_dashboard_autostart(false, false).await;
    }
}

// Detects a stale scheduled task action path after startup and asks the user before
// repairing it. The check applies to every install form: a portable copy can re-point
// the shared task, so a packaged install must be able to take it back when launched again.
//
// Runs on a background thread once the main window is visible, so it never delays startup.
// The UAC prompt is only raised after the user confirms in the in-app dialog; /silent
// (logon/tray) starts never prompt at all and defer the repair to a manual launch.
pub fn spawn_task_path_repair(app_handle: slint::Weak<crate::AppWindow>, is_silent_mode: bool) {
    use crate::network::scheduler;

    let _ = std::thread::spawn(move || {
        // Let the window and its first frame settle before touching the task scheduler.
        std::thread::sleep(std::time::Duration::from_secs(2));

        // Single query: None means the task is missing or unreadable, never create it here.
        let Some(registered) = scheduler::get_task_registered_exe_path() else {
            trace!("Scheduled task not found or unreadable, nothing to repair.");
            return;
        };

        let current = match std::env::current_exe() {
            Ok(path) => path,
            Err(e) => {
                warn!("Failed to get current EXE path: {}", e);
                return;
            }
        };

        if scheduler::paths_equal(&registered, &current) {
            trace!("Scheduled task action is up-to-date, no repair needed.");
            return;
        }

        if is_silent_mode {
            warn!(
                "Scheduled task points to {} but this is a silent start; deferring repair to a manual launch.",
                registered.display()
            );
            return;
        }

        let old_path = registered.to_string_lossy().to_string();
        info!(
            "Scheduled task points to {}. Asking the user before re-registering it...",
            old_path
        );

        let shown = slint::invoke_from_event_loop(move || {
            if let Some(app) = app_handle.upgrade() {
                app.set_show_scheduler_repair_dialog(true);
            }
        });
        if shown.is_err() {
            warn!("Event loop is not running, unable to ask about the scheduled task repair.");
        }
    });
}
