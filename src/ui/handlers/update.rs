// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{debug, info, warn};
use slint::ComponentHandle;
use crate::{AppWindow, AppState, AppInfo, UpdateStage};
use crate::utils::version::effective_channel;

/// Safely update the UI from a background task.
fn set_ui<F>(ah: &slint::Weak<AppWindow>, f: F)
where
    F: FnOnce(&AppWindow) + Send + 'static,
{
    let ah = ah.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = ah.upgrade() {
            f(&app);
        }
    });
}

pub fn setup(app: &AppWindow, app_handle: slint::Weak<AppWindow>, app_state: Arc<Mutex<AppState>>) {
    let ah = app_handle.clone();
    let state_manual = app_state.clone();

    app.on_check_update(move || {
        info!("Manual check update triggered from UI");
        let ah = ah.clone();
        let state_manual = state_manual.clone();

        let current_v = env!("CARGO_PKG_VERSION").to_string();

        tokio::spawn(async move {
            info!("Starting manual check for version: {}", current_v);

            // Manual checks also use the currently effective channel
            let channel = {
                let state = state_manual.lock().await;
                let settings = state.config_manager.get_settings();
                effective_channel(
                    settings.update_channel_stable,
                    settings.update_channel_beta,
                )
            };

            let _ = slint::invoke_from_event_loop({
                let ah = ah.clone();
                move || {
                    if let Some(app) = ah.upgrade() {
                        app.global::<AppInfo>().set_checking_update(true);
                    }
                }
            });

            match crate::app::updater::check_update(&current_v, channel).await {
                Ok(result) => {
                    // Verify channel consistency before writing back: discard the old channel's result after switching
                    let channel_changed = {
                        let state = state_manual.lock().await;
                        let settings = state.config_manager.get_settings();
                        effective_channel(
                            settings.update_channel_stable,
                            settings.update_channel_beta,
                        ) != channel
                    };
                    if channel_changed {
                        debug!("Manual check: channel changed while checking, discarding result");
                        let _ = slint::invoke_from_event_loop({
                            let ah = ah.clone();
                            move || {
                                if let Some(app) = ah.upgrade() {
                                    app.global::<AppInfo>().set_checking_update(false);
                                }
                            }
                        });
                        return;
                    }

                    let has_update = result.has_update;
                    let latest_version = result.latest_version.clone();
                    let release_date = result.release_date.clone();
                    let installer_template = result.installer_template.clone();
                    let download_url = result.download_url.clone();

                    let _ = slint::invoke_from_event_loop({
                        let ah = ah.clone();
                        move || {
                            if let Some(app) = ah.upgrade() {
                                info!("Update check result: has_update={}", has_update);
                                app.global::<AppInfo>().set_checking_update(false);
                                app.global::<AppInfo>().set_has_update(has_update);
                                app.global::<AppInfo>().set_update_resolved_url("".into());
                                app.global::<AppInfo>().set_update_download_url("".into());

                                if has_update {
                                    app.global::<AppInfo>().set_latest_version(latest_version.clone().into());
                                    app.global::<AppInfo>().set_latest_release_date(release_date.clone().into());
                                    app.global::<AppInfo>().set_update_installer_template(installer_template.into());
                                    app.global::<AppInfo>().set_update_download_url(download_url.into());
                                    app.set_show_update_dialog(true);
                                } else {
                                    app.global::<AppInfo>().set_update_installer_template("".into());
                                    app.set_current_message(crate::i18n::tr("dialog.update_latest", &[latest_version.clone(), release_date.clone()]).into());
                                    app.set_show_message_dialog(true);
                                }
                            }
                        }
                    });
                }
                Err(e) => {
                    warn!("Manual check update failed: {}", e);
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = ah.upgrade() {
                            app.global::<AppInfo>().set_checking_update(false);

                            let message = if e == "RequestTimeOut" {
                                crate::i18n::t("dialog.update_timeout")
                            } else {
                                crate::i18n::tr("dialog.update_failed", &[e])
                            };

                            app.set_current_message(message.into());
                            app.set_show_message_dialog(true);
                        }
                    });
                }
            }
        });
    });

    let busy = Arc::new(AtomicBool::new(false));
    let cancel = Arc::new(AtomicBool::new(false));

    // Download, verify and launch the installer.
    let ah_dl = app_handle.clone();
    let busy_dl = busy.clone();
    let cancel_dl = cancel.clone();
    app.on_download_update(move || {
        if busy_dl.swap(true, Ordering::SeqCst) {
            return;
        }
        cancel_dl.store(false, Ordering::SeqCst);

        let Some(app) = ah_dl.upgrade() else {
            busy_dl.store(false, Ordering::SeqCst);
            return;
        };

        // Portable builds fall back to the download page.
        if !app.global::<AppInfo>().get_is_packaged_install() {
            let _ = open::that(app.global::<AppInfo>().get_release_url().to_string());
            busy_dl.store(false, Ordering::SeqCst);
            return;
        }

        let version = app.global::<AppInfo>().get_latest_version().to_string();

        // Reuse the resolved URL on retry; resolve only on first click.
        let mut url = app.global::<AppInfo>().get_update_resolved_url().to_string();
        if url.is_empty() {
            let template = app.global::<AppInfo>().get_update_installer_template().to_string();
            let arch = match crate::utils::machine::os_arch() {
                crate::utils::machine::Arch::Unknown => crate::utils::machine::current_arch(),
                a => a,
            };
            match crate::app::updater::resolve_installer_url(&template, &version, arch.as_str()) {
                Ok(u) => {
                    url = u.clone();
                    app.global::<AppInfo>().set_update_resolved_url(u.into());
                    app.global::<AppInfo>().set_update_file_name(
                        format!(
                            "WSLDashboard.{}.Setup.{}.exe",
                            version.trim_start_matches('v'),
                            arch.as_str()
                        )
                        .into(),
                    );
                }
                Err(e) => {
                    warn!("update: resolve installer url failed: {}", e);
                    let _ = open::that(app.global::<AppInfo>().get_release_url().to_string());
                    busy_dl.store(false, Ordering::SeqCst);
                    return;
                }
            }
        }

        // Switch to the download dialog.
        {
            let info = app.global::<AppInfo>();
            info.set_show_update_download_dialog(true);
            info.set_update_stage(UpdateStage::Downloading);
            info.set_update_progress(0);
            info.set_update_size_text("".into());
            info.set_update_speed_text("".into());
            info.set_update_error_text("".into());
        }

        let (tx, mut rx) = tokio::sync::mpsc::channel::<crate::app::update_installer::UpdateProgress>(16);
        let ah_rx = ah_dl.clone();
        tokio::spawn(async move {
            while let Some(p) = rx.recv().await {
                set_ui(&ah_rx, move |app| {
                    let info = app.global::<AppInfo>();
                    info.set_update_progress(p.percent as i32);
                    info.set_update_size_text(p.size_text.into());
                    info.set_update_speed_text(p.speed_text.into());
                });
            }
        });

        let ah_task = ah_dl.clone();
        let busy_task = busy_dl.clone();
        let cancel_task = cancel_dl.clone();
        let arch_str = match crate::utils::machine::os_arch() {
            crate::utils::machine::Arch::Unknown => crate::utils::machine::current_arch(),
            a => a,
        }
        .as_str()
        .to_string();

        tokio::spawn(async move {
            let result = crate::app::update_installer::download_installer(
                &url,
                &version,
                &arch_str,
                cancel_task.as_ref(),
                move |p| {
                    let _ = tx.try_send(p);
                },
            )
            .await;

            match result {
                Ok(outcome) => {
                    // Merge 100% and the Verifying stage into a single UI update.
                    set_ui(&ah_task, |app| {
                        let info = app.global::<AppInfo>();
                        info.set_update_progress(100);
                        info.set_update_stage(UpdateStage::Verifying);
                    });

                    if let Err(e) = crate::app::update_installer::validate_installer(
                        &outcome.path,
                        outcome.bytes,
                    )
                    .await
                    {
                        set_ui(&ah_task, move |app| {
                            let info = app.global::<AppInfo>();
                            info.set_update_stage(UpdateStage::Failed);
                            info.set_update_error_text(
                                crate::i18n::tr("dialog.update_verify_failed", &[e]).into(),
                            );
                        });
                        busy_task.store(false, Ordering::SeqCst);
                        return;
                    }

                    // Switch to Installing before waiting on UAC.
                    set_ui(&ah_task, |app| {
                        app.global::<AppInfo>().set_update_stage(UpdateStage::Installing);
                    });

                    let launch = tokio::task::spawn_blocking(move || {
                        crate::app::update_installer::launch_silent_install(&outcome.path)
                    })
                    .await;

                    if let Err(e) = launch.map_err(|e| e.to_string()).and_then(|r| r) {
                        let text = if e.contains("UAC elevation failed") {
                            crate::i18n::t("dialog.update_uac_cancelled")
                        } else {
                            crate::i18n::tr("dialog.update_launch_failed", &[e])
                        };
                        set_ui(&ah_task, move |app| {
                            let info = app.global::<AppInfo>();
                            info.set_update_stage(UpdateStage::Failed);
                            info.set_update_error_text(text.into());
                        });
                    }
                }
                Err(e) if e == "cancelled" => {
                    // Cancel: close the dialog and return to Idle.
                    set_ui(&ah_task, |app| {
                        let info = app.global::<AppInfo>();
                        info.set_show_update_download_dialog(false);
                        info.set_update_stage(UpdateStage::Downloading);
                        info.set_update_progress(0);
                        info.set_update_size_text("".into());
                        info.set_update_speed_text("".into());
                    });
                }
                Err(e) => {
                    set_ui(&ah_task, move |app| {
                        let info = app.global::<AppInfo>();
                        info.set_update_stage(UpdateStage::Failed);
                        info.set_update_error_text(
                            crate::i18n::tr("dialog.update_download_failed", &[e]).into(),
                        );
                    });
                }
            }
            busy_task.store(false, Ordering::SeqCst);
        });
    });

    // Cancel only takes effect while downloading.
    let ah_cancel = app_handle.clone();
    let cancel_cb = cancel.clone();
    app.on_cancel_update_download(move || {
        if let Some(app) = ah_cancel.upgrade() {
            if app.global::<AppInfo>().get_update_stage() == UpdateStage::Downloading {
                cancel_cb.store(true, Ordering::SeqCst);
            }
        }
    });

    // Retry reuses update_resolved_url.
    let ah_retry = app_handle.clone();
    app.on_retry_update_download(move || {
        if let Some(app) = ah_retry.upgrade() {
            let info = app.global::<AppInfo>();
            info.set_update_stage(UpdateStage::Downloading);
            info.set_update_progress(0);
            info.set_update_size_text("".into());
            info.set_update_speed_text("".into());
            info.set_update_error_text("".into());
            app.invoke_download_update();
        }
    });

    // Open the download page from the update check dialog.
    let ah_release = app_handle.clone();
    app.on_open_update_release_page(move || {
        if let Some(app) = ah_release.upgrade() {
            let info = app.global::<AppInfo>();
            let server_url = info.get_update_download_url().to_string();
            let url = if server_url.starts_with("https://") || server_url.starts_with("http://") {
                server_url
            } else {
                info.get_download_url().to_string()
            };
            let _ = open::that(url);
        }
    });

    let ah_close = app_handle.clone();
    app.on_close_expire_dialog(move || {
        if let Some(app) = ah_close.upgrade() {
            app.set_show_expire_dialog(false);
        }
    });
}
