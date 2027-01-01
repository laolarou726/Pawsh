//! Competitor SSH Host Importer modal wizard (`OverlayId("pawsh.ssh.import_hosts")`).
//!
//! Backed by Wave 1 [`pawsh_ssh::importers`] supporting all 6 competitor ecosystems:
//! - **Termius** (JSON & CSV)
//! - **Tabby** (`config.yaml`)
//! - **MobaXterm** (`.mxtsessions`)
//! - **Xshell** (`.xsh` file or folder)
//! - **PuTTY** (`.reg` file & native Windows Registry query)
//! - **FinalShell** (`conn/*.json` file or folder)

use crate::PLUGIN_ID;
use crate::i18n::{SshKey, localize, localize_fmt};
use crate::plugin::SshSharedState;
use crate::state::{SshInputFocus, SshUiMessage, SshUiState};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, canvas, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{
    ImportReport, ImportSourceFormat, ImportWarning, ImportedAuthHint, ImportedHost, ProfileId,
    SshConfigLoader, SshProfile, detect_import_format, import_from_path, import_from_str,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, Chip, ControlSize, Divider, EmptyState,
    Modal, SectionHeader, SegmentedControl, SegmentedItem, TextInput, Tone, VirtualList,
};
use pawsh_ui::motion::{MotionPolicy, SmoothScrollExt};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, IconName, ResolvedTheme, WorkspaceRenderView, browse_file_or_dir_input_row,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

#[inline]
const fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

/// Source format selector choice in the Competitor Host Importer modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImportFormatChoice {
    #[default]
    Auto = 0,
    TermiusJson = 1,
    TermiusCsv = 2,
    TabbyYaml = 3,
    MobaXterm = 4,
    Xshell = 5,
    PuttyReg = 6,
    PuttyRegistry = 7,
    FinalShell = 8,
}

impl ImportFormatChoice {
    pub const ALL: [Self; 9] = [
        Self::Auto,
        Self::TermiusJson,
        Self::TermiusCsv,
        Self::TabbyYaml,
        Self::MobaXterm,
        Self::Xshell,
        Self::PuttyReg,
        Self::PuttyRegistry,
        Self::FinalShell,
    ];

    pub const fn to_source_format(self) -> Option<ImportSourceFormat> {
        match self {
            Self::Auto => None,
            Self::TermiusJson => Some(ImportSourceFormat::TermiusJson),
            Self::TermiusCsv => Some(ImportSourceFormat::TermiusCsv),
            Self::TabbyYaml => Some(ImportSourceFormat::TabbyYaml),
            Self::MobaXterm => Some(ImportSourceFormat::MobaXterm),
            Self::Xshell => Some(ImportSourceFormat::Xshell),
            Self::PuttyReg => Some(ImportSourceFormat::PuttyReg),
            Self::PuttyRegistry => Some(ImportSourceFormat::PuttyRegistry),
            Self::FinalShell => Some(ImportSourceFormat::FinalShell),
        }
    }

    pub const fn message_key(self) -> SshKey {
        match self {
            Self::Auto => SshKey::ImportFmtAuto,
            Self::TermiusJson => SshKey::ImportFmtTermiusJson,
            Self::TermiusCsv => SshKey::ImportFmtTermiusCsv,
            Self::TabbyYaml => SshKey::ImportFmtTabby,
            Self::MobaXterm => SshKey::ImportFmtMobaXterm,
            Self::Xshell => SshKey::ImportFmtXshell,
            Self::PuttyReg => SshKey::ImportFmtPuttyReg,
            Self::PuttyRegistry => SshKey::ImportFmtPuttyRegistry,
            Self::FinalShell => SshKey::ImportFmtFinalShell,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }
}

/// Input mode for providing competitor export data.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImportInputMode {
    #[default]
    Path = 0,
    Paste = 1,
}

/// Focusable text fields inside the Competitor Host Importer modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImportHostsField {
    SourcePath = 0,
    PasteContent = 1,
}

/// Conflict policy when an imported host matches an existing saved SSH profile.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DuplicatePolicy {
    #[default]
    SkipExisting = 0,
    OverwriteMatching = 1,
    KeepBothRename = 2,
}

/// Single discovered host row inside the importer preview list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPreviewEntry {
    pub host: ImportedHost,
    pub selected: bool,
    pub is_duplicate: bool,
    pub duplicate_profile_id: Option<ProfileId>,
}

/// Aggregate result of committing selected imported hosts into [`SshSharedState`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportMergeSummary {
    pub added: usize,
    pub overwritten: usize,
    pub skipped_duplicates: usize,
}

impl ImportMergeSummary {
    pub const fn changed_any(self) -> bool {
        self.added > 0 || self.overwritten > 0
    }
}

/// Transient feedback banner displayed in the Competitor Host Importer modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportBanner {
    pub tone: Tone,
    pub message: String,
}

/// Interactive state for the Competitor SSH Host Importer modal wizard.
#[derive(Clone, Debug, Default)]
pub struct HostImporterUiState {
    pub format_choice: ImportFormatChoice,
    pub input_mode: ImportInputMode,
    pub source_path: String,
    pub paste_content: String,
    pub detected_format: Option<ImportSourceFormat>,
    pub preview_entries: Vec<ImportPreviewEntry>,
    pub skipped_count: usize,
    pub warnings: Vec<ImportWarning>,
    pub duplicate_policy: DuplicatePolicy,
    pub has_previewed: bool,
    pub error: Option<String>,
    pub banner: Option<ImportBanner>,
    pub last_merge_summary: Option<ImportMergeSummary>,
}

impl HostImporterUiState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn field_value(&self, field: ImportHostsField) -> &str {
        match field {
            ImportHostsField::SourcePath => &self.source_path,
            ImportHostsField::PasteContent => &self.paste_content,
        }
    }

    pub fn field_value_mut(&mut self, field: ImportHostsField) -> &mut String {
        match field {
            ImportHostsField::SourcePath => &mut self.source_path,
            ImportHostsField::PasteContent => &mut self.paste_content,
        }
    }

    pub fn active_field(&self) -> ImportHostsField {
        match self.input_mode {
            ImportInputMode::Path => ImportHostsField::SourcePath,
            ImportInputMode::Paste => ImportHostsField::PasteContent,
        }
    }

    pub fn clear_preview(&mut self) {
        self.detected_format = None;
        self.preview_entries.clear();
        self.skipped_count = 0;
        self.warnings.clear();
        self.has_previewed = false;
        self.error = None;
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// Best-effort live format detection from current path/paste inputs (for badge hint before Preview).
    pub fn live_detected_format(&self) -> Option<ImportSourceFormat> {
        if let Some(explicit) = self.format_choice.to_source_format() {
            return Some(explicit);
        }
        if let Some(prev) = self.detected_format {
            return Some(prev);
        }
        match self.input_mode {
            ImportInputMode::Path => {
                let raw = self.source_path.trim();
                if raw.is_empty() {
                    None
                } else {
                    detect_import_format(Some(Path::new(raw)), "")
                }
            }
            ImportInputMode::Paste => detect_import_format(None, &self.paste_content),
        }
    }

    pub fn selected_count(&self) -> usize {
        self.preview_entries.iter().filter(|e| e.selected).count()
    }

    pub fn duplicate_count(&self) -> usize {
        self.preview_entries
            .iter()
            .filter(|e| e.is_duplicate)
            .count()
    }

    pub fn toggle_host_selected(&mut self, idx: usize) {
        if let Some(entry) = self.preview_entries.get_mut(idx) {
            entry.selected = !entry.selected;
            self.error = None;
        }
    }

    pub fn set_all_selected(&mut self, selected: bool) {
        for entry in &mut self.preview_entries {
            entry.selected = selected;
        }
        self.error = None;
    }

    /// Parses the currently configured source (path, pasted text, or Windows PuTTY registry)
    /// and populates the preview list with duplicate indicators against `existing_saved`.
    pub fn run_preview(&mut self, existing_saved: &[Arc<SshProfile>]) -> Result<(), String> {
        self.error = None;
        self.banner = None;

        if self.format_choice == ImportFormatChoice::PuttyRegistry {
            return self.run_windows_putty_registry_preview(existing_saved);
        }

        let explicit = self.format_choice.to_source_format();
        let report = match self.input_mode {
            ImportInputMode::Path => {
                let raw = self.source_path.trim();
                if raw.is_empty() {
                    let msg = localize(SshKey::ImportErrPathRequired);
                    self.error = Some(msg.clone());
                    return Err(msg);
                }
                let path = expand_tilde_path(raw);
                import_from_path(&path, explicit).map_err(|e| {
                    let msg = e.to_string();
                    self.error = Some(msg.clone());
                    msg
                })?
            }
            ImportInputMode::Paste => {
                if self.paste_content.trim().is_empty() {
                    let msg = localize(SshKey::ImportErrPasteRequired);
                    self.error = Some(msg.clone());
                    return Err(msg);
                }
                import_from_str(explicit, &self.paste_content, None).map_err(|e| {
                    let msg = e.to_string();
                    self.error = Some(msg.clone());
                    msg
                })?
            }
        };

        self.apply_report(report, existing_saved);
        Ok(())
    }

    /// Queries the native Windows PuTTY Registry (`HKCU\Software\SimonTatham\PuTTY\Sessions`)
    /// on Windows, or returns a clear localized unsupported message on non-Windows platforms.
    pub fn run_windows_putty_registry_preview(
        &mut self,
        existing_saved: &[Arc<SshProfile>],
    ) -> Result<(), String> {
        self.error = None;
        self.banner = None;

        #[cfg(windows)]
        {
            let report = pawsh_ssh::importers::putty::import_putty_from_windows_registry()
                .map_err(|e| {
                    let msg = e.to_string();
                    self.error = Some(msg.clone());
                    msg
                })?;
            self.apply_report(report, existing_saved);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = existing_saved;
            let msg = localize(SshKey::ImportErrRegistryWindowsOnly);
            self.error = Some(msg.clone());
            Err(msg)
        }
    }

    /// Populates preview rows from an [`ImportReport`] and marks duplicates against `existing_saved`.
    pub fn apply_report(&mut self, report: ImportReport, existing_saved: &[Arc<SshProfile>]) {
        let default_user = default_import_username();
        self.detected_format = report.format;
        self.skipped_count = report.skipped;
        self.warnings = report.warnings;
        self.has_previewed = true;
        self.error = None;
        self.preview_entries = report
            .hosts
            .into_iter()
            .map(|host| {
                let dup_id = find_duplicate_profile_id(&host, &default_user, existing_saved);
                ImportPreviewEntry {
                    is_duplicate: dup_id.is_some(),
                    duplicate_profile_id: dup_id,
                    host,
                    selected: true,
                }
            })
            .collect();
    }

    /// Recomputes duplicate flags against the latest `existing_saved` inventory.
    pub fn refresh_duplicate_flags(&mut self, existing_saved: &[Arc<SshProfile>]) {
        let default_user = default_import_username();
        for entry in &mut self.preview_entries {
            let dup_id = find_duplicate_profile_id(&entry.host, &default_user, existing_saved);
            entry.is_duplicate = dup_id.is_some();
            entry.duplicate_profile_id = dup_id;
        }
    }

    /// Commits all selected preview entries into `shared` respecting `duplicate_policy` and
    /// `~/.ssh/config` sync settings.
    pub fn commit_import(
        &mut self,
        shared: &mut SshSharedState,
    ) -> Result<ImportMergeSummary, String> {
        self.error = None;
        let selected_indices: Vec<usize> = self
            .preview_entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.selected)
            .map(|(i, _)| i)
            .collect();

        if selected_indices.is_empty() {
            let msg = localize(SshKey::ImportErrNothingSelected);
            self.error = Some(msg.clone());
            return Err(msg);
        }

        let default_user = default_import_username();
        let sync_new_hosts = shared.should_sync_new_hosts();
        let sync_enabled = shared.ssh_config_sync.enabled;
        let mut summary = ImportMergeSummary::default();

        // Track existing display names (lowercased) so KeepBothRename produces unique names
        // even when multiple imported entries collide with existing or earlier imported hosts.
        let mut used_names: HashSet<String> = shared
            .saved_profiles
            .iter()
            .map(|p| p.name.trim().to_ascii_lowercase())
            .collect();

        for idx in selected_indices {
            let host = self.preview_entries[idx].host.clone();
            let dup_id = find_duplicate_profile_id(&host, &default_user, &shared.saved_profiles);

            match (dup_id, self.duplicate_policy) {
                (Some(_), DuplicatePolicy::SkipExisting) => {
                    summary.skipped_duplicates += 1;
                }
                (Some(existing_id), DuplicatePolicy::OverwriteMatching) => {
                    let mut profile = host.into_ssh_profile(&default_user);
                    let existing_meta = shared
                        .saved_profiles
                        .iter()
                        .find(|p| p.id == existing_id)
                        .map(|existing| {
                            (
                                existing.favorite,
                                existing.sync_with_ssh_config,
                                existing.ssh_config_alias.clone(),
                                existing.ssh_config_file.clone(),
                            )
                        });
                    profile.id = existing_id;
                    let (prev_alias, prev_file) =
                        if let Some((fav, was_synced, old_alias, old_file)) = existing_meta {
                            profile.favorite = fav;
                            profile.sync_with_ssh_config =
                                sync_enabled && (was_synced || sync_new_hosts);
                            profile.ssh_config_file.clone_from(&old_file);
                            (old_alias, old_file)
                        } else {
                            profile.sync_with_ssh_config = sync_new_hosts;
                            (None, None)
                        };
                    used_names.insert(profile.name.trim().to_ascii_lowercase());
                    if profile.sync_with_ssh_config {
                        shared.upsert_profile_with_sync(
                            profile,
                            prev_alias.as_deref(),
                            prev_file.as_deref(),
                        );
                    } else {
                        shared.upsert_saved_profile(profile);
                    }
                    summary.overwritten += 1;
                }
                (Some(_), DuplicatePolicy::KeepBothRename) => {
                    let mut profile = host.into_ssh_profile(&default_user);
                    let unique = generate_unique_host_name(&profile.name, &used_names);
                    used_names.insert(unique.trim().to_ascii_lowercase());
                    profile.name = unique;
                    profile.sync_with_ssh_config = sync_new_hosts;
                    if profile.sync_with_ssh_config {
                        shared.upsert_profile_with_sync(profile, None, None);
                    } else {
                        shared.upsert_saved_profile(profile);
                    }
                    summary.added += 1;
                }
                (None, _) => {
                    let mut profile = host.into_ssh_profile(&default_user);
                    used_names.insert(profile.name.trim().to_ascii_lowercase());
                    profile.sync_with_ssh_config = sync_new_hosts;
                    if profile.sync_with_ssh_config {
                        shared.upsert_profile_with_sync(profile, None, None);
                    } else {
                        shared.upsert_saved_profile(profile);
                    }
                    summary.added += 1;
                }
            }
        }

        self.refresh_duplicate_flags(&shared.saved_profiles);
        self.last_merge_summary = Some(summary);

        let msg = localize_fmt(SshKey::merge_summary(
            summary.added,
            summary.overwritten,
            summary.skipped_duplicates,
        ));
        self.banner = Some(ImportBanner {
            tone: if summary.changed_any() {
                Tone::Success
            } else {
                Tone::Warning
            },
            message: msg,
        });

        Ok(summary)
    }
}

/// Returns the default OS username fallback used when an imported host omits a username.
pub fn default_import_username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "root".to_string())
}

fn find_duplicate_profile_id(
    host: &ImportedHost,
    default_username: &str,
    existing_saved: &[Arc<SshProfile>],
) -> Option<ProfileId> {
    let imp_name = host.name.trim();
    let imp_host = host.host.trim();
    let imp_port = if host.port == 0 { 22 } else { host.port };
    let imp_user = host
        .username
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_username);

    // Match by exact case-insensitive display name first, then by normalized (host, port, user).
    if !imp_name.is_empty()
        && let Some(hit) = existing_saved
            .iter()
            .find(|p| p.name.trim().eq_ignore_ascii_case(imp_name))
    {
        return Some(hit.id.clone());
    }

    existing_saved
        .iter()
        .find(|p| {
            p.host.trim().eq_ignore_ascii_case(imp_host)
                && p.port == imp_port
                && p.username.trim().eq_ignore_ascii_case(imp_user)
        })
        .map(|p| p.id.clone())
}

fn generate_unique_host_name(base: &str, used_lower: &HashSet<String>) -> String {
    let clean = base.trim();
    let stem = if clean.is_empty() { "host" } else { clean };
    let mut n = 2usize;
    loop {
        let candidate = format!("{stem} ({n})");
        if !used_lower.contains(&candidate.to_ascii_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

fn expand_tilde_path(raw: &str) -> PathBuf {
    let home =
        SshConfigLoader::default_path().and_then(|p| p.parent()?.parent().map(Path::to_path_buf));
    pawsh_core::fs::expand_tilde_with_home(raw.trim().trim_matches('"'), home.as_deref())
}

fn format_imported_address(host: &ImportedHost, default_user: &str) -> String {
    let user = host
        .username
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_user);
    let port = if host.port == 0 { 22 } else { host.port };
    if port == 22 {
        format!("{user}@{}", host.host)
    } else {
        format!("{user}@{}:{port}", host.host)
    }
}

const fn auth_hint_key(hint: &ImportedAuthHint) -> SshKey {
    match hint {
        ImportedAuthHint::Auto => SshKey::ImportAuthAuto,
        ImportedAuthHint::Agent => SshKey::ImportAuthAgent,
        ImportedAuthHint::Password => SshKey::ImportAuthPassword,
        ImportedAuthHint::PrivateKey { .. } => SshKey::ImportAuthPrivateKey,
        ImportedAuthHint::KeyboardInteractive => SshKey::ImportAuthKbi,
    }
}

/// Renders the centered Z5 Competitor SSH Host Importer modal wizard.
pub fn render_host_importer_modal(
    ui_state: &SshUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let imp = &ui_state.host_importer;

    let card_w = 660.0_f32;
    let modal_max_h = 680.0_f32;

    // 1. Format selector chips (Auto-Detect default + all competitor formats)
    let mut format_chips = div().flex().flex_row().flex_wrap().gap(px(5.0));
    for choice in ImportFormatChoice::ALL {
        let active = imp.format_choice == choice;
        let fmt_sink = Rc::clone(sink);
        format_chips = format_chips.child(
            Chip::new(
                ("ssh-import-fmt", choice as usize),
                view.msg(choice.message_key()),
                ct,
            )
            .tone(Tone::Accent)
            .active(active)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |window, cx| {
                fmt_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SetImportFormat(choice)),
                    window,
                    cx,
                );
            }),
        );
    }

    // 2. Input mode switcher (File/Folder Path vs Paste Content)
    let mode_sink = Rc::clone(sink);
    let modes = [ImportInputMode::Path, ImportInputMode::Paste];
    let mode_idx = modes.iter().position(|&m| m == imp.input_mode).unwrap_or(0);
    let mode_seg = SegmentedControl::new(
        "ssh-import-mode-seg",
        vec![
            SegmentedItem::new(view.msg(SshKey::ImportModePath)).icon(IconName::Folder),
            SegmentedItem::new(view.msg(SshKey::ImportModePaste)).icon(IconName::ClipboardPaste),
        ],
        mode_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&mode) = modes.get(idx) {
            mode_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SetImportInputMode(mode)),
                window,
                cx,
            );
        }
    });

    // 3. Input control area
    let input_area: AnyElement = match imp.input_mode {
        ImportInputMode::Path => render_path_input(ui_state, theme, view, motion, sink),
        ImportInputMode::Paste => render_paste_input(ui_state, theme, view, motion, sink),
    };

    // Action row: Preview + optional Windows Registry reader + live detected format badge
    let preview_sink = Rc::clone(sink);
    let mut action_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0));

    let left_btns = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(
            Button::new(
                "ssh-import-preview-btn",
                view.msg(SshKey::ImportPreviewBtn),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Search)
            .motion(motion)
            .on_click(move |window, cx| {
                preview_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::PreviewImport),
                    window,
                    cx,
                );
            }),
        );

    #[cfg(windows)]
    let left_btns = {
        let reg_sink = Rc::clone(sink);
        left_btns.child(
            Button::new(
                "ssh-import-putty-reg-btn",
                view.msg(SshKey::ImportReadWindowsRegistry),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::Server)
            .motion(motion)
            .on_click(move |window, cx| {
                reg_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::PreviewWindowsPuttyRegistry,
                    ),
                    window,
                    cx,
                );
            }),
        )
    };

    action_row = action_row.child(left_btns);
    if let Some(detected) = imp.live_detected_format() {
        let label = view.fmt(SshKey::detected_format(detected.display_name()));
        action_row = action_row.child(Badge::new(label, ct).tone(Tone::Accent));
    }

    let mut body = div()
        .id("ssh-import-body")
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(SectionHeader::new(
            view.msg(SshKey::ImportSectionFormat),
            ct,
        ))
        .child(format_chips)
        .child(mode_seg)
        .child(input_area)
        .child(action_row);

    if let Some(ref banner) = imp.banner {
        let dismiss_sink = Rc::clone(sink);
        body = body.child(
            Banner::new("ssh-import-banner", banner.message.clone(), ct)
                .tone(banner.tone)
                .motion(motion)
                .dismiss(IconName::Close, move |window, cx| {
                    dismiss_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::DismissImportBanner),
                        window,
                        cx,
                    );
                }),
        );
    }

    if let Some(ref err) = imp.error {
        body = body.child(
            Banner::new("ssh-import-error", err.clone(), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    // 4. Preview results (discovered hosts + warnings + duplicate policy)
    if imp.has_previewed {
        body = body
            .child(Divider::horizontal(ct))
            .child(render_preview_section(imp, view, motion, sink));
    }

    // Footer
    let close_sink = Rc::clone(sink);
    let merge_sink = Rc::clone(sink);
    let selected_count = imp.selected_count();
    let merge_label = view.fmt(SshKey::merge_btn(selected_count));

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(8.0))
        .child(
            Button::new("ssh-import-close", view.msg(SshKey::EditorCancel), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(move |window, cx| {
                    close_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CloseHostImporter),
                        window,
                        cx,
                    );
                }),
        )
        .child(
            Button::new("ssh-import-commit", merge_label, ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::FileInput)
                .disabled(selected_count == 0)
                .motion(motion)
                .on_click(move |window, cx| {
                    merge_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CommitHostImport),
                        window,
                        cx,
                    );
                }),
        );

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_IMPORT_HOSTS);
    let dismiss_sink = Rc::clone(sink);

    let mut modal = Modal::new("ssh-import-card-enter", ct)
        .width(card_w)
        .max_width(660.0)
        .max_height(modal_max_h)
        .scrollable(true)
        .icon(IconName::FileInput)
        .title(view.msg(SshKey::ImportTitle))
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(SshKey::TooltipClose))
        .motion(motion)
        .footer(footer)
        .child(body);

    if !exiting {
        modal = modal.on_dismiss(move |window, cx| {
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CloseHostImporter),
                window,
                cx,
            );
        });
    }

    let mut wrapper = div().id("ssh-import-scrim").absolute().inset_0();
    if !exiting {
        wrapper = wrapper
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    wrapper
        .child(modal.interactive(!exiting))
        .into_any_element()
}

fn render_path_input(
    ui_state: &SshUiState,
    theme: &ResolvedTheme,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let focus = SshInputFocus::ImportHosts(ImportHostsField::SourcePath);
    let is_focused = ui_state.focused_input == Some(focus);
    let (sel_anchor, sel_cursor) = ui_state.input_selection(focus);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let browse_sink = Rc::clone(sink);

    let input = TextInput::new(
        "ssh-import-source-path",
        ui_state.host_importer.source_path.clone(),
        ct,
    )
    .selection(sel_anchor, sel_cursor)
    .placeholder(view.msg(SshKey::ImportPlaceholderPath))
    .focused(is_focused)
    .size(ControlSize::Md)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_sink(
            HostAction::plugin_message(PLUGIN_ID, SshUiMessage::FocusInput(Some(focus))),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SshUiMessage::SetInputSelection {
                    focus,
                    anchor,
                    cursor,
                },
            ),
            window,
            cx,
        );
    });

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if is_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(view.msg(SshKey::ImportFieldPath)),
        )
        .child(
            browse_file_or_dir_input_row(
                "ssh-import-source-path",
                input,
                None,
                None,
                view.i18n,
                ct,
                move |chosen, window, cx| {
                    browse_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetImportSourcePath(chosen),
                        ),
                        window,
                        cx,
                    );
                },
            )
            .size(ControlSize::Md)
            .motion(motion),
        )
        .into_any_element()
}

fn render_paste_input(
    ui_state: &SshUiState,
    theme: &ResolvedTheme,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let focus = SshInputFocus::ImportHosts(ImportHostsField::PasteContent);
    let is_focused = ui_state.focused_input == Some(focus);
    let text = &ui_state.host_importer.paste_content;
    let focus_sink = Rc::clone(sink);
    let paste_sink = Rc::clone(sink);
    let clear_sink = Rc::clone(sink);

    let line_count = if text.is_empty() {
        0
    } else {
        text.lines().count().max(1)
    };
    let char_count = text.chars().count();
    let stats_text = view.fmt(SshKey::paste_stats(line_count, char_count));

    let border_color = if is_focused {
        theme.accent
    } else {
        ct.border_subtle
    };

    let preview_display: SharedString = if text.is_empty() {
        view.msg(SshKey::ImportPlaceholderPaste)
    } else {
        // Bound rendered preview snippet to keep GPUI text shaping instant on huge exports.
        let max_preview_chars = 6_000;
        if char_count > max_preview_chars {
            let mut truncated: String = text.chars().take(max_preview_chars).collect();
            truncated.push_str("\n…");
            truncated.into()
        } else {
            text.clone().into()
        }
    };

    let paste_ime_probe = is_focused.then(|| {
        let (_, cursor_byte) = ui_state.input_selection(focus);
        let text_for_ime = text.clone();
        let font_px = view.scale().to_px_f32(11.0);
        let line_h = (font_px * 1.35).ceil();
        let char_adv = (font_px * 0.6).max(4.0);
        canvas(
            move |bounds, window, cx| {
                let seq = pawsh_ui::next_text_input_focus_seq(cx);
                if let Some(rect) = pawsh_ui::compute_multiline_ime_caret_bounds(
                    bounds,
                    &text_for_ime,
                    cursor_byte,
                    8.0,
                    line_h,
                    char_adv,
                ) {
                    pawsh_ui::report_focused_text_input_ime_rect(rect, seq, window, cx);
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0()
    });

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(140.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if is_focused {
                            theme.accent
                        } else {
                            theme.text_muted
                        })
                        .child(view.msg(SshKey::ImportFieldPaste)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .text_size(ui_rem(10.5))
                                .text_color(theme.text_muted)
                                .child(stats_text),
                        )
                        .child(
                            Button::new(
                                "ssh-import-paste-clip",
                                view.msg(SshKey::ImportPasteClipboard),
                                ct,
                            )
                            .variant(ButtonVariant::Secondary)
                            .size(ControlSize::Xs)
                            .icon(IconName::ClipboardPaste)
                            .motion(motion)
                            .on_click(move |window, cx| {
                                if let Some(clip) =
                                    cx.read_from_clipboard().and_then(|item| item.text())
                                {
                                    paste_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            SshUiMessage::SetImportPasteContent(clip),
                                        ),
                                        window,
                                        cx,
                                    );
                                }
                            }),
                        )
                        .child(
                            Button::new(
                                "ssh-import-clear-paste",
                                view.msg(SshKey::EditorClear),
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .disabled(text.is_empty())
                            .motion(motion)
                            .on_click(move |window, cx| {
                                clear_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SshUiMessage::ClearImportPasteContent,
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                ),
        )
        .child(
            div()
                .id("ssh-import-paste-box")
                .relative()
                .w_full()
                .min_h(ui_rem(96.0))
                .max_h(ui_rem(156.0))
                .overflow_y_scroll()
                .p(px(8.0))
                .rounded(px(ct.radius_sm))
                .bg(theme.control_bg)
                .border_1()
                .border_color(border_color)
                .cursor_text()
                .font_family(platform_mono_font())
                .text_size(ui_rem(11.0))
                .text_color(if text.is_empty() {
                    theme.text_muted
                } else {
                    theme.text
                })
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    focus_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::FocusInput(Some(focus)),
                        ),
                        window,
                        cx,
                    );
                })
                .child(preview_display)
                .children(paste_ime_probe)
                .smooth_scroll(),
        )
        .into_any_element()
}

struct PreviewRowData {
    selected: bool,
    name: String,
    addr: String,
    auth_lbl: SharedString,
    group: Option<String>,
    tags: Vec<String>,
    is_duplicate: bool,
}

fn render_preview_section(
    imp: &HostImporterUiState,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let summary_text = view.fmt(SshKey::summary_counts(
        imp.preview_entries.len(),
        imp.selected_count(),
        imp.duplicate_count(),
        imp.skipped_count,
    ));

    let all_sink = Rc::clone(sink);
    let none_sink = Rc::clone(sink);

    let mut sec = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(SectionHeader::new(
                    view.msg(SshKey::ImportSectionPreview),
                    ct,
                ))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            Button::new(
                                "ssh-import-sel-all",
                                view.msg(SshKey::ImportSelectAll),
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .disabled(imp.preview_entries.is_empty())
                            .motion(motion)
                            .on_click(move |window, cx| {
                                all_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SshUiMessage::SelectAllImportHosts(true),
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            Button::new(
                                "ssh-import-sel-none",
                                view.msg(SshKey::ImportSelectNone),
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Xs)
                            .disabled(imp.preview_entries.is_empty())
                            .motion(motion)
                            .on_click(move |window, cx| {
                                none_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SshUiMessage::SelectAllImportHosts(false),
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                ),
        )
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(summary_text),
        );

    if !imp.warnings.is_empty() {
        let mut warn_box = div().w_full().flex().flex_col().gap(px(3.0)).child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.warning)
                .child(view.fmt(SshKey::warnings_heading(imp.warnings.len()))),
        );
        for (idx, w) in imp.warnings.iter().take(8).enumerate() {
            let line = if let Some(ref entry) = w.entry {
                format!("{entry}: {}", w.message)
            } else {
                w.message.clone()
            };
            warn_box = warn_box.child(
                div()
                    .id(("ssh-import-warn-line", idx))
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text_muted)
                    .child(line),
            );
        }
        sec = sec.child(
            Card::new(ct)
                .tone(Tone::Warning)
                .padding(8.0)
                .motion(motion)
                .child(warn_box),
        );
    }

    if imp.preview_entries.is_empty() {
        sec = sec.child(
            EmptyState::new(view.msg(SshKey::ImportEmptyPreview), ct)
                .icon(IconName::Server)
                .motion(motion),
        );
        return sec.into_any_element();
    }

    let default_user = default_import_username();
    let rows: Rc<Vec<PreviewRowData>> = Rc::new(
        imp.preview_entries
            .iter()
            .map(|entry| PreviewRowData {
                selected: entry.selected,
                name: entry.host.name.clone(),
                addr: format_imported_address(&entry.host, &default_user),
                auth_lbl: view.msg(auth_hint_key(&entry.host.auth)),
                group: entry
                    .host
                    .group
                    .as_ref()
                    .filter(|g| !g.trim().is_empty())
                    .cloned(),
                tags: entry
                    .host
                    .tags
                    .iter()
                    .filter(|t| !t.trim().is_empty())
                    .take(3)
                    .cloned()
                    .collect(),
                is_duplicate: entry.is_duplicate,
            })
            .collect(),
    );
    let dup_badge_label = view.msg(SshKey::ImportBadgeDuplicate);
    let comp_copy = *ct;
    let theme_control_bg = theme.control_bg;
    let theme_accent = theme.accent;
    let theme_text = theme.text;
    let theme_text_muted = theme.text_muted;
    let list_sink = Rc::clone(sink);

    let host_list = VirtualList::uniform_measured_item(
        "ssh-import-preview-list",
        rows.len(),
        move |idx, _, _| {
            let Some(entry) = rows.get(idx) else {
                return div().into_any_element();
            };
            let toggle_sink = Rc::clone(&list_sink);
            let mut meta_parts: Vec<String> = Vec::with_capacity(2 + entry.tags.len());
            meta_parts.push(entry.auth_lbl.to_string());
            if let Some(ref group) = entry.group {
                meta_parts.push(group.clone());
            }
            for tag in &entry.tags {
                meta_parts.push(tag.clone());
            }
            let meta_line = meta_parts.join(" · ");

            let mut row = div()
                .id(("ssh-import-host-row", idx))
                .w_full()
                .px(px(9.0))
                .py(px(7.0))
                .rounded(px(comp_copy.radius_sm))
                .bg(theme_control_bg)
                .border_1()
                .border_color(if entry.selected {
                    theme_accent.alpha(0.35)
                } else {
                    comp_copy.border_subtle
                })
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            Checkbox::new(
                                ("ssh-import-host-chk", idx),
                                entry.selected,
                                IconName::Check,
                                &comp_copy,
                            )
                            .motion(motion)
                            .on_toggle(move |window, cx| {
                                toggle_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        SshUiMessage::ToggleImportHostSelected(idx),
                                    ),
                                    window,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_size(ui_rem(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme_text)
                                        .truncate()
                                        .child(entry.name.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(platform_mono_font())
                                        .text_size(ui_rem(10.5))
                                        .text_color(theme_text_muted)
                                        .truncate()
                                        .child(entry.addr.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(ui_rem(10.5))
                                        .text_color(theme_text_muted)
                                        .truncate()
                                        .child(meta_line),
                                ),
                        ),
                );
            if entry.is_duplicate {
                row =
                    row.child(div().flex_shrink_0().child(
                        Badge::new(dup_badge_label.clone(), &comp_copy).tone(Tone::Warning),
                    ));
            }
            row.into_any_element()
        },
    )
    .sizing_behavior(ListSizingBehavior::Infer)
    .row_gap(ui_rem(5.0))
    .motion(motion)
    .w_full()
    .max_h(ui_rem(260.0));

    // Wrap `ListSizingBehavior::Infer` + `max_h(...)` VirtualList so Taffy inside the
    // scrollable import modal never inflates phantom blank space above Duplicate Handling.
    sec = sec.child(div().w_full().min_w(ui_rem(0.0)).child(host_list));

    // Duplicate Handling Policy selector
    let dup_policies = [
        DuplicatePolicy::SkipExisting,
        DuplicatePolicy::OverwriteMatching,
        DuplicatePolicy::KeepBothRename,
    ];
    let dup_idx = dup_policies
        .iter()
        .position(|&p| p == imp.duplicate_policy)
        .unwrap_or(0);
    let dup_sink = Rc::clone(sink);

    sec = sec
        .child(SectionHeader::new(
            view.msg(SshKey::ImportSectionDuplicates),
            ct,
        ))
        .child(
            SegmentedControl::new(
                "ssh-import-dup-policy",
                vec![
                    SegmentedItem::new(view.msg(SshKey::ImportDupSkip)),
                    SegmentedItem::new(view.msg(SshKey::ImportDupOverwrite)),
                    SegmentedItem::new(view.msg(SshKey::ImportDupKeepBoth)),
                ],
                dup_idx,
                ct,
            )
            .size(ControlSize::Xs)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&policy) = dup_policies.get(idx) {
                    dup_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetImportDuplicatePolicy(policy),
                        ),
                        window,
                        cx,
                    );
                }
            }),
        );

    sec.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-plugin-ssh-import-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn auto_detects_and_previews_all_six_competitor_formats() {
        let samples: [(&str, ImportSourceFormat, &str); 7] = [
            (
                r#"{"hosts":[{"label":"term-json","address":"10.0.0.1","username":"ops"}]}"#,
                ImportSourceFormat::TermiusJson,
                "10.0.0.1",
            ),
            (
                "Label,Hostname,Port,Username\nterm-csv,10.0.0.2,2222,ops\n",
                ImportSourceFormat::TermiusCsv,
                "10.0.0.2",
            ),
            (
                "profiles:\n  - type: ssh\n    name: tabby-box\n    options:\n      host: 10.0.0.3\n      user: dev\n",
                ImportSourceFormat::TabbyYaml,
                "10.0.0.3",
            ),
            (
                "[Bookmarks]\nSubRep=Prod\nMoba1=#109#0%10.0.0.4%22%ops%%\n",
                ImportSourceFormat::MobaXterm,
                "10.0.0.4",
            ),
            (
                "[CONNECTION]\nProtocol=SSH\nHost=10.0.0.5\nPort=22\n[CONNECTION:AUTHENTICATION]\nUserName=ops\n",
                ImportSourceFormat::Xshell,
                "10.0.0.5",
            ),
            (
                "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\PuttyBox]\n\"HostName\"=\"10.0.0.6\"\n\"UserName\"=\"ops\"\n\"Protocol\"=\"ssh\"\n",
                ImportSourceFormat::PuttyReg,
                "10.0.0.6",
            ),
            (
                r#"{"name":"fs-box","host":"10.0.0.7","port":22,"user_name":"ops","authentication_type":1}"#,
                ImportSourceFormat::FinalShell,
                "10.0.0.7",
            ),
        ];

        for (raw, expected_fmt, expected_host) in samples {
            let mut imp = HostImporterUiState::new();
            imp.input_mode = ImportInputMode::Paste;
            imp.format_choice = ImportFormatChoice::Auto;
            imp.paste_content = raw.to_string();
            assert_eq!(imp.live_detected_format(), Some(expected_fmt));

            imp.run_preview(&[]).expect("preview should succeed");
            assert!(imp.has_previewed);
            assert_eq!(imp.detected_format, Some(expected_fmt));
            assert_eq!(imp.preview_entries.len(), 1);
            assert_eq!(imp.preview_entries[0].host.host, expected_host);
            assert!(imp.preview_entries[0].selected);
        }
    }

    #[test]
    fn importer_surfaces_warnings_and_handles_skip_overwrite_and_keep_both_policies() {
        let dir = unique_temp_dir("dup-policies");
        let mut shared = SshSharedState {
            ssh_config_path_override: Some(dir.join("config")),
            ..Default::default()
        };
        shared.ssh_config_sync.enabled = false;

        // Seed an existing saved profile ("Prod Web", 10.1.0.1, ops).
        let mut existing = SshProfile::new("Prod Web", "10.1.0.1", "ops");
        existing.favorite = true;
        let existing_id = existing.id.clone();
        shared.upsert_saved_profile(existing);

        // PuTTY .reg with 1 duplicate host, 1 brand-new host, and 1 non-SSH serial session (warning + skipped).
        let reg = r#"Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\Prod%20Web]
"HostName"="10.1.0.99"
"PortNumber"=dword:000008ae
"UserName"="deploy"
"Protocol"="ssh"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\New%20Node]
"HostName"="10.2.0.5"
"PortNumber"=dword:00000016
"UserName"="ubuntu"
"Protocol"="ssh"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\SerialPort]
"HostName"="COM3"
"Protocol"="serial"
"#;

        let mut imp = HostImporterUiState::new();
        imp.input_mode = ImportInputMode::Paste;
        imp.paste_content = reg.to_string();
        imp.run_preview(&shared.saved_profiles)
            .expect("preview putty");
        assert_eq!(imp.preview_entries.len(), 2);
        assert_eq!(imp.skipped_count, 1);
        assert_eq!(imp.warnings.len(), 1);
        assert_eq!(imp.duplicate_count(), 1);
        assert!(imp.preview_entries[0].is_duplicate);
        assert!(!imp.preview_entries[1].is_duplicate);

        // 1. Policy = SkipExisting -> adds New Node, skips Prod Web.
        imp.duplicate_policy = DuplicatePolicy::SkipExisting;
        let summary = imp.commit_import(&mut shared).expect("commit skip");
        assert_eq!(
            summary,
            ImportMergeSummary {
                added: 1,
                overwritten: 0,
                skipped_duplicates: 1,
            }
        );
        assert_eq!(shared.saved_profiles.len(), 2);
        assert_eq!(
            shared
                .saved_profiles
                .iter()
                .find(|p| p.id == existing_id)
                .unwrap()
                .host,
            "10.1.0.1"
        );

        // 2. Policy = OverwriteMatching on first host only -> updates host/port & preserves ID + favorite.
        imp.set_all_selected(false);
        imp.toggle_host_selected(0);
        imp.duplicate_policy = DuplicatePolicy::OverwriteMatching;
        let summary = imp.commit_import(&mut shared).expect("commit overwrite");
        assert_eq!(
            summary,
            ImportMergeSummary {
                added: 0,
                overwritten: 1,
                skipped_duplicates: 0,
            }
        );
        assert_eq!(shared.saved_profiles.len(), 2);
        let updated = shared
            .saved_profiles
            .iter()
            .find(|p| p.id == existing_id)
            .unwrap();
        assert_eq!(updated.host, "10.1.0.99");
        assert_eq!(updated.port, 2222);
        assert_eq!(updated.username, "deploy");
        assert!(updated.favorite);

        // 3. Policy = KeepBothRename -> adds "Prod Web (2)" alongside existing "Prod Web".
        imp.duplicate_policy = DuplicatePolicy::KeepBothRename;
        let summary = imp.commit_import(&mut shared).expect("commit keep both");
        assert_eq!(
            summary,
            ImportMergeSummary {
                added: 1,
                overwritten: 0,
                skipped_duplicates: 0,
            }
        );
        assert_eq!(shared.saved_profiles.len(), 3);
        assert!(
            shared
                .saved_profiles
                .iter()
                .any(|p| p.name == "Prod Web (2)")
        );
        assert!(imp.banner.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importer_previews_from_folder_path_and_respects_ssh_config_sync() {
        let dir = unique_temp_dir("path-sync");
        let xsh_dir = dir.join("xshell_sessions");
        std::fs::create_dir_all(&xsh_dir).unwrap();
        std::fs::write(
            xsh_dir.join("api.xsh"),
            "[CONNECTION]\nProtocol=SSH\nHost=10.30.0.1\nPort=2222\n[CONNECTION:AUTHENTICATION]\nUserName=deploy\n",
        )
        .unwrap();

        let ssh_cfg = dir.join("ssh_config");
        let mut shared = SshSharedState {
            ssh_config_path_override: Some(ssh_cfg.clone()),
            ..Default::default()
        };

        let mut imp = HostImporterUiState::new();
        imp.input_mode = ImportInputMode::Path;
        imp.source_path = xsh_dir.display().to_string();
        imp.run_preview(&shared.saved_profiles)
            .expect("preview xshell dir");
        assert_eq!(imp.detected_format, Some(ImportSourceFormat::Xshell));
        assert_eq!(imp.preview_entries.len(), 1);

        let summary = imp.commit_import(&mut shared).expect("commit synced");
        assert_eq!(summary.added, 1);
        assert_eq!(shared.saved_profiles.len(), 1);
        assert!(shared.saved_profiles[0].sync_with_ssh_config);
        let written = std::fs::read_to_string(&ssh_cfg).expect("synced ssh config written");
        assert!(written.contains("10.30.0.1"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
