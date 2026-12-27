//! Keyboard/IME input handling for the External Plugin Browser, Permission Approval Modal,
//! and Declarative UI Drawer, plus pure runtime-to-UI mapping and compatibility helpers.

use super::PawshWorkbench;
use super::a11y::{A11Y_NODE_PLUGIN_PERM_APPROVE, A11Y_NODE_PLUGIN_PERM_CANCEL};
use crate::core_settings::plugin_browser::{PendingPluginPermissionModal, PluginBrowserAction};
use gpui_kit::{Context, KeyDownEvent, Keystroke, Window};
use pawsh_components::TextEditOutcome;
use pawsh_ui::a11y::FocusKeyEvent;

#[cfg(feature = "external-plugins")]
use crate::core_settings::plugin_browser::{
    CapabilityRiskUi, PluginRuntimeBadgeKind, PluginSignatureBadge,
};
#[cfg(feature = "external-plugins")]
use crate::i18n::ExternalPluginKey;
#[cfg(feature = "external-plugins")]
use pawsh_core::I18nSnapshot;
#[cfg(feature = "external-plugins")]
use pawsh_plugin_runtime::{CapabilityRisk, ExternalRuntimeKind, SignatureStatus};

impl PawshWorkbench {
    /// Keyboard handler for the blocking Z5 External Plugin Permission Approval modal.
    pub(crate) fn handle_plugin_permission_modal_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if ks.key == "escape" && no_cmd_mods {
            self.handle_plugin_browser_action(PluginBrowserAction::CancelApproval, window, cx);
            cx.stop_propagation();
            return;
        }
        if ks.key == "tab" && no_cmd_mods {
            let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                shift: ks.modifiers.shift,
            });
            cx.notify();
            cx.stop_propagation();
            return;
        }
        let focused_node = self.overlays.a11y.focus_manager().focused();
        if (ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift)) && no_cmd_mods {
            match focused_node {
                Some(A11Y_NODE_PLUGIN_PERM_CANCEL) => {
                    self.handle_plugin_browser_action(
                        PluginBrowserAction::CancelApproval,
                        window,
                        cx,
                    );
                }
                Some(A11Y_NODE_PLUGIN_PERM_APPROVE)
                    if self
                        .state
                        .plugins_ui
                        .browser
                        .pending_approval
                        .as_ref()
                        .is_some_and(PendingPluginPermissionModal::can_approve) =>
                {
                    self.handle_plugin_browser_action(
                        PluginBrowserAction::ConfirmApproval,
                        window,
                        cx,
                    );
                }
                _ => {}
            }
        }
        cx.stop_propagation();
    }

    /// Handles editing keystrokes inside Plugin Browser URL/path text fields.
    pub(crate) fn handle_plugin_browser_input_key(
        &mut self,
        ks: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let editing_index = self.state.plugins_ui.browser.index_url_focused;
        let editing_source = self.state.plugins_ui.browser.install_source_focused;
        if !editing_index && !editing_source {
            return false;
        }
        let input = if editing_index {
            &mut self.state.plugins_ui.browser.index_url_input
        } else {
            &mut self.state.plugins_ui.browser.install_source_input
        };
        match input.handle_keystroke(ks, cx, false) {
            TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                cx.notify();
                return true;
            }
            TextEditOutcome::Ignored => {}
        }
        let no_mods = !ks.modifiers.platform && !ks.modifiers.control && !ks.modifiers.alt;
        if no_mods && ks.key == "enter" {
            let act = if editing_index {
                PluginBrowserAction::RefreshIndex
            } else {
                PluginBrowserAction::StageFromInput
            };
            self.handle_plugin_browser_action(act, window, cx);
            return true;
        }
        if no_mods && ks.key == "escape" {
            self.state.plugins_ui.browser.clear_input_focus();
            cx.notify();
            return true;
        }
        false
    }

    /// Inserts committed IME/typing text into a focused Plugin Browser text field.
    pub(crate) fn handle_plugin_browser_committed_text(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let input = if self.state.plugins_ui.browser.index_url_focused {
            &mut self.state.plugins_ui.browser.index_url_input
        } else if self.state.plugins_ui.browser.install_source_focused {
            &mut self.state.plugins_ui.browser.install_source_input
        } else {
            return false;
        };
        if input.insert_single_line(text) {
            cx.notify();
        }
        true
    }

    /// Handles editing keystrokes inside a focused external declarative drawer form field.
    pub(crate) fn handle_external_drawer_input_key(
        &mut self,
        ks: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(drawer) = self.overlays.external_drawer.as_mut() else {
            return false;
        };
        let Some(key) = drawer.focused_field.clone() else {
            return false;
        };
        if let Some(ed) = drawer.text_fields.get_mut(&key) {
            match ed.handle_keystroke(ks, cx, false) {
                TextEditOutcome::TextChanged | TextEditOutcome::SelectionChanged => {
                    cx.notify();
                    return true;
                }
                TextEditOutcome::Ignored => {}
            }
        }
        if !ks.modifiers.platform
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && ks.key == "escape"
        {
            drawer.clear_input_focus();
            cx.notify();
            return true;
        }
        false
    }

    /// Inserts committed text into a focused external declarative drawer form field.
    pub(crate) fn handle_external_drawer_committed_text(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(drawer) = self.overlays.external_drawer.as_mut() else {
            return false;
        };
        let Some(key) = drawer.focused_field.clone() else {
            return false;
        };
        if let Some(ed) = drawer.text_fields.get_mut(&key)
            && ed.insert_single_line(text)
        {
            cx.notify();
        }
        true
    }
}

#[cfg(feature = "external-plugins")]
pub(super) const fn map_runtime_kind(kind: ExternalRuntimeKind) -> PluginRuntimeBadgeKind {
    match kind {
        ExternalRuntimeKind::Wasm => PluginRuntimeBadgeKind::Wasm,
        ExternalRuntimeKind::Lua => PluginRuntimeBadgeKind::Lua,
    }
}

#[cfg(feature = "external-plugins")]
pub(super) const fn map_risk(risk: CapabilityRisk) -> CapabilityRiskUi {
    match risk {
        CapabilityRisk::Low => CapabilityRiskUi::Low,
        CapabilityRisk::Moderate => CapabilityRiskUi::Medium,
        CapabilityRisk::High => CapabilityRiskUi::High,
    }
}

#[cfg(feature = "external-plugins")]
pub(super) fn map_signature_status(sig: &SignatureStatus) -> PluginSignatureBadge {
    match sig {
        SignatureStatus::Verified { key_id, .. } => PluginSignatureBadge::Verified {
            key_id: key_id.clone(),
        },
        SignatureStatus::Unsigned => PluginSignatureBadge::Unsigned,
        SignatureStatus::Invalid { reason } => PluginSignatureBadge::Invalid {
            reason: reason.clone(),
        },
    }
}

#[cfg(feature = "external-plugins")]
pub(super) fn check_catalog_compat(
    api_version: u32,
    min_pawsh_version: Option<&str>,
    current_pawsh_version: &str,
    i18n: &I18nSnapshot,
) -> (bool, Option<String>) {
    if api_version != pawsh_plugin_runtime::CURRENT_PLUGIN_API_VERSION {
        return (
            false,
            Some(i18n.fmt(ExternalPluginKey::ext_plugins_compat_err_api(
                api_version,
                pawsh_plugin_runtime::CURRENT_PLUGIN_API_VERSION,
            ))),
        );
    }
    let Some(raw_min) = min_pawsh_version.map(str::trim).filter(|s| !s.is_empty()) else {
        return (true, None);
    };
    let min_v = semver::Version::parse(raw_min);
    let cur_v = semver::Version::parse(current_pawsh_version.trim());
    match (min_v, cur_v) {
        (Ok(min), Ok(cur)) if cur < min => (
            false,
            Some(i18n.fmt(ExternalPluginKey::ext_plugins_compat_err_min_ver(
                &min.to_string(),
                &cur.to_string(),
            ))),
        ),
        (Err(err), _) => (
            false,
            Some(
                i18n.fmt(ExternalPluginKey::ext_plugins_compat_err_invalid_semver(
                    &err.to_string(),
                )),
            ),
        ),
        _ => (true, None),
    }
}
