// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::{info, error};
use slint::ComponentHandle;
use crate::{AppWindow, AppState, AppInfo, Theme, AppI18n, i18n};
use crate::utils::version::{effective_channel, UpdateChannel};

pub fn setup(app: &AppWindow, app_handle: slint::Weak<AppWindow>, app_state: Arc<Mutex<AppState>>) {
    let ah = app_handle.clone();
    let as_ptr = app_state.clone();
    app.on_save_general_settings(move || {
        let ah = ah.clone();
        let as_ptr = as_ptr.clone();
        let _ = slint::spawn_local(async move {
            if let Some(app) = ah.upgrade() {
                let ui_language = app.get_ui_language().to_string();
                let tray_autostart = app.get_tray_autostart();
                let tray_start_minimized = app.get_tray_start_minimized();
                let tray_close_to_tray = app.get_tray_close_to_tray();

                // Update channel: read/write the channel preference matching the current build type
                let selected_channel_index = app.get_selected_update_channel_index();
                let channel = if selected_channel_index == 1 {
                    UpdateChannel::Beta
                } else {
                    UpdateChannel::Stable
                };
                let frequency_index = app.get_selected_update_frequency_index();
                let check_update = if channel == UpdateChannel::Beta {
                    // Keep the existing check-update from config; restore it when switching back to Stable
                    app.get_check_update_interval() as u8
                } else {
                    match frequency_index {
                        0 => 1,
                        2 => 15,
                        3 => 30,
                        _ => 7,
                    }
                };

                let mut state = as_ptr.lock().await;

                // Previous state before saving, used to detect channel changes and roll back on failure
                let old_settings = state.config_manager.get_settings().clone();
                let old_channel = effective_channel(
                    old_settings.update_channel_stable,
                    old_settings.update_channel_beta,
                );
                let channel_changed = old_channel != channel;
                let old_channel_index = if old_channel == UpdateChannel::Beta { 1 } else { 0 };
                let old_frequency_index = match old_settings.check_update {
                    1 => 0,
                    15 => 2,
                    30 => 3,
                    _ => 1,
                };

                // Apply Dashboard autostart setting to Windows
                if let Err(e) = crate::app::autostart::set_dashboard_autostart(tray_autostart, tray_start_minimized).await {
                    error!("Failed to apply dashboard autostart: {}", e);
                }

                // Update tray settings in config
                let tray_settings = crate::config::TraySettings {
                    autostart: tray_autostart,
                    start_minimized: tray_start_minimized,
                    close_to_tray: tray_close_to_tray,
                };
                if let Err(e) = state.config_manager.update_tray_settings(tray_settings) {
                    error!("Failed to save tray settings: {}", e);
                }

                // Update i18n
                let system_lang = state.config_manager.get_config().system.system_language.clone();
                let old_lang = state.config_manager.get_settings().ui_language.clone();
                let lang_to_load = if ui_language == "auto" {
                    &system_lang
                } else {
                    &ui_language
                };
                i18n::load_resources(lang_to_load);
                app.global::<AppI18n>().set_is_rtl(i18n::is_rtl(lang_to_load));
                app.global::<AppI18n>().set_locale_code(i18n::current_lang().into());
                app.global::<AppI18n>().set_version(app.global::<AppI18n>().get_version() + 1);
                // Rebuild language options after language change
                crate::app::runner::build_language_options(&app);
                crate::ui::data::refresh_localized_strings(&app);
                
                crate::app::fonts::apply_ui_font(&app, &ui_language, &system_lang);

                if old_lang != ui_language {
                    info!("Language changed from '{}' to '{}', triggering system tray re-initialization...", old_lang, ui_language);
                    let ah_tray = ah.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = ah_tray.upgrade() {
                            app.invoke_reinit_tray();
                        }
                    });
                }

                let mut settings = state.config_manager.get_settings().clone();
                settings.ui_language = ui_language;
                settings.check_update = check_update;
                // Only write the channel preference for the current build type; the other build's preference stays unchanged
                if crate::utils::version::is_prerelease_build() {
                    settings.update_channel_beta = channel == UpdateChannel::Beta;
                } else {
                    settings.update_channel_stable = channel == UpdateChannel::Stable;
                }
                if channel_changed {
                    // Ensure the next tick / startup is not blocked by the old interval
                    settings.check_time = "0".to_string();
                }

                match state.config_manager.update_settings(settings) {
                    Ok(_) => {
                        drop(state);

                        // Channel switched: clear the update caches of both channels
                        if channel_changed {
                            crate::api::common::clear_latest_version_cache();
                            info!(
                                "Update channel changed to '{}', caches cleared",
                                channel.as_str()
                            );
                        }

                        let ah_ui = ah.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = ah_ui.upgrade() {
                                app.set_check_update_interval(check_update as i32);
                                if channel_changed {
                                    // Clear the old channel's update result to avoid still showing/downloading the old channel's version
                                    let info_ui = app.global::<AppInfo>();
                                    info_ui.set_has_update(false);
                                    info_ui.set_latest_version("".into());
                                    info_ui.set_latest_release_date("".into());
                                    info_ui.set_update_installer_template("".into());
                                    info_ui.set_update_resolved_url("".into());
                                    info_ui.set_update_download_url("".into());
                                }
                                app.set_current_message(i18n::t("settings.saved_success").into());
                                app.set_show_message_dialog(true);
                            }
                        });

                        // Check once immediately on the new channel when the window is visible (automatic check semantics)
                        if channel_changed {
                            spawn_immediate_update_check(ah.clone(), as_ptr.clone());
                        }
                    }
                    Err(e) => {
                        let error_msg = i18n::tr("settings.saved_failed", &[e.to_string()]);
                        drop(state);
                        error!("{}", error_msg);
                        let ah_ui = ah.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = ah_ui.upgrade() {
                                // Save failed: roll back the selected channel and frequency
                                app.set_selected_update_channel_index(old_channel_index);
                                app.set_selected_update_frequency_index(old_frequency_index);
                                app.set_current_message(error_msg.into());
                                app.set_show_message_dialog(true);
                            }
                        });
                    }
                }
            }
        });
    });

    let ah = app_handle.clone();
    let as_ptr = app_state.clone();
    app.on_save_advanced_settings(move || {
        let ah = ah.clone();
        let as_ptr = as_ptr.clone();
        let _ = slint::spawn_local(async move {
            if let Some(app) = ah.upgrade() {
                let distro_location = app.get_distro_location().to_string();
                let backup_location = app.get_backup_location().to_string();
                let logs_location = app.get_logs_location().to_string();
                let auto_shutdown = app.get_auto_shutdown();
                let log_level = app.get_log_level() as u8;
                let log_days = app.get_log_days() as u8;
                let sparse_vhd = app.get_sparse_vhd();
                let mount_auto_probe = app.get_mount_auto_probe();
                
                // Write sparseVhd directly to ~/.wslconfig
                if let Err(e) = crate::utils::wsl_config::set_sparse_vhd(sparse_vhd) {
                    error!("Failed to set sparseVhd in ~/.wslconfig: {}", e);
                } else {
                    info!("Successfully updated sparseVhd to {} in ~/.wslconfig", sparse_vhd);
                }

                let mut state = as_ptr.lock().await;

                // Update logging system if changed
                let current_logs_location = state.config_manager.get_settings().logs_location.clone();
                if let Some(ls) = state.logging_system.as_mut() {
                    if current_logs_location != logs_location {
                        ls.update_path(&logs_location);
                    }
                    ls.update_level(log_level);
                }

                let mut settings = state.config_manager.get_settings().clone();
                settings.distro_location = distro_location;
                settings.backup_location = backup_location;
                settings.logs_location = logs_location;
                settings.auto_shutdown = auto_shutdown;
                settings.mount_auto_probe = mount_auto_probe;
                settings.log_level = log_level;
                settings.log_days = log_days;

                match state.config_manager.update_settings(settings) {
                    Ok(_) => {
                        drop(state);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = ah.upgrade() {
                                app.set_current_message(i18n::t("settings.saved_success").into());
                                app.set_show_message_dialog(true);
                            }
                        });
                    }
                    Err(e) => {
                        let error_msg = i18n::tr("settings.saved_failed", &[e.to_string()]);
                        drop(state);
                        error!("{}", error_msg);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = ah.upgrade() {
                                app.set_current_message(error_msg.into());
                                app.set_show_message_dialog(true);
                            }
                        });
                    }
                }
            }
        });
    });

    let ah = app_handle.clone();
    let as_ptr = app_state.clone();
    app.on_save_interface_settings(move || {
        let ah = ah.clone();
        let as_ptr = as_ptr.clone();
        let _ = slint::spawn_local(async move {
            if let Some(app) = ah.upgrade() {
                let sidebar_add = app.get_sidebar_add();
                let sidebar_toggle = app.get_sidebar_toggle();
                let sidebar_usb = app.get_sidebar_usb();
                let sidebar_network = app.get_sidebar_network();
                let sidebar_scheduler = app.get_sidebar_scheduler();
                let sidebar_mount = app.get_sidebar_mount();
                let sidebar_donate = app.get_sidebar_donate();
                let sidebar_about = app.get_sidebar_about();
                let colorful_icons = app.get_colorful_icons();
                let system_color = app.get_system_color();
                let mail_icon_always = app.get_mail_icon_always();
                let hide_pin_icon = app.get_hide_pin_icon();
                let show_drag = app.global::<crate::AppApi>().get_show_drag();

                let mut state = as_ptr.lock().await;

                // Sync to global theme for immediate effect
                app.global::<crate::Theme>().set_colorful_icons(colorful_icons);

                // Dynamic ThemeWatcher switching
                let old_system_color = state.config_manager.get_settings().system_color;
                if old_system_color != system_color {
                    if system_color {
                        match crate::utils::theme::ThemeWatcher::new(ah.clone()) {
                            Ok(watcher) => {
                                let theme = crate::utils::theme::ThemeWatcher::get_current_theme();
                                app.global::<crate::Theme>().set_dark_mode(theme == crate::utils::theme::Theme::Dark);
                                state.theme_watcher = Some(watcher);
                                info!("ThemeWatcher enabled via settings.");
                            }
                            Err(e) => {
                                error!("Failed to enable ThemeWatcher: {}", e);
                            }
                        }
                    } else {
                        state.theme_watcher = None;
                        info!("ThemeWatcher disabled via settings.");
                    }
                }

                let mut settings = state.config_manager.get_settings().clone();
                settings.colorful_icons = colorful_icons;
                settings.system_color = system_color;
                settings.mail = mail_icon_always;
                settings.hide_pin = hide_pin_icon;
                settings.show_drag = show_drag;
                let _ = state.config_manager.update_settings(settings);

                // If hiding pin icon while window is pinned, auto-unpin
                if hide_pin_icon && app.get_is_pinned() {
                    app.set_is_pinned(false);
                    crate::app::window::set_always_on_top(false);
                }

                let sidebar_config = crate::config::SidebarConfig {
                    add: sidebar_add,
                    toggle: sidebar_toggle,
                    usb: sidebar_usb,
                    network: sidebar_network,
                    scheduler: sidebar_scheduler,
                    mount: sidebar_mount,
                    donate: sidebar_donate,
                    about: sidebar_about,
                };

                match state.config_manager.update_sidebar_settings(sidebar_config) {
                    Ok(_) => {
                        drop(state);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = ah.upgrade() {
                                app.set_current_message(i18n::t("settings.saved_success").into());
                                app.set_show_message_dialog(true);
                            }
                        });
                    }
                    Err(e) => {
                        let error_msg = i18n::tr("settings.saved_failed", &[e.to_string()]);
                        drop(state);
                        error!("{}", error_msg);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(app) = ah.upgrade() {
                                app.set_current_message(error_msg.into());
                                app.set_show_message_dialog(true);
                            }
                        });
                    }
                }
            }
        });
    });

    let ah = app_handle.clone();
    app.on_select_distro_folder(move || {
        if let Some(path) = rfd::FileDialog::new()
            .set_title(i18n::t("settings.select_distro_dir"))
            .pick_folder()
        {
            if let Some(app) = ah.upgrade() {
                app.set_distro_location(path.display().to_string().into());
            }
        }
    });

    let ah = app_handle.clone();
    app.on_select_logs_folder(move || {
        if let Some(path) = rfd::FileDialog::new()
            .set_title(i18n::t("settings.select_log_dir"))
            .pick_folder()
        {
            if let Some(app) = ah.upgrade() {
                app.set_logs_location(path.display().to_string().into());
            }
        }
    });

    let ah = app_handle.clone();
    app.on_select_backup_folder(move || {
        if let Some(path) = rfd::FileDialog::new()
            .set_title(i18n::t("settings.select_backup_dir"))
            .pick_folder()
        {
            if let Some(app) = ah.upgrade() {
                app.set_backup_location(path.display().to_string().into());
            }
        }
    });

    let ah = app_handle.clone();
    let as_ptr = app_state.clone();
    app.on_toggle_theme(move || {
        let ah = ah.clone();
        let as_ptr = as_ptr.clone();
        let _ = slint::spawn_local(async move {
            if let Some(app) = ah.upgrade() {
                let dark_mode = app.global::<Theme>().get_dark_mode();
                let mut state = as_ptr.lock().await;
                let mut settings = state.config_manager.get_settings().clone();
                settings.dark_mode = dark_mode;
                if let Err(e) = state.config_manager.update_settings(settings) {
                    error!("Failed to save color mode: {}", e);
                } else {
                    info!("Color mode saved: {}", if dark_mode { "Dark" } else { "Light" });
                }
            }
        });
    });

    let ah = app_handle.clone();
    let as_ptr = app_state.clone();
    app.on_open_wsl_settings(move || {
        let ah = ah.clone();
        let as_ptr = as_ptr.clone();
        let _ = slint::spawn_local(async move {
            let state = as_ptr.lock().await;
            let executor = state.wsl_dashboard.executor().clone();
            drop(state);

            let show_upgrade_prompt = |app: slint::Weak<AppWindow>| {
                if let Some(app) = app.upgrade() {
                    app.set_current_message(i18n::t("settings.wsl2_required").into());
                    app.set_current_message_link(i18n::t("settings.update_wsl").into());
                    app.set_current_message_url(crate::app::WSL_GITHUB_RELEASES.into());
                    app.set_show_message_dialog(true);
                }
            };

            // 1. Check if it's the Store version (which supports WSL Settings)
            // If wsl --version fails, it's likely the Inbox version or an old version
            let version_check = executor.execute_command(&["--version"]).await;
            if !version_check.success {
                show_upgrade_prompt(ah);
                return;
            }

            // 2. Discover wslsettings.exe path
            let rel_path = "Program Files\\WSL\\wslsettings\\wslsettings.exe";
            let mut exe_path = std::path::PathBuf::from(format!("C:\\{}", rel_path));
            let mut found = exe_path.exists();

            if !found {
                // Try SystemDrive if not C:
                if let Ok(system_drive) = std::env::var("SystemDrive") {
                    if system_drive.to_uppercase() != "C:" {
                        let alt_path = std::path::PathBuf::from(format!("{}\\{}", system_drive, rel_path));
                        if alt_path.exists() {
                            exe_path = alt_path;
                            found = true;
                        }
                    }
                }
            }

            if !found {
                // Exhaustive search on other drive letters
                for drive in b'C'..=b'Z' {
                    let drive_str = format!("{}:", drive as char);
                    let alt_path = std::path::PathBuf::from(format!("{}\\{}", drive_str, rel_path));
                    if alt_path.exists() {
                        exe_path = alt_path;
                        found = true;
                        break;
                    }
                }
            }

            if found {
                let mut cmd = std::process::Command::new(exe_path);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x08000000;
                    cmd.creation_flags(CREATE_NO_WINDOW);
                }
                let _ = cmd.spawn().map_err(|e| {
                    error!("Failed to launch WSL settings: {}", e);
                });
            } else {
                // If wslsettings.exe is not found even on multiple drives,
                // it's almost certainly because the WSL version is < 2.3.0
                show_upgrade_prompt(ah);
            }
        });
    });
    

    let as_ptr = app_state.clone();
    app.on_confirm_stop_wsl(move || {
        let as_ptr = as_ptr.clone();
        let ah = app_handle.clone();
        tokio::spawn(async move {
            let executor = {
                let state = as_ptr.lock().await;
                state.wsl_dashboard.executor().clone()
            };
            
            // Execute wsl --shutdown
            let result = executor.execute_command(&["--shutdown"]).await;
            
            if !result.success {
                error!("Failed to shutdown WSL: {}", result.error.unwrap_or_default());
            } else {
                let check_result = executor.list_distros().await;
                let mut all_stopped = true;
                if check_result.success {
                    if let Some(distros) = check_result.data {
                        for d in distros {
                            if d.status != crate::wsl::models::WslStatus::Stopped {
                                all_stopped = false;
                                break;
                            }
                        }
                    }
                }
                if all_stopped {
                    let state = as_ptr.lock().await;
                    state.wsl_dashboard.mark_all_distros_stopped().await;
                }
                
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = ah.upgrade() {
                        if all_stopped {
                            app.set_current_message(i18n::t("dialog.stop_wsl_success").into());
                        } else {
                            app.set_current_message("wsl --shutdown executed, but not all distributions are stopped.".into());
                        }
                        app.set_show_message_dialog(true);
                    }
                });
            }
        });
    });
}

/// Immediate check after the channel switch is saved successfully (automatic check semantics).
///
/// - If a check is already in flight, wait up to ~60 seconds before starting to avoid concurrent dialogs;
/// - Skip when the main window is hidden; leave it to the next 5-minute tick;
/// - On success write `check-time`; show the dialog directly if an update exists (user-initiated, not suppressed by DND);
///   stay silent when there is no update; on failure only log and do not write `check-time`;
/// - Verify the effective channel before writing back; discard the result if it has been switched again.
fn spawn_immediate_update_check(ah: slint::Weak<AppWindow>, app_state: Arc<Mutex<AppState>>) {
    tokio::spawn(async move {
        // Wait for the in-flight check to finish
        for _ in 0..120 {
            let busy = match ah.upgrade() {
                Some(app) => app.global::<AppInfo>().get_checking_update(),
                None => return,
            };
            if !busy {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }

        // Do not check immediately when the main window is hidden
        if !crate::app::tasks::is_window_visible_now(&ah).await {
            info!("Update channel changed but window hidden, skipping immediate check");
            return;
        }

        let channel = {
            let state = app_state.lock().await;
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

        let current_v = env!("CARGO_PKG_VERSION");
        match crate::app::updater::check_update(current_v, channel).await {
            Ok(result) => {
                // Verify channel consistency before writing back
                let channel_changed = {
                    let state = app_state.lock().await;
                    let settings = state.config_manager.get_settings();
                    effective_channel(
                        settings.update_channel_stable,
                        settings.update_channel_beta,
                    ) != channel
                };
                if channel_changed {
                    tracing::debug!(
                        "Immediate update check: channel changed while checking, discarding result"
                    );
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

                let ah_ui = ah.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = ah_ui.upgrade() {
                        let info_ui = app.global::<AppInfo>();
                        info_ui.set_checking_update(false);
                        info_ui.set_has_update(has_update);
                        info_ui.set_update_resolved_url("".into());
                        info_ui.set_update_download_url("".into());
                        if has_update {
                            info_ui.set_latest_version(latest_version.into());
                            info_ui.set_latest_release_date(release_date.into());
                            info_ui.set_update_installer_template(installer_template.into());
                            info_ui.set_update_download_url(download_url.into());
                            // The user switched the channel manually, so DND suppression does not apply
                            app.set_show_update_dialog(true);
                        } else {
                            info_ui.set_update_installer_template("".into());
                        }
                    }
                });

                // Write check-time on success
                {
                    let mut state = app_state.lock().await;
                    if let Err(e) = state.config_manager.update_check_time() {
                        tracing::warn!(
                            "Failed to persist check-time after immediate check: {}",
                            e
                        );
                    }
                }
            }
            Err(e) => {
                tracing::warn!("Immediate update check failed: {}", e);
                let _ = slint::invoke_from_event_loop({
                    let ah = ah.clone();
                    move || {
                        if let Some(app) = ah.upgrade() {
                            app.global::<AppInfo>().set_checking_update(false);
                        }
                    }
                });
            }
        }
    });
}
