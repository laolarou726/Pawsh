//! Workbench-level accessibility (`A11yController`) orchestration:
//! - One-time registration of `pawsh_ui::a11y::A11Y_BUNDLES` into [`pawsh_core::global_i18n`]
//! - Deterministic landmark, terminal-pane, and modal dialog [`A11yNodeId`] / [`FocusScopeId`] IDs
//! - Zero-overhead inactive fast-paths (`ctrl.is_active()`)
//! - Modal focus-trap push/pop lifecycle (Preferences, Plugin Z5 Overlays, Close Confirm,
//!   Dangerous Command Guard, and Multi-Line Paste Confirm) with exact focus restoration.

use pawsh_core::{Locale, PaneId};
use pawsh_ui::a11y::{
    A11yAnnouncement, A11yController, A11yKey, A11yLivePoliteness, A11yNode, A11yNodeId, A11yRole,
    A11yState, FocusEntry, FocusMoveOutcome, FocusScopeId,
};

/// Synthetic owner ID under which [`pawsh_ui::a11y::A11Y_BUNDLES`] are registered in
/// [`pawsh_core::global_i18n`].
pub const A11Y_I18N_OWNER: &str = "pawsh.ui.a11y";

/// Ensures bilingual (`en` + `zh-CN`) accessibility translation bundles (`a11y.*`) are
/// registered once into [`pawsh_core::global_i18n`] via the batched app i18n initializer.
pub fn ensure_a11y_i18n_registered() {
    crate::i18n::ensure_app_i18n_registered();
}

// --- Deterministic root chrome accessibility node IDs ---

pub const A11Y_NODE_TITLEBAR_TABS: A11yNodeId = A11yNodeId(10);
pub const A11Y_NODE_NEW_TAB_BTN: A11yNodeId = A11yNodeId(11);
pub const A11Y_NODE_SETTINGS_BTN: A11yNodeId = A11yNodeId(12);

// --- Deterministic persistent config recovery banner node IDs ---

pub const A11Y_NODE_CONFIG_RECOVERY_BANNER: A11yNodeId = A11yNodeId(20);
pub const A11Y_NODE_CONFIG_RECOVERY_OPEN: A11yNodeId = A11yNodeId(21);
pub const A11Y_NODE_CONFIG_RECOVERY_RELOAD: A11yNodeId = A11yNodeId(22);
pub const A11Y_NODE_CONFIG_RECOVERY_RESET: A11yNodeId = A11yNodeId(23);

// --- Deterministic dismissible unknown-keys warning banner node IDs (P6.4) ---

pub const A11Y_NODE_UNKNOWN_KEYS_BANNER: A11yNodeId = A11yNodeId(25);
pub const A11Y_NODE_UNKNOWN_KEYS_OPEN: A11yNodeId = A11yNodeId(26);
pub const A11Y_NODE_UNKNOWN_KEYS_DISMISS: A11yNodeId = A11yNodeId(27);

// --- Deterministic post-update rollback notice banner node IDs (P6.2) ---

pub const A11Y_NODE_UPDATE_ROLLBACK_BANNER: A11yNodeId = A11yNodeId(30);
pub const A11Y_NODE_UPDATE_ROLLBACK_RELEASES: A11yNodeId = A11yNodeId(31);
pub const A11Y_NODE_UPDATE_ROLLBACK_DISMISS: A11yNodeId = A11yNodeId(32);

// --- Deterministic modal focus-scope & dialog/control node IDs ---

pub const FOCUS_SCOPE_SETTINGS: FocusScopeId = FocusScopeId::new(100);
pub const A11Y_NODE_SETTINGS_DIALOG: A11yNodeId = A11yNodeId(100);
pub const A11Y_NODE_SETTINGS_NAV: A11yNodeId = A11yNodeId(101);
pub const A11Y_NODE_SETTINGS_CONTENT: A11yNodeId = A11yNodeId(102);
pub const A11Y_NODE_SETTINGS_CLOSE: A11yNodeId = A11yNodeId(103);

pub const FOCUS_SCOPE_PLUGIN_OVERLAY: FocusScopeId = FocusScopeId::new(200);
pub const A11Y_NODE_PLUGIN_OVERLAY_DIALOG: A11yNodeId = A11yNodeId(200);
pub const A11Y_NODE_PLUGIN_OVERLAY_INPUT: A11yNodeId = A11yNodeId(201);
pub const A11Y_NODE_PLUGIN_OVERLAY_LIST: A11yNodeId = A11yNodeId(202);
pub const A11Y_NODE_PLUGIN_OVERLAY_CLOSE: A11yNodeId = A11yNodeId(203);

pub const FOCUS_SCOPE_CLOSE_CONFIRM: FocusScopeId = FocusScopeId::new(300);
pub const A11Y_NODE_CLOSE_CONFIRM_DIALOG: A11yNodeId = A11yNodeId(300);
pub const A11Y_NODE_CLOSE_CONFIRM_REMEMBER: A11yNodeId = A11yNodeId(301);
pub const A11Y_NODE_CLOSE_CONFIRM_CANCEL: A11yNodeId = A11yNodeId(302);
pub const A11Y_NODE_CLOSE_CONFIRM_CONFIRM: A11yNodeId = A11yNodeId(303);

pub const FOCUS_SCOPE_COMMAND_GUARD: FocusScopeId = FocusScopeId::new(400);
pub const A11Y_NODE_COMMAND_GUARD_DIALOG: A11yNodeId = A11yNodeId(400);
pub const A11Y_NODE_COMMAND_GUARD_INPUT: A11yNodeId = A11yNodeId(401);
pub const A11Y_NODE_COMMAND_GUARD_CLEAR: A11yNodeId = A11yNodeId(402);
pub const A11Y_NODE_COMMAND_GUARD_CANCEL: A11yNodeId = A11yNodeId(403);
pub const A11Y_NODE_COMMAND_GUARD_EXECUTE: A11yNodeId = A11yNodeId(404);

pub const FOCUS_SCOPE_PASTE_CONFIRM: FocusScopeId = FocusScopeId::new(500);
pub const A11Y_NODE_PASTE_CONFIRM_DIALOG: A11yNodeId = A11yNodeId(500);
pub const A11Y_NODE_PASTE_CONFIRM_CANCEL: A11yNodeId = A11yNodeId(501);
pub const A11Y_NODE_PASTE_CONFIRM_SINGLE: A11yNodeId = A11yNodeId(502);
pub const A11Y_NODE_PASTE_CONFIRM_PASTE: A11yNodeId = A11yNodeId(503);

pub const FOCUS_SCOPE_PROFILE_EDITOR: FocusScopeId = FocusScopeId::new(600);
pub const A11Y_NODE_PROFILE_EDITOR_DIALOG: A11yNodeId = A11yNodeId(600);
pub const A11Y_NODE_PROFILE_EDITOR_CONTENT: A11yNodeId = A11yNodeId(601);
pub const A11Y_NODE_PROFILE_EDITOR_CANCEL: A11yNodeId = A11yNodeId(602);
pub const A11Y_NODE_PROFILE_EDITOR_SAVE: A11yNodeId = A11yNodeId(603);

pub const FOCUS_SCOPE_HISTORY_SEARCH: FocusScopeId = FocusScopeId::new(700);
pub const A11Y_NODE_HISTORY_DIALOG: A11yNodeId = A11yNodeId(700);
pub const A11Y_NODE_HISTORY_INPUT: A11yNodeId = A11yNodeId(701);
pub const A11Y_NODE_HISTORY_FILTERS: A11yNodeId = A11yNodeId(702);
pub const A11Y_NODE_HISTORY_LIST: A11yNodeId = A11yNodeId(703);
pub const A11Y_NODE_HISTORY_INSERT: A11yNodeId = A11yNodeId(704);
pub const A11Y_NODE_HISTORY_RUN: A11yNodeId = A11yNodeId(705);
pub const A11Y_NODE_HISTORY_DELETE: A11yNodeId = A11yNodeId(706);
pub const A11Y_NODE_HISTORY_CLOSE: A11yNodeId = A11yNodeId(707);

pub const FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM: FocusScopeId = FocusScopeId::new(800);
pub const A11Y_NODE_CLEAR_HISTORY_DIALOG: A11yNodeId = A11yNodeId(800);
pub const A11Y_NODE_CLEAR_HISTORY_CANCEL: A11yNodeId = A11yNodeId(801);
pub const A11Y_NODE_CLEAR_HISTORY_CONFIRM: A11yNodeId = A11yNodeId(802);

pub const FOCUS_SCOPE_MCP_APPROVAL: FocusScopeId = FocusScopeId::new(900);
pub const A11Y_NODE_MCP_APPROVAL_DIALOG: A11yNodeId = A11yNodeId(900);
pub const A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK: A11yNodeId = A11yNodeId(901);
pub const A11Y_NODE_MCP_APPROVAL_DENY: A11yNodeId = A11yNodeId(902);
pub const A11Y_NODE_MCP_APPROVAL_APPROVE: A11yNodeId = A11yNodeId(903);

pub const FOCUS_SCOPE_TRANSFER_MODAL: FocusScopeId = FocusScopeId::new(1000);
pub const A11Y_NODE_TRANSFER_DIALOG: A11yNodeId = A11yNodeId(1000);
pub const A11Y_NODE_TRANSFER_CHOOSE: A11yNodeId = A11yNodeId(1001);
pub const A11Y_NODE_TRANSFER_CANCEL: A11yNodeId = A11yNodeId(1002);

pub const FOCUS_SCOPE_SAVE_LAUNCH_CONFIG: FocusScopeId = FocusScopeId::new(1100);
pub const A11Y_NODE_SAVE_LAUNCH_DIALOG: A11yNodeId = A11yNodeId(1100);
pub const A11Y_NODE_SAVE_LAUNCH_NAME: A11yNodeId = A11yNodeId(1101);
pub const A11Y_NODE_SAVE_LAUNCH_DESC: A11yNodeId = A11yNodeId(1102);
pub const A11Y_NODE_SAVE_LAUNCH_CANCEL: A11yNodeId = A11yNodeId(1103);
pub const A11Y_NODE_SAVE_LAUNCH_SUBMIT: A11yNodeId = A11yNodeId(1104);

pub const FOCUS_SCOPE_WORKSPACE_TRUST: FocusScopeId = FocusScopeId::new(1200);
pub const A11Y_NODE_WORKSPACE_TRUST_DIALOG: A11yNodeId = A11yNodeId(1200);
pub const A11Y_NODE_WORKSPACE_TRUST_CANCEL: A11yNodeId = A11yNodeId(1201);
pub const A11Y_NODE_WORKSPACE_TRUST_RESTRICTED: A11yNodeId = A11yNodeId(1202);
pub const A11Y_NODE_WORKSPACE_TRUST_APPROVE: A11yNodeId = A11yNodeId(1203);

pub const FOCUS_SCOPE_MANAGE_LAUNCH_CONFIGS: FocusScopeId = FocusScopeId::new(1300);
pub const A11Y_NODE_MANAGE_LAUNCH_DIALOG: A11yNodeId = A11yNodeId(1300);
pub const A11Y_NODE_MANAGE_LAUNCH_SAVE: A11yNodeId = A11yNodeId(1301);
pub const A11Y_NODE_MANAGE_LAUNCH_CLOSE: A11yNodeId = A11yNodeId(1302);

pub const FOCUS_SCOPE_SETTINGS_IMPORT: FocusScopeId = FocusScopeId::new(1400);
pub const A11Y_NODE_SETTINGS_IMPORT_DIALOG: A11yNodeId = A11yNodeId(1400);
pub const A11Y_NODE_SETTINGS_IMPORT_CANCEL: A11yNodeId = A11yNodeId(1401);
pub const A11Y_NODE_SETTINGS_IMPORT_APPLY: A11yNodeId = A11yNodeId(1402);

pub const FOCUS_SCOPE_SETTINGS_RESET: FocusScopeId = FocusScopeId::new(1500);
pub const A11Y_NODE_SETTINGS_RESET_DIALOG: A11yNodeId = A11yNodeId(1500);
pub const A11Y_NODE_SETTINGS_RESET_CANCEL: A11yNodeId = A11yNodeId(1501);
pub const A11Y_NODE_SETTINGS_RESET_CONFIRM: A11yNodeId = A11yNodeId(1502);

pub const FOCUS_SCOPE_PLUGIN_PERMISSION: FocusScopeId = FocusScopeId::new(1600);
pub const A11Y_NODE_PLUGIN_PERM_DIALOG: A11yNodeId = A11yNodeId(1600);
pub const A11Y_NODE_PLUGIN_PERM_LIST: A11yNodeId = A11yNodeId(1601);
pub const A11Y_NODE_PLUGIN_PERM_CANCEL: A11yNodeId = A11yNodeId(1602);
pub const A11Y_NODE_PLUGIN_PERM_APPROVE: A11yNodeId = A11yNodeId(1603);

/// High-bit namespace separating dynamically allocated [`PaneId`] accessibility nodes from static
/// chrome/modal IDs (`0x1000_0000_0000_0000 | (pane_id & 0x0FFF_FFFF_FFFF_FFFF)`).
///
/// Masking the payload to the lower 60 bits guarantees bits 61..=63 remain `0`, keeping every
/// live pane node strictly disjoint from AccessKit's synthetic live-region (`1 << 62`) and
/// terminal `Role::TextRun` (`1 << 63`) ID namespaces even when `PaneId::as_u64()` has high bits set.
const PANE_NODE_NAMESPACE: u64 = 1 << 60;
const PANE_NODE_PAYLOAD_MASK: u64 = (1 << 60) - 1;

/// Maps a live [`PaneId`] deterministically to its non-zero [`A11yNodeId`].
#[inline]
#[must_use]
pub fn pane_a11y_node_id(pane_id: PaneId) -> A11yNodeId {
    A11yNodeId(PANE_NODE_NAMESPACE | (pane_id.as_u64() & PANE_NODE_PAYLOAD_MASK))
}

/// Updates the root [`A11yNodeId::ROOT`] window node's accessible title, emitting a native name
/// change notification only when an assistive technology client is active and the title changed.
pub fn sync_window_root_title(ctrl: &mut A11yController, title: &str) {
    let trimmed = title.trim();
    let label = if trimmed.is_empty() { "Pawsh" } else { trimmed };
    let changed = ctrl
        .tree()
        .node(A11yNodeId::ROOT)
        .is_none_or(|n| n.label != label);
    if !changed {
        return;
    }
    let _ = ctrl
        .tree_mut()
        .update_root(A11yNode::new(A11yNodeId::ROOT, A11yRole::Window, label));
    if ctrl.is_active() {
        ctrl.bridge().notify_name_changed(A11yNodeId::ROOT, label);
    }
}

/// Registers root workbench chrome landmarks + the active terminal pane node in `FocusScopeId::ROOT`
/// and mirrors focus onto the active terminal pane whenever no blocking modal is trapping focus.
pub fn sync_root_focus_scope(
    ctrl: &mut A11yController,
    active_pane_id: Option<PaneId>,
    active_session_label: Option<&str>,
    locale: Locale,
) {
    ensure_root_chrome_nodes(ctrl, locale);

    let mut entries = vec![
        FocusEntry::new(A11Y_NODE_TITLEBAR_TABS, 0, A11yRole::TabList),
        FocusEntry::new(A11Y_NODE_NEW_TAB_BTN, 1, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_SETTINGS_BTN, 2, A11yRole::Button),
    ];

    if let Some(pane_id) = active_pane_id {
        let term_node_id = pane_a11y_node_id(pane_id);
        if ctrl.tree().node(term_node_id).is_none() {
            let label = active_session_label
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| A11yKey::TerminalDefaultLabel.resolve(locale));
            let _ = ctrl.tree_mut().upsert_node(
                A11yNodeId::ROOT,
                A11yNode::new(term_node_id, A11yRole::Terminal, label),
            );
        }
        entries.push(FocusEntry::new(term_node_id, 3, A11yRole::Terminal));
        ctrl.focus_manager_mut()
            .set_scope_entries(FocusScopeId::ROOT, entries);

        if !ctrl.focus_manager().is_trapped() {
            let _ = ctrl.focus_manager_mut().set_focus(term_node_id);
            mirror_focus_to_tree_and_bridge(ctrl, Some(term_node_id));
        }
    } else {
        ctrl.focus_manager_mut()
            .set_scope_entries(FocusScopeId::ROOT, entries);
    }
}

/// Removes a closed pane's accessibility node from `ctrl`'s tree if present.
pub fn remove_pane_a11y_node(ctrl: &mut A11yController, pane_id: PaneId) {
    let node_id = pane_a11y_node_id(pane_id);
    if ctrl.tree().node(node_id).is_some() {
        let _ = ctrl.tree_mut().remove_subtree(node_id);
    }
}

/// Accessible label set for the persistent configuration recovery alert banner.
#[derive(Clone, Copy, Debug)]
pub struct ConfigRecoveryA11yLabels<'a> {
    pub banner_label: &'a str,
    pub open_file_label: &'a str,
    pub reload_label: &'a str,
    pub reset_label: &'a str,
    pub busy: bool,
}

/// Synchronizes the persistent config recovery alert banner and its 3 interactive buttons into
/// `ctrl`'s accessibility tree (`A11yRole::Alert` + child `A11yRole::Button`s), or removes the
/// subtree cleanly once recovery mode exits.
pub fn sync_config_recovery_a11y(
    ctrl: &mut A11yController,
    labels: Option<ConfigRecoveryA11yLabels<'_>>,
) {
    let Some(labels) = labels else {
        if ctrl.tree().node(A11Y_NODE_CONFIG_RECOVERY_BANNER).is_some() {
            let _ = ctrl
                .tree_mut()
                .remove_subtree(A11Y_NODE_CONFIG_RECOVERY_BANNER);
        }
        return;
    };

    let banner = A11yNode::new(
        A11Y_NODE_CONFIG_RECOVERY_BANNER,
        A11yRole::Alert,
        labels.banner_label,
    );
    let _ = ctrl.tree_mut().upsert_node(A11yNodeId::ROOT, banner);

    let open_btn = A11yNode::new(
        A11Y_NODE_CONFIG_RECOVERY_OPEN,
        A11yRole::Button,
        labels.open_file_label,
    );
    let reload_btn = A11yNode::new(
        A11Y_NODE_CONFIG_RECOVERY_RELOAD,
        A11yRole::Button,
        labels.reload_label,
    )
    .with_state(A11yState::new().with_disabled(labels.busy));
    let reset_btn = A11yNode::new(
        A11Y_NODE_CONFIG_RECOVERY_RESET,
        A11yRole::Button,
        labels.reset_label,
    )
    .with_state(A11yState::new().with_disabled(labels.busy));

    for child in [open_btn, reload_btn, reset_btn] {
        let _ = ctrl
            .tree_mut()
            .upsert_node(A11Y_NODE_CONFIG_RECOVERY_BANNER, child);
    }

    if ctrl.is_active() {
        ctrl.bridge()
            .notify_name_changed(A11Y_NODE_CONFIG_RECOVERY_BANNER, labels.banner_label);
    }
}

/// Localized labels for the post-update rollback alert banner accessibility nodes.
pub struct UpdateRollbackA11yLabels<'a> {
    pub banner: &'a str,
    pub view_releases: &'a str,
    pub dismiss: &'a str,
}

/// Syncs or removes the post-update rollback alert banner in `ctrl`'s [`A11yTree`].
pub fn sync_update_rollback_a11y(
    ctrl: &mut A11yController,
    labels: Option<UpdateRollbackA11yLabels<'_>>,
) {
    let Some(labels) = labels else {
        if ctrl.tree().node(A11Y_NODE_UPDATE_ROLLBACK_BANNER).is_some() {
            let _ = ctrl
                .tree_mut()
                .remove_subtree(A11Y_NODE_UPDATE_ROLLBACK_BANNER);
        }
        return;
    };

    let banner = A11yNode::new(
        A11Y_NODE_UPDATE_ROLLBACK_BANNER,
        A11yRole::Alert,
        labels.banner,
    );
    let _ = ctrl.tree_mut().upsert_node(A11yNodeId::ROOT, banner);

    let releases_btn = A11yNode::new(
        A11Y_NODE_UPDATE_ROLLBACK_RELEASES,
        A11yRole::Button,
        labels.view_releases,
    );
    let dismiss_btn = A11yNode::new(
        A11Y_NODE_UPDATE_ROLLBACK_DISMISS,
        A11yRole::Button,
        labels.dismiss,
    );
    for child in [releases_btn, dismiss_btn] {
        let _ = ctrl
            .tree_mut()
            .upsert_node(A11Y_NODE_UPDATE_ROLLBACK_BANNER, child);
    }

    if ctrl.is_active() {
        ctrl.bridge()
            .notify_name_changed(A11Y_NODE_UPDATE_ROLLBACK_BANNER, labels.banner);
    }
}

/// Announces a configuration recovery status update to an active screen reader (zero-overhead
/// no-op when no assistive technology client is active).
pub fn announce_config_recovery(ctrl: &A11yController, message: &str, assertive: bool) {
    if !ctrl.is_active() {
        return;
    }
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return;
    }
    let announcement = A11yAnnouncement {
        message: trimmed.to_string(),
        politeness: if assertive {
            A11yLivePoliteness::Assertive
        } else {
            A11yLivePoliteness::Polite
        },
        timestamp_ms: pawsh_core::unix_epoch_ms(),
    };
    ctrl.bridge().announce(&announcement);
}

/// Accessible label set for the dismissible unknown-keys / future-version warning banner (`P6.4`).
#[derive(Clone, Copy, Debug)]
pub struct UnknownKeysA11yLabels<'a> {
    pub banner: &'a str,
    pub open_config: &'a str,
    pub dismiss: &'a str,
}

/// Synchronizes the dismissible unknown-keys warning banner (`A11yRole::Alert`) and its action
/// buttons into `ctrl`'s accessibility tree, or removes the subtree when cleared/dismissed.
pub fn sync_unknown_keys_a11y(
    ctrl: &mut A11yController,
    labels: Option<UnknownKeysA11yLabels<'_>>,
) {
    let Some(labels) = labels else {
        if ctrl.tree().node(A11Y_NODE_UNKNOWN_KEYS_BANNER).is_some() {
            let _ = ctrl
                .tree_mut()
                .remove_subtree(A11Y_NODE_UNKNOWN_KEYS_BANNER);
        }
        return;
    };

    let banner = A11yNode::new(
        A11Y_NODE_UNKNOWN_KEYS_BANNER,
        A11yRole::Alert,
        labels.banner,
    );
    let _ = ctrl
        .tree_mut()
        .upsert_node(A11Y_NODE_ROOT_PARENT_ID, banner);
    let open_btn = A11yNode::new(
        A11Y_NODE_UNKNOWN_KEYS_OPEN,
        A11yRole::Button,
        labels.open_config,
    );
    let dismiss_btn = A11yNode::new(
        A11Y_NODE_UNKNOWN_KEYS_DISMISS,
        A11yRole::Button,
        labels.dismiss,
    );
    for child in [open_btn, dismiss_btn] {
        let _ = ctrl
            .tree_mut()
            .upsert_node(A11Y_NODE_UNKNOWN_KEYS_BANNER, child);
    }

    if ctrl.is_active() {
        ctrl.bridge()
            .notify_name_changed(A11Y_NODE_UNKNOWN_KEYS_BANNER, labels.banner);
    }
}

const A11Y_NODE_ROOT_PARENT_ID: A11yNodeId = A11yNodeId::ROOT;

/// Politely announces an unknown-keys or settings-bundle status update when AT is active.
pub fn announce_unknown_keys(ctrl: &A11yController, message: &str) {
    announce_config_recovery(ctrl, message, false);
}

/// Pushes a blocking Settings Import Preview Diff modal focus trap onto `ctrl` (`P6.4`).
pub fn push_settings_import_modal_scope(
    ctrl: &mut A11yController,
    title: &str,
    cancel_label: &str,
    apply_label: &str,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_SETTINGS_IMPORT_DIALOG, A11yRole::Dialog, title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_SETTINGS_IMPORT_CANCEL,
            A11yRole::Button,
            cancel_label,
        ),
        A11yNode::new(
            A11Y_NODE_SETTINGS_IMPORT_APPLY,
            A11yRole::Button,
            apply_label,
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_SETTINGS_IMPORT_CANCEL, 0, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_SETTINGS_IMPORT_APPLY, 1, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_SETTINGS_IMPORT, dialog, children, entries)
}

/// Pushes a blocking Reset All Settings confirmation modal focus trap onto `ctrl` (`P6.4`).
pub fn push_settings_reset_modal_scope(
    ctrl: &mut A11yController,
    title: &str,
    cancel_label: &str,
    confirm_label: &str,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_SETTINGS_RESET_DIALOG, A11yRole::Dialog, title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_SETTINGS_RESET_CANCEL,
            A11yRole::Button,
            cancel_label,
        ),
        A11yNode::new(
            A11Y_NODE_SETTINGS_RESET_CONFIRM,
            A11yRole::Button,
            confirm_label,
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_SETTINGS_RESET_CANCEL, 0, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_SETTINGS_RESET_CONFIRM, 1, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_SETTINGS_RESET, dialog, children, entries)
}

/// Formats a concise bilingual-safe summary for [`pawsh_ui::a11y::TerminalA11yAdapter::announce_danger_confirmation`].
#[must_use]
pub fn format_danger_guard_summary(env_label: &str, command: &str, reason: &str) -> String {
    let env = env_label.trim();
    let cmd = command.trim();
    let rsn = reason.trim();
    match (env.is_empty(), cmd.is_empty(), rsn.is_empty()) {
        (false, false, false) => format!("[{env}] {cmd} — {rsn}"),
        (false, false, true) => format!("[{env}] {cmd}"),
        (false, true, false) => format!("[{env}] {rsn}"),
        (true, false, false) => format!("{cmd} — {rsn}"),
        (true, false, true) => cmd.to_string(),
        (true, true, false) => rsn.to_string(),
        (false, true, true) => env.to_string(),
        (true, true, true) => String::new(),
    }
}

/// Pushes a blocking Preferences modal focus trap onto `ctrl`.
pub fn push_settings_modal_scope(ctrl: &mut A11yController, locale: Locale) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(
        A11Y_NODE_SETTINGS_DIALOG,
        A11yRole::Dialog,
        A11yKey::ModalSettingsTitle.resolve(locale),
    )
    .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_SETTINGS_NAV,
            A11yRole::ListItem,
            A11yKey::ModalSettingsNav.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_SETTINGS_CONTENT,
            A11yRole::Region,
            A11yKey::ModalSettingsContent.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_SETTINGS_CLOSE,
            A11yRole::Button,
            A11yKey::ModalSettingsClose.resolve(locale),
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_SETTINGS_NAV, 0, A11yRole::ListItem),
        FocusEntry::new(A11Y_NODE_SETTINGS_CONTENT, 1, A11yRole::Region),
        FocusEntry::new(A11Y_NODE_SETTINGS_CLOSE, 2, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_SETTINGS, dialog, children, entries)
}

/// Pushes a blocking Local Terminal Profile Appearance Editor modal focus trap onto `ctrl`.
pub fn push_profile_editor_modal_scope(
    ctrl: &mut A11yController,
    title: &str,
    cancel_label: &str,
    save_label: &str,
    locale: Locale,
) -> Option<A11yNodeId> {
    let dialog_title = if title.trim().is_empty() {
        A11yKey::RoleDialog.resolve(locale)
    } else {
        title.trim()
    };
    let dialog = A11yNode::new(
        A11Y_NODE_PROFILE_EDITOR_DIALOG,
        A11yRole::Dialog,
        dialog_title,
    )
    .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_PROFILE_EDITOR_CONTENT,
            A11yRole::Region,
            A11yKey::ModalSettingsContent.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_PROFILE_EDITOR_CANCEL,
            A11yRole::Button,
            cancel_label,
        ),
        A11yNode::new(A11Y_NODE_PROFILE_EDITOR_SAVE, A11yRole::Button, save_label),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_PROFILE_EDITOR_CONTENT, 0, A11yRole::Region),
        FocusEntry::new(A11Y_NODE_PROFILE_EDITOR_CANCEL, 1, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_PROFILE_EDITOR_SAVE, 2, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_PROFILE_EDITOR, dialog, children, entries)
}

/// Pushes a blocking Plugin Z5 overlay modal focus trap onto `ctrl`.
pub fn push_plugin_overlay_modal_scope(
    ctrl: &mut A11yController,
    overlay_label: &str,
    locale: Locale,
) -> Option<A11yNodeId> {
    let title = if overlay_label.trim().is_empty() {
        A11yKey::RoleDialog.resolve(locale)
    } else {
        overlay_label.trim()
    };
    let dialog = A11yNode::new(A11Y_NODE_PLUGIN_OVERLAY_DIALOG, A11yRole::Dialog, title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_PLUGIN_OVERLAY_INPUT,
            A11yRole::TextField,
            A11yKey::ModalOverlayInput.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_PLUGIN_OVERLAY_LIST,
            A11yRole::ListItem,
            A11yKey::ModalOverlayList.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_PLUGIN_OVERLAY_CLOSE,
            A11yRole::Button,
            A11yKey::ModalOverlayClose.resolve(locale),
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_PLUGIN_OVERLAY_INPUT, 0, A11yRole::TextField),
        FocusEntry::new(A11Y_NODE_PLUGIN_OVERLAY_LIST, 1, A11yRole::ListItem),
        FocusEntry::new(A11Y_NODE_PLUGIN_OVERLAY_CLOSE, 2, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_PLUGIN_OVERLAY, dialog, children, entries)
}

/// Updates the accessible label of an already-open Plugin Z5 overlay dialog without disturbing
/// the modal stack's saved focus restoration target.
pub fn update_plugin_overlay_dialog_label(ctrl: &mut A11yController, overlay_label: &str) {
    let trimmed = overlay_label.trim();
    if trimmed.is_empty() || ctrl.tree().node(A11Y_NODE_PLUGIN_OVERLAY_DIALOG).is_none() {
        return;
    }
    let dialog = A11yNode::new(A11Y_NODE_PLUGIN_OVERLAY_DIALOG, A11yRole::Dialog, trimmed)
        .with_state(A11yState::new().with_modal(true));
    let _ = ctrl.tree_mut().upsert_node(A11yNodeId::ROOT, dialog);
    if ctrl.is_active() {
        ctrl.bridge()
            .notify_name_changed(A11Y_NODE_PLUGIN_OVERLAY_DIALOG, trimmed);
    }
}

/// Pushes a blocking Close-Window / Quit confirmation modal focus trap onto `ctrl`.
pub fn push_close_confirm_modal_scope(
    ctrl: &mut A11yController,
    title: &str,
    remember_label: &str,
    cancel_label: &str,
    confirm_label: &str,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_CLOSE_CONFIRM_DIALOG, A11yRole::Dialog, title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_CLOSE_CONFIRM_REMEMBER,
            A11yRole::Checkbox,
            remember_label,
        ),
        A11yNode::new(
            A11Y_NODE_CLOSE_CONFIRM_CANCEL,
            A11yRole::Button,
            cancel_label,
        ),
        A11yNode::new(
            A11Y_NODE_CLOSE_CONFIRM_CONFIRM,
            A11yRole::Button,
            confirm_label,
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_CLOSE_CONFIRM_REMEMBER, 0, A11yRole::Checkbox),
        FocusEntry::new(A11Y_NODE_CLOSE_CONFIRM_CANCEL, 1, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_CLOSE_CONFIRM_CONFIRM, 2, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_CLOSE_CONFIRM, dialog, children, entries)
}

/// Builds the deterministic [`FocusEntry`] list for the Dangerous Command Guard modal.
#[must_use]
pub fn command_guard_focus_entries(
    wants_typed_input: bool,
    blocked: bool,
    can_execute: bool,
) -> Vec<FocusEntry> {
    let mut entries = Vec::with_capacity(4);
    if wants_typed_input && !blocked {
        entries.push(FocusEntry::new(
            A11Y_NODE_COMMAND_GUARD_INPUT,
            0,
            A11yRole::TextField,
        ));
    }
    entries.push(FocusEntry::new(
        A11Y_NODE_COMMAND_GUARD_CLEAR,
        1,
        A11yRole::Button,
    ));
    entries.push(FocusEntry::new(
        A11Y_NODE_COMMAND_GUARD_CANCEL,
        2,
        A11yRole::Button,
    ));
    if !blocked {
        entries.push(
            FocusEntry::new(A11Y_NODE_COMMAND_GUARD_EXECUTE, 3, A11yRole::Button)
                .enabled(can_execute),
        );
    }
    entries
}

/// Pushes a blocking Dangerous-Command Guard (`PROD`/`STAGING`) modal focus trap onto `ctrl`.
#[allow(
    clippy::too_many_arguments,
    reason = "modal focus scope helper accepts independent dialog title, guard flags, and locale"
)]
pub fn push_command_guard_modal_scope(
    ctrl: &mut A11yController,
    title: &str,
    wants_typed_input: bool,
    blocked: bool,
    can_execute: bool,
    locale: Locale,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_COMMAND_GUARD_DIALOG, A11yRole::Dialog, title)
        .with_state(A11yState::new().with_modal(true));
    let mut children = Vec::with_capacity(4);
    if wants_typed_input && !blocked {
        children.push(A11yNode::new(
            A11Y_NODE_COMMAND_GUARD_INPUT,
            A11yRole::TextField,
            A11yKey::ModalGuardInput.resolve(locale),
        ));
    }
    children.push(A11yNode::new(
        A11Y_NODE_COMMAND_GUARD_CLEAR,
        A11yRole::Button,
        A11yKey::ModalGuardClear.resolve(locale),
    ));
    children.push(A11yNode::new(
        A11Y_NODE_COMMAND_GUARD_CANCEL,
        A11yRole::Button,
        A11yKey::ModalGuardCancel.resolve(locale),
    ));
    if !blocked {
        children.push(
            A11yNode::new(
                A11Y_NODE_COMMAND_GUARD_EXECUTE,
                A11yRole::Button,
                A11yKey::ModalGuardExecute.resolve(locale),
            )
            .with_state(A11yState::new().with_disabled(!can_execute)),
        );
    }
    let entries = command_guard_focus_entries(wants_typed_input, blocked, can_execute);
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_COMMAND_GUARD, dialog, children, entries)
}

/// Updates the Dangerous Command Guard modal's focus entries and button disabled state as the
/// operator types the confirmation phrase (enabling `Execute Anyway` once matched).
pub fn update_command_guard_modal_entries(
    ctrl: &mut A11yController,
    wants_typed_input: bool,
    blocked: bool,
    can_execute: bool,
) {
    if ctrl.focus_manager().active_scope() != FOCUS_SCOPE_COMMAND_GUARD {
        return;
    }
    let entries = command_guard_focus_entries(wants_typed_input, blocked, can_execute);
    ctrl.focus_manager_mut()
        .set_scope_entries(FOCUS_SCOPE_COMMAND_GUARD, entries);
    if !blocked && let Some(mut node) = ctrl.tree().node(A11Y_NODE_COMMAND_GUARD_EXECUTE).cloned() {
        node.state.disabled = !can_execute;
        let _ = ctrl
            .tree_mut()
            .upsert_node(A11Y_NODE_COMMAND_GUARD_DIALOG, node);
    }
}

/// Pushes a blocking Multi-Line Paste Confirmation modal focus trap onto `ctrl`.
pub fn push_paste_confirm_modal_scope(
    ctrl: &mut A11yController,
    locale: Locale,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(
        A11Y_NODE_PASTE_CONFIRM_DIALOG,
        A11yRole::Dialog,
        A11yKey::ModalPasteTitle.resolve(locale),
    )
    .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_PASTE_CONFIRM_CANCEL,
            A11yRole::Button,
            A11yKey::ModalPasteCancel.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_PASTE_CONFIRM_SINGLE,
            A11yRole::Button,
            A11yKey::ModalPasteSingle.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_PASTE_CONFIRM_PASTE,
            A11yRole::Button,
            A11yKey::ModalPasteConfirm.resolve(locale),
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_PASTE_CONFIRM_CANCEL, 0, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_PASTE_CONFIRM_SINGLE, 1, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_PASTE_CONFIRM_PASTE, 2, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_PASTE_CONFIRM, dialog, children, entries)
}

/// Localized accessible label set for the Ctrl+R Command History fuzzy search modal.
#[derive(Clone, Copy, Debug)]
pub struct HistorySearchA11yLabels<'a> {
    pub title: &'a str,
    pub search_label: &'a str,
    pub insert_label: &'a str,
    pub run_label: &'a str,
    pub delete_label: &'a str,
    pub close_label: &'a str,
}

/// Pushes a blocking Ctrl+R Command History fuzzy search modal focus trap onto `ctrl`.
pub fn push_history_search_modal_scope(
    ctrl: &mut A11yController,
    labels: &HistorySearchA11yLabels<'_>,
    locale: Locale,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_HISTORY_DIALOG, A11yRole::Dialog, labels.title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_HISTORY_INPUT,
            A11yRole::TextField,
            labels.search_label,
        ),
        A11yNode::new(A11Y_NODE_HISTORY_FILTERS, A11yRole::Region, labels.title),
        A11yNode::new(
            A11Y_NODE_HISTORY_LIST,
            A11yRole::ListItem,
            A11yKey::ModalOverlayList.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_HISTORY_INSERT,
            A11yRole::Button,
            labels.insert_label,
        ),
        A11yNode::new(A11Y_NODE_HISTORY_RUN, A11yRole::Button, labels.run_label),
        A11yNode::new(
            A11Y_NODE_HISTORY_DELETE,
            A11yRole::Button,
            labels.delete_label,
        ),
        A11yNode::new(
            A11Y_NODE_HISTORY_CLOSE,
            A11yRole::Button,
            labels.close_label,
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_HISTORY_INPUT, 0, A11yRole::TextField),
        FocusEntry::new(A11Y_NODE_HISTORY_FILTERS, 1, A11yRole::Region),
        FocusEntry::new(A11Y_NODE_HISTORY_LIST, 2, A11yRole::ListItem),
        FocusEntry::new(A11Y_NODE_HISTORY_INSERT, 3, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_HISTORY_RUN, 4, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_HISTORY_DELETE, 5, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_HISTORY_CLOSE, 6, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_HISTORY_SEARCH, dialog, children, entries)
}

/// Pushes a blocking Clear Command History confirmation modal focus trap onto `ctrl`.
pub fn push_clear_history_confirm_modal_scope(
    ctrl: &mut A11yController,
    title: &str,
    cancel_label: &str,
    confirm_label: &str,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_CLEAR_HISTORY_DIALOG, A11yRole::Dialog, title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_CLEAR_HISTORY_CANCEL,
            A11yRole::Button,
            cancel_label,
        ),
        A11yNode::new(
            A11Y_NODE_CLEAR_HISTORY_CONFIRM,
            A11yRole::Button,
            confirm_label,
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_CLEAR_HISTORY_CANCEL, 0, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_CLEAR_HISTORY_CONFIRM, 1, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(
        ctrl,
        FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM,
        dialog,
        children,
        entries,
    )
}

/// Builds the focus-ring entry list for the Pawsh MCP Tool Approval modal.
#[must_use]
pub fn mcp_approval_focus_entries(requires_checkbox: bool, can_approve: bool) -> Vec<FocusEntry> {
    let mut entries = Vec::with_capacity(3);
    let mut order = 0;
    if requires_checkbox {
        entries.push(FocusEntry::new(
            A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK,
            order,
            A11yRole::Checkbox,
        ));
        order += 1;
    }
    entries.push(FocusEntry::new(
        A11Y_NODE_MCP_APPROVAL_DENY,
        order,
        A11yRole::Button,
    ));
    order += 1;
    let mut approve = FocusEntry::new(A11Y_NODE_MCP_APPROVAL_APPROVE, order, A11yRole::Button);
    approve.enabled = can_approve;
    entries.push(approve);
    entries
}

/// Accessible label bundle for the Pawsh MCP Tool Approval modal.
#[derive(Clone, Copy, Debug)]
pub struct McpApprovalA11yLabels<'a> {
    pub title: &'a str,
    pub confirm_checkbox_label: &'a str,
    pub deny_label: &'a str,
    pub approve_label: &'a str,
}

/// Pushes a blocking Pawsh MCP Tool Approval modal focus trap onto `ctrl`.
pub fn push_mcp_approval_modal_scope(
    ctrl: &mut A11yController,
    labels: &McpApprovalA11yLabels<'_>,
    requires_checkbox: bool,
    can_approve: bool,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(
        A11Y_NODE_MCP_APPROVAL_DIALOG,
        A11yRole::Dialog,
        labels.title,
    )
    .with_state(A11yState::new().with_modal(true));
    let mut children = Vec::with_capacity(3);
    if requires_checkbox {
        children.push(
            A11yNode::new(
                A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK,
                A11yRole::Checkbox,
                labels.confirm_checkbox_label,
            )
            .with_state(A11yState::new().with_checked(can_approve)),
        );
    }
    children.push(A11yNode::new(
        A11Y_NODE_MCP_APPROVAL_DENY,
        A11yRole::Button,
        labels.deny_label,
    ));
    children.push(
        A11yNode::new(
            A11Y_NODE_MCP_APPROVAL_APPROVE,
            A11yRole::Button,
            labels.approve_label,
        )
        .with_state(A11yState::new().with_disabled(!can_approve)),
    );
    let entries = mcp_approval_focus_entries(requires_checkbox, can_approve);
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_MCP_APPROVAL, dialog, children, entries)
}

/// Updates the Pawsh MCP Tool Approval modal focus entries and control states after toggling the
/// review checkbox.
pub fn update_mcp_approval_modal_entries(
    ctrl: &mut A11yController,
    requires_checkbox: bool,
    can_approve: bool,
) {
    if ctrl.focus_manager().active_scope() != FOCUS_SCOPE_MCP_APPROVAL {
        return;
    }
    let entries = mcp_approval_focus_entries(requires_checkbox, can_approve);
    ctrl.focus_manager_mut()
        .set_scope_entries(FOCUS_SCOPE_MCP_APPROVAL, entries);
    if requires_checkbox
        && let Some(mut chk) = ctrl
            .tree()
            .node(A11Y_NODE_MCP_APPROVAL_CONFIRM_CHK)
            .cloned()
    {
        chk.state.checked = Some(can_approve);
        let _ = ctrl
            .tree_mut()
            .upsert_node(A11Y_NODE_MCP_APPROVAL_DIALOG, chk);
    }
    if let Some(mut btn) = ctrl.tree().node(A11Y_NODE_MCP_APPROVAL_APPROVE).cloned() {
        btn.state.disabled = !can_approve;
        let _ = ctrl
            .tree_mut()
            .upsert_node(A11Y_NODE_MCP_APPROVAL_DIALOG, btn);
    }
}

/// Accessible label bundle for the in-band ZMODEM / trzsz file transfer progress modal.
#[derive(Clone, Copy, Debug)]
pub struct TransferModalA11yLabels<'a> {
    pub title: &'a str,
    pub choose_files_label: &'a str,
    pub cancel_label: &'a str,
}

/// Builds focus-ring entries for the in-band terminal file transfer modal.
#[must_use]
pub fn transfer_modal_focus_entries(show_choose_files: bool) -> Vec<FocusEntry> {
    let mut entries = Vec::with_capacity(2);
    let mut order = 0;
    if show_choose_files {
        entries.push(FocusEntry::new(
            A11Y_NODE_TRANSFER_CHOOSE,
            order,
            A11yRole::Button,
        ));
        order += 1;
    }
    entries.push(FocusEntry::new(
        A11Y_NODE_TRANSFER_CANCEL,
        order,
        A11yRole::Button,
    ));
    entries
}

/// Pushes a blocking ZMODEM / trzsz file transfer modal focus trap onto `ctrl`.
pub fn push_transfer_modal_scope(
    ctrl: &mut A11yController,
    labels: &TransferModalA11yLabels<'_>,
    show_choose_files: bool,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_TRANSFER_DIALOG, A11yRole::Dialog, labels.title)
        .with_state(A11yState::new().with_modal(true));
    let mut children = Vec::with_capacity(2);
    if show_choose_files {
        children.push(A11yNode::new(
            A11Y_NODE_TRANSFER_CHOOSE,
            A11yRole::Button,
            labels.choose_files_label,
        ));
    }
    children.push(A11yNode::new(
        A11Y_NODE_TRANSFER_CANCEL,
        A11yRole::Button,
        labels.cancel_label,
    ));
    let entries = transfer_modal_focus_entries(show_choose_files);
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_TRANSFER_MODAL, dialog, children, entries)
}

/// Accessible label bundle for the External Plugin Install & Permission Approval modal (`P6.1`).
#[derive(Clone, Copy, Debug)]
pub struct PluginPermissionA11yLabels<'a> {
    pub title: &'a str,
    pub permissions_list_label: &'a str,
    pub cancel_label: &'a str,
    pub approve_label: &'a str,
}

/// Builds focus-ring entries for the External Plugin Install & Permission Approval modal.
#[must_use]
pub fn plugin_permission_focus_entries(can_approve: bool) -> Vec<FocusEntry> {
    let mut approve = FocusEntry::new(A11Y_NODE_PLUGIN_PERM_APPROVE, 2, A11yRole::Button);
    approve.enabled = can_approve;
    vec![
        FocusEntry::new(A11Y_NODE_PLUGIN_PERM_LIST, 0, A11yRole::Region),
        FocusEntry::new(A11Y_NODE_PLUGIN_PERM_CANCEL, 1, A11yRole::Button),
        approve,
    ]
}

/// Pushes a blocking External Plugin Install & Permission Approval modal focus trap onto `ctrl`.
pub fn push_plugin_permission_modal_scope(
    ctrl: &mut A11yController,
    labels: &PluginPermissionA11yLabels<'_>,
    can_approve: bool,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_PLUGIN_PERM_DIALOG, A11yRole::Dialog, labels.title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_PLUGIN_PERM_LIST,
            A11yRole::Region,
            labels.permissions_list_label,
        ),
        A11yNode::new(
            A11Y_NODE_PLUGIN_PERM_CANCEL,
            A11yRole::Button,
            labels.cancel_label,
        ),
        A11yNode::new(
            A11Y_NODE_PLUGIN_PERM_APPROVE,
            A11yRole::Button,
            labels.approve_label,
        )
        .with_state(A11yState::new().with_disabled(!can_approve)),
    ];
    let entries = plugin_permission_focus_entries(can_approve);
    push_modal_scope_with_nodes(
        ctrl,
        FOCUS_SCOPE_PLUGIN_PERMISSION,
        dialog,
        children,
        entries,
    )
}

/// Updates the transfer modal's focus-trap entries when transitioning from file selection into
/// active transfer streaming.
pub fn update_transfer_modal_entries(
    ctrl: &mut A11yController,
    labels: &TransferModalA11yLabels<'_>,
    show_choose_files: bool,
) {
    if ctrl.focus_manager().active_scope() != FOCUS_SCOPE_TRANSFER_MODAL {
        return;
    }
    if show_choose_files {
        let _ = ctrl.tree_mut().upsert_node(
            A11Y_NODE_TRANSFER_DIALOG,
            A11yNode::new(
                A11Y_NODE_TRANSFER_CHOOSE,
                A11yRole::Button,
                labels.choose_files_label,
            ),
        );
    } else if ctrl.tree().node(A11Y_NODE_TRANSFER_CHOOSE).is_some() {
        let _ = ctrl.tree_mut().remove_subtree(A11Y_NODE_TRANSFER_CHOOSE);
    }
    let _ = ctrl.tree_mut().upsert_node(
        A11Y_NODE_TRANSFER_DIALOG,
        A11yNode::new(
            A11Y_NODE_TRANSFER_CANCEL,
            A11yRole::Button,
            labels.cancel_label,
        ),
    );
    let entries = transfer_modal_focus_entries(show_choose_files);
    ctrl.focus_manager_mut()
        .set_scope_entries(FOCUS_SCOPE_TRANSFER_MODAL, entries);
    if !show_choose_files && ctrl.focus_manager().focused() != Some(A11Y_NODE_TRANSFER_CANCEL) {
        let _ = ctrl
            .focus_manager_mut()
            .set_focus(A11Y_NODE_TRANSFER_CANCEL);
    }
    let synced_focus = ctrl.focus_manager().focused();
    mirror_focus_to_tree_and_bridge(ctrl, synced_focus);
}

/// Accessible label bundle for the Save Current Layout as Launch Config modal.
#[derive(Clone, Copy, Debug)]
pub struct SaveLaunchConfigA11yLabels<'a> {
    pub title: &'a str,
    pub name_label: &'a str,
    pub desc_label: &'a str,
    pub cancel_label: &'a str,
    pub submit_label: &'a str,
}

/// Pushes a blocking Save Launch Config modal focus trap onto `ctrl`.
pub fn push_save_launch_config_modal_scope(
    ctrl: &mut A11yController,
    labels: &SaveLaunchConfigA11yLabels<'_>,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_SAVE_LAUNCH_DIALOG, A11yRole::Dialog, labels.title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_SAVE_LAUNCH_NAME,
            A11yRole::TextField,
            labels.name_label,
        ),
        A11yNode::new(
            A11Y_NODE_SAVE_LAUNCH_DESC,
            A11yRole::TextField,
            labels.desc_label,
        ),
        A11yNode::new(
            A11Y_NODE_SAVE_LAUNCH_CANCEL,
            A11yRole::Button,
            labels.cancel_label,
        ),
        A11yNode::new(
            A11Y_NODE_SAVE_LAUNCH_SUBMIT,
            A11yRole::Button,
            labels.submit_label,
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_SAVE_LAUNCH_NAME, 0, A11yRole::TextField),
        FocusEntry::new(A11Y_NODE_SAVE_LAUNCH_DESC, 1, A11yRole::TextField),
        FocusEntry::new(A11Y_NODE_SAVE_LAUNCH_CANCEL, 2, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_SAVE_LAUNCH_SUBMIT, 3, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(
        ctrl,
        FOCUS_SCOPE_SAVE_LAUNCH_CONFIG,
        dialog,
        children,
        entries,
    )
}

/// Accessible label bundle for the Project Workspace Trust modal.
#[derive(Clone, Copy, Debug)]
pub struct WorkspaceTrustA11yLabels<'a> {
    pub title: &'a str,
    pub cancel_label: &'a str,
    pub restricted_label: &'a str,
    pub approve_label: &'a str,
}

/// Pushes a blocking Workspace Trust modal focus trap onto `ctrl` (initial focus lands on Cancel
/// so accidental Enter never silently trusts an untrusted repository).
pub fn push_workspace_trust_modal_scope(
    ctrl: &mut A11yController,
    labels: &WorkspaceTrustA11yLabels<'_>,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(
        A11Y_NODE_WORKSPACE_TRUST_DIALOG,
        A11yRole::Dialog,
        labels.title,
    )
    .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(
            A11Y_NODE_WORKSPACE_TRUST_CANCEL,
            A11yRole::Button,
            labels.cancel_label,
        ),
        A11yNode::new(
            A11Y_NODE_WORKSPACE_TRUST_RESTRICTED,
            A11yRole::Button,
            labels.restricted_label,
        ),
        A11yNode::new(
            A11Y_NODE_WORKSPACE_TRUST_APPROVE,
            A11yRole::Button,
            labels.approve_label,
        ),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_WORKSPACE_TRUST_CANCEL, 0, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_WORKSPACE_TRUST_RESTRICTED, 1, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_WORKSPACE_TRUST_APPROVE, 2, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(ctrl, FOCUS_SCOPE_WORKSPACE_TRUST, dialog, children, entries)
}

/// Pushes a blocking Manage Launch Configs modal focus trap onto `ctrl`.
pub fn push_manage_launch_configs_modal_scope(
    ctrl: &mut A11yController,
    title: &str,
    save_label: &str,
    close_label: &str,
) -> Option<A11yNodeId> {
    let dialog = A11yNode::new(A11Y_NODE_MANAGE_LAUNCH_DIALOG, A11yRole::Dialog, title)
        .with_state(A11yState::new().with_modal(true));
    let children = vec![
        A11yNode::new(A11Y_NODE_MANAGE_LAUNCH_SAVE, A11yRole::Button, save_label),
        A11yNode::new(A11Y_NODE_MANAGE_LAUNCH_CLOSE, A11yRole::Button, close_label),
    ];
    let entries = vec![
        FocusEntry::new(A11Y_NODE_MANAGE_LAUNCH_SAVE, 0, A11yRole::Button),
        FocusEntry::new(A11Y_NODE_MANAGE_LAUNCH_CLOSE, 1, A11yRole::Button),
    ];
    push_modal_scope_with_nodes(
        ctrl,
        FOCUS_SCOPE_MANAGE_LAUNCH_CONFIGS,
        dialog,
        children,
        entries,
    )
}

/// Moves focus inside the active A11y focus scope to `node_id` and mirrors it to the
/// [`A11yTree`] and OS assistive bridge (used when pointer clicks move focus between modal fields).
pub fn focus_a11y_node(ctrl: &mut A11yController, node_id: A11yNodeId) {
    let _ = ctrl.focus_manager_mut().set_focus(node_id);
    mirror_focus_to_tree_and_bridge(ctrl, Some(node_id));
}

/// Pops `scope_id` from `ctrl`'s [`FocusTrapManager`], removes `dialog_node_id` from [`A11yTree`],
/// restores focus to the exact previously focused node, and notifies the OS bridge when active.
pub fn pop_modal_scope_with_nodes(
    ctrl: &mut A11yController,
    scope_id: FocusScopeId,
    dialog_node_id: A11yNodeId,
) -> Option<A11yNodeId> {
    let restored = if ctrl.focus_manager().active_scope() == scope_id {
        ctrl.focus_manager_mut()
            .pop_modal_scope()
            .and_then(|(_, restored)| restored)
    } else {
        match ctrl.focus_manager_mut().pop_scope(scope_id) {
            FocusMoveOutcome::ScopePopped { restored, .. } => restored,
            FocusMoveOutcome::Moved(id) => Some(id),
            FocusMoveOutcome::Unchanged => None,
        }
    };

    if ctrl.tree().node(dialog_node_id).is_some() {
        let _ = ctrl.tree_mut().remove_subtree(dialog_node_id);
    }

    let final_focus = restored.or_else(|| ctrl.focus_manager().focused());
    mirror_focus_to_tree_and_bridge(ctrl, final_focus);
    final_focus
}

fn push_modal_scope_with_nodes(
    ctrl: &mut A11yController,
    scope_id: FocusScopeId,
    dialog_node: A11yNode,
    children: Vec<A11yNode>,
    entries: Vec<FocusEntry>,
) -> Option<A11yNodeId> {
    let dialog_id = dialog_node.id;
    let _ = ctrl.tree_mut().upsert_node(A11yNodeId::ROOT, dialog_node);
    for child in children {
        let _ = ctrl.tree_mut().upsert_node(dialog_id, child);
    }
    let initial = ctrl.focus_manager_mut().push_modal_scope(scope_id, entries);
    mirror_focus_to_tree_and_bridge(ctrl, initial);
    initial
}

fn ensure_root_chrome_nodes(ctrl: &mut A11yController, locale: Locale) {
    for node in [
        A11yNode::new(
            A11Y_NODE_TITLEBAR_TABS,
            A11yRole::TabList,
            A11yKey::RoleTabList.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_NEW_TAB_BTN,
            A11yRole::Button,
            A11yKey::ChromeNewTab.resolve(locale),
        ),
        A11yNode::new(
            A11Y_NODE_SETTINGS_BTN,
            A11yRole::Button,
            A11yKey::ChromeSettings.resolve(locale),
        ),
    ] {
        let _ = ctrl.tree_mut().upsert_node(A11yNodeId::ROOT, node);
    }
}

fn mirror_focus_to_tree_and_bridge(ctrl: &mut A11yController, target: Option<A11yNodeId>) {
    let Some(id) = target else {
        let _ = ctrl.tree_mut().set_focus(None);
        return;
    };
    if ctrl.tree_mut().set_focus(Some(id)).unwrap_or(false)
        && ctrl.is_active()
        && let Some(node) = ctrl.tree().node(id)
    {
        ctrl.bridge().notify_focus_changed(node);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workbench::PawshWorkbench;
    use crate::workbench::close_confirm::CloseConfirmIntent;
    use gpui_kit::{AppContext as _, Keystroke, px, size};
    use parking_lot::Mutex;
    use pawsh_core::{
        CommandBlockId, EnvironmentVisualStyle, LocalShellConfig, NotificationProtocol,
        Osc133Marker, SessionControlEvent, SessionId, SessionTarget, SessionTransport,
        TerminalInputEvent, TerminalNotification, TerminalNotificationUrgency,
        TerminalProtocolEvent, TerminalSize, TransportError, TransportStreams, global_i18n,
    };
    use pawsh_plugin_api::{CommandInterceptDecision, GuardSeverity, OverlayId};
    use pawsh_term::worker::{SessionWorkerHandle, WorkerConfig};
    use pawsh_ui::a11y::{
        A11yAnnouncement, A11yLivePoliteness, A11yTreeUpdate, NativeWindowHandle,
        PlatformA11yBackend, PlatformA11yBridge, PlatformA11yEvent, TestA11yBridge,
    };
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;
    use tokio::sync::{Notify, mpsc};

    struct SharedTestBridge(Arc<TestA11yBridge>);

    impl PlatformA11yBridge for SharedTestBridge {
        fn backend(&self) -> PlatformA11yBackend {
            self.0.backend()
        }
        fn is_active(&self) -> bool {
            self.0.is_active()
        }
        fn attach_window(&self, handle: NativeWindowHandle) {
            self.0.attach_window(handle);
        }
        fn push_tree_update(&self, update: &A11yTreeUpdate) {
            self.0.push_tree_update(update);
        }
        fn notify_focus_changed(&self, node: &A11yNode) {
            self.0.notify_focus_changed(node);
        }
        fn notify_value_changed(&self, node_id: A11yNodeId, value: &str) {
            self.0.notify_value_changed(node_id, value);
        }
        fn notify_name_changed(&self, node_id: A11yNodeId, name: &str) {
            self.0.notify_name_changed(node_id, name);
        }
        fn notify_text_selection_changed(
            &self,
            node_id: A11yNodeId,
            start_utf16: usize,
            end_utf16: usize,
        ) {
            self.0
                .notify_text_selection_changed(node_id, start_utf16, end_utf16);
        }
        fn notify_caret_moved(&self, node_id: A11yNodeId, char_offset: usize) {
            self.0.notify_caret_moved(node_id, char_offset);
        }
        fn notify_text_inserted(&self, node_id: A11yNodeId, offset: usize, text: &str) {
            self.0.notify_text_inserted(node_id, offset, text);
        }
        fn notify_window_activated(&self, title: &str) {
            self.0.notify_window_activated(title);
        }
        fn announce(&self, announcement: &A11yAnnouncement) {
            self.0.announce(announcement);
        }
    }

    struct DummyTransport {
        session_id: SessionId,
        target: SessionTarget,
        out_rx: Mutex<Option<mpsc::Receiver<bytes::Bytes>>>,
        ctrl_rx: Mutex<Option<mpsc::UnboundedReceiver<SessionControlEvent>>>,
    }

    impl SessionTransport for DummyTransport {
        fn session_id(&self) -> SessionId {
            self.session_id
        }
        fn target(&self) -> &SessionTarget {
            &self.target
        }
        fn start<'life0, 'async_trait>(
            &'life0 mut self,
            _initial_size: TerminalSize,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<TransportStreams, TransportError>> + Send + 'async_trait,
            >,
        >
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            let out_rx = self.out_rx.lock().take();
            let ctrl_rx = self.ctrl_rx.lock().take();
            Box::pin(async move {
                Ok(TransportStreams {
                    output_rx: out_rx.ok_or(TransportError::Closed)?,
                    control_rx: ctrl_rx.ok_or(TransportError::Closed)?,
                })
            })
        }
        fn write<'life0, 'life1, 'async_trait>(
            &'life0 self,
            _data: &'life1 [u8],
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            'life1: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn resize<'life0, 'async_trait>(
            &'life0 self,
            _size: TerminalSize,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
        fn close<'life0, 'async_trait>(
            &'life0 self,
        ) -> Pin<Box<dyn Future<Output = Result<(), TransportError>> + Send + 'async_trait>>
        where
            'life0: 'async_trait,
            Self: 'async_trait,
        {
            Box::pin(async { Ok(()) })
        }
    }

    #[gpui_kit::test]
    fn live_workbench_wires_a11y_terminal_sync_announcements_and_modal_focus_traps(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let probe = Arc::new(TestA11yBridge::new());
        let mut ids = None;
        let win = cx.open_window(size(px(1024.0), px(700.0)), |window, cx| {
            let (mut wb, p1, s1, p2, s2) = PawshWorkbench::new_split_for_test(window, cx);
            wb.layout.focus_handle.focus(window, cx);
            wb.set_a11y_controller(A11yController::with_bridge(
                "Pawsh Test",
                Locale::En,
                Box::new(SharedTestBridge(Arc::clone(&probe))),
            ));
            ids = Some((p1, s1, p2, s2));
            wb
        });
        let (_pane_1, _session_1, pane_2, session_2) = ids.expect("split pane IDs");
        cx.run_until_parked();
        cx.update_window(win.into(), |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();

        let pane_2_node = pane_a11y_node_id(pane_2);

        // 1. First render attached window, registered A11Y_BUNDLES, and focused active terminal.
        win.update(cx, |wb, _, _| {
            assert!(wb.overlays.a11y_window_attached);
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(pane_2_node)
            );
            assert_eq!(wb.overlays.a11y.tree().focus(), Some(pane_2_node));
            assert!(matches!(
                global_i18n().t("a11y.role.terminal").as_ref(),
                "Terminal" | "终端"
            ));
        })
        .unwrap();

        // 2. Bind a live SessionWorkerHandle to pane_2, populate text + URL, test snapshot sync,
        //    Vi Mode, Quick Select Hints, and Multi-Line Paste Confirmation announcements & trap!
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime");
        let (out_tx, out_rx) = mpsc::channel(16);
        let (_ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let transport = Box::new(DummyTransport {
            session_id: session_2,
            target: SessionTarget::local(&LocalShellConfig::default()),
            out_rx: Mutex::new(Some(out_rx)),
            ctrl_rx: Mutex::new(Some(ctrl_rx)),
        });
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let dirty_notify = Arc::new(Notify::new());
        let dn_clone = Arc::clone(&dirty_notify);
        let worker = SessionWorkerHandle::spawn(
            rt.handle(),
            session_2,
            transport,
            WorkerConfig {
                initial_size: TerminalSize::new(80, 12),
                ..WorkerConfig::default()
            },
            Arc::new(AtomicU64::new(0)),
            Arc::new(move || dn_clone.notify_one()),
            event_tx,
        );
        worker.with_engine(|eng| {
            eng.process_bytes(b"deploy ok https://pawsh.dev/docs\r\n");
        });

        let pane_2_entity = win
            .update(cx, |wb, _, cx| {
                let entity = wb.sessions.pane_views[&pane_2].clone();
                entity.update(cx, |pane, cx| {
                    pane.bind_worker(worker.clone(), Arc::clone(&dirty_notify), cx);
                    pane.refresh_snapshot_from_worker(cx);
                });
                entity
            })
            .unwrap();
        cx.run_until_parked();

        win.update(cx, |wb, _, _| {
            let term_node = wb
                .overlays
                .a11y
                .tree()
                .node(pane_2_node)
                .expect("active terminal node in A11yTree");
            assert!(
                term_node
                    .value
                    .as_deref()
                    .is_some_and(|txt| txt.contains("https://pawsh.dev/docs")),
                "expected viewport text synced into A11yNode, got: {:?}",
                term_node.value
            );
        })
        .unwrap();

        // Vi Mode & Hints Mode transition announcements.
        probe.clear();
        win.update(cx, |_, _, cx| {
            pane_2_entity.update(cx, |pane, cx| {
                assert!(pane.toggle_vi_mode(cx));
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            probe
                .announcements()
                .iter()
                .any(|a| a.message.contains("Vi mode")
                    && a.politeness == A11yLivePoliteness::Assertive),
            "expected assertive Vi mode entry announcement, got: {:?}",
            probe.announcements()
        );

        probe.clear();
        win.update(cx, |_, _, cx| {
            pane_2_entity.update(cx, |pane, cx| {
                assert!(pane.toggle_hints_mode(cx));
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            probe
                .announcements()
                .iter()
                .any(|a| a.message.contains("Hints mode")
                    && a.politeness == A11yLivePoliteness::Assertive),
            "expected assertive Hints mode entry announcement, got: {:?}",
            probe.announcements()
        );
        win.update(cx, |_, _, cx| {
            pane_2_entity.update(cx, |pane, cx| {
                pane.exit_hints_mode(cx);
            });
        })
        .unwrap();
        cx.run_until_parked();

        // Multi-line paste confirmation -> assertive announcement + modal focus trap + Escape restore.
        probe.clear();
        win.update(cx, |_, _, cx| {
            pane_2_entity.update(cx, |pane, cx| {
                pane.paste_text("echo one\necho two\n".to_string(), cx);
                assert!(pane.has_pending_paste());
            });
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            probe
                .announcements()
                .iter()
                .any(|a| a.message.contains("Multi-line paste")
                    && a.politeness == A11yLivePoliteness::Assertive),
            "expected paste confirmation announcement, got: {:?}",
            probe.announcements()
        );
        win.update(cx, |wb, _, _| {
            assert_eq!(
                wb.overlays.a11y.focus_manager().active_scope(),
                FOCUS_SCOPE_PASTE_CONFIRM
            );
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_PASTE_CONFIRM_CANCEL)
            );
        })
        .unwrap();
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx)
            })
            .unwrap()
        );
        win.update(cx, |wb, _, _| {
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_PASTE_CONFIRM_SINGLE)
            );
        })
        .unwrap();
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        cx.run_until_parked();
        win.update(cx, |wb, _, _| {
            assert!(!wb.overlays.a11y.focus_manager().is_trapped());
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(pane_2_node)
            );
        })
        .unwrap();

        // 3. CommandFinished (exit 0 & non-zero) + OSC 9/99/777 Notification forwarding (pure-core safe!).
        // Advance past the 150ms polite-announcement throttle window from step 2's output delta.
        std::thread::sleep(std::time::Duration::from_millis(165));
        probe.clear();
        win.update(cx, |wb, window, cx| {
            wb.state
                .set_session_running_command(session_2, Some("cargo test"), true);
            wb.handle_control_event_batch(
                vec![
                    (
                        session_2,
                        SessionControlEvent::CommandBlockChanged {
                            block_id: CommandBlockId(1),
                            marker: Osc133Marker::CommandFinished { exit_code: Some(0) },
                        },
                    ),
                    (
                        session_2,
                        SessionControlEvent::CommandBlockChanged {
                            block_id: CommandBlockId(2),
                            marker: Osc133Marker::CommandFinished { exit_code: Some(2) },
                        },
                    ),
                    (
                        session_2,
                        SessionControlEvent::PluginEvent(
                            TerminalProtocolEvent::Notification(TerminalNotification {
                                protocol: NotificationProtocol::Osc99,
                                title: Some("Build".to_string()),
                                body: "Deployment ready".to_string(),
                                id: None,
                                urgency: TerminalNotificationUrgency::Critical,
                                occasion: None,
                            })
                            .into_plugin_event(session_2),
                        ),
                    ),
                ],
                window,
                cx,
            );
        })
        .unwrap();
        let anns = probe.announcements();
        assert!(
            anns.iter()
                .any(|a| a.message.contains("cargo test") && a.message.contains("succeeded")),
            "expected command succeeded announcement, got: {anns:?}"
        );
        assert!(
            anns.iter()
                .any(|a| a.message.contains("code 2")
                    && a.politeness == A11yLivePoliteness::Assertive),
            "expected assertive non-zero exit announcement, got: {anns:?}"
        );
        assert!(
            anns.iter()
                .any(|a| a.message.contains("Build") && a.message.contains("Deployment ready")),
            "expected OSC 99 notification announcement, got: {anns:?}"
        );

        // 4. PROD Dangerous Command Guard: assertive announcement, Tab skips disabled Execute,
        //    typing confirmation enables Execute, and Escape restores exact focus to pane_2.
        probe.clear();
        win.update(cx, |wb, window, cx| {
            let env_style = EnvironmentVisualStyle::prod();
            wb.open_command_guard_modal(
                session_2,
                pane_2,
                "kubectl delete ns prod".to_string(),
                Some(&env_style),
                Some("PROD".to_string()),
                CommandInterceptDecision::Confirm {
                    rule_id: "prod-delete".to_string(),
                    reason: "Destructive namespace delete".to_string(),
                    matched_pattern: Some("kubectl delete".to_string()),
                    severity: GuardSeverity::Critical,
                    require_typed_confirmation: Some("PROD".to_string()),
                },
                TerminalInputEvent::Key {
                    code: pawsh_core::KeyCode::Enter,
                    modifiers: pawsh_core::Modifiers::empty(),
                },
                window,
                cx,
            );
        })
        .unwrap();
        assert!(
            probe.announcements().iter().any(|a| {
                a.message.contains("PROD")
                    && a.message.contains("kubectl delete ns prod")
                    && a.politeness == A11yLivePoliteness::Assertive
            }),
            "expected assertive PROD danger announcement, got: {:?}",
            probe.announcements()
        );
        win.update(cx, |wb, _, _| {
            assert_eq!(
                wb.overlays.a11y.focus_manager().active_scope(),
                FOCUS_SCOPE_COMMAND_GUARD
            );
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_COMMAND_GUARD_INPUT)
            );
        })
        .unwrap();
        // Tab cycles INPUT -> CLEAR -> CANCEL -> wraps to INPUT (skipping disabled EXECUTE!)
        for expected in [
            A11Y_NODE_COMMAND_GUARD_CLEAR,
            A11Y_NODE_COMMAND_GUARD_CANCEL,
            A11Y_NODE_COMMAND_GUARD_INPUT,
        ] {
            assert!(
                cx.update_window(win.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx)
                })
                .unwrap()
            );
            win.update(cx, |wb, _, _| {
                assert_eq!(wb.overlays.a11y.focus_manager().focused(), Some(expected));
            })
            .unwrap();
        }
        // Typing "PROD" enables EXECUTE in the focus trap!
        win.update(cx, |wb, window, cx| {
            wb.handle_committed_text("PROD", window, cx);
        })
        .unwrap();
        for expected in [
            A11Y_NODE_COMMAND_GUARD_CLEAR,
            A11Y_NODE_COMMAND_GUARD_CANCEL,
            A11Y_NODE_COMMAND_GUARD_EXECUTE,
        ] {
            assert!(
                cx.update_window(win.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx)
                })
                .unwrap()
            );
            win.update(cx, |wb, _, _| {
                assert_eq!(wb.overlays.a11y.focus_manager().focused(), Some(expected));
            })
            .unwrap();
        }
        // Escape dismisses Danger Guard and restores exact focus to pane_2.
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        win.update(cx, |wb, _, _| {
            assert!(wb.overlays.command_guard_pending.is_none());
            assert!(!wb.overlays.a11y.focus_manager().is_trapped());
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(pane_2_node)
            );
            assert_eq!(wb.overlays.a11y.tree().focus(), Some(pane_2_node));
        })
        .unwrap();

        // 5. Nested modal focus traps: Preferences -> Tab to CLOSE -> Close Confirm -> Tab & Space
        //    -> Escape restores Preferences CLOSE -> Escape restores pane_2!
        win.update(cx, |wb, _, cx| {
            wb.set_settings_open(true, cx);
        })
        .unwrap();
        for expected in [A11Y_NODE_SETTINGS_CONTENT, A11Y_NODE_SETTINGS_CLOSE] {
            assert!(
                cx.update_window(win.into(), |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx)
                })
                .unwrap()
            );
            win.update(cx, |wb, _, _| {
                assert_eq!(wb.overlays.a11y.focus_manager().focused(), Some(expected));
            })
            .unwrap();
        }
        // Open Close Confirm nested above Preferences
        win.update(cx, |wb, window, cx| {
            wb.open_close_confirm(CloseConfirmIntent::CloseWindow, window, cx);
            assert_eq!(wb.overlays.a11y.focus_manager().modal_depth(), 2);
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_CLOSE_CONFIRM_REMEMBER)
            );
        })
        .unwrap();
        // Space toggles Remember checkbox; Shift+Tab wraps backward to Confirm button
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("space").unwrap(), cx)
            })
            .unwrap()
        );
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("shift-tab").unwrap(), cx)
            })
            .unwrap()
        );
        win.update(cx, |wb, _, _| {
            assert!(wb.overlays.close_confirm_remember);
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_CLOSE_CONFIRM_CONFIRM)
            );
        })
        .unwrap();
        // Escape pops Close Confirm -> exact focus restored to SETTINGS_CLOSE
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        win.update(cx, |wb, _, _| {
            assert!(!wb.overlays.close_confirm_open);
            assert_eq!(
                wb.overlays.a11y.focus_manager().active_scope(),
                FOCUS_SCOPE_SETTINGS
            );
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_SETTINGS_CLOSE)
            );
        })
        .unwrap();
        // Second Escape pops Preferences -> exact focus restored to pane_2
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        win.update(cx, |wb, _, _| {
            assert!(!wb.state.settings_open);
            assert!(!wb.overlays.a11y.focus_manager().is_trapped());
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(pane_2_node)
            );
        })
        .unwrap();

        // 6. Plugin Z5 Overlay focus trap + Escape restoration
        win.update(cx, |wb, _, cx| {
            wb.set_active_overlay(Some(OverlayId::new("pawsh.command_palette")), cx);
            assert_eq!(
                wb.overlays.a11y.focus_manager().active_scope(),
                FOCUS_SCOPE_PLUGIN_OVERLAY
            );
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_PLUGIN_OVERLAY_INPUT)
            );
        })
        .unwrap();
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx)
            })
            .unwrap()
        );
        win.update(cx, |wb, _, _| {
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(A11Y_NODE_PLUGIN_OVERLAY_LIST)
            );
        })
        .unwrap();
        assert!(
            cx.update_window(win.into(), |_, window, cx| {
                window.dispatch_keystroke(Keystroke::parse("escape").unwrap(), cx)
            })
            .unwrap()
        );
        win.update(cx, |wb, _, _| {
            assert!(wb.state.active_overlay.is_none());
            assert_eq!(
                wb.overlays.a11y.focus_manager().focused(),
                Some(pane_2_node)
            );
        })
        .unwrap();

        // 7. Zero-overhead inactive fast-path: inactive bridge produces ZERO bridge events and
        //    enqueues ZERO stale announcements!
        probe.set_active(false);
        probe.clear();
        win.update(cx, |wb, window, cx| {
            assert!(!wb.refresh_a11y_active_hint());
            wb.sync_active_terminal_a11y(cx);
            wb.handle_control_event_batch(
                vec![(
                    session_2,
                    SessionControlEvent::CommandBlockChanged {
                        block_id: CommandBlockId(99),
                        marker: Osc133Marker::CommandFinished { exit_code: Some(1) },
                    },
                )],
                window,
                cx,
            );
            assert_eq!(wb.overlays.a11y.terminal().pending_count(), 0);
        })
        .unwrap();
        assert!(
            probe.events().is_empty(),
            "inactive bridge must record zero events, got: {:?}",
            probe.events()
        );
        assert!(
            !probe
                .events()
                .iter()
                .any(|e| matches!(e, PlatformA11yEvent::Announcement(_)))
        );

        drop(out_tx);
        worker.close();
    }
}
