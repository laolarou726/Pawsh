//! Shared Team Vault coordinator actions and editor persistence.

use super::CloudSyncCoordinator;
use crate::PLUGIN_ID;
use crate::config::TeamVaultConfig;
use crate::config::sanitize_vault_id;
use crate::crypto::validate_passphrase;
use crate::team_ops;
use pawsh_core::PluginId;
use pawsh_plugin_api::HostAction;
use std::sync::Arc;
use zeroize::Zeroizing;

impl CloudSyncCoordinator {
    // --- Shared Team Vault Actions (delegated to modular `team_ops.rs`) ---

    pub fn team_pull(self: &Arc<Self>, vault_id: String) -> Vec<HostAction> {
        team_ops::run_signed_team_pull(self, vault_id)
    }

    pub fn team_push(self: &Arc<Self>, vault_id: String, force: bool) -> Vec<HostAction> {
        team_ops::run_signed_team_push(self, vault_id, force)
    }

    pub fn ensure_team_security_loaded_async(self: &Arc<Self>, vault_id: String) {
        team_ops::ensure_team_security_loaded_async(self, vault_id);
    }

    pub fn team_bootstrap_identity(self: &Arc<Self>, vault_id: String) -> Vec<HostAction> {
        team_ops::bootstrap_team_identity_async(self, vault_id)
    }

    pub fn team_rotate_signing_key(
        self: &Arc<Self>,
        vault_id: String,
        revoke_old_immediately: bool,
    ) -> Vec<HostAction> {
        team_ops::rotate_team_signing_key_async(self, vault_id, revoke_old_immediately)
    }

    pub fn team_revoke_key(
        self: &Arc<Self>,
        vault_id: String,
        member_id: String,
        key_id: Option<String>,
        reason: String,
    ) -> Vec<HostAction> {
        team_ops::revoke_team_member_key_async(self, vault_id, member_id, key_id, reason)
    }

    /// Saves the currently open Team Vault Editor modal into `config.team_vaults`.
    pub fn save_team_editor(self: &Arc<Self>) -> Vec<HostAction> {
        let (save, should_persist) = {
            let mut st = self.inner.write();
            let Some(editor) = st.team_editor.clone() else {
                return vec![HostAction::CloseOverlay, HostAction::NotifyPluginUi];
            };

            let raw_name = st.inputs.team_name.text().trim().to_string();
            let raw_id = st.inputs.team_vault_id.text().trim().to_string();
            let raw_pass = st.inputs.team_passphrase.text().to_string();
            let folder_override = st.inputs.team_folder_override.text().trim().to_string();
            let gist_override = st.inputs.team_gist_override.text().trim().to_string();

            if raw_name.is_empty() {
                if let Some(ref mut ed) = st.team_editor {
                    ed.validation_error = Some("Team vault name must not be empty".to_string());
                }
                return vec![HostAction::NotifyPluginUi];
            }
            if !editor.categories.any_selected() {
                if let Some(ref mut ed) = st.team_editor {
                    ed.validation_error =
                        Some("Select at least one team sync category".to_string());
                }
                return vec![HostAction::NotifyPluginUi];
            }
            if !raw_pass.is_empty()
                && let Err(err) = validate_passphrase(&raw_pass)
            {
                if let Some(ref mut ed) = st.team_editor {
                    ed.validation_error = Some(err.to_string());
                }
                return vec![HostAction::NotifyPluginUi];
            }

            let vault_id = if let Some(ref existing) = editor.editing_vault_id {
                existing.clone()
            } else if raw_id.is_empty() {
                sanitize_vault_id(&raw_name.to_ascii_lowercase().replace(' ', "-"))
            } else {
                sanitize_vault_id(&raw_id)
            };

            let folder_opt = (!folder_override.is_empty()).then_some(folder_override);
            let gist_opt = (!gist_override.is_empty()).then_some(gist_override);

            if let Some(existing) = st.config.find_team_vault_mut(&vault_id) {
                existing.name = raw_name;
                existing.role = editor.role;
                existing.categories = editor.categories;
                existing.cipher = editor.cipher;
                existing.folder_override = folder_opt;
                existing.gist_id_override = gist_opt;
            } else {
                let mut tv = TeamVaultConfig {
                    vault_id: vault_id.clone(),
                    name: raw_name,
                    enabled: true,
                    role: editor.role,
                    categories: editor.categories,
                    cipher: editor.cipher,
                    kdf_profile: st.config.vault_kdf_profile,
                    folder_override: folder_opt,
                    gist_id_override: gist_opt,
                    ..TeamVaultConfig::default()
                };
                tv.sanitize();
                st.config.team_vaults.push(tv);
            }

            let mut pass_updated = false;
            if !raw_pass.is_empty() {
                st.team_passphrases
                    .insert(vault_id.clone(), Zeroizing::new(raw_pass.clone()));
                st.secrets.team_passphrases.insert(vault_id, raw_pass);
                st.mark_secrets_dirty();
                pass_updated = true;
            }
            st.inputs.team_passphrase.zeroize_and_clear();
            st.inputs.focused = None;
            st.team_editor = None;

            let save = HostAction::SavePluginConfig {
                plugin_id: PluginId::from(PLUGIN_ID),
                config: st.config.to_toml(),
            };
            let persist =
                pass_updated && st.is_unlocked() && st.config.remember_encrypted_credentials;
            (save, persist)
        };
        if should_persist {
            self.persist_credentials_quietly();
        }
        vec![save, HostAction::CloseOverlay, HostAction::NotifyPluginUi]
    }
}
