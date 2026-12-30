use pawsh_components::{IconSource, Tone};
use pawsh_config::AudioBellMode;
use pawsh_core::{I18nSnapshot, Locale};
use pawsh_ui::looks_like_i18n_key;
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};

use super::catalog_core::append_core_and_plugin_records;
use super::catalog_terminal::append_terminal_records;
use super::{
    IndexedSettingRecord, SettingsIndexFingerprint, SettingsSearchContext, SettingsSearchKind,
};

pub(super) fn compute_index_fingerprint(
    ctx: &SettingsSearchContext<'_>,
    plugin_config_revision: u64,
) -> SettingsIndexFingerprint {
    let mut tabs_h = FxHasher::default();
    for tab in ctx.ui_extensions.settings_tabs() {
        tab.id.hash(&mut tabs_h);
        tab.owner.hash(&mut tabs_h);
        tab.label.hash(&mut tabs_h);
        tab.priority.hash(&mut tabs_h);
        ctx.ui_extensions
            .settings_tab_description(&tab.id, ctx.view)
            .hash(&mut tabs_h);
        for sub in ctx.ui_extensions.settings_sub_sections(&tab.id, ctx.view) {
            sub.id.hash(&mut tabs_h);
            sub.title.hash(&mut tabs_h);
            sub.description.hash(&mut tabs_h);
            sub.keywords.hash(&mut tabs_h);
        }
    }
    for btn in ctx.ui_extensions.titlebar_buttons() {
        btn.id.hash(&mut tabs_h);
        btn.label.hash(&mut tabs_h);
        std::mem::discriminant(&btn.slot).hash(&mut tabs_h);
    }
    for panel in ctx.ui_extensions.dockable_side_panels() {
        panel.plugin_id.hash(&mut tabs_h);
        panel.default_dock.hash(&mut tabs_h);
    }

    let mut kb_h = FxHasher::default();
    ctx.view.commands.all().len().hash(&mut kb_h);
    for cmd in ctx.view.commands.all() {
        cmd.id.as_str().hash(&mut kb_h);
        cmd.title.hash(&mut kb_h);
    }
    ctx.keybindings_cfg.bindings.len().hash(&mut kb_h);
    for (k, v) in &ctx.keybindings_cfg.bindings {
        k.hash(&mut kb_h);
        std::mem::discriminant(v).hash(&mut kb_h);
        for ch in v.chords() {
            ch.hash(&mut kb_h);
        }
    }
    ctx.keybinding_conflicts.len().hash(&mut kb_h);

    let mut pl_h = FxHasher::default();
    ctx.view.plugin_descriptors.len().hash(&mut pl_h);
    for d in ctx.view.plugin_descriptors {
        d.manifest.id.as_str().hash(&mut pl_h);
        d.enabled.hash(&mut pl_h);
        std::mem::discriminant(&d.state).hash(&mut pl_h);
    }

    let mut dyn_h = FxHasher::default();
    ctx.view.terminal_settings.font_chain().hash(&mut dyn_h);
    ctx.view.terminal_settings.font_features.hash(&mut dyn_h);
    ctx.view.terminal_settings.term.hash(&mut dyn_h);
    ctx.view.terminal_settings.word_separators.hash(&mut dyn_h);
    ctx.view
        .terminal_settings
        .default_working_dir
        .hash(&mut dyn_h);
    match &ctx.view.terminal_settings.audio_bell {
        AudioBellMode::Off => 0u8.hash(&mut dyn_h),
        AudioBellMode::System => 1u8.hash(&mut dyn_h),
        AudioBellMode::Custom(p) => {
            2u8.hash(&mut dyn_h);
            p.hash(&mut dyn_h);
        }
    }
    ctx.local_profiles.profiles.len().hash(&mut dyn_h);
    for p in &ctx.local_profiles.profiles {
        p.id.hash(&mut dyn_h);
        p.name.hash(&mut dyn_h);
    }
    ctx.log_config.log_dir.hash(&mut dyn_h);
    ctx.log_dir.hash(&mut dyn_h);
    ctx.update_snapshot.current_version.hash(&mut dyn_h);
    ctx.update_settings.skipped_version.hash(&mut dyn_h);
    std::mem::discriminant(&ctx.update_snapshot.status).hash(&mut dyn_h);

    SettingsIndexFingerprint {
        i18n_revision: ctx.view.i18n.revision(),
        theme_gen: ctx.view.theme.theme_gen,
        plugin_config_revision,
        tabs_hash: tabs_h.finish(),
        commands_kb_hash: kb_h.finish(),
        plugins_hash: pl_h.finish(),
        dynamic_core_hash: dyn_h.finish(),
    }
}

/// Resolves an i18n key or literal string into `(active_locale_display, all_locale_values)`.
pub(super) fn resolve_bilingual(raw: &str, i18n: &I18nSnapshot) -> (String, Vec<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (String::new(), Vec::new());
    }
    if !looks_like_i18n_key(trimmed) {
        return (trimmed.to_string(), vec![trimmed.to_string()]);
    }
    let display = i18n.t(trimmed).into_owned();
    let mut all = Vec::with_capacity(Locale::ALL.len());
    for loc in Locale::ALL {
        if let Some(val) = i18n.get_exact(loc, trimmed)
            && !val.trim().is_empty()
            && !all.iter().any(|s| s == val)
        {
            all.push(val.to_string());
        }
    }
    if all.is_empty() {
        all.push(display.clone());
    }
    (display, all)
}

pub(super) fn push_alt_unique(alts: &mut Vec<(String, String)>, text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let lower = trimmed.to_lowercase();
    if !alts.iter().any(|(_, l)| l == &lower) {
        alts.push((trimmed.to_string(), lower));
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal search index record constructor"
)]
pub(super) fn make_record(
    kind: SettingsSearchKind,
    tab_id: &str,
    tab_label_display: &str,
    tab_icon: Option<IconSource>,
    anchor_id: Option<&str>,
    section_raw: Option<&str>,
    title_raw: &str,
    desc_raw: Option<&str>,
    extra_keywords: &[String],
    tab_bilingual: &[String],
    i18n: &I18nSnapshot,
) -> IndexedSettingRecord {
    let (title_display, title_all) = resolve_bilingual(title_raw, i18n);
    let title_lower = title_display.to_lowercase();

    let (section_label, section_all) = match section_raw {
        Some(raw) if !raw.trim().is_empty() => {
            let (disp, all) = resolve_bilingual(raw, i18n);
            (Some(disp), all)
        }
        _ => (None, Vec::new()),
    };
    let section_lower = section_label.as_deref().map_or_default(str::to_lowercase);

    let (description, desc_all) = match desc_raw {
        Some(raw) if !raw.trim().is_empty() => {
            let (disp, all) = resolve_bilingual(raw, i18n);
            (Some(disp), all)
        }
        _ => (None, Vec::new()),
    };
    let description_lower = description.as_deref().map_or_default(str::to_lowercase);

    let mut alt_titles = Vec::new();
    let mut alt_texts = Vec::new();
    for v in title_all {
        if v.to_lowercase() != title_lower {
            push_alt_unique(&mut alt_titles, &v);
            push_alt_unique(&mut alt_texts, &v);
        }
    }
    for v in section_all {
        if v.to_lowercase() != section_lower {
            push_alt_unique(&mut alt_texts, &v);
        }
    }
    for v in desc_all {
        if v.to_lowercase() != description_lower {
            push_alt_unique(&mut alt_texts, &v);
        }
    }
    for v in tab_bilingual {
        push_alt_unique(&mut alt_texts, v);
    }
    for kw in extra_keywords {
        let (_, vals) = resolve_bilingual(kw, i18n);
        for v in vals {
            push_alt_unique(&mut alt_texts, &v);
        }
    }

    let tab_label_lower = tab_label_display.to_lowercase();
    let mut combined_lower = String::with_capacity(
        tab_label_lower.len()
            + section_lower.len()
            + title_lower.len()
            + description_lower.len()
            + 64,
    );
    combined_lower.push_str(&tab_label_lower);
    combined_lower.push(' ');
    combined_lower.push_str(&section_lower);
    combined_lower.push(' ');
    combined_lower.push_str(&title_lower);
    combined_lower.push(' ');
    combined_lower.push_str(&description_lower);
    for (_, al) in &alt_texts {
        combined_lower.push(' ');
        combined_lower.push_str(al);
    }

    IndexedSettingRecord {
        kind,
        tab_id: tab_id.to_string(),
        tab_label: tab_label_display.to_string(),
        tab_label_lower,
        tab_icon,
        anchor_id: anchor_id.map(ToString::to_string),
        section_label,
        section_lower,
        title: title_display,
        title_lower,
        alt_titles,
        description,
        description_lower,
        alt_texts,
        combined_lower,
        badge_text: None,
        badge_tone: Tone::Neutral,
        prefill_sub_query: None,
        is_tab_overview: false,
    }
}

pub(super) fn core_tab_bilingual(key: impl pawsh_core::MessageKey) -> Vec<String> {
    let mut out = Vec::with_capacity(Locale::ALL.len());
    for loc in Locale::ALL {
        let s = key.resolve_static(loc).to_string();
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

pub(super) fn build_settings_search_index(
    ctx: &SettingsSearchContext<'_>,
) -> Vec<IndexedSettingRecord> {
    let i18n = ctx.view.i18n.as_ref();
    let mut out = Vec::with_capacity(320);
    append_terminal_records(ctx, i18n, &mut out);
    append_core_and_plugin_records(ctx, i18n, &mut out);
    out
}
