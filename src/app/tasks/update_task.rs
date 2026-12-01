// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

// Update check task (periodic, every 5 minutes)
//
// Every tick re-evaluates the persisted `check-time` against the interval of
// the effective update channel. If the interval has not elapsed, the tick
// returns immediately without any network request.
// - Stable channel: interval = settings.check-update days (1/7/15/30, default 7).
// - Beta channel: fixed PRERELEASE_CHECK_INTERVAL_MINUTES (60).
//
// The first tick keeps the original startup chain (window visible -> compat done
// -> 5s delay) so the dialog priority chain is preserved. Later ticks never block
// the scheduler: when the window is hidden (tray) the tick is skipped.
// `startup_checks_done` is signaled once, at the end of the first tick.
//
// A successful check always advances `check-time`, regardless of whether an
// update was found, so 5-minute ticks do not turn into 5-minute requests.

use std::sync::atomic::{AtomicBool, Ordering};
use tracing::{debug, info, warn};
use slint::ComponentHandle;
use crate::{AppWindow, AppInfo};
use crate::app::task_scheduler::{ScheduledTask, TaskInterval};
use crate::utils::version::{effective_channel, UpdateChannel};

/// Minimum interval for pre-release builds (alpha/beta/rc), in minutes.
/// Adjust this constant to change how often pre-release builds may hit the API.
pub const PRERELEASE_CHECK_INTERVAL_MINUTES: i64 = 60;

/// Startup delay before the first check (seconds), keeps the dialog priority order.
const STARTUP_DELAY_SECS: u64 = 5;

/// Max wait for WslCompatTask: 150 × 200ms = 30s.
const COMPAT_WAIT_ATTEMPTS: u32 = 150;

pub struct UpdateCheckTask {
    pub app_state: std::sync::Arc<tokio::sync::Mutex<crate::AppState>>,
    /// Whether the one-time startup chain (visibility / compat / delay) has run.
    /// Also gates the window-visibility check for all subsequent ticks.
    startup_chain_done: AtomicBool,
}

impl UpdateCheckTask {
    pub fn new(app_state: std::sync::Arc<tokio::sync::Mutex<crate::AppState>>) -> Self {
        Self {
            app_state,
            startup_chain_done: AtomicBool::new(false),
        }
    }
}

#[async_trait::async_trait]
impl ScheduledTask for UpdateCheckTask {
    fn name(&self) -> &str {
        "update_check"
    }

    fn interval(&self) -> TaskInterval {
        // Tick every 5 minutes; the user-configured days are the business gate,
        // evaluated inside the tick and never implying a network request.
        TaskInterval::FiveMinutes
    }

    fn requires_window_visible(&self) -> bool {
        // The first tick blocks on visibility internally; later ticks use a
        // non-blocking check so the 300s group is never stalled by a hidden window.
        false
    }

    async fn execute(&self, app_handle: &slint::Weak<AppWindow>) -> Result<(), String> {
        let is_first = !self.startup_chain_done.load(Ordering::Acquire);

        let result = if is_first {
            self.do_startup_check(app_handle).await
        } else {
            self.do_periodic_check(app_handle).await
        };

        if is_first {
            self.startup_chain_done.store(true, Ordering::Release);

            // Signal downstream tasks (sync_monitor) that the startup checks are done.
            // SyncMonitorTask waits on this flag before checking DND, ensuring it has the lowest priority.
            let state = self.app_state.lock().await;
            state.startup_checks_done.store(true, Ordering::Release);
            info!("update_check: startup_checks_done signaled");
        }

        result
    }
}

impl UpdateCheckTask {
    /// First tick: preserves the original startup timing and dialog priority chain.
    async fn do_startup_check(&self, app_handle: &slint::Weak<AppWindow>) -> Result<(), String> {
        // Ultimate gate: wait for window visibility at the very start to preserve startup timing
        crate::app::tasks::wait_for_window_visible(app_handle).await;

        // Wait for WslCompatTask to finish (up to 30s) so its DND is recorded before us, preserving the priority chain
        self.wait_for_compat().await;

        // Delay 5 seconds before checking
        tokio::time::sleep(std::time::Duration::from_secs(STARTUP_DELAY_SECS)).await;

        self.check_if_due(app_handle).await
    }

    /// Later ticks: cheap re-evaluation of the interval; skipped while hidden so the
    /// scheduler group is never blocked by the `wait_for_window_visible` loop.
    async fn do_periodic_check(&self, app_handle: &slint::Weak<AppWindow>) -> Result<(), String> {
        if !crate::app::tasks::is_window_visible_now(app_handle).await {
            debug!("update_check: window hidden, skipping this tick");
            return Ok(());
        }

        self.check_if_due(app_handle).await
    }

    async fn wait_for_compat(&self) {
        let flag = {
            let state = self.app_state.lock().await;
            state.compat_task_done.clone()
        };
        for _ in 0..COMPAT_WAIT_ATTEMPTS {
            if flag.load(Ordering::Acquire) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    async fn check_if_due(&self, app_handle: &slint::Weak<AppWindow>) -> Result<(), String> {
        let current_v = env!("CARGO_PKG_VERSION");

        // Read settings
        let (last_check_time, check_update_days, stable_uses_stable, beta_uses_beta) = {
            let state = self.app_state.lock().await;
            let settings = state.config_manager.get_settings();
            (
                settings.check_time.parse::<i64>().unwrap_or(0),
                settings.check_update as i64,
                settings.update_channel_stable,
                settings.update_channel_beta,
            )
        };

        // The effective channel determines the endpoint, cache, and check interval
        let channel = effective_channel(stable_uses_stable, beta_uses_beta);

        // Check if interval has been reached
        let now_ms = chrono::Utc::now().timestamp_millis();
        let interval_ms = check_interval_ms(channel, check_update_days);
        let elapsed_ms = now_ms.saturating_sub(last_check_time);

        if elapsed_ms < interval_ms {
            debug!(
                "update_check: interval not reached (elapsed={}ms, interval={}ms), skipping",
                elapsed_ms, interval_ms
            );
            return Ok(());
        }

        info!(
            "update_check: interval reached (elapsed={}ms, interval={}ms), checking...",
            elapsed_ms, interval_ms
        );

        // Set checking_update = true
        {
            let ah = app_handle.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(app) = ah.upgrade() {
                    app.global::<AppInfo>().set_checking_update(true);
                }
            });
        }

        match crate::app::updater::check_update(current_v, channel).await {
            Ok(result) => {
                // Verify channel consistency before writing back: discard the old channel's result if the channel changed during the check
                let channel_changed = {
                    let state = self.app_state.lock().await;
                    let settings = state.config_manager.get_settings();
                    effective_channel(settings.update_channel_stable, settings.update_channel_beta)
                        != channel
                };
                if channel_changed {
                    debug!("update_check: channel changed while checking, discarding result");
                    let ah = app_handle.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = ah.upgrade() {
                            app.global::<AppInfo>().set_checking_update(false);
                        }
                    });
                    return Ok(());
                }

                let has_update = result.has_update;
                let latest_version = result.latest_version.clone();
                let release_date = result.release_date.clone();
                let installer_template = result.installer_template.clone();
                let download_url = result.download_url.clone();

                // Always update AppInfo properties (used by About page)
                let ah = app_handle.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = ah.upgrade() {
                        app.global::<AppInfo>().set_checking_update(false);
                        app.global::<AppInfo>().set_has_update(has_update);
                        if has_update {
                            app.global::<AppInfo>().set_latest_version(latest_version.into());
                            app.global::<AppInfo>().set_latest_release_date(release_date.into());
                            app.global::<AppInfo>().set_update_installer_template(installer_template.into());
                            app.global::<AppInfo>().set_update_download_url(download_url.into());
                            app.global::<AppInfo>().set_update_resolved_url("".into());
                        } else {
                            app.global::<AppInfo>().set_update_installer_template("".into());
                            app.global::<AppInfo>().set_update_download_url("".into());
                            app.global::<AppInfo>().set_update_resolved_url("".into());
                        }
                    }
                });

                // A successful check always advances check-time, so the next allowed
                // check is one interval away (stops the 5-minute tick from polling).
                {
                    let mut state = self.app_state.lock().await;
                    if let Err(e) = state.config_manager.update_check_time() {
                        warn!("update_check: failed to persist check-time: {}", e);
                    }
                }

                if has_update {
                    // DND check
                    let should_show = {
                        let state = self.app_state.lock().await;
                        state.dialog_dnd.can_show_dialog()
                    };

                    if !should_show {
                        info!("update_check: update available but DND active, suppressing dialog");
                        return Ok(());
                    }

                    // Record DND timestamp and show dialog
                    {
                        let mut state = self.app_state.lock().await;
                        state.dialog_dnd.record_dialog_shown();
                    }

                    info!("update_check: update available, showing dialog");
                    let ah = app_handle.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(app) = ah.upgrade() {
                            app.set_show_update_dialog(true);
                        }
                    });
                }
            }
            Err(e) => {
                if e == "RequestTimeOut" {
                    warn!("update_check: timed out");
                } else {
                    warn!("update_check: failed: {}", e);
                }
                let ah = app_handle.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(app) = ah.upgrade() {
                        app.global::<AppInfo>().set_checking_update(false);
                    }
                });
            }
        }

        Ok(())
    }
}

/// Minimum interval (in milliseconds) between two update checks.
///
/// - Beta channel ignores the user setting and uses a fixed interval.
/// - Stable channel uses the configured number of days.
fn check_interval_ms(channel: UpdateChannel, days: i64) -> i64 {
    match channel {
        UpdateChannel::Beta => PRERELEASE_CHECK_INTERVAL_MINUTES * 60 * 1000,
        UpdateChannel::Stable => days.max(0) * 24 * 60 * 60 * 1000,
    }
}

#[cfg(test)]
mod tests {
    use super::{check_interval_ms, PRERELEASE_CHECK_INTERVAL_MINUTES};
    use crate::utils::version::UpdateChannel;

    const DAY_MS: i64 = 24 * 60 * 60 * 1000;

    #[test]
    fn beta_ignores_configured_days() {
        let expected = PRERELEASE_CHECK_INTERVAL_MINUTES * 60 * 1000;
        assert_eq!(check_interval_ms(UpdateChannel::Beta, 1), expected);
        assert_eq!(check_interval_ms(UpdateChannel::Beta, 7), expected);
        assert_eq!(check_interval_ms(UpdateChannel::Beta, 30), expected);
    }

    #[test]
    fn stable_uses_configured_days() {
        assert_eq!(check_interval_ms(UpdateChannel::Stable, 1), DAY_MS);
        assert_eq!(check_interval_ms(UpdateChannel::Stable, 7), 7 * DAY_MS);
        assert_eq!(check_interval_ms(UpdateChannel::Stable, 15), 15 * DAY_MS);
        assert_eq!(check_interval_ms(UpdateChannel::Stable, 30), 30 * DAY_MS);
    }

    #[test]
    fn zero_or_negative_days_means_every_tick() {
        assert_eq!(check_interval_ms(UpdateChannel::Stable, 0), 0);
        assert_eq!(check_interval_ms(UpdateChannel::Stable, -1), 0);
    }

    #[test]
    fn beta_interval_is_one_hour() {
        assert_eq!(check_interval_ms(UpdateChannel::Beta, 0), 60 * 60 * 1000);
    }
}
