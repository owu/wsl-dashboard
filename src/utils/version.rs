// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

/// Whether the given version string is a pre-release build (alpha/beta/rc),
/// e.g. `0.10.0-alpha.1`, `0.10.0-beta.1`, `0.10.0-rc.1`.
pub fn is_prerelease_version(version: &str) -> bool {
    let v = version.to_ascii_lowercase();
    v.contains("alpha") || v.contains("beta") || v.contains("rc")
}

/// Update channel: stable (Stable) and preview (Beta).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateChannel {
    Stable,
    Beta,
}

impl UpdateChannel {
    /// Channel name (used for logging and cache identification).
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateChannel::Stable => "stable",
            UpdateChannel::Beta => "beta",
        }
    }
}

/// Whether the current build is a pre-release (alpha/beta/rc).
pub fn is_prerelease_build() -> bool {
    is_prerelease_version(env!("CARGO_PKG_VERSION"))
}

/// Select the channel preference by build type:
/// - Stable builds read `update-channel-stable`: true = stable channel, false = beta channel
/// - Pre-release builds read `update-channel-beta`: true = beta channel, false = stable channel
pub fn channel_for_build(
    stable_uses_stable: bool,
    beta_uses_beta: bool,
    prerelease_build: bool,
) -> UpdateChannel {
    if prerelease_build {
        if beta_uses_beta {
            UpdateChannel::Beta
        } else {
            UpdateChannel::Stable
        }
    } else if stable_uses_stable {
        UpdateChannel::Stable
    } else {
        UpdateChannel::Beta
    }
}

/// The effective channel in the current runtime environment.
pub fn effective_channel(stable_uses_stable: bool, beta_uses_beta: bool) -> UpdateChannel {
    channel_for_build(stable_uses_stable, beta_uses_beta, is_prerelease_build())
}

#[cfg(test)]
mod tests {
    use super::{
        channel_for_build, effective_channel, is_prerelease_build, is_prerelease_version,
        UpdateChannel,
    };

    #[test]
    fn detects_prerelease_channels() {
        assert!(is_prerelease_version("0.10.0-alpha.1"));
        assert!(is_prerelease_version("0.10.0-beta.1"));
        assert!(is_prerelease_version("0.10.0-rc.1"));
        assert!(is_prerelease_version("v0.10.0-BETA.1"));
    }

    #[test]
    fn treats_stable_versions_as_release() {
        assert!(!is_prerelease_version("0.10.0"));
        assert!(!is_prerelease_version("v1.2.3"));
    }

    #[test]
    fn stable_build_uses_stable_preference() {
        // true = stable channel
        assert_eq!(
            channel_for_build(true, true, false),
            UpdateChannel::Stable
        );
        // false = beta channel
        assert_eq!(
            channel_for_build(false, true, false),
            UpdateChannel::Beta
        );
    }

    #[test]
    fn prerelease_build_uses_beta_preference() {
        // true = beta channel
        assert_eq!(
            channel_for_build(true, true, true),
            UpdateChannel::Beta
        );
        // false = stable channel
        assert_eq!(
            channel_for_build(true, false, true),
            UpdateChannel::Stable
        );
    }

    #[test]
    fn two_preferences_are_independent() {
        // Changing the stable preference does not affect what pre-release builds read, and vice versa
        assert_eq!(
            channel_for_build(false, true, false),
            UpdateChannel::Beta
        );
        assert_eq!(
            channel_for_build(true, false, true),
            UpdateChannel::Stable
        );
    }

    #[test]
    fn effective_channel_uses_current_build_type() {
        let expected = if is_prerelease_build() {
            UpdateChannel::Beta
        } else {
            UpdateChannel::Stable
        };
        assert_eq!(effective_channel(true, true), expected);
    }
}
