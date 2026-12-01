// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

//! UI font resolution.
//!
//! This is the single source of truth for choosing `Theme.default_font`.
//! The font is chosen from the effective UI language, the OS locale and the
//! set of installed font families. See `.documents/v0.14.0/fonts.v3.md`.

use std::collections::HashSet;
use std::sync::OnceLock;

use slint::ComponentHandle;
use tracing::{info, warn};

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
};

use crate::{AppWindow, Theme, i18n};

/// When the UI language uses Latin script and the OS locale uses a script with
/// a dedicated font (CJK, Indic, Thai, Burmese, Ethiopic), prefer the OS font
/// so mixed content (distro names, notes, announcements) is also covered.
///
/// R1 (CJK UI) is unaffected by this switch. Set to `false` to restore the old
/// memory-first behaviour for Latin UIs on CJK systems.
pub const COMPAT_SYSTEM_SCRIPT_FONT: bool = true;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptGroup {
    Latin,
    Cyrillic,
    Greek,
    Hebrew,
    Arabic,
    Urdu,
    Sindhi,
    Devanagari,
    Bengali,
    Gurmukhi,
    Telugu,
    Tamil,
    Kannada,
    Malayalam,
    Thai,
    Burmese,
    Ethiopic,
    ZhCn,
    ZhTw,
    Japanese,
    Korean,
}

impl ScriptGroup {
    pub fn is_cjk(self) -> bool {
        matches!(
            self,
            Self::ZhCn | Self::ZhTw | Self::Japanese | Self::Korean
        )
    }

    /// Script groups whose primary font is not Segoe UI.
    ///
    /// Only these groups are worth switching to for mixed content, and all of
    /// them cover Latin characters (verified against Windows 11 fonts).
    pub fn has_dedicated_font(self) -> bool {
        !matches!(
            self,
            Self::Latin
                | Self::Cyrillic
                | Self::Greek
                | Self::Hebrew
                | Self::Arabic
                | Self::Urdu
                | Self::Sindhi
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontReason {
    /// R1: CJK UI language.
    UiCjk,
    /// R2: Latin UI language, OS locale with a dedicated script font.
    OsScriptCompat,
    /// R3: UI language script.
    UiScript,
}

#[derive(Debug)]
pub struct FontDecision {
    pub family: &'static str,
    pub chain: &'static [&'static str],
    pub reason: FontReason,
    pub ui_group: ScriptGroup,
    pub os_group: ScriptGroup,
}

// Font chains. The first entry is the primary font; the rest are fallbacks
// probed against the installed font set.
const LATIN: &[&str] = &["Segoe UI", "Tahoma", "Arial"];
const CYRILLIC: &[&str] = &["Segoe UI", "Tahoma", "Arial"];
const GREEK: &[&str] = &["Segoe UI", "Tahoma", "Arial"];
const HEBREW: &[&str] = &["Segoe UI", "Tahoma", "Arial"];
const ARABIC: &[&str] = &["Segoe UI", "Tahoma", "Arial"];
const URDU: &[&str] = &["Segoe UI", "Urdu Typesetting", "Tahoma"];
const SINDHI: &[&str] = &["Segoe UI", "Tahoma", "Arial"];
const DEVANAGARI: &[&str] = &["Nirmala UI", "Mangal", "Segoe UI"];
const BENGALI: &[&str] = &["Nirmala UI", "Vrinda", "Segoe UI"];
const GURMUKHI: &[&str] = &["Nirmala UI", "Raavi", "Segoe UI"];
const TELUGU: &[&str] = &["Nirmala UI", "Gautami", "Segoe UI"];
const TAMIL: &[&str] = &["Nirmala UI", "Latha", "Segoe UI"];
const KANNADA: &[&str] = &["Nirmala UI", "Tunga", "Segoe UI"];
const MALAYALAM: &[&str] = &["Nirmala UI", "Kartika", "Segoe UI"];
const THAI: &[&str] = &["Leelawadee UI", "Tahoma", "Segoe UI"];
const BURMESE: &[&str] = &["Myanmar Text", "Segoe UI"];
const ETHIOPIC: &[&str] = &["Ebrima", "Segoe UI"];
const ZHCN: &[&str] = &[
    "Microsoft YaHei UI",
    "Microsoft YaHei",
    "SimSun",
    "Segoe UI",
];
const ZHTW: &[&str] = &[
    "Microsoft JhengHei UI",
    "Microsoft JhengHei",
    "MingLiU",
    "Segoe UI",
];
const JA: &[&str] = &["Yu Gothic UI", "Meiryo UI", "MS Gothic", "Segoe UI"];
const KO: &[&str] = &["Malgun Gothic", "Gulim", "Segoe UI"];

fn chain_for(group: ScriptGroup) -> &'static [&'static str] {
    match group {
        ScriptGroup::Latin => LATIN,
        ScriptGroup::Cyrillic => CYRILLIC,
        ScriptGroup::Greek => GREEK,
        ScriptGroup::Hebrew => HEBREW,
        ScriptGroup::Arabic => ARABIC,
        ScriptGroup::Urdu => URDU,
        ScriptGroup::Sindhi => SINDHI,
        ScriptGroup::Devanagari => DEVANAGARI,
        ScriptGroup::Bengali => BENGALI,
        ScriptGroup::Gurmukhi => GURMUKHI,
        ScriptGroup::Telugu => TELUGU,
        ScriptGroup::Tamil => TAMIL,
        ScriptGroup::Kannada => KANNADA,
        ScriptGroup::Malayalam => MALAYALAM,
        ScriptGroup::Thai => THAI,
        ScriptGroup::Burmese => BURMESE,
        ScriptGroup::Ethiopic => ETHIOPIC,
        ScriptGroup::ZhCn => ZHCN,
        ScriptGroup::ZhTw => ZHTW,
        ScriptGroup::Japanese => JA,
        ScriptGroup::Korean => KO,
    }
}

/// Maps a normalized UI language code to its script group.
pub fn ui_group_for(code: &str) -> ScriptGroup {
    match code {
        "zh-CN" => ScriptGroup::ZhCn,
        "zh-TW" => ScriptGroup::ZhTw,
        "ja" => ScriptGroup::Japanese,
        "ko" => ScriptGroup::Korean,
        "hi" | "mr" => ScriptGroup::Devanagari,
        "bn" => ScriptGroup::Bengali,
        "pa" => ScriptGroup::Gurmukhi,
        "te" => ScriptGroup::Telugu,
        "ta" => ScriptGroup::Tamil,
        "kn" => ScriptGroup::Kannada,
        "ml" => ScriptGroup::Malayalam,
        "th" => ScriptGroup::Thai,
        "my" => ScriptGroup::Burmese,
        "am" => ScriptGroup::Ethiopic,
        "ar" | "fa" => ScriptGroup::Arabic,
        "ur" => ScriptGroup::Urdu,
        "sd" => ScriptGroup::Sindhi,
        "ru" | "uk" => ScriptGroup::Cyrillic,
        "el" => ScriptGroup::Greek,
        "he" => ScriptGroup::Hebrew,
        _ => ScriptGroup::Latin,
    }
}

/// Maps a raw OS locale tag to its script group, keeping script/region details
/// that `normalize_language_code` intentionally drops.
pub fn os_group_for(raw: &str) -> ScriptGroup {
    let tag = raw.to_lowercase().replace('_', "-");
    let base = i18n::normalize_language_code(&tag);
    let parts: Vec<&str> = tag.split('-').collect();
    let has = |p: &str| parts.iter().any(|x| *x == p);

    match base.as_str() {
        // Punjabi (Pakistan) is written in Shahmukhi (Arabic script).
        "pa" if has("pk") => ScriptGroup::Urdu,
        // Uzbek/Azerbaijani can be written in Cyrillic, Arabic or Latin.
        "uz" | "az" => {
            if has("cyrl") {
                ScriptGroup::Cyrillic
            } else if has("arab") {
                ScriptGroup::Arabic
            } else {
                ScriptGroup::Latin
            }
        }
        _ => ui_group_for(&base),
    }
}

/// Resolves the UI font using the production policy.
pub fn resolve_ui_font(ui_lang: &str, os_lang: &str) -> FontDecision {
    resolve_ui_font_with(ui_lang, os_lang, COMPAT_SYSTEM_SCRIPT_FONT)
}

fn resolve_ui_font_with(ui_lang: &str, os_lang: &str, compat: bool) -> FontDecision {
    // `normalize_language_code("auto")` returns "en", so resolve `auto` first.
    let ui_code = if ui_lang.eq_ignore_ascii_case("auto") {
        i18n::normalize_language_code(os_lang)
    } else {
        i18n::normalize_language_code(ui_lang)
    };

    let ui_group = ui_group_for(&ui_code);
    let os_group = os_group_for(os_lang);

    let (group, reason) = if ui_group.is_cjk() {
        // R1: CJK UI must never rely on fallback.
        (ui_group, FontReason::UiCjk)
    } else if compat && ui_group == ScriptGroup::Latin && os_group.has_dedicated_font() {
        // R2: protect mixed content for Latin UIs on CJK/Indic/Thai/... systems.
        (os_group, FontReason::OsScriptCompat)
    } else {
        // R3: follow the UI language script.
        (ui_group, FontReason::UiScript)
    };

    let chain = chain_for(group);
    FontDecision {
        family: pick(chain),
        chain,
        reason,
        ui_group,
        os_group,
    }
}

fn pick(chain: &'static [&'static str]) -> &'static str {
    pick_from(chain, installed_families())
}

fn pick_from(chain: &'static [&'static str], installed: &HashSet<String>) -> &'static str {
    // If enumeration failed, optimistically use the primary font instead of
    // degrading every language to Segoe UI.
    if installed.is_empty() {
        return chain.first().copied().unwrap_or("Segoe UI");
    }

    chain
        .iter()
        .copied()
        .find(|family| installed.contains(&family.to_lowercase()))
        .unwrap_or("Segoe UI")
}

fn installed_families() -> &'static HashSet<String> {
    static CACHE: OnceLock<HashSet<String>> = OnceLock::new();

    CACHE.get_or_init(|| {
        let mut set = HashSet::new();

        // SAFETY: DirectWrite calls are read-only and the factory/collection are
        // kept alive for the duration of the enumeration.
        unsafe {
            let factory: IDWriteFactory = match DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) {
                Ok(factory) => factory,
                Err(e) => {
                    warn!(target: "font", error = %e, "DWriteCreateFactory failed");
                    return set;
                }
            };

            let mut collection: Option<IDWriteFontCollection> = None;
            if let Err(e) = factory.GetSystemFontCollection(&mut collection, false) {
                warn!(target: "font", error = %e, "GetSystemFontCollection failed");
                return set;
            }
            let Some(collection) = collection else {
                return set;
            };

            for index in 0..collection.GetFontFamilyCount() {
                let Ok(family) = collection.GetFontFamily(index) else {
                    continue;
                };
                let Ok(names) = family.GetFamilyNames() else {
                    continue;
                };

                for name_index in 0..names.GetCount() {
                    let Ok(len) = names.GetStringLength(name_index) else {
                        continue;
                    };
                    if len == 0 {
                        continue;
                    }

                    let mut buffer = vec![0u16; len as usize + 1];
                    if names.GetString(name_index, &mut buffer).is_ok() {
                        buffer.truncate(len as usize);
                        set.insert(String::from_utf16_lossy(&buffer).to_lowercase());
                    }
                }
            }
        }

        set
    })
}

/// Applies the resolved UI font to the Slint theme.
pub fn apply_ui_font(app: &AppWindow, ui_lang: &str, os_lang: &str) {
    let decision = resolve_ui_font(ui_lang, os_lang);
    info!(
        target: "font",
        ui = ui_lang,
        os = os_lang,
        ui_group = ?decision.ui_group,
        os_group = ?decision.os_group,
        reason = ?decision.reason,
        family = decision.family,
        chain = ?decision.chain,
        "font decision"
    );
    app.global::<Theme>()
        .set_default_font(decision.family.into());
}

/// Applies an icon font that exists on the current system.
pub fn apply_icon_font(app: &AppWindow) {
    let family = pick(&["Segoe Fluent Icons", "Segoe MDL2 Assets", "Segoe UI Symbol"]);
    info!(target: "font", family, "icon font decision");
    app.global::<Theme>().set_icon_font(family.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group_of_ui(lang: &str, os: &str) -> (ScriptGroup, FontReason) {
        let decision = resolve_ui_font(lang, os);
        (decision.ui_group, decision.reason)
    }

    #[test]
    fn ui_groups_cover_all_supported_languages() {
        let cases = [
            ("zh-CN", ScriptGroup::ZhCn),
            ("zh-TW", ScriptGroup::ZhTw),
            ("ja", ScriptGroup::Japanese),
            ("ko", ScriptGroup::Korean),
            ("hi", ScriptGroup::Devanagari),
            ("mr", ScriptGroup::Devanagari),
            ("bn", ScriptGroup::Bengali),
            ("pa", ScriptGroup::Gurmukhi),
            ("te", ScriptGroup::Telugu),
            ("ta", ScriptGroup::Tamil),
            ("kn", ScriptGroup::Kannada),
            ("ml", ScriptGroup::Malayalam),
            ("th", ScriptGroup::Thai),
            ("my", ScriptGroup::Burmese),
            ("am", ScriptGroup::Ethiopic),
            ("ar", ScriptGroup::Arabic),
            ("fa", ScriptGroup::Arabic),
            ("ur", ScriptGroup::Urdu),
            ("sd", ScriptGroup::Sindhi),
            ("ru", ScriptGroup::Cyrillic),
            ("uk", ScriptGroup::Cyrillic),
            ("el", ScriptGroup::Greek),
            ("he", ScriptGroup::Hebrew),
            ("en", ScriptGroup::Latin),
            ("es", ScriptGroup::Latin),
            ("fr", ScriptGroup::Latin),
            ("de", ScriptGroup::Latin),
            ("pt", ScriptGroup::Latin),
            ("it", ScriptGroup::Latin),
            ("nl", ScriptGroup::Latin),
            ("sv", ScriptGroup::Latin),
            ("cs", ScriptGroup::Latin),
            ("hu", ScriptGroup::Latin),
            ("no", ScriptGroup::Latin),
            ("da", ScriptGroup::Latin),
            ("fi", ScriptGroup::Latin),
            ("sk", ScriptGroup::Latin),
            ("sl", ScriptGroup::Latin),
            ("is", ScriptGroup::Latin),
            ("tr", ScriptGroup::Latin),
            ("vi", ScriptGroup::Latin),
            ("id", ScriptGroup::Latin),
            ("ms", ScriptGroup::Latin),
            ("fil", ScriptGroup::Latin),
            ("ceb", ScriptGroup::Latin),
            ("jv", ScriptGroup::Latin),
            ("ha", ScriptGroup::Latin),
            ("uz", ScriptGroup::Latin),
            ("az", ScriptGroup::Latin),
            ("pl", ScriptGroup::Latin),
        ];

        assert_eq!(cases.len(), 50);
        for (code, expected) in cases {
            assert_eq!(ui_group_for(code), expected, "ui_group_for({code})");
        }
    }

    #[test]
    fn unknown_and_empty_languages_fall_back_to_latin() {
        assert_eq!(ui_group_for(""), ScriptGroup::Latin);
        assert_eq!(ui_group_for("xx-YY"), ScriptGroup::Latin);
    }

    #[test]
    fn os_tags_keep_script_and_region_information() {
        assert_eq!(os_group_for("zh-Hant-TW"), ScriptGroup::ZhTw);
        assert_eq!(os_group_for("zh-Hans-CN"), ScriptGroup::ZhCn);
        assert_eq!(os_group_for("pa-PK"), ScriptGroup::Urdu);
        assert_eq!(os_group_for("pa-IN"), ScriptGroup::Gurmukhi);
        assert_eq!(os_group_for("uz-Cyrl-UZ"), ScriptGroup::Cyrillic);
        assert_eq!(os_group_for("uz-Arab-AF"), ScriptGroup::Arabic);
        assert_eq!(os_group_for("uz-Latn-UZ"), ScriptGroup::Latin);
        assert_eq!(os_group_for("az-Cyrl-AZ"), ScriptGroup::Cyrillic);
        assert_eq!(os_group_for(""), ScriptGroup::Latin);
    }

    #[test]
    fn cjk_ui_language_is_never_replaced_by_system_font() {
        let decision = resolve_ui_font("zh-CN", "zh-CN");
        assert_eq!(decision.reason, FontReason::UiCjk);
        assert_eq!(decision.chain, ZHCN);

        let decision = resolve_ui_font("ja", "zh-CN");
        assert_eq!(decision.reason, FontReason::UiCjk);
        assert_eq!(decision.chain, JA);

        let decision = resolve_ui_font("zh-TW", "en-US");
        assert_eq!(decision.reason, FontReason::UiCjk);
        assert_eq!(decision.chain, ZHTW);

        let decision = resolve_ui_font("ko", "en-US");
        assert_eq!(decision.reason, FontReason::UiCjk);
        assert_eq!(decision.chain, KO);
    }

    #[test]
    fn latin_ui_on_cjk_system_uses_system_script_font() {
        let decision = resolve_ui_font("en", "zh-CN");
        assert_eq!(decision.reason, FontReason::OsScriptCompat);
        assert_eq!(decision.chain, ZHCN);

        let decision = resolve_ui_font("en", "ja-JP");
        assert_eq!(decision.reason, FontReason::OsScriptCompat);
        assert_eq!(decision.chain, JA);

        let decision = resolve_ui_font("de", "ko-KR");
        assert_eq!(decision.reason, FontReason::OsScriptCompat);
        assert_eq!(decision.chain, KO);

        let decision = resolve_ui_font("en", "th-TH");
        assert_eq!(decision.reason, FontReason::OsScriptCompat);
        assert_eq!(decision.chain, THAI);

        let decision = resolve_ui_font("en", "am-ET");
        assert_eq!(decision.reason, FontReason::OsScriptCompat);
        assert_eq!(decision.chain, ETHIOPIC);
    }

    #[test]
    fn non_latin_ui_is_not_replaced_by_system_font() {
        let decision = resolve_ui_font("ar", "zh-CN");
        assert_eq!(decision.reason, FontReason::UiScript);
        assert_eq!(decision.chain, ARABIC);

        let decision = resolve_ui_font("ru", "th-TH");
        assert_eq!(decision.reason, FontReason::UiScript);
        assert_eq!(decision.chain, CYRILLIC);

        let decision = resolve_ui_font("hi", "zh-CN");
        assert_eq!(decision.reason, FontReason::UiScript);
        assert_eq!(decision.chain, DEVANAGARI);
    }

    #[test]
    fn compat_switch_can_disable_r2_without_affecting_r1() {
        let decision = resolve_ui_font_with("en", "zh-CN", false);
        assert_eq!(decision.reason, FontReason::UiScript);
        assert_eq!(decision.chain, LATIN);

        let decision = resolve_ui_font_with("zh-CN", "zh-CN", false);
        assert_eq!(decision.reason, FontReason::UiCjk);
        assert_eq!(decision.chain, ZHCN);
    }

    #[test]
    fn auto_uses_the_system_language() {
        assert_eq!(
            group_of_ui("auto", "zh-TW"),
            (ScriptGroup::ZhTw, FontReason::UiCjk)
        );
        assert_eq!(
            group_of_ui("auto", "ja-JP"),
            (ScriptGroup::Japanese, FontReason::UiCjk)
        );
        assert_eq!(
            group_of_ui("auto", "th-TH"),
            (ScriptGroup::Thai, FontReason::UiScript)
        );
        assert_eq!(
            group_of_ui("auto", "pa-PK"),
            (ScriptGroup::Gurmukhi, FontReason::UiScript)
        );
        assert_eq!(
            group_of_ui("auto", "en-US"),
            (ScriptGroup::Latin, FontReason::UiScript)
        );
    }

    #[test]
    fn installed_font_probe_finds_segoe_ui() {
        let families = installed_families();
        assert!(
            !families.is_empty(),
            "DirectWrite font enumeration returned no families"
        );
        assert!(
            families.contains("segoe ui"),
            "Segoe UI should be present on Windows"
        );
    }

    #[test]
    fn pick_skips_missing_fonts_and_keeps_the_primary_when_probe_failed() {
        let empty = HashSet::new();
        assert_eq!(pick_from(ZHCN, &empty), "Microsoft YaHei UI");

        let mut installed = HashSet::new();
        installed.insert("segoe ui".to_string());
        assert_eq!(pick_from(ZHCN, &installed), "Segoe UI");

        let mut installed = HashSet::new();
        installed.insert("microsoft jhenghei ui".to_string());
        assert_eq!(pick_from(ZHTW, &installed), "Microsoft JhengHei UI");
    }
}
