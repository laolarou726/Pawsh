//! External Plugin Browser & Permission Approval Modal for Preferences -> Plugins (`P6.1`).
//!
//! Self-contained UI state and renderers working identically under default features and
//! `--no-default-features` so headless GPUI layout & accessibility audits verify every theme,
//! scale, density, and locale without depending on `pawsh-plugin-runtime`.

use crate::core_settings::plugins_tab::{CorePluginsAction, CorePluginsCallback};
use crate::i18n::ExternalPluginKey;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListAlignment, ListState,
    ParentElement, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, DynamicList, EmptyState,
    SectionHeader, SegmentedControl, SegmentedItem, Switch, TextEditState, TextInput, Tone,
};
use pawsh_core::I18nSnapshot;
use pawsh_motion::{MotionPolicy, SmoothScrollExt};
use pawsh_ui::icons::{ICON_INLINE, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::{I18nUiExt, browse_file_or_dir_input_row, ui_rem};
use rustc_hash::FxHasher;
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

/// Default GitHub-hosted plugin index JSON URL (unified with `pawsh-plugin-runtime`).
#[cfg(feature = "external-plugins")]
pub use pawsh_plugin_runtime::DEFAULT_PLUGIN_INDEX_URL;

/// Default GitHub-hosted plugin index JSON URL (`--no-default-features` fallback).
#[cfg(not(feature = "external-plugins"))]
pub const DEFAULT_PLUGIN_INDEX_URL: &str =
    "https://raw.githubusercontent.com/laolarou726/Pawsh/main/plugins-index.json";

/// Top-level mode switch inside Preferences -> Plugins.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PluginsManagerTabMode {
    #[default]
    Builtin,
    External,
}

/// Sub-tab inside the External Plugins & Plugin Browser section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExternalBrowserSubTab {
    #[default]
    Installed,
    Catalog,
    LocalOrUrl,
}

/// Runtime badge rendered on installed/catalog external plugin cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginRuntimeBadgeKind {
    Wasm,
    Lua,
}

/// Ed25519 signature verification status displayed in cards and the install approval modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginSignatureBadge {
    Verified { key_id: String },
    Unsigned,
    Invalid { reason: String },
}

/// Risk level for a requested external plugin capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapabilityRiskUi {
    Low,
    Medium,
    High,
}

impl CapabilityRiskUi {
    #[inline]
    pub const fn tone(self) -> Tone {
        match self {
            Self::Low => Tone::Accent,
            Self::Medium => Tone::Warning,
            Self::High => Tone::Danger,
        }
    }

    #[inline]
    pub const fn label_key(self) -> ExternalPluginKey {
        match self {
            Self::Low => ExternalPluginKey::ExtCapRiskLow,
            Self::Medium => ExternalPluginKey::ExtCapRiskMedium,
            Self::High => ExternalPluginKey::ExtCapRiskHigh,
        }
    }
}

/// Capability toggle row displayed in installed plugin cards and the permission approval modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalCapabilityUiItem {
    pub bit: u32,
    pub canonical_key: String,
    pub risk: CapabilityRiskUi,
    pub granted: bool,
}

/// UI snapshot of an installed external WASM/Lua plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledExternalPluginUi {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub runtime: PluginRuntimeBadgeKind,
    pub api_version: u32,
    pub min_pawsh_version: Option<String>,
    pub active: bool,
    pub fault_reason: Option<String>,
    pub signature: PluginSignatureBadge,
    pub capabilities: Vec<ExternalCapabilityUiItem>,
    pub allowed_domains: Vec<String>,
    pub allowed_paths: Vec<String>,
    pub panel_id: Option<String>,
}

/// Unverified Ed25519 signature metadata advertised in a remote plugin catalog JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogSignatureUi {
    pub key_id: Option<String>,
    pub public_key_hex: Option<String>,
    pub signature: String,
}

/// UI snapshot of an entry from a GitHub-hosted external plugin index JSON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogPluginUi {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub runtime: PluginRuntimeBadgeKind,
    pub api_version: u32,
    pub min_pawsh_version: Option<String>,
    pub download_url: String,
    pub sha256: String,
    pub has_signature: bool,
    pub index_signature: Option<CatalogSignatureUi>,
    pub requested_caps: Vec<String>,
    pub allowed_domains: Vec<String>,
    pub allowed_paths: Vec<String>,
    pub installed_version: Option<String>,
    pub compatible: bool,
    pub incompatibility_reason: Option<String>,
}

/// Staged external plugin package awaiting explicit user review & permission approval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPluginPermissionModal {
    pub plugin_id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub description: String,
    pub runtime: PluginRuntimeBadgeKind,
    pub api_version: u32,
    pub min_pawsh_version: Option<String>,
    pub source_label: String,
    pub sha256: String,
    pub is_update: bool,
    pub compatible: bool,
    pub incompatibility_reason: Option<String>,
    pub signature: PluginSignatureBadge,
    pub capabilities: Vec<ExternalCapabilityUiItem>,
    pub allowed_domains: Vec<String>,
    pub allowed_paths: Vec<String>,
    pub staging_dir: PathBuf,
}

impl PendingPluginPermissionModal {
    /// Returns `true` when the package passes compatibility and signature safety checks and may be approved.
    #[inline]
    #[must_use]
    pub const fn can_approve(&self) -> bool {
        self.compatible && !matches!(self.signature, PluginSignatureBadge::Invalid { .. })
    }

    /// Computes the bitmask of capabilities currently toggled ON in the modal.
    #[must_use]
    pub fn approved_cap_bits(&self) -> u32 {
        self.capabilities
            .iter()
            .filter(|c| c.granted)
            .fold(0u32, |acc, c| acc | c.bit)
    }
}

/// Interactive UI state for the External Plugin Browser inside `CorePluginsUiState`.
#[derive(Clone, Debug)]
pub struct ExternalPluginBrowserState {
    pub mode: PluginsManagerTabMode,
    pub sub_tab: ExternalBrowserSubTab,
    pub index_url_input: TextEditState,
    pub index_url_focused: bool,
    pub install_source_input: TextEditState,
    pub install_source_focused: bool,
    pub busy_fetching_index: bool,
    pub busy_staging: bool,
    pub status_banner: Option<(Tone, String)>,
    pub installed: Vec<InstalledExternalPluginUi>,
    pub catalog: Vec<CatalogPluginUi>,
    pub pending_approval: Option<PendingPluginPermissionModal>,
    #[doc(hidden)]
    pub installed_list_state: ListState,
    #[doc(hidden)]
    pub installed_list_hash: Rc<Cell<u64>>,
    #[doc(hidden)]
    pub catalog_list_state: ListState,
    #[doc(hidden)]
    pub catalog_list_hash: Rc<Cell<u64>>,
}

impl Default for ExternalPluginBrowserState {
    fn default() -> Self {
        Self {
            mode: PluginsManagerTabMode::Builtin,
            sub_tab: ExternalBrowserSubTab::Installed,
            index_url_input: TextEditState::new(DEFAULT_PLUGIN_INDEX_URL),
            index_url_focused: false,
            install_source_input: TextEditState::default(),
            install_source_focused: false,
            busy_fetching_index: false,
            busy_staging: false,
            status_banner: None,
            installed: Vec::new(),
            catalog: Vec::new(),
            pending_approval: None,
            installed_list_state: ListState::new(0, ListAlignment::Top, px(220.0)),
            installed_list_hash: Rc::new(Cell::new(0)),
            catalog_list_state: ListState::new(0, ListAlignment::Top, px(220.0)),
            catalog_list_hash: Rc::new(Cell::new(0)),
        }
    }
}

impl ExternalPluginBrowserState {
    /// Returns `true` when either Plugin Browser text field currently holds input focus.
    #[inline]
    #[must_use]
    pub const fn has_focused_input(&self) -> bool {
        self.index_url_focused || self.install_source_focused
    }

    /// Clears focus and selection from all Plugin Browser text inputs.
    pub fn clear_input_focus(&mut self) -> bool {
        let mut cleared = false;
        if self.index_url_focused {
            self.index_url_focused = false;
            self.index_url_input.collapse_selection();
            cleared = true;
        }
        if self.install_source_focused {
            self.install_source_focused = false;
            self.install_source_input.collapse_selection();
            cleared = true;
        }
        cleared
    }
}

/// Actions emitted by the External Plugin Browser and Permission Approval Modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginBrowserAction {
    SetMode(PluginsManagerTabMode),
    SetSubTab(ExternalBrowserSubTab),
    FocusIndexUrl,
    SetIndexUrlSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearIndexUrl,
    RefreshIndex,
    FocusInstallSource,
    SetInstallSourceSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearInstallSource,
    SetInstallSource(String),
    StageFromInput,
    StageFromCatalog(String),
    ToggleInstalledCapability {
        plugin_id: String,
        cap_bit: u32,
        granted: bool,
    },
    UninstallPlugin(String),
    OpenDeclarativePanel {
        plugin_id: String,
        panel_id: String,
    },
    ToggleModalCapability(u32),
    CancelApproval,
    ConfirmApproval,
}

#[inline]
fn stable_hash(key: &str) -> u64 {
    let mut h = FxHasher::default();
    key.hash(&mut h);
    h.finish()
}

/// Maps a canonical capability string (from manifest or runtime) to bilingual title & description keys.
#[must_use]
pub fn capability_i18n_keys(canonical_key: &str) -> (ExternalPluginKey, ExternalPluginKey) {
    match canonical_key.to_ascii_lowercase().as_str() {
        "terminal_read" | "terminal.read" => (
            ExternalPluginKey::ExtCapTerminalRead,
            ExternalPluginKey::ExtCapTerminalReadDesc,
        ),
        "terminal_write" | "terminal.write" => (
            ExternalPluginKey::ExtCapTerminalWrite,
            ExternalPluginKey::ExtCapTerminalWriteDesc,
        ),
        "session_events" | "events" => (
            ExternalPluginKey::ExtCapSessionEvents,
            ExternalPluginKey::ExtCapSessionEventsDesc,
        ),
        "declarative_ui" | "ui" | "ui.panel" => (
            ExternalPluginKey::ExtCapDeclarativeUi,
            ExternalPluginKey::ExtCapDeclarativeUiDesc,
        ),
        "status_bar" | "status" => (
            ExternalPluginKey::ExtCapStatusBar,
            ExternalPluginKey::ExtCapStatusBarDesc,
        ),
        "command_palette" | "commands" => (
            ExternalPluginKey::ExtCapCommandPalette,
            ExternalPluginKey::ExtCapCommandPaletteDesc,
        ),
        "keybindings" => (
            ExternalPluginKey::ExtCapKeybindings,
            ExternalPluginKey::ExtCapKeybindingsDesc,
        ),
        "network_io" | "network" => (
            ExternalPluginKey::ExtCapNetworkIo,
            ExternalPluginKey::ExtCapNetworkIoDesc,
        ),
        "filesystem_read" | "fs_read" | "fs.read" => (
            ExternalPluginKey::ExtCapFilesystemRead,
            ExternalPluginKey::ExtCapFilesystemReadDesc,
        ),
        "highlight_rules" | "highlighter" | "row_highlighter" => (
            ExternalPluginKey::ExtCapHighlightRules,
            ExternalPluginKey::ExtCapHighlightRulesDesc,
        ),
        "quick_connect" => (
            ExternalPluginKey::ExtCapQuickConnect,
            ExternalPluginKey::ExtCapQuickConnectDesc,
        ),
        "settings" | "settings_ui" => (
            ExternalPluginKey::ExtCapSettings,
            ExternalPluginKey::ExtCapSettingsDesc,
        ),
        _ => (
            ExternalPluginKey::ExtCapToast,
            ExternalPluginKey::ExtCapToastDesc,
        ),
    }
}

pub(crate) fn format_compat_badge_label(
    api_version: u32,
    min_pawsh_version: Option<&str>,
    i18n: &I18nSnapshot,
) -> gpui_kit::SharedString {
    match min_pawsh_version.map(str::trim).filter(|s| !s.is_empty()) {
        Some(min_ver) => i18n.fmt_shared(ExternalPluginKey::ext_plugins_compat_ok(
            api_version,
            min_ver,
        )),
        None => i18n.fmt_shared(ExternalPluginKey::ext_plugins_compat_api_only(api_version)),
    }
}

pub(crate) fn render_signature_badge(
    sig: &PluginSignatureBadge,
    i18n: &I18nSnapshot,
    comp: &pawsh_components::ComponentTheme,
) -> AnyElement {
    match sig {
        PluginSignatureBadge::Verified { key_id } => Badge::new(
            format!(
                "{} ({key_id})",
                i18n.msg(ExternalPluginKey::ExtPluginsSigVerified)
            ),
            comp,
        )
        .tone(Tone::Success)
        .icon(IconName::ShieldCheck)
        .size(ControlSize::Xs)
        .into_any_element(),
        PluginSignatureBadge::Unsigned => Badge::new(
            i18n.msg_shared(ExternalPluginKey::ExtPluginsSigUnsigned),
            comp,
        )
        .tone(Tone::Warning)
        .icon(IconName::AlertTriangle)
        .size(ControlSize::Xs)
        .into_any_element(),
        PluginSignatureBadge::Invalid { .. } => Badge::new(
            i18n.msg_shared(ExternalPluginKey::ExtPluginsSigInvalid),
            comp,
        )
        .tone(Tone::Danger)
        .icon(IconName::ShieldAlert)
        .size(ControlSize::Xs)
        .into_any_element(),
    }
}

pub(crate) fn format_inline_plugin_meta(
    runtime: PluginRuntimeBadgeKind,
    api_version: u32,
    min_pawsh_version: Option<&str>,
    i18n: &I18nSnapshot,
) -> gpui_kit::SharedString {
    let runtime_key = match runtime {
        PluginRuntimeBadgeKind::Wasm => ExternalPluginKey::ExtPluginsRuntimeWasm,
        PluginRuntimeBadgeKind::Lua => ExternalPluginKey::ExtPluginsRuntimeLua,
    };
    let runtime_label = i18n.msg(runtime_key);
    let compat_label = format_compat_badge_label(api_version, min_pawsh_version, i18n);
    format!("{runtime_label} · {compat_label}").into()
}

/// Renders the top Built-in vs External & Browser segmented mode selector inside Preferences -> Plugins.
pub fn render_plugins_mode_switch(
    mode: PluginsManagerTabMode,
    installed_ext_count: usize,
    i18n: &I18nSnapshot,
    comp: &pawsh_components::ComponentTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let ext_label = if installed_ext_count > 0 {
        format!(
            "{} ({installed_ext_count})",
            i18n.msg(ExternalPluginKey::PluginsModeExternal)
        )
    } else {
        i18n.msg(ExternalPluginKey::PluginsModeExternal).to_string()
    };
    let selected = match mode {
        PluginsManagerTabMode::Builtin => 0,
        PluginsManagerTabMode::External => 1,
    };
    let cb = Rc::clone(on_action);
    SegmentedControl::new(
        "plugins-manager-mode-switch",
        vec![
            SegmentedItem::new(i18n.msg_shared(ExternalPluginKey::PluginsModeBuiltin))
                .icon(IconName::Puzzle),
            SegmentedItem::new(ext_label).icon(IconName::Package),
        ],
        selected,
        comp,
    )
    .size(ControlSize::Sm)
    .full_width(true)
    .a11y_label(i18n.msg_shared(ExternalPluginKey::ExtPluginsSectionTitle))
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let next = if idx == 0 {
            PluginsManagerTabMode::Builtin
        } else {
            PluginsManagerTabMode::External
        };
        cb(
            CorePluginsAction::Browser(PluginBrowserAction::SetMode(next)),
            window,
            cx,
        );
    })
    .into_any_element()
}

/// Renders the complete External Plugins & Plugin Browser section inside Preferences -> Plugins.
pub fn render_external_plugins_browser(
    browser: &ExternalPluginBrowserState,
    external_runtime_compiled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mut header_col = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(
            SectionHeader::new(
                i18n.msg_shared(ExternalPluginKey::ExtPluginsSectionTitle),
                comp,
            )
            .icon(IconName::Package)
            .trailing(browser.installed.len().to_string()),
        );

    if !external_runtime_compiled {
        return div()
            .id("ext-plugins-unavailable-scroll")
            .size_full()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(ui_rem(10.0))
            .child(header_col)
            .child(
                Card::new(comp).padding(14.0).motion(motion).child(
                    EmptyState::new(
                        i18n.msg_shared(ExternalPluginKey::ExtPluginsUnavailableTitle),
                        comp,
                    )
                    .description(i18n.msg_shared(ExternalPluginKey::ExtPluginsUnavailableDesc))
                    .icon(IconName::Package)
                    .motion(motion),
                ),
            )
            .smooth_scroll()
            .motion(motion)
            .into_any_element();
    }

    let sub_idx = match browser.sub_tab {
        ExternalBrowserSubTab::Installed => 0,
        ExternalBrowserSubTab::Catalog => 1,
        ExternalBrowserSubTab::LocalOrUrl => 2,
    };
    let sub_cb = Rc::clone(on_action);
    let sub_switch = SegmentedControl::new(
        "ext-plugins-subtab-switch",
        vec![
            SegmentedItem::new(format!(
                "{} ({})",
                i18n.msg(ExternalPluginKey::ExtPluginsSubtabInstalled),
                browser.installed.len()
            )),
            SegmentedItem::new(i18n.msg_shared(ExternalPluginKey::ExtPluginsSubtabBrowse)),
            SegmentedItem::new(i18n.msg_shared(ExternalPluginKey::ExtPluginsSubtabInstall)),
        ],
        sub_idx,
        comp,
    )
    .size(ControlSize::Xs)
    .full_width(true)
    .a11y_label(i18n.msg_shared(ExternalPluginKey::ExtPluginsSectionTitle))
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let tab = match idx {
            0 => ExternalBrowserSubTab::Installed,
            1 => ExternalBrowserSubTab::Catalog,
            _ => ExternalBrowserSubTab::LocalOrUrl,
        };
        sub_cb(
            CorePluginsAction::Browser(PluginBrowserAction::SetSubTab(tab)),
            window,
            cx,
        );
    });
    header_col = header_col.child(sub_switch);

    if let Some((tone, msg)) = &browser.status_banner {
        header_col = header_col.child(
            Banner::new("ext-plugins-status-banner", msg.clone(), comp)
                .tone(*tone)
                .motion(motion),
        );
    }
    header_col = header_col.child(Divider::horizontal(comp));

    let content = match browser.sub_tab {
        ExternalBrowserSubTab::Installed => {
            render_installed_external_list(browser, i18n, theme, motion, on_action)
        }
        ExternalBrowserSubTab::Catalog => {
            render_catalog_browser(browser, i18n, theme, motion, on_action)
        }
        ExternalBrowserSubTab::LocalOrUrl => {
            render_local_or_url_installer(browser, i18n, theme, motion, on_action)
        }
    };

    div()
        .size_full()
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(header_col)
        .child(div().flex_1().min_h(px(0.0)).w_full().child(content))
        .into_any_element()
}

fn render_installed_external_list(
    browser: &ExternalPluginBrowserState,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let comp = &theme.components;
    if browser.installed.is_empty() {
        let browse_cb = Rc::clone(on_action);
        return div()
            .id("ext-plugins-installed-empty-scroll")
            .size_full()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .child(
                Card::new(comp).padding(14.0).motion(motion).child(
                    EmptyState::new(
                        i18n.msg_shared(ExternalPluginKey::ExtPluginsEmptyTitle),
                        comp,
                    )
                    .description(i18n.msg_shared(ExternalPluginKey::ExtPluginsEmptyDesc))
                    .icon(IconName::Package)
                    .action(
                        i18n.msg_shared(ExternalPluginKey::ExtPluginsSubtabBrowse),
                        move |window, cx| {
                            browse_cb(
                                CorePluginsAction::Browser(PluginBrowserAction::SetSubTab(
                                    ExternalBrowserSubTab::Catalog,
                                )),
                                window,
                                cx,
                            );
                        },
                    )
                    .motion(motion),
                ),
            )
            .smooth_scroll()
            .motion(motion)
            .into_any_element();
    }

    let mut sh = FxHasher::default();
    browser.installed.len().hash(&mut sh);
    for p in &browser.installed {
        p.id.hash(&mut sh);
        p.capabilities.len().hash(&mut sh);
        p.fault_reason.is_some().hash(&mut sh);
    }
    let next_hash = sh.finish();
    if browser.installed_list_hash.get() != next_hash
        || browser.installed_list_state.item_count() != browser.installed.len()
    {
        browser.installed_list_hash.set(next_hash);
        browser
            .installed_list_state
            .reset_with_uniform_height(browser.installed.len(), px(140.0));
    }

    let installed_rc = Rc::new(browser.installed.clone());
    let i18n_owned = i18n.clone();
    let theme_rc = Rc::new(theme.clone());
    let on_action_rc = Rc::clone(on_action);

    DynamicList::new(
        "ext-plugins-installed-list",
        installed_rc.len(),
        move |ix, _w, _cx| {
            let Some(plugin) = installed_rc.get(ix) else {
                return div().into_any_element();
            };
            div()
                .w_full()
                .pb(ui_rem(10.0))
                .child(render_installed_external_card(
                    plugin,
                    &i18n_owned,
                    &theme_rc,
                    motion,
                    &on_action_rc,
                ))
                .into_any_element()
        },
    )
    .with_state(browser.installed_list_state.clone())
    .estimated_item_height(ui_rem(140.0))
    .reset_key(next_hash)
    .motion(motion)
    .size_full()
    .min_h(px(0.0))
    .into_any_element()
}

fn render_installed_external_card(
    plugin: &InstalledExternalPluginUi,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let comp = &theme.components;
    let id_hash = stable_hash(&plugin.id);
    let muted_fg = if comp.high_contrast {
        comp.text
    } else {
        theme.text_muted
    };

    let mut header_badges =
        div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(6.0))
            .child(div().text_size(ui_rem(10.5)).text_color(muted_fg).child(
                format_inline_plugin_meta(
                    plugin.runtime,
                    plugin.api_version,
                    plugin.min_pawsh_version.as_deref(),
                    i18n,
                ),
            ))
            .child(render_signature_badge(&plugin.signature, i18n, comp));

    if plugin.fault_reason.is_some() {
        header_badges = header_badges.child(
            Badge::new(i18n.msg_shared(pawsh_core::CoreKey::PluginsFaulted), comp)
                .tone(Tone::Danger)
                .size(ControlSize::Xs),
        );
    }

    let uninstall_id = plugin.id.clone();
    let uninstall_cb = Rc::clone(on_action);
    let mut action_btns = div().flex_shrink_0().flex().items_center().gap(ui_rem(6.0));
    if let Some(panel_id) = &plugin.panel_id {
        let open_pid = plugin.id.clone();
        let open_panel = panel_id.clone();
        let open_cb = Rc::clone(on_action);
        action_btns = action_btns.child(
            Button::new(
                ("ext-open-panel", id_hash),
                i18n.msg_shared(ExternalPluginKey::ExtPluginsOpenPanelBtn),
                comp,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Xs)
            .icon(IconName::PanelRight)
            .motion(motion)
            .on_click(move |window, cx| {
                open_cb(
                    CorePluginsAction::Browser(PluginBrowserAction::OpenDeclarativePanel {
                        plugin_id: open_pid.clone(),
                        panel_id: open_panel.clone(),
                    }),
                    window,
                    cx,
                );
            }),
        );
    }
    action_btns = action_btns.child(
        Button::new(
            ("ext-uninstall", id_hash),
            i18n.msg_shared(ExternalPluginKey::ExtPluginsUninstallBtn),
            comp,
        )
        .variant(ButtonVariant::Danger)
        .size(ControlSize::Xs)
        .icon(IconName::Trash)
        .motion(motion)
        .on_click(move |window, cx| {
            uninstall_cb(
                CorePluginsAction::Browser(PluginBrowserAction::UninstallPlugin(
                    uninstall_id.clone(),
                )),
                window,
                cx,
            );
        }),
    );

    let (icon_bg, icon_fg, icon_border) = if plugin.fault_reason.is_some() {
        comp.tone_colors(Tone::Danger)
    } else if plugin.active {
        comp.tone_colors(Tone::Accent)
    } else {
        (theme.control_bg, muted_fg, theme.divider_hairline)
    };
    let icon_badge = div()
        .w(ui_rem(26.0))
        .h(ui_rem(26.0))
        .flex_shrink_0()
        .rounded(ui_rem(comp.radius_sm))
        .bg(icon_bg)
        .border_1()
        .border_color(icon_border)
        .flex()
        .items_center()
        .justify_center()
        .child(render_icon(IconName::Package, ICON_INLINE, icon_fg));

    let mut body = div().w_full().flex().flex_col().gap(ui_rem(8.0)).child(
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(ui_rem(10.0))
            .child(icon_badge)
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(4.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(ui_rem(6.0))
                            .child(
                                div()
                                    .min_w(ui_rem(0.0))
                                    .flex()
                                    .items_center()
                                    .gap(ui_rem(6.0))
                                    .child(
                                        div()
                                            .text_size(ui_rem(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.text)
                                            .truncate()
                                            .child(plugin.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(ui_rem(10.5))
                                            .text_color(muted_fg)
                                            .child(format!("v{}", plugin.version)),
                                    ),
                            )
                            .child(action_btns),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(ui_rem(11.0))
                            .text_color(muted_fg)
                            .child(plugin.description.clone()),
                    )
                    .child(header_badges),
            ),
    );

    if let Some(reason) = &plugin.fault_reason {
        body = body.child(
            Banner::new(("ext-plugin-fault", id_hash), reason.clone(), comp)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    if !plugin.capabilities.is_empty() {
        let mut perms_box = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .pt(ui_rem(6.0))
            .border_t_1()
            .border_color(theme.divider_hairline)
            .child(
                div()
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted_fg)
                    .child(i18n.msg_shared(ExternalPluginKey::ExtPluginsPermissionsHeader)),
            );

        for cap in &plugin.capabilities {
            let (title_key, desc_key) = capability_i18n_keys(&cap.canonical_key);
            let cap_hash = stable_hash(&format!("{}:{}", plugin.id, cap.bit));
            let cap_pid = plugin.id.clone();
            let cap_bit = cap.bit;
            let next_granted = !cap.granted;
            let cap_cb = Rc::clone(on_action);

            perms_box = perms_box.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_col()
                            .gap(ui_rem(1.0))
                            .child({
                                let mut cap_title_row = div()
                                    .flex()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(ui_rem(5.0))
                                    .child(
                                        div()
                                            .text_size(ui_rem(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text)
                                            .child(i18n.msg_shared(title_key)),
                                    );
                                if !matches!(cap.risk, CapabilityRiskUi::Low) {
                                    cap_title_row = cap_title_row.child(
                                        Badge::new(i18n.msg_shared(cap.risk.label_key()), comp)
                                            .tone(cap.risk.tone())
                                            .size(ControlSize::Xs),
                                    );
                                }
                                cap_title_row
                            })
                            .child(
                                div()
                                    .text_size(ui_rem(10.5))
                                    .text_color(muted_fg)
                                    .child(i18n.msg_shared(desc_key)),
                            ),
                    )
                    .child(
                        div().flex_shrink_0().child(
                            Switch::new(("ext-cap-toggle", cap_hash), cap.granted, comp)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_toggle(move |window, cx| {
                                    cap_cb(
                                        CorePluginsAction::Browser(
                                            PluginBrowserAction::ToggleInstalledCapability {
                                                plugin_id: cap_pid.clone(),
                                                cap_bit,
                                                granted: next_granted,
                                            },
                                        ),
                                        window,
                                        cx,
                                    );
                                }),
                        ),
                    ),
            );
        }

        if !plugin.allowed_domains.is_empty() {
            perms_box = perms_box.child(
                div()
                    .w_full()
                    .text_size(ui_rem(10.5))
                    .text_color(muted_fg)
                    .child(format!(
                        "{} {}",
                        i18n.msg(ExternalPluginKey::ExtPluginsAllowedDomains),
                        plugin.allowed_domains.join(", ")
                    )),
            );
        }
        if !plugin.allowed_paths.is_empty() {
            perms_box = perms_box.child(
                div()
                    .w_full()
                    .text_size(ui_rem(10.5))
                    .text_color(muted_fg)
                    .child(format!(
                        "{} {}",
                        i18n.msg(ExternalPluginKey::ExtPluginsAllowedPaths),
                        plugin.allowed_paths.join(", ")
                    )),
            );
        }

        body = body.child(perms_box);
    }

    Card::new(comp)
        .padding(12.0)
        .tone(if plugin.fault_reason.is_some() {
            Tone::Danger
        } else {
            Tone::Neutral
        })
        .motion(motion)
        .child(body)
        .into_any_element()
}

fn render_catalog_browser(
    browser: &ExternalPluginBrowserState,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let comp = &theme.components;

    let focus_cb = Rc::clone(on_action);
    let sel_cb = Rc::clone(on_action);
    let clear_cb = Rc::clone(on_action);
    let refresh_cb = Rc::clone(on_action);

    let index_controls = Card::new(comp)
        .padding(12.0)
        .gap(8.0)
        .motion(motion)
        .child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(i18n.msg_shared(ExternalPluginKey::ExtPluginsIndexUrlLabel)),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(ui_rem(8.0))
                .child(
                    div().flex_1().min_w(ui_rem(180.0)).child(
                        TextInput::new(
                            "ext-plugin-index-url",
                            browser.index_url_input.text().to_string(),
                            comp,
                        )
                        .state(&browser.index_url_input)
                        .placeholder(
                            i18n.msg_shared(ExternalPluginKey::ExtPluginsIndexUrlPlaceholder),
                        )
                        .focused(browser.index_url_focused)
                        .size(ControlSize::Sm)
                        .clear_icon(IconName::Close)
                        .motion(motion)
                        .on_focus(move |window, cx| {
                            focus_cb(
                                CorePluginsAction::Browser(PluginBrowserAction::FocusIndexUrl),
                                window,
                                cx,
                            );
                        })
                        .on_selection_change(move |anchor, cursor, window, cx| {
                            sel_cb(
                                CorePluginsAction::Browser(
                                    PluginBrowserAction::SetIndexUrlSelection { anchor, cursor },
                                ),
                                window,
                                cx,
                            );
                        })
                        .on_clear(move |window, cx| {
                            clear_cb(
                                CorePluginsAction::Browser(PluginBrowserAction::ClearIndexUrl),
                                window,
                                cx,
                            );
                        }),
                    ),
                )
                .child(
                    Button::new(
                        "ext-plugin-refresh-index",
                        if browser.busy_fetching_index {
                            i18n.msg_shared(ExternalPluginKey::ExtPluginsRefreshing)
                        } else {
                            i18n.msg_shared(ExternalPluginKey::ExtPluginsRefreshIndex)
                        },
                        comp,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::RefreshCw)
                    .disabled(browser.busy_fetching_index)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        refresh_cb(
                            CorePluginsAction::Browser(PluginBrowserAction::RefreshIndex),
                            window,
                            cx,
                        );
                    }),
                ),
        );

    let container = div()
        .size_full()
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(div().w_full().flex_shrink_0().child(index_controls));

    if browser.catalog.is_empty() {
        return container
            .child(
                div()
                    .id("ext-plugins-catalog-empty-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .overflow_y_scroll()
                    .child(
                        Card::new(comp).padding(14.0).motion(motion).child(
                            EmptyState::new(
                                i18n.msg_shared(ExternalPluginKey::ExtPluginsBrowseEmptyTitle),
                                comp,
                            )
                            .description(
                                i18n.msg_shared(ExternalPluginKey::ExtPluginsBrowseEmptyDesc),
                            )
                            .icon(IconName::Globe)
                            .motion(motion),
                        ),
                    )
                    .smooth_scroll()
                    .motion(motion),
            )
            .into_any_element();
    }

    let mut sh = FxHasher::default();
    browser.catalog.len().hash(&mut sh);
    for entry in &browser.catalog {
        entry.id.hash(&mut sh);
        entry.version.hash(&mut sh);
    }
    let next_hash = sh.finish();
    if browser.catalog_list_hash.get() != next_hash
        || browser.catalog_list_state.item_count() != browser.catalog.len()
    {
        browser.catalog_list_hash.set(next_hash);
        browser
            .catalog_list_state
            .reset_with_uniform_height(browser.catalog.len(), px(108.0));
    }

    let catalog_rc = Rc::new(browser.catalog.clone());
    let busy_staging = browser.busy_staging;
    let i18n_owned = i18n.clone();
    let theme_rc = Rc::new(theme.clone());
    let on_action_rc = Rc::clone(on_action);

    let vlist = DynamicList::new(
        "ext-plugins-catalog-list",
        catalog_rc.len(),
        move |ix, _w, _cx| {
            let Some(entry) = catalog_rc.get(ix) else {
                return div().into_any_element();
            };
            div()
                .w_full()
                .pb(ui_rem(10.0))
                .child(render_catalog_entry_card(
                    entry,
                    busy_staging,
                    &i18n_owned,
                    &theme_rc,
                    motion,
                    &on_action_rc,
                ))
                .into_any_element()
        },
    )
    .with_state(browser.catalog_list_state.clone())
    .estimated_item_height(ui_rem(108.0))
    .reset_key(next_hash)
    .motion(motion)
    .flex_1()
    .min_h(px(0.0))
    .w_full();

    container.child(vlist).into_any_element()
}

fn render_catalog_entry_card(
    entry: &CatalogPluginUi,
    busy_staging: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let comp = &theme.components;
    let muted_fg = if comp.high_contrast {
        comp.text
    } else {
        theme.text_muted
    };
    let entry_hash = stable_hash(&entry.id);
    let stage_id = entry.id.clone();
    let stage_cb = Rc::clone(on_action);
    let is_installed = entry.installed_version.is_some();
    let is_update = entry
        .installed_version
        .as_deref()
        .is_some_and(|v| v != entry.version);

    let mut badges = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(div().text_size(ui_rem(10.5)).text_color(muted_fg).child(
            format_inline_plugin_meta(
                entry.runtime,
                entry.api_version,
                entry.min_pawsh_version.as_deref(),
                i18n,
            ),
        ));
    if !entry.compatible {
        badges = badges.child(
            Badge::new(
                i18n.msg_shared(ExternalPluginKey::ExtPluginsCompatBad),
                comp,
            )
            .tone(Tone::Danger)
            .size(ControlSize::Xs),
        );
    }
    badges = badges.child(if entry.has_signature || entry.index_signature.is_some() {
        Badge::new(
            i18n.msg_shared(ExternalPluginKey::ExtPluginsSigSignedUnverified),
            comp,
        )
        .tone(Tone::Accent)
        .icon(IconName::ShieldAlert)
        .size(ControlSize::Xs)
    } else {
        Badge::new(
            i18n.msg_shared(ExternalPluginKey::ExtPluginsSigUnsigned),
            comp,
        )
        .tone(Tone::Warning)
        .size(ControlSize::Xs)
    });

    if is_update {
        badges = badges.child(
            Badge::new(
                i18n.msg_shared(ExternalPluginKey::ExtPluginsUpdateAvailableBadge),
                comp,
            )
            .tone(Tone::Accent)
            .size(ControlSize::Xs),
        );
    } else if is_installed {
        badges = badges.child(
            Badge::new(
                i18n.msg_shared(ExternalPluginKey::ExtPluginsInstalledBadge),
                comp,
            )
            .tone(Tone::Success)
            .size(ControlSize::Xs),
        );
    }

    let btn_label = if is_update {
        i18n.msg_shared(ExternalPluginKey::ExtPluginsUpdateBtn)
    } else {
        i18n.msg_shared(ExternalPluginKey::ExtPluginsInstallBtn)
    };

    Card::new(comp)
        .padding(12.0)
        .gap(6.0)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(entry.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(10.5))
                                .text_color(muted_fg)
                                .child(format!("v{} · {}", entry.version, entry.author)),
                        ),
                )
                .child(
                    Button::new(("ext-catalog-install", entry_hash), btn_label, comp)
                        .variant(if is_update {
                            ButtonVariant::Primary
                        } else {
                            ButtonVariant::Subtle
                        })
                        .size(ControlSize::Xs)
                        .icon(IconName::Download)
                        .disabled(busy_staging || !entry.compatible)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            stage_cb(
                                CorePluginsAction::Browser(PluginBrowserAction::StageFromCatalog(
                                    stage_id.clone(),
                                )),
                                window,
                                cx,
                            );
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .text_size(ui_rem(11.0))
                .text_color(muted_fg)
                .child(entry.description.clone()),
        )
        .child(badges)
        .into_any_element()
}

fn render_local_or_url_installer(
    browser: &ExternalPluginBrowserState,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &CorePluginsCallback,
) -> AnyElement {
    let comp = &theme.components;
    let focus_cb = Rc::clone(on_action);
    let sel_cb = Rc::clone(on_action);
    let clear_cb = Rc::clone(on_action);
    let browse_cb = Rc::clone(on_action);
    let stage_cb = Rc::clone(on_action);
    let has_input = !browser.install_source_input.text().trim().is_empty();

    let source_input = TextInput::new(
        "ext-plugin-install-source",
        browser.install_source_input.text().to_string(),
        comp,
    )
    .state(&browser.install_source_input)
    .placeholder(i18n.msg_shared(ExternalPluginKey::ExtPluginsInstallSourcePlaceholder))
    .focused(browser.install_source_focused)
    .size(ControlSize::Sm)
    .clear_icon(IconName::Close)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_cb(
            CorePluginsAction::Browser(PluginBrowserAction::FocusInstallSource),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_cb(
            CorePluginsAction::Browser(PluginBrowserAction::SetInstallSourceSelection {
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        clear_cb(
            CorePluginsAction::Browser(PluginBrowserAction::ClearInstallSource),
            window,
            cx,
        );
    });

    let source_row = browse_file_or_dir_input_row(
        "ext-plugin-install-source",
        source_input,
        None,
        None,
        i18n,
        comp,
        move |chosen, window, cx| {
            browse_cb(
                CorePluginsAction::Browser(PluginBrowserAction::SetInstallSource(chosen)),
                window,
                cx,
            );
        },
    )
    .size(ControlSize::Sm)
    .disabled(browser.busy_staging)
    .motion(motion);

    div()
        .id("ext-plugins-local-installer-scroll")
        .size_full()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .pb(ui_rem(4.0))
        .child(
            Card::new(comp)
                .padding(12.0)
                .gap(8.0)
                .motion(motion)
                .child(
                    div()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(ExternalPluginKey::ExtPluginsInstallSourceLabel)),
                )
                .child(source_row)
                .child(
                    div().w_full().flex().justify_end().child(
                        Button::new(
                            "ext-plugin-stage-local",
                            if browser.busy_staging {
                                i18n.msg_shared(ExternalPluginKey::ExtPluginsStaging)
                            } else {
                                i18n.msg_shared(ExternalPluginKey::ExtPluginsStageReview)
                            },
                            comp,
                        )
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(IconName::ShieldCheck)
                        .disabled(browser.busy_staging || !has_input)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            stage_cb(
                                CorePluginsAction::Browser(PluginBrowserAction::StageFromInput),
                                window,
                                cx,
                            );
                        }),
                    ),
                ),
        )
        .smooth_scroll()
        .motion(motion)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::test_snapshot_for_locale;
    use gpui_kit::{AppContext, Context, Render, TestAppContext, Window, size};
    use pawsh_core::{Locale, SurfaceStyle, ThemePalette};

    fn make_installed(idx: usize) -> InstalledExternalPluginUi {
        InstalledExternalPluginUi {
            id: format!("ext.installed.{idx}"),
            name: format!("Installed Extension {idx}"),
            version: "1.0.0".to_string(),
            author: "Pawsh".to_string(),
            description: format!("External extension #{idx} for virtualization testing"),
            runtime: if idx.is_multiple_of(2) {
                PluginRuntimeBadgeKind::Wasm
            } else {
                PluginRuntimeBadgeKind::Lua
            },
            api_version: 2,
            min_pawsh_version: Some("2.0.0".to_string()),
            active: !idx.is_multiple_of(3),
            fault_reason: None,
            signature: PluginSignatureBadge::Verified {
                key_id: "pawsh-official".to_string(),
            },
            capabilities: vec![ExternalCapabilityUiItem {
                bit: 1,
                canonical_key: "ui.settings".to_string(),
                risk: CapabilityRiskUi::Low,
                granted: true,
            }],
            allowed_domains: Vec::new(),
            allowed_paths: Vec::new(),
            panel_id: None,
        }
    }

    fn make_catalog(idx: usize) -> CatalogPluginUi {
        CatalogPluginUi {
            id: format!("ext.catalog.{idx}"),
            name: format!("Catalog Plugin {idx}"),
            version: "2.1.0".to_string(),
            author: "Community".to_string(),
            description: format!("Remote catalog entry #{idx}"),
            runtime: PluginRuntimeBadgeKind::Wasm,
            api_version: 2,
            min_pawsh_version: Some("2.0.0".to_string()),
            download_url: format!("https://example.invalid/plugins/{idx}.pawshpkg"),
            sha256: "0".repeat(64),
            has_signature: true,
            index_signature: None,
            requested_caps: Vec::new(),
            allowed_domains: Vec::new(),
            allowed_paths: Vec::new(),
            installed_version: None,
            compatible: true,
            incompatibility_reason: None,
        }
    }

    #[gpui_kit::test]
    fn external_plugin_browser_virtualizes_large_installed_and_catalog_lists(
        cx: &mut TestAppContext,
    ) {
        struct BrowserHarness {
            browser: ExternalPluginBrowserState,
            theme: ResolvedTheme,
        }

        impl Render for BrowserHarness {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let i18n = test_snapshot_for_locale(Locale::En);
                let on_action: CorePluginsCallback = Rc::new(|_, _, _| {});
                div()
                    .w(px(620.0))
                    .h(px(600.0))
                    .p(px(12.0))
                    .child(render_external_plugins_browser(
                        &self.browser,
                        true,
                        &i18n,
                        &self.theme,
                        MotionPolicy::instant(),
                        &on_action,
                    ))
            }
        }

        let browser = ExternalPluginBrowserState {
            installed: (0..50).map(make_installed).collect(),
            catalog: (0..80).map(make_catalog).collect(),
            ..ExternalPluginBrowserState::default()
        };
        let theme =
            ResolvedTheme::resolve(&ThemePalette::core_default(), &SurfaceStyle::core_opaque());

        let win = cx.open_window(size(px(640.0), px(640.0)), move |_, _| BrowserHarness {
            browser: browser.clone(),
            theme,
        });

        for sub_tab in [
            ExternalBrowserSubTab::Installed,
            ExternalBrowserSubTab::Catalog,
            ExternalBrowserSubTab::LocalOrUrl,
        ] {
            win.update(cx, |h, _, cx| {
                h.browser.sub_tab = sub_tab;
                cx.notify();
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(win.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
        }

        // Verify list states were populated with exact item counts.
        win.update(cx, |h, _, _| {
            assert_eq!(h.browser.installed_list_state.item_count(), 50);
            assert_eq!(h.browser.catalog_list_state.item_count(), 80);
        })
        .unwrap();
    }
}
