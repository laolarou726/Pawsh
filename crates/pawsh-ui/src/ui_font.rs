//! Cross-platform UI font resolution protecting Linux from GPUI 0.3's uninstalled
//! `.SystemUIFont` sentinel (`"IBM Plex Sans"`) and `gpui_renderer_wgpu` variable-font
//! weight collapse (e.g. `NotoSansCJK-VF` rasterizing at Thin `wght=100`).
//!
//! On macOS and Windows, [`resolve_ui_font`] returns `None` so native CoreText / DirectWrite
//! `.SystemUIFont` behavior is left completely untouched.

use gpui_kit::{Font, WindowTextSystem};
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use gpui_kit::{FontFallbacks, FontFeatures, FontStyle, FontWeight, SharedString};
use std::collections::{HashMap, HashSet};
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use std::sync::OnceLock;

/// Preferred regional script ordering for Linux CJK UI fallback selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CjkRegion {
    Sc,
    Tc,
    Jp,
    Kr,
}

/// Ordered Latin UI sans-serif candidates checked on Linux before falling back to system defaults.
pub const LINUX_UI_PRIMARY_CANDIDATES: &[&str] = &[
    "Inter",
    "IBM Plex Sans",
    "Ubuntu",
    "Cantarell",
    "Noto Sans",
    "Source Sans 3",
    "Source Sans Pro",
    "Roboto",
    "Liberation Sans",
    "DejaVu Sans",
    "Adwaita Sans",
    "FreeSans",
];

/// Ordered symbol and emoji fallback candidates appended after CJK UI families on Linux.
pub const LINUX_UI_SYMBOL_EMOJI_CANDIDATES: &[&str] = &[
    "Noto Color Emoji",
    "Noto Sans Symbols2",
    "Noto Sans Symbols",
    "DejaVu Sans",
];

/// Returns the ordered CJK UI fallback candidates tuned for `region`.
pub const fn linux_cjk_candidates(region: CjkRegion) -> &'static [&'static str] {
    match region {
        CjkRegion::Sc => &[
            "Noto Sans CJK SC",
            "Source Han Sans SC",
            "Source Han Sans CN",
            "Sarasa UI SC",
            "Sarasa Gothic SC",
            "HarmonyOS Sans SC",
            "MiSans",
            "PingFang SC",
            "Microsoft YaHei",
            "WenQuanYi Micro Hei",
            "WenQuanYi Zen Hei",
            "Noto Sans SC",
            "Droid Sans Fallback",
            "Noto Sans CJK TC",
            "Noto Sans CJK JP",
            "Noto Sans CJK KR",
        ],
        CjkRegion::Tc => &[
            "Noto Sans CJK TC",
            "Source Han Sans TC",
            "Source Han Sans TW",
            "Sarasa UI TC",
            "Sarasa Gothic TC",
            "Noto Sans CJK HK",
            "Noto Sans TC",
            "WenQuanYi Micro Hei",
            "WenQuanYi Zen Hei",
            "Droid Sans Fallback",
            "Noto Sans CJK SC",
            "Noto Sans CJK JP",
            "Noto Sans CJK KR",
        ],
        CjkRegion::Jp => &[
            "Noto Sans CJK JP",
            "Source Han Sans JP",
            "Source Han Sans",
            "Sarasa UI J",
            "Sarasa Gothic J",
            "IBM Plex Sans JP",
            "Noto Sans JP",
            "IPAGothic",
            "VL Gothic",
            "Droid Sans Fallback",
            "Noto Sans CJK SC",
            "Noto Sans CJK TC",
            "Noto Sans CJK KR",
        ],
        CjkRegion::Kr => &[
            "Noto Sans CJK KR",
            "Source Han Sans KR",
            "Source Han Sans K",
            "Sarasa UI K",
            "Sarasa Gothic K",
            "NanumGothic",
            "Noto Sans KR",
            "UnDotum",
            "Droid Sans Fallback",
            "Noto Sans CJK SC",
            "Noto Sans CJK TC",
            "Noto Sans CJK JP",
        ],
    }
}

/// Parses `fc-list --format=%{family}\t%{variable}\n` stdout and returns lowercase family names
/// that exist **only** as variable fonts (never as static faces).
///
/// Families that have at least one static face (`variable = False`) are excluded because
/// fontconfig/cosmic-text can pick their static Regular/Bold faces cleanly without hitting
/// `gpui_renderer_wgpu` 0.3.0's missing `normalized_coords` variable-font rasterization bug.
pub fn parse_fc_list_variable_only_families(stdout: &str) -> HashSet<String> {
    let mut static_families = HashSet::new();
    let mut variable_families = HashSet::new();

    for line in stdout.lines() {
        let trimmed = line.trim();
        let Some((families_raw, var_raw)) = trimmed.split_once('\t') else {
            continue;
        };
        let is_variable = match var_raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" => true,
            "false" | "0" | "no" => false,
            _ => continue,
        };
        let target = if is_variable {
            &mut variable_families
        } else {
            &mut static_families
        };
        for alias in families_raw.split(',') {
            let name = alias.trim();
            if !name.is_empty() {
                target.insert(name.to_ascii_lowercase());
            }
        }
    }

    variable_families
        .into_iter()
        .filter(|name| !static_families.contains(name))
        .collect()
}

/// Detects preferred CJK fallback region from POSIX locale environment variables.
pub fn parse_cjk_region_from_locale_str(raw: &str) -> CjkRegion {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("zh_tw")
        || lower.starts_with("zh-tw")
        || lower.starts_with("zh_hk")
        || lower.starts_with("zh-hk")
        || lower.starts_with("zh_hant")
        || lower.starts_with("zh-hant")
    {
        CjkRegion::Tc
    } else if lower.starts_with("ja") {
        CjkRegion::Jp
    } else if lower.starts_with("ko") {
        CjkRegion::Kr
    } else {
        CjkRegion::Sc
    }
}

/// Pure, testable Linux UI font selector picking:
/// 1. A primary Latin UI sans family (preferring static multi-weight faces over variable-only).
/// 2. An ordered fallback chain placing static multi-weight CJK first, static single-weight CJK
///    second, variable-only CJK third (safety net against tofu), then emoji/symbols.
pub fn select_linux_ui_font_plan<F, S>(
    installed_names: &[String],
    variable_only: &HashSet<String, S>,
    mut has_distinct_bold: F,
    cjk_region: CjkRegion,
) -> Option<(String, Vec<String>)>
where
    F: FnMut(&str) -> bool,
    S: std::hash::BuildHasher,
{
    let mut sys_map: HashMap<String, &str> = HashMap::with_capacity(installed_names.len());
    for name in installed_names {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            sys_map
                .entry(trimmed.to_ascii_lowercase())
                .or_insert(trimmed);
        }
    }
    if sys_map.is_empty() {
        return None;
    }

    let mut bold_cache: HashMap<String, bool> = HashMap::new();
    let mut check_bold = |exact: &str| -> bool {
        let key = exact.to_ascii_lowercase();
        if let Some(&cached) = bold_cache.get(&key) {
            cached
        } else {
            let res = has_distinct_bold(exact);
            bold_cache.insert(key, res);
            res
        }
    };

    // Pass 1..4 primary selection: static+bold -> static -> bold -> any installed.
    let mut chosen_primary: Option<String> = None;
    for pass in 0..4 {
        for &candidate in LINUX_UI_PRIMARY_CANDIDATES {
            let key = candidate.to_ascii_lowercase();
            let Some(&exact) = sys_map.get(&key) else {
                continue;
            };
            let is_var_only = variable_only.contains(&key);
            let ok = match pass {
                0 => !is_var_only && check_bold(exact),
                1 => !is_var_only,
                2 => check_bold(exact),
                _ => true,
            };
            if ok {
                chosen_primary = Some(exact.to_string());
                break;
            }
        }
        if chosen_primary.is_some() {
            break;
        }
    }

    let primary = chosen_primary?;
    let primary_lower = primary.to_ascii_lowercase();

    // Partition CJK fallbacks into static multi-weight, static single-weight, and variable-only.
    let mut cjk_static_bold = Vec::new();
    let mut cjk_static_single = Vec::new();
    let mut cjk_var_only = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(primary_lower);

    for &candidate in linux_cjk_candidates(cjk_region) {
        let key = candidate.to_ascii_lowercase();
        let Some(&exact) = sys_map.get(&key) else {
            continue;
        };
        if !seen.insert(key.clone()) {
            continue;
        }
        if variable_only.contains(&key) {
            cjk_var_only.push(exact.to_string());
        } else if check_bold(exact) {
            cjk_static_bold.push(exact.to_string());
        } else {
            cjk_static_single.push(exact.to_string());
        }
    }

    let mut fallbacks = Vec::with_capacity(
        cjk_static_bold.len() + cjk_static_single.len() + cjk_var_only.len() + 4,
    );
    fallbacks.extend(cjk_static_bold);
    fallbacks.extend(cjk_static_single);
    fallbacks.extend(cjk_var_only);

    for &candidate in LINUX_UI_SYMBOL_EMOJI_CANDIDATES {
        let key = candidate.to_ascii_lowercase();
        let Some(&exact) = sys_map.get(&key) else {
            continue;
        };
        if seen.insert(key) {
            fallbacks.push(exact.to_string());
        }
    }

    Some((primary, fallbacks))
}

/// Returns the cached set of lowercase family names that are variable-only on Linux.
///
/// On macOS and Windows this always returns an empty set without spawning any subprocess.
pub fn linux_variable_only_families() -> &'static HashSet<String> {
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        static CACHE: OnceLock<HashSet<String>> = OnceLock::new();
        CACHE.get_or_init(detect_linux_variable_only_families)
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        static EMPTY: std::sync::OnceLock<HashSet<String>> = std::sync::OnceLock::new();
        EMPTY.get_or_init(HashSet::new)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn detect_linux_variable_only_families() -> HashSet<String> {
    let Ok(output) = std::process::Command::new("fc-list")
        .args(["--format=%{family}\t%{variable}\n"])
        .output()
    else {
        return HashSet::new();
    };
    if !output.status.success() {
        return HashSet::new();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_fc_list_variable_only_families(&stdout)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn detect_linux_cjk_preference() -> CjkRegion {
    for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            return parse_cjk_region_from_locale_str(&val);
        }
    }
    CjkRegion::Sc
}

/// Resolves the platform-appropriate root UI [`Font`].
///
/// - On macOS & Windows: returns `None` so GPUI uses native `.SystemUIFont` (SF Pro / Segoe UI).
/// - On Linux: resolves and caches once per process a real installed static UI sans primary paired
///   with an ordered CJK/symbol/emoji fallback chain (demoting variable-only fonts that
///   `gpui_renderer_wgpu 0.3.0` renders at Thin weight).
pub fn resolve_ui_font(text_system: &WindowTextSystem) -> Option<Font> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let _ = text_system;
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        static UI_FONT: OnceLock<Option<Font>> = OnceLock::new();
        UI_FONT
            .get_or_init(|| {
                let installed = text_system.all_font_names();
                let var_only = linux_variable_only_families();
                let cjk_region = detect_linux_cjk_preference();

                let (primary, fallbacks) = select_linux_ui_font_plan(
                    &installed,
                    var_only,
                    |family| {
                        let regular = Font {
                            family: SharedString::from(family.to_string()),
                            features: FontFeatures::default(),
                            fallbacks: None,
                            weight: FontWeight::NORMAL,
                            style: FontStyle::Normal,
                        };
                        let bold = Font {
                            weight: FontWeight::BOLD,
                            ..regular.clone()
                        };
                        let regular_id = text_system.resolve_font(&regular);
                        let bold_id = text_system.resolve_font(&bold);
                        if regular_id == bold_id {
                            return false;
                        }
                        text_system
                            .get_font_for_id(regular_id)
                            .is_some_and(|resolved| resolved.family.eq_ignore_ascii_case(family))
                    },
                    cjk_region,
                )?;

                Some(Font {
                    family: SharedString::from(primary),
                    features: FontFeatures::default(),
                    fallbacks: (!fallbacks.is_empty())
                        .then(|| FontFallbacks::from_fonts(fallbacks)),
                    weight: FontWeight::NORMAL,
                    style: FontStyle::Normal,
                })
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fc_list_identifies_variable_only_families_and_ignores_mixed_static() {
        let sample = "\
Noto Sans CJK SC,Noto Sans CJK SC VF\tTrue\n\
Noto Sans,Noto Sans Regular\tTrue\n\
Noto Sans\tFalse\n\
Cantarell\tTrue\n\
Ubuntu\tFalse\n\
WenQuanYi Micro Hei\tFalse\n\
BadLineWithoutTab\n\
Adwaita Sans\tunknown\n\
";
        let var_only = parse_fc_list_variable_only_families(sample);
        assert!(var_only.contains("noto sans cjk sc"));
        assert!(var_only.contains("noto sans cjk sc vf"));
        assert!(var_only.contains("cantarell"));
        // Noto Sans has a static face too, so it must NOT be treated as variable-only.
        assert!(!var_only.contains("noto sans"));
        assert!(!var_only.contains("ubuntu"));
        assert!(!var_only.contains("wenquanyi micro hei"));
        assert!(!var_only.contains("adwaita sans"));
    }

    #[test]
    fn select_linux_ui_font_plan_prefers_static_bold_and_demotes_vf_cjk() {
        let installed = vec![
            "Cantarell".to_string(),
            "Noto Sans".to_string(),
            "Noto Sans CJK SC".to_string(),
            "WenQuanYi Micro Hei".to_string(),
            "Noto Color Emoji".to_string(),
        ];
        let mut var_only = HashSet::new();
        var_only.insert("cantarell".to_string());
        var_only.insert("noto sans cjk sc".to_string());

        let (primary, fallbacks) = select_linux_ui_font_plan(
            &installed,
            &var_only,
            |f| matches!(f, "Noto Sans" | "Cantarell"),
            CjkRegion::Sc,
        )
        .expect("should resolve Linux UI font plan");

        // Static multi-weight Noto Sans beats variable-only Cantarell even though Cantarell is earlier.
        assert_eq!(primary, "Noto Sans");
        // Static WenQuanYi Micro Hei must precede variable-only Noto Sans CJK SC, while
        // Noto Sans CJK SC stays as a last-resort CJK fallback before emoji.
        assert_eq!(
            fallbacks,
            vec![
                "WenQuanYi Micro Hei",
                "Noto Sans CJK SC",
                "Noto Color Emoji"
            ]
        );
    }

    #[test]
    fn select_linux_ui_font_plan_prefers_static_noto_cjk_and_retains_vf_only_fallback() {
        // Static multi-weight Noto Sans CJK SC wins over single-weight WenQuanYi Micro Hei.
        let installed_static = vec![
            "Ubuntu".to_string(),
            "Noto Sans CJK SC".to_string(),
            "WenQuanYi Micro Hei".to_string(),
        ];
        let (primary, fallbacks) = select_linux_ui_font_plan(
            &installed_static,
            &HashSet::new(),
            |f| matches!(f, "Ubuntu" | "Noto Sans CJK SC"),
            CjkRegion::Sc,
        )
        .unwrap();
        assert_eq!(primary, "Ubuntu");
        assert_eq!(fallbacks, vec!["Noto Sans CJK SC", "WenQuanYi Micro Hei"]);

        // When VF-only CJK is the sole CJK font, it is retained to prevent tofu boxes.
        let installed_vf_only = vec!["Cantarell".to_string(), "Noto Sans CJK SC".to_string()];
        let mut var_only = HashSet::new();
        var_only.insert("cantarell".to_string());
        var_only.insert("noto sans cjk sc".to_string());
        let (primary, fallbacks) =
            select_linux_ui_font_plan(&installed_vf_only, &var_only, |_| true, CjkRegion::Sc)
                .unwrap();
        assert_eq!(primary, "Cantarell");
        assert_eq!(fallbacks, vec!["Noto Sans CJK SC"]);
    }

    #[test]
    fn select_linux_ui_font_plan_respects_cjk_region_order() {
        let installed = vec![
            "Inter".to_string(),
            "Noto Sans CJK SC".to_string(),
            "Noto Sans CJK TC".to_string(),
            "Noto Sans CJK JP".to_string(),
            "Noto Sans CJK KR".to_string(),
        ];
        let (_, fb_jp) =
            select_linux_ui_font_plan(&installed, &HashSet::new(), |_| true, CjkRegion::Jp)
                .unwrap();
        assert_eq!(fb_jp[0], "Noto Sans CJK JP");

        let (_, fb_tc) =
            select_linux_ui_font_plan(&installed, &HashSet::new(), |_| true, CjkRegion::Tc)
                .unwrap();
        assert_eq!(fb_tc[0], "Noto Sans CJK TC");

        let (_, fb_kr) =
            select_linux_ui_font_plan(&installed, &HashSet::new(), |_| true, CjkRegion::Kr)
                .unwrap();
        assert_eq!(fb_kr[0], "Noto Sans CJK KR");

        assert_eq!(
            parse_cjk_region_from_locale_str("zh_TW.UTF-8"),
            CjkRegion::Tc
        );
        assert_eq!(
            parse_cjk_region_from_locale_str("zh_HK.UTF-8"),
            CjkRegion::Tc
        );
        assert_eq!(
            parse_cjk_region_from_locale_str("ja_JP.UTF-8"),
            CjkRegion::Jp
        );
        assert_eq!(
            parse_cjk_region_from_locale_str("ko_KR.UTF-8"),
            CjkRegion::Kr
        );
        assert_eq!(
            parse_cjk_region_from_locale_str("en_US.UTF-8"),
            CjkRegion::Sc
        );
        assert_eq!(
            parse_cjk_region_from_locale_str("zh_CN.UTF-8"),
            CjkRegion::Sc
        );
    }
}
