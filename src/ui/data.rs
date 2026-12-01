// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::rc::Rc;
use tokio::sync::Mutex;
use tracing::{trace,debug, error};
use slint::{ModelRc, VecModel, Model, ComponentHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use chrono::Datelike;

// Import Slint UI components
use crate::{AppState, AppWindow, Distro, InstallableDistro, SettingsStrings, wsl};
use crate::i18n;
use once_cell::sync::Lazy;
use std::time::{Instant, Duration};

static LAST_WSL_REFRESH: Lazy<std::sync::Mutex<Option<Instant>>> = Lazy::new(|| std::sync::Mutex::new(None));
static LAST_USB_REFRESH: Lazy<std::sync::Mutex<Option<Instant>>> = Lazy::new(|| std::sync::Mutex::new(None));
static IS_BUSY: AtomicBool = AtomicBool::new(false);

pub fn set_busy(busy: bool) {
    IS_BUSY.store(busy, Ordering::SeqCst);
}

pub fn is_busy() -> bool {
    IS_BUSY.load(Ordering::SeqCst)
}

pub struct BusyGuard;

impl BusyGuard {
    pub fn new() -> Self {
        set_busy(true);
        Self
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        set_busy(false);
    }
}

pub fn should_refresh_wsl(reason: &str, is_visible: bool) -> bool {
    if is_busy() {
        trace!("WSL refresh skipped (reason: {}, app is busy)", reason);
        return false;
    }
    let mut last = LAST_WSL_REFRESH.lock().unwrap();
    if let Some(t) = *last {
        let elapsed = t.elapsed();
        // Allow manual trigger to bypass the 4s debounce
        if reason != "manual trigger" && elapsed < Duration::from_secs(4) {
            trace!("WSL refresh skipped (reason: {}, elapsed: {:?})", reason, elapsed);
            return false;
        }
    }

    // Manual triggers represent explicit user intent and should bypass visibility checks
    if !is_visible && reason != "manual trigger" {
        trace!("WSL refresh skipped (reason: {}, window hidden in tray)", reason);
        return false;
    }

    *last = Some(Instant::now());
    trace!("WSL refresh triggered (reason: {})", reason);
    true
}

pub fn should_refresh_usb(reason: &str, is_visible: bool) -> bool {
    if is_busy() {
        trace!("USB refresh skipped (reason: {}, app is busy)", reason);
        return false;
    }
    let mut last = LAST_USB_REFRESH.lock().unwrap();
    if let Some(t) = *last {
        let elapsed = t.elapsed();
        // Allow manual trigger to bypass the 4s debounce
        if reason != "manual trigger" && elapsed < Duration::from_secs(4) {
            trace!("USB refresh skipped (reason: {}, elapsed: {:?})", reason, elapsed);
            return false;
        }
    }

    // Manual triggers represent explicit user intent and should bypass visibility checks
    if !is_visible && reason != "manual trigger" {
        trace!("USB refresh skipped (reason: {}, window hidden in tray)", reason);
        return false;
    }

    *last = Some(Instant::now());
    trace!("USB refresh triggered (reason: {})", reason);
    true
}

pub fn refresh_localized_strings(app: &AppWindow) {
    // The minute count shown in the Beta channel frequency text comes from a backend constant; never hardcode it in the UI or language packs.
    let prerelease_minutes =
        crate::app::tasks::update_task::PRERELEASE_CHECK_INTERVAL_MINUTES.to_string();

    app.set_settings_strings(SettingsStrings {
        language: i18n::tr("settings.language", &[]).into(),
        auto_update: i18n::tr("settings.update_interval", &[]).into(),
        update_channel: i18n::tr("settings.update_channel", &[]).into(),
        update_channel_stable: i18n::tr("settings.update_channel_stable", &[]).into(),
        update_channel_beta: i18n::tr("settings.update_channel_beta", &[]).into(),
        update_channel_hint: i18n::tr("settings.update_channel_hint", &[]).into(),
        update_frequency_beta_option: i18n::tr(
            "settings.update_frequency_beta_option",
            &[prerelease_minutes.clone()],
        )
        .into(),
        log_level: i18n::tr("settings.log_level", &[]).into(),
        log_retention: i18n::tr("settings.log_retention_days", &[]).into(),
        log_path: i18n::tr("settings.log_path", &[]).into(),
        select_folder: i18n::tr("settings.select_folder", &[]).into(),
        install_dir: i18n::tr("settings.distro_dir", &[]).into(),
        backup_dir: i18n::tr("settings.backup_dir", &[]).into(),
        auto_close: i18n::tr("settings.auto_shutdown_msg", &[]).into(),
        system_color: i18n::tr("settings.system_color", &[]).into(),
        auto_start: i18n::tr("settings.tray_autostart", &[]).into(),
        minimize_tray: i18n::tr("settings.tray_start_minimized", &[]).into(),
        close_to_tray: i18n::tr("settings.tray_close_to_tray", &[]).into(),
        save: i18n::tr("settings.save", &[]).into(),
        wsl_settings: i18n::tr("settings.wsl_settings", &[]).into(),
        sidebar_features: i18n::tr("settings.sidebar_features", &[]).into(),
        tab_general: i18n::tr("settings.tab_general", &[]).into(),
        tab_advanced: i18n::tr("settings.tab_advanced", &[]).into(),
        tab_interface: i18n::tr("settings.tab_interface", &[]).into(),
        tab_shortcuts: i18n::tr("settings.tab_shortcuts", &[]).into(),
        sparse_vhd: i18n::tr("settings.sparse_vhd", &[]).into(),
        sparse_vhd_desc: i18n::tr("settings.sparse_vhd_desc", &[]).into(),
        mount_auto_probe: i18n::tr("settings.mount_auto_probe", &[]).into(),
        mount_auto_probe_desc: i18n::tr("settings.mount_auto_probe_desc", &[]).into(),
        colorful_icons: i18n::tr("settings.colorful_icons", &[]).into(),
        mail_icon_always: i18n::tr("settings.mail_icon_always", &[]).into(),
        hide_pin_icon: i18n::tr("settings.hide_pin_icon", &[]).into(),
        show_drag_icon: i18n::tr("settings.show_drag_icon", &[]).into(),
        stop_wsl: i18n::tr("settings.stop_wsl", &[]).into(),
    });

    // Update channel and frequency option models (rebuilt on language refresh)
    let channel_options: Vec<slint::SharedString> = vec![
        i18n::tr("settings.update_channel_stable", &[]).into(),
        i18n::tr("settings.update_channel_beta", &[]).into(),
    ];
    app.set_channel_options(ModelRc::from(Rc::new(VecModel::from(channel_options))));

    let stable_frequency_options: Vec<slint::SharedString> = vec![
        i18n::tr("settings.update_options.daily", &[]).into(),
        i18n::tr("settings.update_options.weekly", &[]).into(),
        i18n::tr("settings.update_options.biweekly", &[]).into(),
        i18n::tr("settings.update_options.monthly", &[]).into(),
    ];
    app.set_update_frequency_stable_options(ModelRc::from(Rc::new(VecModel::from(
        stable_frequency_options,
    ))));

    let beta_frequency_options: Vec<slint::SharedString> = vec![i18n::tr(
        "settings.update_frequency_beta_option",
        &[prerelease_minutes.clone()],
    )
    .into()];
    app.set_update_frequency_beta_options(ModelRc::from(Rc::new(VecModel::from(
        beta_frequency_options,
    ))));

    app.set_about_strings(crate::AboutStrings {
        title: i18n::tr("about.title", &[]).into(),
        description: i18n::tr("about.description", &[]).into(),
        version: i18n::tr("about.version", &[]).into(),
        updates: i18n::tr("about.updates", &[]).into(),
        check_update: i18n::tr("about.check_update", &[]).into(),
        website: i18n::tr("about.website", &[]).into(),
        repository: i18n::tr("about.repository", &[]).into(),
        group: i18n::tr("about.group", &[]).into(),
        issues: i18n::tr("about.issues", &[]).into(),
        star: i18n::tr("about.star", &[]).into(),
        love: i18n::tr("about.love", &[]).into(),
        github: "".into(), // Not used in UI currently
        license: i18n::tr("about.license", &[]).into(),
        copyright: {
            let current_year = chrono::Local::now().year();
            let year_str = if current_year <= 2026 {
                "2026".to_string()
            } else {
                format!("2026-{}", current_year)
            };
            i18n::tr("about.copyright", &[year_str]).into()
        },
        privacy_policy: i18n::tr("about.privacy_policy", &[]).into(),
        terms_of_service: i18n::tr("about.terms_of_service", &[]).into(),
    });

    app.set_donate_strings(crate::DonateStrings {
        donate_link_label: i18n::tr("donate.donate_link_label", &[]).into(),
        payment_methods_title: i18n::tr("donate.payment_methods_title", &[]).into(),
        donation_note: i18n::tr("donate.donation_note", &[]).into(),
        donation_record: i18n::tr("donate.donation_record", &[]).into(),
        copied: i18n::tr("donate.copied", &[]).into(),
        copy_wallet: i18n::tr("donate.copy_wallet", &[]).into(),
        copy_email: i18n::tr("donate.copy_email", &[]).into(),
        scan_qr: i18n::tr("donate.scan_qr", &[]).into(),
        visit_link: i18n::tr("donate.visit_link", &[]).into(),
    });

    update_install_sources(app);

    // Rebuild mirror distro names from cache with new language translation.
    // The names are pre-formatted strings stored in Slint's model, so they won't
    // update automatically when the language changes — we must rebuild them here.
    if let Ok(cache) = MIRROR_LIST_CACHE.lock() {
        if !cache.is_empty() {
            let names: Vec<slint::SharedString> = cache.iter()
                .map(|d| {
                    let count_label = i18n::tr("add.mirror_count", &[d.sources.len().to_string()]);
                    format!("{} {} ({})", d.name, d.version, count_label).into()
                })
                .collect();
            let model = VecModel::from(names);
            app.set_mirror_distro_names(slint::ModelRc::from(Rc::new(model)));
        }
    }
}

pub fn update_install_sources(app: &AppWindow) {
    let sources = vec![
        i18n::tr("add.sources.rootfs", &[]),
        i18n::tr("add.sources.vhdx", &[]),
        i18n::tr("add.sources.store", &[]),
        i18n::tr("add.sources.mirrors", &[]),
    ];

    let shared_sources: Vec<slint::SharedString> = sources.into_iter().map(|s| s.into()).collect();
    let model = VecModel::from(shared_sources);
    app.set_install_sources(slint::ModelRc::from(Rc::new(model)));
}

// Generic helper to get localized text for use in Handlers
pub fn get_i18n_text(key: &str) -> String {
    i18n::tr(key, &[])
}

// Refresh all core data
pub async fn refresh_data(app_handle: slint::Weak<AppWindow>, app_state: Arc<Mutex<AppState>>) {
    debug!("refresh_data: Starting background data refresh");
    let ah = app_handle.clone();
    let as_ptr = app_state.clone();

    let _ = slint::invoke_from_event_loop({
        let ah = ah.clone();
        move || {
            if let Some(app) = ah.upgrade() {
                app.set_wsl_loading(true);
            }
        }
    });

    // 1. Show cached list immediately (warm start)
    refresh_distros_ui(ah, as_ptr).await;
    
    // 2. Trigger initial background refresh to get live WSL data
    // Mark as refreshed NOW to prevent periodic monitor from triggering immediately
    {
        let mut last_wsl = LAST_WSL_REFRESH.lock().unwrap();
        *last_wsl = Some(Instant::now());
        let mut last_usb = LAST_USB_REFRESH.lock().unwrap();
        *last_usb = Some(Instant::now());
    }

    let app_state_clone = app_state.clone();
    tokio::spawn(async move {
        let dashboard = {
            let state = app_state_clone.lock().await;
            state.wsl_dashboard.clone()
        };
        debug!("refresh_data: Triggering initial live WSL sync...");
        let _ = dashboard.refresh_distros().await;
    });
    
    debug!("refresh_data: Background data refresh scheduled");
}

// Static lock to ensure only one refresh runs at a time to prevent UI thread flooding
static IS_REFRESHING: AtomicBool = AtomicBool::new(false);

// Global static snapshot to prevent redundant refreshes across all threads
static LAST_REFRESH_SNAPSHOT: Lazy<std::sync::Mutex<Option<Vec<(String, String, String, bool, Option<&'static str>, bool, String)>>>> = Lazy::new(|| std::sync::Mutex::new(None));
static LAST_INSTALLABLE_SNAPSHOT: Lazy<std::sync::Mutex<Option<Vec<String>>>> = Lazy::new(|| std::sync::Mutex::new(None));

// Refresh UI list of installed distributions
pub async fn refresh_distros_ui(app_handle: slint::Weak<AppWindow>, app_state: Arc<Mutex<AppState>>) {
    // Basic debounce: if already refreshing, skip this request
    if IS_REFRESHING.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }

    // Ensure we reset the flag when done
    let _refresh_guard = scopeguard::guard((), |_| {
        IS_REFRESHING.store(false, Ordering::SeqCst);
    });

    // Acquire all needed data under a single lock
    let (distros, executor, is_manual_op) = {
        let lock_timeout = std::time::Duration::from_millis(1000);
        match tokio::time::timeout(lock_timeout, app_state.lock()).await {
            Ok(app_state_lock) => {
                let mut distros = app_state_lock.wsl_dashboard.get_distros().await;
                debug!("refresh_distros_ui: Found {} installed distributions", distros.len());
                // Sort by user-defined order from instances.toml
                let instances_path = crate::config::ConfigManager::get_instances_path();
                let container = crate::config::instances::load_instances(&instances_path);
                let order_map: std::collections::HashMap<String, usize> = container.last_distros
                    .iter()
                    .enumerate()
                    .map(|(i, d)| (d.name.clone(), i))
                    .collect();

                distros.sort_by(|a, b| {
                    let rank_a = order_map.get(&a.name).copied().unwrap_or(usize::MAX);
                    let rank_b = order_map.get(&b.name).copied().unwrap_or(usize::MAX);
                    rank_a.cmp(&rank_b)
                });
                (
                    distros,
                    app_state_lock.wsl_dashboard.executor().clone(),
                    app_state_lock.wsl_dashboard.is_manual_operation(),
                )
            }
            Err(_) => {
                error!("refresh_distros_ui: AppState lock timeout, skipping UI refresh");
                return;
            }
        }
    };

    // Quick check: has the actual data changed before we do heavy icon loading?
    let instances_path = crate::config::ConfigManager::get_instances_path();
    let container = crate::config::instances::load_instances(&instances_path);
    let current_snapshot: Vec<(String, String, String, bool, Option<&'static str>, bool, String)> = distros.iter().map(|d| {
        let auto_startup = container.instances.get(&d.name).map(|c| c.auto_startup).unwrap_or(false);
        let distro_notes = container.instances.get(&d.name).map(|c| c.distro_notes.clone()).unwrap_or_default();
        (
            d.name.clone(),
            format!("{:?}", d.status),
            format!("{:?}", d.version),
            d.is_default,
            crate::utils::icon_mapper::map_name_to_icon_key(&d.name),
            auto_startup,
            distro_notes,
        )
    }).collect();

    let data_changed = {
        let mut last = LAST_REFRESH_SNAPSHOT.lock().unwrap();
        if let Some(ref l) = *last {
            if l.len() != current_snapshot.len() || l.iter().zip(current_snapshot.iter()).any(|(a, b)| a != b) {
                *last = Some(current_snapshot);
                true
            } else {
                false
            }
        } else {
            *last = Some(current_snapshot);
            true
        }
    };

    if !data_changed {
        return;
    }

    // Sync last_distros cache in instances.toml (new distros appended, stale removed, status updated)
    sync_last_distros_cache(&distros);

    let mut intermediate_distros = Vec::new();
    if data_changed {
        debug!("refresh_distros_ui: Data changed, proceeding with icon loading (count: {})", distros.len());
        let mut needs_background_icon_check = Vec::new();

        for d in distros {
            let icon_key: Option<&'static str> = crate::utils::icon_mapper::map_name_to_icon_key(&d.name);
            
            if icon_key.is_none() && d.status == wsl::models::WslStatus::Running {
                 if !crate::utils::icon_mapper::is_distro_probed(&d.name) {
                    needs_background_icon_check.push(d.name.clone());
                 }
            }

            intermediate_distros.push((
                d.name.clone(),
                match d.status {
                    wsl::models::WslStatus::Running => "Running",
                    wsl::models::WslStatus::Stopped => "Stopped",
                },
                match d.version {
                    wsl::models::WslVersion::V1 => "1",
                    wsl::models::WslVersion::V2 => "2",
                },
                d.is_default,
                icon_key,
                crate::utils::icon_mapper::get_initial(&d.name),
                icon_key.and_then(crate::utils::icon_mapper::load_icon_data),
                container.instances.get(&d.name).map(|c| c.auto_startup).unwrap_or(false),
                container.instances.get(&d.name).map(|c| c.distro_notes.clone()).unwrap_or_default(),
            ));
        }

        // Trigger background icon check if needed
        if !needs_background_icon_check.is_empty() {
            let as_ptr = app_state.clone();
            let exec = executor.clone();
            tokio::spawn(async move {
                let mut found_any = false;
                for name in needs_background_icon_check {
                    if !crate::utils::icon_mapper::start_probing(name.clone()) {
                        continue; // Already probing or probed
                    }
                    
                    let result = exec.execute_command(&["-d", &name, "--exec", "cat", "/etc/os-release"]).await;
                    if result.success {
                        // Mark as probed so we don't retry constantly even if we don't find a match
                        crate::utils::icon_mapper::mark_distro_probed(name.clone());
                        
                        for line in result.output.lines() {
                            let line = line.trim();
                            if line.is_empty() { continue; }
                            if let Some(eq_pos) = line.find('=') {
                                let key = line[..eq_pos].trim().to_lowercase();
                                let value = line[eq_pos + 1..].trim().trim_matches('"').trim();
                                if !value.is_empty() {
                                    match key.as_str() {
                                        "id" | "id_like" | "name" | "pretty_name" => {
                                            if let Some(icon_key) = crate::utils::icon_mapper::map_name_to_icon_key(value) {
                                                crate::utils::icon_mapper::add_dynamic_mapping(name.clone(), icon_key);
                                                found_any = true;
                                                break;
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    } else {
                        // If failed, also mark as probed to avoid infinite retry loop if distro is temporarily broken
                        // or we could retry with backoff, but for now safe approach:
                         crate::utils::icon_mapper::mark_distro_probed(name.clone());
                    }
                }
                if found_any {
                    let state = as_ptr.lock().await;
                    state.wsl_dashboard.state_changed().notify_one();
                }
            });
        }
    }

    static IS_UI_UPDATING: AtomicBool = AtomicBool::new(false);
    if IS_UI_UPDATING.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return;
    }

    let _ = slint::invoke_from_event_loop(move || {
        let _update_guard = scopeguard::guard((), |_| {
            IS_UI_UPDATING.store(false, Ordering::SeqCst);
        });

        if let Some(app) = app_handle.upgrade() {
            if data_changed {
                let slint_distros: Vec<Distro> = intermediate_distros.into_iter().map(|(name, status, version, is_default, icon_key, initial, preloaded_icon, auto_startup, distro_notes)| {
                    let mut image = slint::Image::default();
                    let mut has_icon = false;
                    
                    if let Some(icon_data) = preloaded_icon {
                        let cache_key = icon_key.map(|s| s.to_string()).unwrap_or_else(|| name.clone());
                        if let Some(img) = crate::utils::icon_mapper::load_image_from_data(cache_key, icon_data) {
                            image = img;
                            has_icon = true;
                        }
                    }

                    Distro {
                        name: name.into(),
                        status: status.into(),
                        version: version.into(),
                        is_default,
                        icon: image,
                        has_icon,
                        initial: initial.into(),
                        distro_display_name: crate::utils::icon_mapper::get_display_name(icon_key).into(),
                        boot_run: auto_startup,
                        notes: distro_notes.into(),
                    }
                }).collect();

                // Try to update existing model in-place if possible to minimize Repeater churn
                let existing_model = app.get_distros();
                let needs_full_rebuild = existing_model.row_count() != slint_distros.len();
                
                let mut data_actually_changed = true;
                if !needs_full_rebuild {
                    data_actually_changed = false;
                    for (i, new_distro) in slint_distros.iter().enumerate() {
                        if let Some(old_distro) = existing_model.row_data(i) {
                            if old_distro.name != new_distro.name 
                                || old_distro.status != new_distro.status
                                || old_distro.is_default != new_distro.is_default 
                                || old_distro.has_icon != new_distro.has_icon
                                || old_distro.boot_run != new_distro.boot_run
                                || old_distro.notes != new_distro.notes {
                                data_actually_changed = true;
                                break;
                            }
                        } else {
                            data_actually_changed = true;
                            break;
                        }
                    }
                }
                
                if data_actually_changed {
                    let model = VecModel::from(slint_distros);
                    let model_rc = ModelRc::from(Rc::new(model));
                    app.set_distros(model_rc);
                }

                // Update WSL error state based on distro count
                let distro_count = app.get_distros().row_count();
                if distro_count == 0 {
                    app.set_distro_not_found("not_found".into());
                    app.set_wsl_loading(false);
                    super::handlers::wsl_guide::trigger_fetch_home_api(app_handle.clone());
                } else {
                    if app.get_distro_not_found().to_string() != "" {
                        app.set_distro_not_found("".into());
                        app.set_wsl_guide_url("".into());
                    }
                    app.set_wsl_loading(false);
                }
            }
            
            if !is_manual_op && !is_busy() && app.get_task_status_visible() {
                app.set_task_status_visible(false);
            }
        }
    });
}


fn get_distro_sort_rank(name: &str) -> usize {
    let lower = name.to_lowercase();
    if lower.contains("ubuntu") { return 1; }
    if lower.contains("debian") { return 2; }
    if lower.contains("kali") { return 3; }
    if lower.contains("arch") { return 4; }
    if lower.contains("fedora") { return 5; }
    if lower.contains("opensuse") { return 6; }
    if lower.contains("suse linux enterprise") || lower.contains("sles") { return 7; }
    if lower.contains("almalinux") { return 8; }
    if lower.contains("rocky") { return 9; }
    if lower.contains("oracle") { return 10; }
    if lower.contains("alpine") { return 11; }
    if lower.contains("openeuler") { return 12; }
    if lower.contains("mint") { return 13; }
    999
}

// Sync `last_distros` cache in `instances.toml` with live WSL data.
// - Stale (deleted) distros are removed — the registry set is authoritative.
// - New distros are appended to the end.
// - Running/stopped status and is_default are updated.
//
// Deletion is based on the registry (`HKCU\...\Lxss`, without going through the WSL service/VM):
// "zero distros" is only assumed and the list cleared when the registry set is empty;
// otherwise, even if the live list is empty (e.g. `wsl -l -v` times out due to a slow cold start),
// the cached order is kept to avoid accidentally wiping drag-and-drop ordering data.
fn sync_last_distros_cache(distros: &[crate::wsl::models::WslDistro]) {
    let path = crate::config::ConfigManager::get_instances_path();
    let mut container = crate::config::instances::load_instances(&path);

    let installed_names: std::collections::HashSet<String> =
        crate::utils::registry::get_wsl_distros_from_reg()
            .into_iter()
            .map(|d| d.name)
            .collect();

    // 1. Remove stale distros that no longer exist (based on the registry set)
    container.last_distros.retain(|d| installed_names.contains(&d.name));

    // 2. Append newly discovered distros (to the end)
    let existing_names: std::collections::HashSet<String> =
        container.last_distros.iter().map(|d| d.name.clone()).collect();
    for d in distros {
        if !existing_names.contains(&d.name) {
            container.last_distros.push(crate::config::models::CachedDistro {
                name: d.name.clone(),
                status: format!("{:?}", d.status),
                version: format!("{:?}", d.version),
                is_default: d.is_default,
            });
        }
    }

    // 3. Update running status and is_default
    for cached in container.last_distros.iter_mut() {
        if let Some(live) = distros.iter().find(|d| d.name == cached.name) {
            cached.status = format!("{:?}", live.status);
            cached.is_default = live.is_default;
        }
    }

    container.common.modify_time = chrono::Utc::now().timestamp_millis().to_string();
    if let Err(e) = crate::config::instances::save_instances_to_disk(&path, &container) {
        tracing::error!("Failed to sync last_distros cache: {}", e);
    }
}

// Save distro order after drag-and-drop reorder.
// Moves the element at `from_index` to `to_index` in `last_distros` array.
pub fn save_distro_order(from_index: usize, to_index: usize) {
    let path = crate::config::ConfigManager::get_instances_path();
    let mut container = crate::config::instances::load_instances(&path);

    let len = container.last_distros.len();
    if from_index >= len || to_index >= len || from_index == to_index {
        return;
    }

    let item = container.last_distros.remove(from_index);
    container.last_distros.insert(to_index, item);

    container.common.modify_time = chrono::Utc::now().timestamp_millis().to_string();
    if let Err(e) = crate::config::instances::save_instances_to_disk(&path, &container) {
        tracing::error!("Failed to save distro order: {}", e);
    }
}

// Refresh UI list of installable distributions
pub async fn refresh_installable_distros(app_handle: slint::Weak<AppWindow>, app_state: Arc<Mutex<AppState>>) {
    let ah = app_handle.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = ah.upgrade() {
            app.set_is_store_loading(true);
        }
    });

    let result = {
        let app_state = app_state.lock().await;
        app_state.wsl_dashboard.executor().list_available_distros().await
    };

    if result.success {
        let mut available = wsl::parser::parse_available_distros(&result.output);
        // Sort by predefined distribution order, then by name Z-A
        available.sort_by(|a, b| {
            let rank_a = get_distro_sort_rank(&a.1);
            let rank_b = get_distro_sort_rank(&b.1);
            if rank_a != rank_b {
                rank_a.cmp(&rank_b)
            } else {
                b.1.to_lowercase().cmp(&a.1.to_lowercase())
            }
        });
        
        let current_names: Vec<String> = available.iter().map(|(n, _)| n.clone()).collect();
        let unchanged = {
            let mut last = LAST_INSTALLABLE_SNAPSHOT.lock().unwrap();
            if let Some(ref l) = *last {
                if *l == current_names {
                    true
                } else {
                    *last = Some(current_names);
                    false
                }
            } else {
                *last = Some(current_names);
                false
            }
        };

        if unchanged {
            return;
        }

        let slint_installables: Vec<InstallableDistro> = available.iter().map(|(name, friendly)| {
            InstallableDistro {
                name: name.clone().into(),
                friendly_name: friendly.clone().into(),
            }
        }).collect();

        let friendly_names: Vec<slint::SharedString> = available.iter().map(|(_, friendly)| {
            friendly.clone().into()
        }).collect();

        let _ = slint::invoke_from_event_loop(move || {
            let model = VecModel::from(slint_installables);
            let model_rc = ModelRc::from(Rc::new(model));
            
            let names_model = VecModel::from(friendly_names);
            let names_rc = ModelRc::from(Rc::new(names_model));
            
            if let Some(app) = app_handle.upgrade() {
                app.set_installable_distros(model_rc);
                app.set_installable_distro_names(names_rc);
                app.set_is_store_loading(false);
                
                // If no selection, default to first item and sync UI fields
                if app.get_selected_install_distro().is_empty() && app.get_installable_distro_names().row_count() > 0 {
                    if let Some(first) = app.get_installable_distro_names().row_data(0) {
                        app.set_selected_install_distro(first.clone());
                        // Only trigger synchronization if selected source is Microsoft Store (2)
                        if app.get_selected_source_idx() == 2 {
                            app.invoke_distro_selected(first);
                        }
                    }
                }
            }
        });
    } else {
        let ah = app_handle.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = ah.upgrade() {
                app.set_is_store_loading(false);
            }
        });
    }
}

pub static MIRROR_LIST_CACHE: Lazy<std::sync::Mutex<Vec<crate::api::models::DistroInfo>>> = Lazy::new(|| std::sync::Mutex::new(Vec::new()));

pub async fn refresh_mirror_distros(app_handle: slint::Weak<AppWindow>, _app_state: Arc<Mutex<AppState>>) {
    let ah = app_handle.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = ah.upgrade() {
            app.set_is_mirror_loading(true);
            app.set_mirror_list_available(false);
            let empty_model = VecModel::from(Vec::<slint::SharedString>::new());
            app.set_mirror_distro_names(ModelRc::from(Rc::new(empty_model)));
            update_install_sources(&app);
        }
    });

    let (response, install_data_opt, err_msg) = tokio::task::spawn_blocking(move || {
        let install_data = crate::api::common::wslui_helper_install();
        if let Some(ref online_distros) = install_data.online_distros {
            let mirror_url = online_distros.url.clone();
            (crate::api::common::wslui_helper_mirrors(&mirror_url), Some(install_data), None)
        } else {
            (crate::api::models::MirrorListResponse::default(), None, Some("Failed to obtain mirror API information".to_string()))
        }
    }).await.unwrap_or_else(|_| (crate::api::models::MirrorListResponse::default(), None, Some("Background task failed".to_string())));
    
    if let Some(err) = err_msg {
        let ah = app_handle.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = ah.upgrade() {
                app.set_is_mirror_loading(false);
                app.set_mirror_list_available(false);
                app.set_install_status(err.into());
                app.set_install_success(false);
                update_install_sources(&app);
            }
        });
        return;
    }

    let install_data = install_data_opt.unwrap();
    
    // Sort by predefined distribution order, then by name in descending order
    // Choose the mirror list based on the OS platform: x64 (default) uses distros, arm64 uses mirrors
    let mut distros = response.select_distros();
    distros.sort_by(|a, b| {
        let rank_a = get_distro_sort_rank(&a.name);
        let rank_b = get_distro_sort_rank(&b.name);
        if rank_a != rank_b {
            rank_a.cmp(&rank_b)
        } else {
            let name_a = format!("{} {}", a.name, a.version);
            let name_b = format!("{} {}", b.name, b.version);
            name_b.to_lowercase().cmp(&name_a.to_lowercase())
        }
    });

    // Cache it
    if let Ok(mut cache) = MIRROR_LIST_CACHE.lock() {
        *cache = distros.clone();
    }

    let names: Vec<slint::SharedString> = distros.iter()
        .map(|d| {
            let count_label = i18n::tr("add.mirror_count", &[d.sources.len().to_string()]);
            format!("{} {} ({})", d.name, d.version, count_label).into()
        })
        .collect();
    
    let source_url = install_data.online_source.as_ref().map(|o| o.url.clone()).unwrap_or_default();

    let ah = app_handle.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(app) = ah.upgrade() {
            let model = VecModel::from(names);
            app.set_mirror_distro_names(ModelRc::from(Rc::new(model)));
            app.set_mirror_list_available(true);
            app.set_is_mirror_loading(false);
            
            app.set_mirror_source_url(source_url.into());
            
            update_install_sources(&app);
            
            if app.get_selected_mirror_distro().is_empty() && app.get_mirror_distro_names().row_count() > 0 {
                if let Some(first) = app.get_mirror_distro_names().row_data(0) {
                    let first_str: slint::SharedString = first;
                    app.set_selected_mirror_distro(first_str.clone());
                    // Only trigger synchronization if selected source is Linux Mirrors (3)
                    if app.get_selected_source_idx() == 3 {
                        app.invoke_distro_selected(first_str);
                    }
                }
            }
        }
    });
}


pub async fn load_local_mirror_distros(app_handle: slint::Weak<AppWindow>, json_path_str: String) {
    let json_path = std::path::Path::new(&json_path_str);
    if !json_path.exists() {
        tracing::warn!("[Debug] Local mirror JSON file not found: {}", json_path_str);
        let msg = i18n::t("debug.mirrors_file_not_found");
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = app_handle.upgrade() {
                app.set_install_status(msg.into());
                app.set_install_success(false);
                app.set_task_status_visible(false);
            }
        });
        return;
    }

    // Also fetch install_data to get mirror_source_url (same as normal network path)
    let source_url = tokio::task::spawn_blocking(|| {
        let install_data = crate::api::common::wslui_helper_install();
        install_data.online_source.map(|o| o.url).unwrap_or_default()
    }).await.unwrap_or_default();

    match std::fs::read_to_string(json_path) {
        Ok(json_str) => {
            match serde_json::from_str::<crate::api::client::ApiResponse<crate::api::models::MirrorListResponse>>(&json_str) {
                Ok(api_response) => {
                    let mirror_response = api_response.data;

                    // Choose the mirror list based on the OS platform: x64 (default) uses distros, arm64 uses mirrors
                    let mut distros = mirror_response.select_distros();
                    distros.sort_by(|a, b| {
                        let rank_a = get_distro_sort_rank(&a.name);
                        let rank_b = get_distro_sort_rank(&b.name);
                        if rank_a != rank_b {
                            rank_a.cmp(&rank_b)
                        } else {
                            let name_a = format!("{} {}", a.name, a.version);
                            let name_b = format!("{} {}", b.name, b.version);
                            name_b.to_lowercase().cmp(&name_a.to_lowercase())
                        }
                    });

                    if let Ok(mut cache) = MIRROR_LIST_CACHE.lock() {
                        *cache = distros.clone();
                    }

                    let names: Vec<slint::SharedString> = distros
                        .iter()
                        .map(|d| {
                            let count_label = i18n::tr("add.mirror_count", &[d.sources.len().to_string()]);
                            format!("{} {} ({})", d.name, d.version, count_label).into()
                        })
                        .collect();

                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = app_handle.upgrade() {
                            let model = VecModel::from(names);
                            app.set_mirror_distro_names(ModelRc::from(Rc::new(model)));
                            app.set_mirror_list_available(true);
                            app.set_is_mirror_loading(false);
                            app.set_task_status_visible(false);
                            app.set_mirror_source_url(source_url.into());
                            update_install_sources(&app);

                            if app.get_selected_mirror_distro().is_empty()
                                && app.get_mirror_distro_names().row_count() > 0
                            {
                                if let Some(first) = app.get_mirror_distro_names().row_data(0) {
                                    let first_str: slint::SharedString = first;
                                    app.set_selected_mirror_distro(first_str.clone());
                                    if app.get_selected_source_idx() == 3 {
                                        app.invoke_distro_selected(first_str);
                                    }
                                }
                            }
                        }
                    });
                }
                Err(e) => {
                    tracing::warn!("[Debug] Failed to parse MirrorListResponse from '{}': {}", json_path_str, e);
                    let msg = i18n::t("debug.mirrors_parse_failed");
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = app_handle.upgrade() {
                            app.set_install_status(msg.into());
                            app.set_install_success(false);
                            app.set_task_status_visible(false);
                        }
                    });
                }
            }
        }
        Err(e) => {
            tracing::warn!("[Debug] Failed to read local mirror JSON '{}': {}", json_path_str, e);
            let msg = i18n::t("debug.mirrors_file_not_found");
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = app_handle.upgrade() {
                    app.set_install_status(msg.into());
                    app.set_install_success(false);
                    app.set_task_status_visible(false);
                }
            });
        }
    }
}

// Load configuration to UI
pub async fn load_settings_to_ui(app: &AppWindow, app_state: &Arc<Mutex<AppState>>, settings: &crate::config::UserSettings, tray: &crate::config::TraySettings) {
    app.set_ui_language(settings.ui_language.clone().into());
    app.set_distro_location(settings.distro_location.clone().into());
    app.set_new_instance_path(settings.distro_location.clone().into());
    app.set_backup_location(settings.backup_location.clone().into());
    app.set_logs_location(settings.logs_location.clone().into());
    app.set_auto_shutdown(settings.auto_shutdown);
    app.set_system_color(settings.system_color);
    app.global::<crate::Theme>().set_system_color(settings.system_color);
    app.set_colorful_icons(settings.colorful_icons);
    app.global::<crate::Theme>().set_colorful_icons(settings.colorful_icons);
    app.set_mail_icon_always(settings.mail);
    app.set_hide_pin_icon(settings.hide_pin);
    app.global::<crate::AppApi>().set_show_drag(settings.show_drag);
    app.set_sidebar_collapsed(settings.sidebar_collapsed);
    app.set_tray_autostart(tray.autostart);
    app.set_tray_start_minimized(tray.start_minimized);
    app.set_tray_close_to_tray(tray.close_to_tray);
    app.set_log_level(settings.log_level as i32);

    let sidebar = app_state.lock().await.config_manager.get_config().sidebar.clone();
    app.set_sidebar_toggle(sidebar.toggle);
    app.set_sidebar_add(sidebar.add);
    app.set_sidebar_usb(sidebar.usb);
    app.set_sidebar_network(sidebar.network);
    app.set_sidebar_scheduler(sidebar.scheduler);
    app.set_sidebar_mount(sidebar.mount);
    app.set_sidebar_about(sidebar.about);
    app.set_sidebar_donate(sidebar.donate);

    // Set RTL mode based on current resolved language
    let current_lang = i18n::current_lang();
    app.global::<crate::AppI18n>().set_is_rtl(i18n::is_rtl(&current_lang));
    // Refresh localized strings to apply translations immediately
    refresh_localized_strings(app);
    
    // Validate and set log retention days
    let mut log_days = settings.log_days;
    if !vec![7, 15, 30].contains(&log_days) {
        debug!("Invalid log-days value ({}), resetting to 7", log_days);
        log_days = 7;
    }
    app.set_log_days(log_days as i32);

    // Validate and set check_update interval
    let mut check_update = settings.check_update;
    if !vec![1, 7, 15, 30].contains(&check_update) {
        debug!("Invalid check-update value ({}), resetting to 7", check_update);
        check_update = 7;
    }
    app.set_check_update_interval(check_update as i32);

    // Update channel: read the channel preference matching the current build type
    let effective_update_channel = crate::utils::version::effective_channel(
        settings.update_channel_stable,
        settings.update_channel_beta,
    );
    app.set_selected_update_channel_index(if effective_update_channel == crate::utils::version::UpdateChannel::Beta {
        1
    } else {
        0
    });
    app.set_selected_update_frequency_index(match check_update {
        1 => 0,
        15 => 2,
        30 => 3,
        _ => 1,
    });

    // Update settings if any were invalid
    if log_days != settings.log_days || check_update != settings.check_update {
        let mut state_mut = app_state.lock().await;
        let mut settings_mut = state_mut.config_manager.get_settings().clone();
        settings_mut.log_days = log_days;
        settings_mut.check_update = check_update;
        let _ = state_mut.config_manager.update_settings(settings_mut);
    }
    
    app.global::<crate::Theme>().set_dark_mode(settings.dark_mode);
    
    // Resolve UI font from app language + system locale (single source of truth: src/app/fonts.rs).
    let sys_lang = {
        let state = app_state.lock().await;
        state.config_manager.get_config().system.system_language.clone()
    };
    crate::app::fonts::apply_ui_font(app, &settings.ui_language, &sys_lang);

    let sparse_vhd = crate::utils::wsl_config::get_sparse_vhd();
    app.set_sparse_vhd(sparse_vhd);
    app.set_mount_auto_probe(settings.mount_auto_probe);

    debug!("Configuration loaded to UI (Language: {}, Mode: {}, LogLevel: {}, LogDays: {})", 
          settings.ui_language, if settings.dark_mode { "Dark" } else { "Light" }, settings.log_level, log_days);
}
