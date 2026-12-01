// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use tokio::sync::Mutex;
use crate::{AppState, AppWindow};
use crate::network;
use super::utils::show_toast;

pub fn setup(app: &AppWindow, app_handle: slint::Weak<AppWindow>, _app_state: Arc<Mutex<AppState>>) {
    let ah_check = app_handle.clone();
    app.on_check_network_task_status(move || {
        let ah = ah_check.clone();
        let exists = network::scheduler::check_task_exists();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = ah.upgrade() {
                app.set_network_is_helper_installed(exists);
            }
        });
    });

    let ah_run = app_handle.clone();
    app.on_initialize_task_clicked(move || {
        let ah = ah_run.clone();
        tokio::spawn(async move {
            match network::scheduler::register_task_with_elevation() {
                Ok(_) => {
                    let ah_success = ah.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = ah_success.upgrade() {
                            app.set_network_is_helper_installed(true);
                        }
                    });
                    show_toast(ah, crate::i18n::t("network.task_scheduled"));
                },
                Err(e) => {
                    let msg = if e.contains("InvalidOperation") || e.contains("denied") {
                        crate::i18n::t("network.error_uac")
                    } else {
                        crate::i18n::tr("network.task_failed", &[e.to_string()])
                    };
                    show_toast(ah, msg);
                }
            }
        });
    });

    // Startup self-check found a stale scheduled task action path and asked the user.
    // Only now do we raise the UAC prompt and re-register the task.
    let ah_confirm = app_handle.clone();
    app.on_confirm_scheduler_repair(move || {
        let ah = ah_confirm.clone();
        if let Some(app) = ah.upgrade() {
            app.set_show_scheduler_repair_dialog(false);
        }
        tokio::spawn(async move {
            match network::scheduler::register_task_with_elevation() {
                Ok(_) => {
                    let ah_success = ah.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = ah_success.upgrade() {
                            app.set_network_is_helper_installed(true);
                        }
                    });
                    show_toast(ah, crate::i18n::t("dialog.scheduler_repair_success"));
                },
                Err(e) if is_uac_cancelled(&e) => {
                    show_toast(ah, crate::i18n::t("dialog.scheduler_repair_cancelled"));
                },
                Err(e) => {
                    show_toast(ah, crate::i18n::tr("dialog.scheduler_repair_failed", &[e]));
                }
            }
        });
    });

    let ah_cancel = app_handle;
    app.on_cancel_scheduler_repair(move || {
        if let Some(app) = ah_cancel.upgrade() {
            app.set_show_scheduler_repair_dialog(false);
        }
    });
}

// Detect a UAC prompt that the user dismissed, so it is reported as "cancelled"
// instead of a hard failure. ShellExecuteExW wraps ERROR_CANCELLED (1223/0x800704C7).
fn is_uac_cancelled(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    lower.contains("cancel") || lower.contains("1223") || lower.contains("0x800704c7")
}
