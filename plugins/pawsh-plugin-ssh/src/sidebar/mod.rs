//! Performance-optimized translucent SSH & Sessions sidebar (`264px` default).
//!
//! Performance invariants:
//! - Profiles are stored as `Arc<SshProfile>` (zero `SshProfile` clones per row).
//! - Filtered & sorted indices + row hover group names are cached in [`SidebarFilterCache`]
//!   and recomputed ONLY when filter text or profile list version changes (never per frame).
//! - Interactive controls use zero-allocation tuple `ElementId`s (`(&'static str, usize)`).

mod header;
mod host_row;
mod layout;
mod popovers;
mod sessions;
mod tree;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use self::header::{
    format_sidebar_entry_subtitle, is_section_badge_homogeneous, should_show_sidebar_badge,
};
pub use self::layout::render_ssh_sidebar;
pub use self::popovers::{render_new_connection_menu_popover, render_type_filter_popover};

use crate::CMD_NEW_HOST;
use crate::PEER_SFTP_PLUGIN_ID;
use crate::PEER_TUNNELS_PLUGIN_ID;
use crate::i18n::SshKey;
use crate::latency::LatencyUiSnapshot;
use crate::quick_connect::build_quick_connect_profile;
use crate::quick_connect::parse_quick_connect_target;
use gpui_kit::Context;
use gpui_kit::FontWeight;
use gpui_kit::Hsla;
use gpui_kit::IntoElement;
use gpui_kit::ParentElement;
use gpui_kit::Render;
use gpui_kit::SharedString;
use gpui_kit::Styled;
use gpui_kit::Window;
use gpui_kit::div;
use pawsh_core::I18nSnapshot;
use pawsh_core::LOCAL_TRANSPORT_ID;
use pawsh_core::TabId;
use pawsh_core::WindowId;
use pawsh_plugin_api::CommandId;
use pawsh_plugin_api::ConnectionCreateAction;
use pawsh_plugin_api::ConnectionProviderMeta;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::QuickConnectEntry;
use pawsh_plugin_api::QuickConnectProvider;
use pawsh_plugin_api::TabDragVisualMode;
use pawsh_plugin_api::TabDropIndicator;
use pawsh_plugin_api::TabOrganizationProvider;
use pawsh_plugin_api::WorkspaceHub;
use pawsh_ssh::SSH_TRANSPORT_ID;
use pawsh_ui::BASE_UI_REM_PX;
use pawsh_ui::HostActionSink;
use pawsh_ui::I18nUiExt;
use pawsh_ui::IconName;
use pawsh_ui::ResolvedTheme;
use pawsh_ui::ViewportScaleMetrics;
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::looks_like_i18n_key;
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::ui_rem;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Owned render context captured by `'static` virtualized SSH sidebar row closures.
pub(super) struct SshSidebarRenderCtx {
    pub theme: Arc<ResolvedTheme>,
    pub i18n: Arc<I18nSnapshot>,
    pub window_id: WindowId,
    pub active_tab: TabId,
    pub sidebar_row_py: f32,
    pub peers: SidebarPeerVisibility,
    pub preview_hub: Option<Arc<dyn WorkspaceHub>>,
    pub tab_org_provider: Option<Arc<dyn TabOrganizationProvider>>,
    pub drag_indicator: Option<TabDropIndicator>,
    pub latency_snapshot: LatencyUiSnapshot,
    pub motion: MotionPolicy,
    pub sink: HostActionSink,
}

/// Runtime toggle between Flat and Tree presentation for the Active Sessions section
/// whenever `pawsh.tabs` publishes [`TabOrganizationProvider`] in `ServiceRegistry`.
static ACTIVE_SESSIONS_TREE_MODE: AtomicBool = AtomicBool::new(true);

const SECTION_ACTIVE_SESSIONS: &str = "active_sessions";
const SECTION_SSH_SAVED: &str = "ssh_saved";
const SECTION_SSH_CONFIG: &str = "ssh_config";
const PEER_SPLIT_PANES_PLUGIN_ID: &str = "pawsh.split_panes";

/// Resolved visibility flags for peer-plugin UI triggers rendered inside the SSH sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SidebarPeerVisibility {
    pub show_sftp: bool,
    pub show_tunnels: bool,
    pub show_split: bool,
}

impl SidebarPeerVisibility {
    #[inline]
    #[must_use]
    pub(crate) fn from_view(view: &WorkspaceRenderView<'_>) -> Self {
        Self {
            show_sftp: view.is_plugin_active(PEER_SFTP_PLUGIN_ID),
            show_tunnels: view.is_plugin_active(PEER_TUNNELS_PLUGIN_ID),
            show_split: view.is_plugin_active(PEER_SPLIT_PANES_PLUGIN_ID),
        }
    }

    #[inline]
    #[must_use]
    pub(crate) const fn has_footer_peer_actions(self) -> bool {
        self.show_sftp || self.show_tunnels
    }

    #[inline]
    #[must_use]
    pub(crate) const fn has_ssh_session_hover_actions(
        self,
        is_ssh: bool,
        allow_close: bool,
    ) -> bool {
        allow_close || (is_ssh && (self.show_sftp || self.show_tunnels))
    }
}

/// Floating translucent ghost preview shown while dragging an active session tab or tab group
/// inside the left sidebar.
struct SidebarTabDragPreview {
    label: SharedString,
    accent: Hsla,
    bg: Hsla,
    fg: Hsla,
    border: Hsla,
    is_group: bool,
    count: Option<usize>,
    workspace_hub: Option<Arc<dyn WorkspaceHub>>,
    detach_label: SharedString,
    dock_label: SharedString,
}

impl Render for SidebarTabDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut pill = div()
            .px(ui_rem(10.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(7.0))
            .bg(self.bg.alpha(0.92))
            .border_1()
            .border_color(self.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .w(ui_rem(7.0))
                    .h(ui_rem(7.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(self.accent),
            )
            .child(
                div()
                    .max_w(ui_rem(180.0))
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(if self.is_group {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(self.label.clone()),
            );

        if let Some(count) = self.count {
            pill = pill.child(
                div()
                    .px(ui_rem(4.5))
                    .py(ui_rem(1.0))
                    .rounded_full()
                    .bg(self.accent.alpha(0.22))
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .child(count.to_string()),
            );
        }

        if let Some(badge_label) =
            self.workspace_hub
                .as_ref()
                .and_then(|hub| match hub.active_tab_drag_visual_mode() {
                    TabDragVisualMode::InWindow => None,
                    TabDragVisualMode::DetachNewWindow => Some(self.detach_label.clone()),
                    TabDragVisualMode::DockIntoWindow => Some(self.dock_label.clone()),
                })
        {
            pill = pill.child(
                div()
                    .px(ui_rem(5.0))
                    .py(ui_rem(1.0))
                    .rounded_full()
                    .bg(self.accent.alpha(0.26))
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .child(badge_label),
            );
        }

        pill
    }
}

#[inline]
fn dispatch_actions(
    actions: Vec<HostAction>,
    sink: &HostActionSink,
    window: &mut Window,
    cx: &mut gpui_kit::App,
) {
    for action in actions {
        sink(action, window, cx);
    }
}

/// Computes the responsive effective sidebar width matching `render_sidebar` clamping rules.
pub(crate) fn compute_sidebar_width(stored_width: f32, metrics: ViewportScaleMetrics) -> f32 {
    if !metrics.has_valid_width() {
        return stored_width.clamp(180.0, 380.0);
    }
    let design_vw = metrics.design_width();
    if design_vw > 420.0 {
        metrics
            .clamp_drawer_width_rems(stored_width.clamp(180.0, 380.0), 0.42, 210.0)
            .0
            * BASE_UI_REM_PX
    } else {
        let max_w = (design_vw - 48.0).clamp(180.0, 380.0);
        stored_width.clamp(180.0_f32.min(max_w), max_w)
    }
}

/// Resolves an i18n key or literal label contributed by a connection provider.
fn resolve_provider_label(view: &WorkspaceRenderView<'_>, raw: &str) -> SharedString {
    if looks_like_i18n_key(raw) {
        I18nUiExt::tr_dyn(view, raw)
    } else {
        SharedString::new(raw)
    }
}

/// Collects all enabled connection-creation submenu actions from active [`QuickConnectProvider`]s,
/// sorted deterministically by `(priority, id)` and deduplicated by `id`.
pub fn collect_connection_create_actions(
    view: &WorkspaceRenderView<'_>,
) -> Vec<ConnectionCreateAction> {
    collect_connection_create_actions_from(view.quick_connect)
}

/// Slice-based helper collecting sorted, deduplicated [`ConnectionCreateAction`]s from `providers`.
pub fn collect_connection_create_actions_from(
    providers: &[Arc<dyn QuickConnectProvider>],
) -> Vec<ConnectionCreateAction> {
    let mut actions: Vec<ConnectionCreateAction> = providers
        .iter()
        .flat_map(|provider| provider.create_actions())
        .collect();

    if actions.is_empty() {
        actions.push(ConnectionCreateAction {
            id: CMD_NEW_HOST.to_string(),
            label: SshKey::MenuNewSsh.key().to_string(),
            description: Some(SshKey::MenuNewSshDesc.key().to_string()),
            icon_path: Some(IconName::Server.asset_path().to_string()),
            command_id: CommandId::new(CMD_NEW_HOST),
            shortcut_hint: Some(
                if cfg!(target_os = "macos") {
                    "⌘⇧H"
                } else {
                    "Ctrl+Shift+H"
                }
                .to_string(),
            ),
            priority: 10,
        });
    }

    actions.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| a.id.cmp(&b.id)));
    let mut seen = HashSet::new();
    actions.retain(|action| seen.insert(action.id.clone()));
    actions
}

/// Collects all active [`QuickConnectProvider`]s together with their [`ConnectionProviderMeta`],
/// sorted deterministically by `(priority, provider_id)`.
pub fn collect_sidebar_providers<'a>(
    view: &WorkspaceRenderView<'a>,
) -> Vec<(&'a Arc<dyn QuickConnectProvider>, ConnectionProviderMeta)> {
    collect_sidebar_providers_from(view.quick_connect)
}

/// Slice-based helper collecting sorted `(provider, meta)` pairs from `providers`.
pub fn collect_sidebar_providers_from(
    providers: &[Arc<dyn QuickConnectProvider>],
) -> Vec<(&Arc<dyn QuickConnectProvider>, ConnectionProviderMeta)> {
    let mut sorted: Vec<_> = providers
        .iter()
        .map(|provider| (provider, provider.provider_meta()))
        .collect();
    sorted.sort_by(|(_, a), (_, b)| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
    sorted
}

/// Resolves all ad-hoc direct connection targets for `query` across enabled providers matching
/// `type_filter`, giving explicit non-SSH protocols (`telnet://`, `tcp://`, `COM3`, `mosh://`,
/// `docker://`, `k8s://`, `tmux-cc://`, `mux://`) priority over generic SSH fallback parsing.
pub fn collect_direct_connect_entries(
    query: &str,
    type_filter: Option<&str>,
    view: &WorkspaceRenderView<'_>,
) -> Vec<QuickConnectEntry> {
    collect_direct_connect_entries_from(query, type_filter, view.quick_connect, |target| {
        I18nUiExt::fmt(view, SshKey::connect_to(target)).to_string()
    })
}

/// Slice-based helper resolving ad-hoc direct connection targets across `providers`.
pub fn collect_direct_connect_entries_from(
    query: &str,
    type_filter: Option<&str>,
    providers: &[Arc<dyn QuickConnectProvider>],
    format_ssh_fallback_title: impl FnOnce(&str) -> String,
) -> Vec<QuickConnectEntry> {
    let trimmed = query.trim();
    if trimmed.is_empty() || trimmed.starts_with('>') {
        return Vec::new();
    }

    let sorted_providers = collect_sidebar_providers_from(providers);
    let mut non_ssh_entries = Vec::new();
    let mut ssh_provider_entry = None;

    for (provider, meta) in &sorted_providers {
        if let Some(filter_id) = type_filter
            && meta.provider_id != filter_id
        {
            continue;
        }
        if meta.provider_id == SSH_TRANSPORT_ID {
            ssh_provider_entry = provider.parse_direct_target(trimmed);
        } else if let Some(entry) = provider.parse_direct_target(trimmed) {
            non_ssh_entries.push(entry);
        }
    }

    if !non_ssh_entries.is_empty() {
        return non_ssh_entries;
    }

    if type_filter.is_none() || type_filter == Some(SSH_TRANSPORT_ID) {
        if let Some(entry) = ssh_provider_entry {
            return vec![entry];
        }
        if let Some(parsed) = parse_quick_connect_target(trimmed)
            && let Some(profile) = build_quick_connect_profile(&parsed)
        {
            let addr = profile.display_address();
            return vec![QuickConnectEntry {
                id: format!("ssh:direct:{addr}"),
                provider_id: SSH_TRANSPORT_ID.to_string(),
                title: format_ssh_fallback_title(parsed.as_str()),
                subtitle: addr,
                badge: Some("SSH".to_string()),
                icon_path: Some(IconName::Zap.asset_path().to_string()),
                color_tag: None,
                favorite: false,
                is_direct: true,
                target: profile.to_session_target(),
                edit_command: None,
                delete_command: None,
            }];
        }
    }

    Vec::new()
}

/// Resolves the highest-priority direct connection entry for pressing `Enter` in the sidebar filter.
pub fn resolve_direct_connect_entry(
    query: &str,
    type_filter: Option<&str>,
    view: &WorkspaceRenderView<'_>,
) -> Option<QuickConnectEntry> {
    collect_direct_connect_entries(query, type_filter, view)
        .into_iter()
        .next()
}

fn default_ssh_provider_meta() -> ConnectionProviderMeta {
    ConnectionProviderMeta {
        provider_id: SSH_TRANSPORT_ID.to_string(),
        display_name: SshKey::SidebarSshSectionTitle.key().to_string(),
        short_name: SshKey::SidebarTypeSsh.key().to_string(),
        icon_path: Some(IconName::Server.asset_path().to_string()),
        transport_schemes: vec![SSH_TRANSPORT_ID.to_string()],
        primary_create_command: Some(CommandId::new(CMD_NEW_HOST)),
        refresh_command: None,
        priority: 10,
        show_when_empty_in_filter: true,
    }
}

fn transport_fallback_icon(transport_id: &str) -> IconName {
    IconName::for_transport(transport_id)
}

fn transport_badge_label(transport_id: &str) -> Option<SharedString> {
    match transport_id {
        LOCAL_TRANSPORT_ID | "" => None,
        "ssh" => Some(SharedString::new_static("SSH")),
        "telnet" => Some(SharedString::new_static("Telnet")),
        "tcp" => Some(SharedString::new_static("TCP")),
        "serial" => Some(SharedString::new_static("Serial")),
        "mosh" => Some(SharedString::new_static("Mosh")),
        "docker" => Some(SharedString::new_static("Docker")),
        "podman" => Some(SharedString::new_static("Podman")),
        "k8s" => Some(SharedString::new_static("K8s")),
        "tmux-cc" => Some(SharedString::new_static("tmux")),
        "mux" => Some(SharedString::new_static("Mux")),
        other => Some(SharedString::from(other.to_ascii_uppercase())),
    }
}

fn hash_str_key(s: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in s.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
