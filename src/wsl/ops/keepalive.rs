// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

//! Shared keep-alive entry used by both manual start and auto-start.
//!
//! Design notes:
//! - Always run as root (`-u root`) so the session does not depend on the
//!   distro's default user being initialized correctly.
//! - Distros without auto-start use a script-less keep-alive command, avoiding
//!   writes to `/etc` (read-only rootfs, etc.).
//! - Liveness is decided by `try_wait()` only; the final status confirmation is
//!   left to the dashboard's delayed refresh.

use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;
use tracing::{debug, info, warn};

use crate::app::WSL_INIT_SCRIPT;
use crate::config;
use crate::wsl::executor::WslCommandExecutor;
use crate::wsl::models::WslCommandResult;

/// Marker used to detect the current script template version.
const SCRIPT_MARKER: &str = "# WSL Dashboard init script v2";

/// Heredoc terminator; user hooks containing this token are rejected.
const HEREDOC_EOF: &str = "WSLDASH_EOF";

/// Script-less keep-alive. Uses a loop instead of `sleep infinity` so that
/// BusyBox-based distros (Alpine, etc.) work as well.
const DIRECT_CMD: &str = "while :; do sleep 3600; done";

/// Time to wait before checking whether `wsl.exe` exited immediately.
const EARLY_EXIT_CHECK: Duration = Duration::from_millis(700);

/// PIDs of keep-alive sessions started by this process (distro name -> pid).
static ACTIVE: Lazy<Mutex<HashMap<String, u32>>> = Lazy::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepaliveMode {
    /// Auto-start: run the user hook, then keep alive (script `start`).
    Start,
    /// Manual start on an auto-start-enabled distro (script `keepalive`).
    Keepalive,
    /// Script-less keep-alive (no `/etc` dependency).
    Direct,
}

/// Build the init script template.
pub fn script_template(user_hook: &str) -> String {
    let hook = user_hook.trim();
    let mut content = String::from("#! /bin/sh\n");
    content.push_str(SCRIPT_MARKER);
    content.push('\n');
    content.push_str("# mode: start = user hook + keep-alive; keepalive = keep-alive only\n\n");
    content.push_str("keepalive() {\n    while :; do sleep 3600; done\n}\n\n");
    content.push_str("case \"$1\" in\n  start)\n");
    if !hook.is_empty() {
        content.push_str(&format!("    ( {} ) > /dev/null 2>&1 &\n", hook));
    }
    content.push_str("    keepalive\n    ;;\n  keepalive|\"\")\n    keepalive\n    ;;\nesac\n");
    content
}

/// Always (re)write the init script. Used by the settings save flow.
pub async fn write_script(
    executor: &WslCommandExecutor,
    distro_name: &str,
    user_hook: &str,
) -> Result<(), String> {
    if user_hook.contains(HEREDOC_EOF) {
        return Err(format!(
            "startup script must not contain '{}'",
            HEREDOC_EOF
        ));
    }

    let content = script_template(user_hook);
    let setup_cmd = format!(
        "cat > {path} <<'{eof}'\n{content}{eof}\nchmod +x {path}",
        path = WSL_INIT_SCRIPT,
        content = content,
        eof = HEREDOC_EOF
    );

    let result = executor
        .execute_command_with_timeout(
            &["-d", distro_name, "-u", "root", "-e", "sh", "-c", &setup_cmd],
            Some(Duration::from_secs(20)),
        )
        .await;

    if result.success {
        debug!("Wrote init script for '{}'", distro_name);
        Ok(())
    } else {
        Err(result
            .error
            .unwrap_or_else(|| "failed to write init script".to_string()))
    }
}

/// Ensure the init script exists and uses the current template.
pub async fn ensure_script(
    executor: &WslCommandExecutor,
    distro_name: &str,
    user_hook: &str,
) -> Result<(), String> {
    let check_cmd = format!(
        "grep -q '{}' {} 2>/dev/null && echo v2 || echo v1",
        SCRIPT_MARKER, WSL_INIT_SCRIPT
    );
    let check = executor
        .execute_command_with_timeout(
            &["-d", distro_name, "-u", "root", "-e", "sh", "-c", &check_cmd],
            Some(Duration::from_secs(20)),
        )
        .await;

    if check.success && check.data.as_deref().map(str::trim) == Some("v2") {
        return Ok(());
    }

    write_script(executor, distro_name, user_hook).await
}

/// Spawn a `wsl.exe` keep-alive client. The returned child is only used for the
/// early-exit check; dropping it does not terminate the process.
pub fn spawn(distro_name: &str, mode: KeepaliveMode) -> Result<std::process::Child, String> {
    let mut cmd = std::process::Command::new("wsl.exe");
    cmd.args(["-d", distro_name, "-u", "root"]);
    match mode {
        KeepaliveMode::Start => {
            cmd.arg(WSL_INIT_SCRIPT).arg("start");
        }
        KeepaliveMode::Keepalive => {
            cmd.arg(WSL_INIT_SCRIPT).arg("keepalive");
        }
        KeepaliveMode::Direct => {
            cmd.args(["--", "/bin/sh", "-c", DIRECT_CMD]);
        }
    }
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::null());
    if let Ok(system_root) = std::env::var("SystemRoot") {
        cmd.current_dir(system_root);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn keep-alive for '{}': {}", distro_name, e))?;
    let pid = child.id();
    ACTIVE.lock().unwrap().insert(distro_name.to_string(), pid);
    info!(
        "Keep-alive spawned for '{}' (mode={:?}, pid={})",
        distro_name, mode, pid
    );
    Ok(child)
}

/// Manual start entry: double-track keep-alive with early-exit detection.
pub async fn start(
    executor: &WslCommandExecutor,
    distro_name: &str,
) -> WslCommandResult<String> {
    if is_active(distro_name) {
        info!("Keep-alive already active for '{}', skipping", distro_name);
        return WslCommandResult::success(
            format!("Keep-alive for '{}' is already active", distro_name),
            None,
        );
    }

    let instances_path = config::ConfigManager::get_instances_path();
    let container = config::instances::load_instances(&instances_path);
    let (auto_startup, startup_script) = container
        .instances
        .get(distro_name)
        .map(|c| (c.auto_startup, c.startup_script.clone()))
        .unwrap_or((false, String::new()));

    let first = if auto_startup {
        match ensure_script(executor, distro_name, &startup_script).await {
            Ok(()) => spawn(distro_name, KeepaliveMode::Keepalive),
            Err(e) => {
                warn!(
                    "Init script unavailable for '{}' ({}), falling back to direct keep-alive",
                    distro_name, e
                );
                spawn(distro_name, KeepaliveMode::Direct)
            }
        }
    } else {
        spawn(distro_name, KeepaliveMode::Direct)
    };

    let mut child = match first {
        Ok(child) => child,
        Err(e) => return WslCommandResult::error(String::new(), e),
    };

    tokio::time::sleep(EARLY_EXIT_CHECK).await;
    match child.try_wait() {
        Ok(None) => {
            // Still running; the delayed dashboard refresh confirms the status.
            drop(child);
            WslCommandResult::success(
                format!("Distro '{}' started with keep-alive", distro_name),
                None,
            )
        }
        Ok(Some(status)) => {
            warn!(
                "Keep-alive for '{}' exited immediately (code={:?}), retrying once",
                distro_name,
                status.code()
            );
            forget(distro_name);
            retry_once(distro_name).await
        }
        Err(e) => {
            forget(distro_name);
            WslCommandResult::error(
                String::new(),
                format!("failed to inspect keep-alive process: {}", e),
            )
        }
    }
}

async fn retry_once(distro_name: &str) -> WslCommandResult<String> {
    let mut retry = match spawn(distro_name, KeepaliveMode::Direct) {
        Ok(child) => child,
        Err(e) => return WslCommandResult::error(String::new(), e),
    };

    tokio::time::sleep(EARLY_EXIT_CHECK).await;
    match retry.try_wait() {
        Ok(None) => {
            drop(retry);
            WslCommandResult::success(
                format!("Distro '{}' started with keep-alive (retry)", distro_name),
                None,
            )
        }
        other => {
            forget(distro_name);
            let reason = match other {
                Ok(Some(status)) => format!("keep-alive exited with code {:?}", status.code()),
                Err(e) => format!("failed to inspect keep-alive process: {}", e),
                Ok(None) => unreachable!(),
            };
            WslCommandResult::error(String::new(), reason)
        }
    }
}

/// Auto-start entry used by the scheduler.
pub fn spawn_autostart(distro_name: &str) -> Result<(), String> {
    spawn(distro_name, KeepaliveMode::Start).map(|child| {
        drop(child);
    })
}

pub fn is_active(distro_name: &str) -> bool {
    ACTIVE.lock().unwrap().contains_key(distro_name)
}

pub fn forget(distro_name: &str) {
    ACTIVE.lock().unwrap().remove(distro_name);
}

pub fn clear_all() {
    ACTIVE.lock().unwrap().clear();
}

/// Drop tracked sessions that are no longer running, based on `wsl -l -v`.
pub fn retain_running(running: &[String]) {
    let mut active = ACTIVE.lock().unwrap();
    active.retain(|name, _| running.iter().any(|n| n == name));
}
