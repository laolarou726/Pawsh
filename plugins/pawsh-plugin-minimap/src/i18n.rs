//! Bilingual `en` + `zh-CN` translation bundles for `pawsh.minimap`.

use pawsh_core::{Locale, TranslationBundle};

const EN: &[(&str, &str)] = &[
    ("minimap.tab.label", "Scrollbar & Minimap"),
    ("minimap.settings.title", "Terminal Scrollbar & Minimap"),
    ("minimap.settings.mode_section", "Scrollbar Style"),
    ("minimap.settings.mode_standard", "Standard"),
    ("minimap.settings.mode_minimap", "Minimap"),
    ("minimap.settings.width", "Minimap Width"),
    ("minimap.settings.opacity", "Opacity"),
    ("minimap.settings.reserve_space", "Reserve right-edge space"),
    (
        "minimap.settings.reserve_space_desc",
        "Keep text clear of the minimap rail",
    ),
    (
        "minimap.settings.search_markers",
        "Show search match markers",
    ),
    ("minimap.settings.decrease", "Decrease width"),
    ("minimap.settings.increase", "Increase width"),
    ("minimap.settings.reset", "Reset Defaults"),
];

const ZH_CN: &[(&str, &str)] = &[
    ("minimap.tab.label", "滚动条与小地图"),
    ("minimap.settings.title", "终端滚动条与小地图"),
    ("minimap.settings.mode_section", "滚动条模式"),
    ("minimap.settings.mode_standard", "标准滚动条"),
    ("minimap.settings.mode_minimap", "小地图模式"),
    ("minimap.settings.width", "小地图宽度"),
    ("minimap.settings.opacity", "不透明度"),
    ("minimap.settings.reserve_space", "预留右侧空间"),
    (
        "minimap.settings.reserve_space_desc",
        "让文本避开小地图区域",
    ),
    ("minimap.settings.search_markers", "显示搜索匹配标记"),
    ("minimap.settings.decrease", "减小宽度"),
    ("minimap.settings.increase", "增大宽度"),
    ("minimap.settings.reset", "恢复默认"),
];

const CMD_EN: &[(&str, &str)] = &[
    ("minimap.toggle.title", "Toggle Terminal Scrollbar Minimap"),
    (
        "minimap.toggle.desc",
        "Switch terminal scrollbar between Standard and Minimap modes",
    ),
];

const CMD_ZH_CN: &[(&str, &str)] = &[
    ("minimap.toggle.title", "切换终端滚动条小地图"),
    (
        "minimap.toggle.desc",
        "在标准滚动条与终端滚屏小地图模式之间切换",
    ),
];

pub const BUNDLES: &[TranslationBundle] = &[
    TranslationBundle::new("minimap", Locale::En, EN),
    TranslationBundle::new("minimap", Locale::ZhCn, ZH_CN),
    TranslationBundle::new("cmd", Locale::En, CMD_EN),
    TranslationBundle::new("cmd", Locale::ZhCn, CMD_ZH_CN),
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn en_and_zh_cn_have_exact_key_parity() {
        let en_keys: BTreeSet<&str> = EN.iter().map(|(k, _)| *k).collect();
        let zh_keys: BTreeSet<&str> = ZH_CN.iter().map(|(k, _)| *k).collect();
        assert_eq!(en_keys.len(), EN.len(), "duplicate EN keys");
        assert_eq!(zh_keys.len(), ZH_CN.len(), "duplicate zh-CN keys");
        assert_eq!(en_keys, zh_keys, "EN and zh-CN key mismatch");

        let cmd_en: BTreeSet<&str> = CMD_EN.iter().map(|(k, _)| *k).collect();
        let cmd_zh: BTreeSet<&str> = CMD_ZH_CN.iter().map(|(k, _)| *k).collect();
        assert_eq!(cmd_en.len(), CMD_EN.len(), "duplicate CMD_EN keys");
        assert_eq!(cmd_zh.len(), CMD_ZH_CN.len(), "duplicate CMD_ZH_CN keys");
        assert_eq!(cmd_en, cmd_zh, "CMD EN and zh-CN key mismatch");

        let reg = pawsh_core::I18nRegistry::new();
        reg.register_bundles(&pawsh_core::PluginId::new("pawsh.minimap"), BUNDLES);
        let en_snap = reg.snapshot();
        assert_eq!(en_snap.t("minimap.tab.label"), "Scrollbar & Minimap");
        assert_eq!(
            en_snap.t("cmd.minimap.toggle.title"),
            "Toggle Terminal Scrollbar Minimap"
        );
        reg.set_locale(Locale::ZhCn);
        let zh_snap = reg.snapshot();
        assert_eq!(zh_snap.t("minimap.tab.label"), "滚动条与小地图");
        assert_eq!(
            zh_snap.t("cmd.minimap.toggle.title"),
            "切换终端滚动条小地图"
        );
    }
}
