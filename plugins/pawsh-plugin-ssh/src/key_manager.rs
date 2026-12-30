//! Built-in pure-Rust SSH Key Manager modal (`OverlayId("pawsh.ssh.key_manager")`).
//!
//! Backed by Wave 1 [`pawsh_ssh::SshKeyManager`], supporting:
//! - Scanning & inspecting `~/.ssh` keys (algorithm, bit length, comment, encrypted badge,
//!   certificate indicator, SHA-256 & optional MD5 fingerprints) + 1-click Copy Public Key
//! - Off-UI-thread pure-Rust key pair generation (Ed25519, ECDSA P-256/P-384, RSA 2048/4096)
//!   with overwrite protection and optional OS credential vault passphrase storage
//! - One-click `ssh-copy-id` targeting either an active live SSH session (`SshKeyManager::copy_id`)
//!   or a saved/`~/.ssh/config` host via standalone SFTP (`SshKeyManager::copy_id_via_sftp`).

use crate::PLUGIN_ID;
use crate::i18n::{SshKey, localize, localize_fmt};
use crate::state::{SshInputFocus, SshUiMessage, SshUiState};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, div, px,
};
use pawsh_core::SessionId;
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{
    CopyIdOutcome, CredentialKey, CredentialStore, GeneratedKeyPair, KeyAlgorithmSpec,
    LiveSshSession, PrivateKeyFileInfo, ProfileId, SecretString, SftpClient, SshConfigLoader,
    SshConnectOptions, SshKeyManager, SshProfile, SshSessionRegistry, public_key_path_for,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, Chip, ControlSize, Divider, EmptyState,
    IconButton, Modal, SecretInput, SectionHeader, SegmentedControl, SegmentedItem, SelectableCard,
    StatusDot, TextInput, Tone,
};
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::ui_rem;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, ResolvedTheme, WorkspaceRenderView,
    browse_save_file_input_row,
};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use zeroize::Zeroize;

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

/// Returns the user's default `~/.ssh` directory path.
pub fn default_ssh_dir() -> PathBuf {
    SshConfigLoader::default_path()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from(".ssh"))
}

/// Active tab inside the SSH Key Manager modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum KeyManagerTab {
    #[default]
    Keys = 0,
    Generate = 1,
    CopyId = 2,
}

/// Editable text inputs inside the SSH Key Manager modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyManagerField {
    Filename = 0,
    Comment = 1,
    Passphrase = 2,
    ConfirmPassphrase = 3,
}

/// Semantic tone for status banners inside the SSH Key Manager modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyManagerBannerTone {
    Success,
    Info,
    Warning,
    Danger,
}

impl KeyManagerBannerTone {
    const fn to_ui_tone(self) -> Tone {
        match self {
            Self::Success => Tone::Success,
            Self::Info => Tone::Accent,
            Self::Warning => Tone::Warning,
            Self::Danger => Tone::Danger,
        }
    }
}

/// Transient feedback banner displayed inside the SSH Key Manager modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyManagerBanner {
    pub tone: KeyManagerBannerTone,
    pub message: String,
}

/// Destination selected for a one-click `ssh-copy-id` deployment.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CopyIdTarget {
    LiveSession {
        session_id: SessionId,
        label: String,
        address: String,
    },
    Profile {
        profile_id: ProfileId,
        label: String,
        address: String,
        is_imported: bool,
    },
}

impl CopyIdTarget {
    pub fn display_label(&self) -> String {
        match self {
            Self::LiveSession { label, address, .. } | Self::Profile { label, address, .. } => {
                if label.is_empty() || label == address {
                    address.clone()
                } else {
                    format!("{label} ({address})")
                }
            }
        }
    }
}

/// Validated parameters for an asynchronous key generation request.
#[derive(Clone)]
pub struct GenerateKeyRequest {
    pub algorithm: KeyAlgorithmSpec,
    pub private_key_path: PathBuf,
    pub comment: String,
    pub passphrase: Option<SecretString>,
    pub save_passphrase_to_vault: bool,
    pub overwrite: bool,
}

impl std::fmt::Debug for GenerateKeyRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GenerateKeyRequest")
            .field("algorithm", &self.algorithm)
            .field("private_key_path", &self.private_key_path)
            .field("comment", &self.comment)
            .field(
                "passphrase",
                &self.passphrase.as_ref().map(|_| "[REDACTED]"),
            )
            .field("save_passphrase_to_vault", &self.save_passphrase_to_vault)
            .field("overwrite", &self.overwrite)
            .finish()
    }
}

/// Thread-safe background runtime state for SSH key scanning, generation, and `ssh-copy-id`.
#[derive(Clone, Debug, Default)]
pub struct KeyManagerRuntime {
    /// Optional SSH directory override (used for deterministic unit tests).
    pub ssh_dir_override: Option<PathBuf>,
    pub keys: Vec<PrivateKeyFileInfo>,
    pub scanning: bool,
    pub generating: bool,
    pub copying_id: bool,
    pub banner: Option<KeyManagerBanner>,
    pub last_generated_path: Option<PathBuf>,
}

impl KeyManagerRuntime {
    pub fn effective_ssh_dir(&self) -> PathBuf {
        self.ssh_dir_override
            .clone()
            .unwrap_or_else(default_ssh_dir)
    }

    /// Synchronously scans the configured SSH directory (suitable for background threads & tests).
    pub fn scan_now(&mut self) {
        let dir = self.effective_ssh_dir();
        self.keys = SshKeyManager::list_ssh_dir_keys(&dir);
        self.scanning = false;
    }

    pub fn clear_ephemeral(&mut self) {
        self.keys.clear();
        self.keys.shrink_to_fit();
        self.scanning = false;
        self.generating = false;
        self.copying_id = false;
        self.banner = None;
        self.last_generated_path = None;
    }
}

/// Interactive UI draft state for the SSH Key Manager modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyManagerUiState {
    pub active_tab: KeyManagerTab,
    pub selected_key_path: Option<PathBuf>,
    pub show_md5: bool,
    pub algorithm: KeyAlgorithmSpec,
    pub filename: String,
    pub filename_customized: bool,
    pub comment: String,
    pub passphrase: String,
    pub confirm_passphrase: String,
    pub passphrase_visible: bool,
    pub save_passphrase_to_vault: bool,
    pub overwrite_confirmed: bool,
    pub validation_error: Option<String>,
    pub selected_target: Option<CopyIdTarget>,
}

impl Default for KeyManagerUiState {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyManagerUiState {
    pub fn new() -> Self {
        let default_user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "user".to_string());
        Self {
            active_tab: KeyManagerTab::Keys,
            selected_key_path: None,
            show_md5: false,
            algorithm: KeyAlgorithmSpec::Ed25519,
            filename: KeyAlgorithmSpec::Ed25519.default_filename().to_string(),
            filename_customized: false,
            comment: format!("{default_user}@pawsh"),
            passphrase: String::new(),
            confirm_passphrase: String::new(),
            passphrase_visible: false,
            save_passphrase_to_vault: true,
            overwrite_confirmed: false,
            validation_error: None,
            selected_target: None,
        }
    }

    pub fn prepare_open(&mut self, save_by_default: bool) {
        self.save_passphrase_to_vault = save_by_default;
        self.validation_error = None;
    }

    /// Zeroizes typed passphrases from memory.
    pub fn zeroize_secrets(&mut self) {
        self.passphrase.zeroize();
        self.passphrase.shrink_to_fit();
        self.confirm_passphrase.zeroize();
        self.confirm_passphrase.shrink_to_fit();
        self.passphrase_visible = false;
        self.overwrite_confirmed = false;
    }

    pub fn set_algorithm(&mut self, spec: KeyAlgorithmSpec) {
        let prev_default = self.algorithm.default_filename();
        self.algorithm = spec;
        if !self.filename_customized
            || self.filename.trim().is_empty()
            || self.filename.trim() == prev_default
        {
            self.filename = spec.default_filename().to_string();
            self.filename_customized = false;
        }
        self.overwrite_confirmed = false;
        self.validation_error = None;
    }

    pub fn field_value(&self, field: KeyManagerField) -> &str {
        match field {
            KeyManagerField::Filename => &self.filename,
            KeyManagerField::Comment => &self.comment,
            KeyManagerField::Passphrase => &self.passphrase,
            KeyManagerField::ConfirmPassphrase => &self.confirm_passphrase,
        }
    }

    pub fn field_value_mut(&mut self, field: KeyManagerField) -> &mut String {
        match field {
            KeyManagerField::Filename => &mut self.filename,
            KeyManagerField::Comment => &mut self.comment,
            KeyManagerField::Passphrase => &mut self.passphrase,
            KeyManagerField::ConfirmPassphrase => &mut self.confirm_passphrase,
        }
    }

    pub fn ordered_fields(&self) -> Vec<KeyManagerField> {
        if self.active_tab == KeyManagerTab::Generate {
            vec![
                KeyManagerField::Filename,
                KeyManagerField::Comment,
                KeyManagerField::Passphrase,
                KeyManagerField::ConfirmPassphrase,
            ]
        } else {
            Vec::new()
        }
    }

    /// Resolves the target private key path under `ssh_dir` (preventing path traversal for
    /// relative filenames while still allowing explicit `~/...` or absolute paths).
    pub fn resolve_target_key_path(&self, ssh_dir: &Path) -> Result<PathBuf, String> {
        let raw = self.filename.trim();
        if raw.is_empty() {
            return Err(localize(SshKey::KeymgrErrFilenameRequired));
        }

        let expanded =
            if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
                if let Some(home) = SshConfigLoader::default_path()
                    .and_then(|p| p.parent()?.parent().map(Path::to_path_buf))
                {
                    home.join(rest)
                } else {
                    PathBuf::from(raw)
                }
            } else {
                PathBuf::from(raw)
            };

        if expanded.is_absolute() {
            if expanded.file_name().is_none() {
                return Err(localize(SshKey::KeymgrErrFilenameInvalid));
            }
            return Ok(expanded);
        }

        // Relative filename: disallow `..`, root/prefix, or nested separators.
        let mut components = expanded.components();
        match (components.next(), components.next()) {
            (Some(Component::Normal(name)), None) if !name.is_empty() => Ok(ssh_dir.join(name)),
            _ => Err(localize(SshKey::KeymgrErrFilenameInvalid)),
        }
    }

    /// Returns `true` when the target private key or its companion `.pub` file already exists.
    pub fn target_key_exists(&self, ssh_dir: &Path) -> bool {
        let Ok(path) = self.resolve_target_key_path(ssh_dir) else {
            return false;
        };
        path.exists() || public_key_path_for(&path).exists()
    }

    /// Validates the Generate form and returns a ready-to-execute [`GenerateKeyRequest`].
    pub fn validate_generate(&self, ssh_dir: &Path) -> Result<GenerateKeyRequest, String> {
        let private_key_path = self.resolve_target_key_path(ssh_dir)?;
        let pub_path = public_key_path_for(&private_key_path);
        if (private_key_path.exists() || pub_path.exists()) && !self.overwrite_confirmed {
            return Err(localize(SshKey::KeymgrErrOverwriteRequired));
        }

        if (!self.passphrase.is_empty() || !self.confirm_passphrase.is_empty())
            && self.passphrase != self.confirm_passphrase
        {
            return Err(localize(SshKey::KeymgrErrPassphraseMismatch));
        }

        let passphrase =
            (!self.passphrase.is_empty()).then(|| SecretString::new(self.passphrase.clone()));
        let save_passphrase_to_vault = passphrase.is_some() && self.save_passphrase_to_vault;

        Ok(GenerateKeyRequest {
            algorithm: self.algorithm,
            private_key_path,
            comment: self.comment.trim().to_string(),
            passphrase,
            save_passphrase_to_vault,
            overwrite: self.overwrite_confirmed,
        })
    }

    /// Returns the currently selected key entry, falling back to the first discovered key.
    pub fn selected_key<'a>(
        &self,
        keys: &'a [PrivateKeyFileInfo],
    ) -> Option<&'a PrivateKeyFileInfo> {
        if let Some(ref sel) = self.selected_key_path
            && let Some(hit) = keys.iter().find(|k| &k.path == sel)
        {
            return Some(hit);
        }
        keys.first()
    }

    /// Validates the `ssh-copy-id` form and returns `(selected_key, target)`.
    pub fn validate_copy_id<'a>(
        &self,
        keys: &'a [PrivateKeyFileInfo],
    ) -> Result<(&'a PrivateKeyFileInfo, CopyIdTarget), String> {
        let key = self
            .selected_key(keys)
            .ok_or_else(|| localize(SshKey::KeymgrCopyidErrNoKey))?;
        let target = self
            .selected_target
            .clone()
            .ok_or_else(|| localize(SshKey::KeymgrCopyidErrNoTarget))?;
        Ok((key, target))
    }
}

/// Executes key pair generation on disk and optionally saves the passphrase in `credential_store`.
pub async fn run_generate_key_pair(
    req: GenerateKeyRequest,
    credential_store: Option<Arc<dyn CredentialStore>>,
) -> Result<(GeneratedKeyPair, bool), String> {
    let generated = SshKeyManager::generate_and_save(
        req.algorithm,
        &req.private_key_path,
        &req.comment,
        req.passphrase.as_ref().map(SecretString::expose),
        req.overwrite,
    )
    .map_err(|e| e.to_string())?;

    let mut saved_in_vault = false;
    if req.save_passphrase_to_vault
        && let (Some(store), Some(secret)) = (credential_store, req.passphrase.as_ref())
    {
        let key = CredentialKey::key_passphrase(&req.private_key_path);
        match store.store(&key, secret).await {
            Ok(()) => saved_in_vault = true,
            Err(err) => {
                tracing::warn!(
                    backend = store.backend_name(),
                    %err,
                    "failed to store generated SSH key passphrase in OS vault"
                );
            }
        }
    }

    Ok((generated, saved_in_vault))
}

/// Executes one-click `ssh-copy-id` against either an active live SSH session
/// (`SshKeyManager::copy_id`) or a saved/imported profile (`SftpClient::connect_standalone` +
/// `SshKeyManager::copy_id_via_sftp`).
pub async fn run_copy_id(
    public_key_openssh: &str,
    target: &CopyIdTarget,
    registry: &Arc<SshSessionRegistry>,
    target_profile: Option<SshProfile>,
    connect_opts: SshConnectOptions,
) -> Result<CopyIdOutcome, String> {
    let public_key = ssh_key::PublicKey::from_openssh(public_key_openssh.trim())
        .map_err(|e| format!("invalid SSH public key: {e}"))?;

    match target {
        CopyIdTarget::LiveSession { session_id, .. } => {
            let live = registry
                .get(*session_id)
                .filter(LiveSshSession::is_connected)
                .ok_or_else(|| localize(SshKey::KeymgrCopyidErrSessionGone))?;
            SshKeyManager::copy_id(&live, &public_key)
                .await
                .map_err(|e| e.to_string())
        }
        CopyIdTarget::Profile { profile_id, .. } => {
            if let Some(live) = registry.find_by_profile(profile_id).into_iter().next() {
                return SshKeyManager::copy_id(&live, &public_key)
                    .await
                    .map_err(|e| e.to_string());
            }
            let profile =
                target_profile.ok_or_else(|| localize(SshKey::KeymgrCopyidErrProfileGone))?;
            let sftp = Box::pin(SftpClient::connect_standalone(profile, connect_opts))
                .await
                .map_err(|e| e.to_string())?;
            let result = SshKeyManager::copy_id_via_sftp(&sftp, &public_key)
                .await
                .map_err(|e| e.to_string());
            let _ = sftp.close().await;
            result
        }
    }
}

/// Formats a bilingual success banner for a [`CopyIdOutcome`].
pub fn format_copy_id_outcome_banner(
    outcome: CopyIdOutcome,
    target_label: &str,
) -> KeyManagerBanner {
    match outcome {
        CopyIdOutcome::Added => KeyManagerBanner {
            tone: KeyManagerBannerTone::Success,
            message: localize_fmt(SshKey::copyid_added(target_label)),
        },
        CopyIdOutcome::AlreadyPresent => KeyManagerBanner {
            tone: KeyManagerBannerTone::Info,
            message: localize_fmt(SshKey::copyid_already_present(target_label)),
        },
    }
}

/// Formats a bilingual success banner for a newly generated key pair.
pub fn format_generate_success_banner(
    private_key_path: &Path,
    fingerprint_sha256: &str,
    saved_in_vault: bool,
) -> KeyManagerBanner {
    let name = private_key_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("key");
    let message = if saved_in_vault {
        localize_fmt(SshKey::gen_success_saved_vault(name, fingerprint_sha256))
    } else {
        localize_fmt(SshKey::gen_success(name, fingerprint_sha256))
    };
    KeyManagerBanner {
        tone: KeyManagerBannerTone::Success,
        message,
    }
}

/// Renders the centered Z5 Built-in SSH Key Manager modal sheet.
#[allow(
    clippy::too_many_arguments,
    reason = "key manager modal renderer accepts UI state, runtime, profiles, live sessions, vault settings, view, and sink"
)]
pub fn render_key_manager_modal(
    ui_state: &SshUiState,
    runtime: &KeyManagerRuntime,
    saved_profiles: &[Arc<SshProfile>],
    imported_profiles: &[Arc<SshProfile>],
    live_sessions: &[LiveSshSession],
    vault_label: &str,
    use_system_vault: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let km = &ui_state.key_manager;
    let ssh_dir = runtime.effective_ssh_dir();

    let card_w = 620.0_f32;
    let modal_max_h = 680.0_f32;

    let tab_sink = Rc::clone(sink);
    let tabs = [
        KeyManagerTab::Keys,
        KeyManagerTab::Generate,
        KeyManagerTab::CopyId,
    ];
    let active_tab_idx = tabs.iter().position(|&t| t == km.active_tab).unwrap_or(0);
    let tab_bar = SegmentedControl::new(
        "ssh-keymgr-tabs",
        vec![
            SegmentedItem::new(view.msg(SshKey::KeymgrTabKeys)).icon(IconName::Key),
            SegmentedItem::new(view.msg(SshKey::KeymgrTabGenerate)).icon(IconName::Plus),
            SegmentedItem::new(view.msg(SshKey::KeymgrTabCopyId)).icon(IconName::Server),
        ],
        active_tab_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&tab) = tabs.get(idx) {
            tab_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SetKeyManagerTab(tab)),
                window,
                cx,
            );
        }
    });

    let tab_content: AnyElement = match km.active_tab {
        KeyManagerTab::Keys => render_keys_tab(km, runtime, &ssh_dir, view, motion, sink),
        KeyManagerTab::Generate => render_generate_tab(
            ui_state,
            runtime,
            &ssh_dir,
            vault_label,
            use_system_vault,
            view,
            motion,
            sink,
        ),
        KeyManagerTab::CopyId => render_copy_id_tab(
            km,
            runtime,
            saved_profiles,
            imported_profiles,
            live_sessions,
            view,
            motion,
            sink,
        ),
    };

    let mut body = div()
        .id("ssh-keymgr-body")
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .child(tab_bar);

    if let Some(ref banner) = runtime.banner {
        let dismiss_sink = Rc::clone(sink);
        body = body.child(
            Banner::new("ssh-keymgr-status-banner", banner.message.clone(), ct)
                .tone(banner.tone.to_ui_tone())
                .motion(motion)
                .dismiss(IconName::Close, move |window, cx| {
                    dismiss_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::DismissKeyManagerBanner,
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    if let Some(ref err) = km.validation_error {
        body = body.child(
            Banner::new("ssh-keymgr-validation-error", err.clone(), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    body = body.child(tab_content);

    // Footer buttons depend on active tab
    let close_sink = Rc::clone(sink);
    let mut right_actions = div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            Button::new("ssh-keymgr-close", view.msg(SshKey::TooltipClose), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(move |window, cx| {
                    close_sink(
                        HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CloseKeyManager),
                        window,
                        cx,
                    );
                }),
        );

    match km.active_tab {
        KeyManagerTab::Keys => {}
        KeyManagerTab::Generate => {
            let gen_sink = Rc::clone(sink);
            let label = if runtime.generating {
                view.msg(SshKey::KeymgrGenWorking)
            } else {
                view.msg(SshKey::KeymgrGenSubmit)
            };
            right_actions = right_actions.child(
                Button::new("ssh-keymgr-gen-submit", label, ct)
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Key)
                    .disabled(runtime.generating)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        gen_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::SubmitGenerateKeyPair,
                            ),
                            window,
                            cx,
                        );
                    }),
            );
        }
        KeyManagerTab::CopyId => {
            let deploy_sink = Rc::clone(sink);
            let can_deploy = !runtime.copying_id
                && km.selected_key(&runtime.keys).is_some()
                && km.selected_target.is_some();
            let label = if runtime.copying_id {
                view.msg(SshKey::KeymgrCopyidWorking)
            } else {
                view.msg(SshKey::KeymgrCopyidSubmit)
            };
            right_actions = right_actions.child(
                Button::new("ssh-keymgr-copyid-submit", label, ct)
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Send)
                    .disabled(!can_deploy)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        deploy_sink(
                            HostAction::plugin_message(PLUGIN_ID, SshUiMessage::SubmitCopyId),
                            window,
                            cx,
                        );
                    }),
            );
        }
    }

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .child(right_actions);

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_KEY_MANAGER);
    let dismiss_sink = Rc::clone(sink);

    let mut modal = Modal::new("ssh-keymgr-card-enter", ct)
        .width(card_w)
        .max_width(620.0)
        .max_height(modal_max_h)
        .scrollable(true)
        .icon(IconName::Key)
        .title(view.msg(SshKey::KeymgrTitle))
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(SshKey::TooltipClose))
        .motion(motion)
        .footer(footer)
        .child(body);

    if !exiting {
        modal = modal.on_dismiss(move |window, cx| {
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, SshUiMessage::CloseKeyManager),
                window,
                cx,
            );
        });
    }

    let mut wrapper = div().id("ssh-keymgr-scrim").absolute().inset_0();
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

#[allow(
    clippy::too_many_arguments,
    reason = "keys tab renderer accepts key manager state, runtime, ssh dir, view, motion, and sink"
)]
fn render_keys_tab(
    km: &KeyManagerUiState,
    runtime: &KeyManagerRuntime,
    ssh_dir: &Path,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let refresh_sink = Rc::clone(sink);
    let md5_sink = Rc::clone(sink);

    let toolbar = div()
        .w_full()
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
                .gap(px(6.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .child(view.msg(SshKey::KeymgrDirLabel)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(platform_mono_font())
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text)
                        .truncate()
                        .child(ssh_dir.display().to_string()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    Chip::new("ssh-keymgr-toggle-md5", view.msg(SshKey::KeymgrShowMd5), ct)
                        .active(km.show_md5)
                        .bordered(true)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            md5_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SshUiMessage::ToggleKeyManagerShowMd5,
                                ),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new("ssh-keymgr-refresh", IconName::RefreshCw, ct)
                        .variant(ButtonVariant::Secondary)
                        .box_size(24.0)
                        .icon_size(ICON_SM)
                        .tooltip(view.msg(SshKey::KeymgrRefresh))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            refresh_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    SshUiMessage::RefreshKeyManagerKeys,
                                ),
                                window,
                                cx,
                            );
                        }),
                ),
        );

    let mut col = div().w_full().flex().flex_col().gap(px(8.0)).child(toolbar);

    if runtime.scanning && runtime.keys.is_empty() {
        col = col.child(
            Banner::new("ssh-keymgr-scanning", view.msg(SshKey::KeymgrScanning), ct)
                .tone(Tone::Neutral)
                .motion(motion),
        );
        return col.into_any_element();
    }

    if runtime.keys.is_empty() {
        let gen_tab_sink = Rc::clone(sink);
        col = col.child(
            EmptyState::new(view.msg(SshKey::KeymgrEmptyTitle), ct)
                .icon(IconName::Key)
                .action(view.msg(SshKey::KeymgrEmptyCta), move |window, cx| {
                    gen_tab_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetKeyManagerTab(KeyManagerTab::Generate),
                        ),
                        window,
                        cx,
                    );
                })
                .motion(motion),
        );
        return col.into_any_element();
    }

    let selected_path = km.selected_key(&runtime.keys).map(|k| k.path.as_path());

    for (idx, info) in runtime.keys.iter().enumerate() {
        let is_selected = selected_path == Some(info.path.as_path());
        let filename = info
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("key")
            .to_string();
        let alg_label = if let Some(bits) = info.public_key.key_bits {
            let bits_lbl = view.fmt(SshKey::keymgr_bits(bits));
            format!("{} · {bits_lbl}", info.public_key.algorithm)
        } else {
            info.public_key.algorithm.clone()
        };

        let sel_path = info.path.clone();
        let sel_sink = Rc::clone(sink);
        let copy_pub = info.public_key.openssh_public_key.clone();
        let copy_sink = Rc::clone(sink);
        let deploy_path = info.path.clone();
        let deploy_sink = Rc::clone(sink);

        let mut badges = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .child(Badge::new(alg_label, ct).tone(Tone::Accent));

        if info.is_encrypted {
            badges = badges
                .child(Badge::new(view.msg(SshKey::KeymgrBadgeEncrypted), ct).tone(Tone::Warning));
        }
        if info.certificate_path.is_some() {
            badges =
                badges.child(Badge::new(view.msg(SshKey::KeymgrBadgeCert), ct).tone(Tone::Success));
        }

        let mut card_body = div().w_full().flex().flex_col().gap(px(6.0)).child(
            div()
                .w_full()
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
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(filename),
                        )
                        .child(
                            div()
                                .font_family(platform_mono_font())
                                .text_size(ui_rem(10.0))
                                .text_color(theme.text_muted)
                                .truncate()
                                .child(info.path.display().to_string()),
                        ),
                )
                .child(badges),
        );

        if !info.public_key.comment.trim().is_empty() {
            card_body = card_body.child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(info.public_key.comment.clone()),
            );
        }

        let mut fp_box = div()
            .w_full()
            .p(px(6.0))
            .rounded(px(5.0))
            .bg(theme.pill_bg)
            .border_1()
            .border_color(theme.subtle_border)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text)
                    .truncate()
                    .child(info.public_key.fingerprint_sha256.clone()),
            );

        if km.show_md5 {
            fp_box = fp_box.child(
                div()
                    .font_family(platform_mono_font())
                    .text_size(ui_rem(10.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(info.public_key.fingerprint_md5.clone()),
            );
        }

        card_body = card_body.child(fp_box).child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(px(6.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    Button::new(
                        ("ssh-keymgr-copy-pub", idx),
                        view.msg(SshKey::KeymgrCopyPublicKey),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Xs)
                    .icon(IconName::Copy)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        copy_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::CopyKeyPublicKey(copy_pub.clone()),
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        ("ssh-keymgr-deploy-btn", idx),
                        view.msg(SshKey::KeymgrDeployKey),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .icon(IconName::Send)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        deploy_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::StartCopyIdForKey(deploy_path.clone()),
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        );

        col = col.child(
            SelectableCard::new(("ssh-keymgr-item", idx), is_selected, ct)
                .padding(10.0)
                .motion(motion)
                .on_click(move |window, cx| {
                    sel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SelectKeyManagerKey(sel_path.clone()),
                        ),
                        window,
                        cx,
                    );
                })
                .child(card_body),
        );
    }

    col.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "generate tab renderer accepts UI state, runtime, ssh dir, vault label/flag, view, motion, and sink"
)]
fn render_generate_tab(
    ui_state: &SshUiState,
    runtime: &KeyManagerRuntime,
    ssh_dir: &Path,
    vault_label: &str,
    use_system_vault: bool,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let km = &ui_state.key_manager;

    let specs = [
        (KeyAlgorithmSpec::Ed25519, SshKey::KeymgrAlgEd25519),
        (KeyAlgorithmSpec::EcdsaP256, SshKey::KeymgrAlgEcdsaP256),
        (KeyAlgorithmSpec::EcdsaP384, SshKey::KeymgrAlgEcdsaP384),
        (KeyAlgorithmSpec::Rsa2048, SshKey::KeymgrAlgRsa2048),
        (KeyAlgorithmSpec::Rsa4096, SshKey::KeymgrAlgRsa4096),
    ];
    let mut alg_selector = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, (spec, k)) in specs.iter().enumerate() {
        let alg_sink = Rc::clone(sink);
        let chosen = *spec;
        alg_selector = alg_selector.child(
            Chip::new(("ssh-keymgr-alg-seg", idx), view.msg(*k), ct)
                .active(km.algorithm == chosen)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |window, cx| {
                    alg_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetKeyGenAlgorithm(chosen),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    let resolved_path = km.resolve_target_key_path(ssh_dir).ok();
    let target_exists = km.target_key_exists(ssh_dir);
    let save_initial_dir = resolved_path
        .as_ref()
        .and_then(|p| p.parent())
        .map_or_else(|| ssh_dir.to_path_buf(), Path::to_path_buf);
    let save_suggested_name = resolved_path
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .or_else(|| {
            let trimmed = km.filename.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });

    let mut form = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(SectionHeader::new(view.msg(SshKey::KeymgrGenAlgorithm), ct))
        .child(alg_selector)
        .child(render_km_save_path_field(
            view.msg(SshKey::KeymgrGenFilename),
            &km.filename,
            view.msg(SshKey::KeymgrGenFilenamePlaceholder),
            save_initial_dir,
            save_suggested_name,
            ui_state,
            view,
            motion,
            sink,
        ));

    if let Some(ref path) = resolved_path {
        let p_str = path.display().to_string();
        form = form.child(
            div()
                .font_family(platform_mono_font())
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .truncate()
                .child(view.fmt(SshKey::gen_target_path(p_str.as_str()))),
        );
    }

    if target_exists {
        let ow_sink = Rc::clone(sink);
        let p_str = resolved_path
            .as_ref()
            .map_or_else(|| km.filename.clone(), |p| p.display().to_string());
        form = form
            .child(
                Banner::new(
                    "ssh-keymgr-overwrite-warn",
                    view.fmt(SshKey::gen_overwrite_warn(p_str.as_str())),
                    ct,
                )
                .tone(Tone::Warning)
                .motion(motion),
            )
            .child(
                Checkbox::new(
                    "ssh-keymgr-overwrite-confirm",
                    km.overwrite_confirmed,
                    IconName::Check,
                    ct,
                )
                .label(view.msg(SshKey::KeymgrGenOverwriteConfirm))
                .motion(motion)
                .on_toggle(move |window, cx| {
                    ow_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::ToggleKeyGenOverwriteConfirmed,
                        ),
                        window,
                        cx,
                    );
                }),
            );
    }

    form = form
        .child(render_km_text_field(
            view.msg(SshKey::KeymgrGenComment),
            KeyManagerField::Comment,
            &km.comment,
            view.msg(SshKey::KeymgrGenCommentPlaceholder),
            ui_state,
            theme,
            motion,
            sink,
        ))
        .child(Divider::horizontal(ct))
        .child(render_km_secret_field(
            view.msg(SshKey::KeymgrGenPassphrase),
            KeyManagerField::Passphrase,
            &km.passphrase,
            km.passphrase_visible,
            view.msg(SshKey::KeymgrGenPassphrasePlaceholder),
            ui_state,
            view,
            motion,
            sink,
        ))
        .child(render_km_secret_field(
            view.msg(SshKey::KeymgrGenConfirmPassphrase),
            KeyManagerField::ConfirmPassphrase,
            &km.confirm_passphrase,
            km.passphrase_visible,
            view.msg(SshKey::KeymgrGenConfirmPlaceholder),
            ui_state,
            view,
            motion,
            sink,
        ));

    if use_system_vault && !km.passphrase.is_empty() {
        let vault_sink = Rc::clone(sink);
        form = form.child(
            Checkbox::new(
                "ssh-keymgr-save-vault",
                km.save_passphrase_to_vault,
                IconName::Check,
                ct,
            )
            .label(view.fmt(SshKey::gen_save_vault(vault_label)))
            .disabled(runtime.generating)
            .motion(motion)
            .on_toggle(move |window, cx| {
                vault_sink(
                    HostAction::plugin_message(PLUGIN_ID, SshUiMessage::ToggleKeyGenSavePassphrase),
                    window,
                    cx,
                );
            }),
        );
    }

    form.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "copy-id tab renderer accepts key manager state, runtime, profiles, live sessions, view, motion, and sink"
)]
fn render_copy_id_tab(
    km: &KeyManagerUiState,
    runtime: &KeyManagerRuntime,
    saved_profiles: &[Arc<SshProfile>],
    imported_profiles: &[Arc<SshProfile>],
    live_sessions: &[LiveSshSession],
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;

    let mut col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(SectionHeader::new(
            view.msg(SshKey::KeymgrCopyidSelectKey),
            ct,
        ));

    if runtime.keys.is_empty() {
        let gen_sink = Rc::clone(sink);
        col = col.child(
            EmptyState::new(view.msg(SshKey::KeymgrEmptyTitle), ct)
                .icon(IconName::Key)
                .action(view.msg(SshKey::KeymgrEmptyCta), move |window, cx| {
                    gen_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetKeyManagerTab(KeyManagerTab::Generate),
                        ),
                        window,
                        cx,
                    );
                })
                .motion(motion),
        );
        return col.into_any_element();
    }

    let selected_key = km.selected_key(&runtime.keys);
    let mut key_chips = div().flex().flex_row().flex_wrap().gap(px(6.0));
    for (idx, info) in runtime.keys.iter().enumerate() {
        let active = selected_key.is_some_and(|s| s.path == info.path);
        let name = info
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("key")
            .to_string();
        let path = info.path.clone();
        let sel_sink = Rc::clone(sink);
        key_chips = key_chips.child(
            Chip::new(("ssh-keymgr-copyid-key", idx), name, ct)
                .icon(IconName::Key)
                .tone(Tone::Accent)
                .active(active)
                .bordered(true)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(move |window, cx| {
                    sel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SelectKeyManagerKey(path.clone()),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }
    col = col.child(key_chips);

    if let Some(info) = selected_key {
        col = col.child(
            Card::new(ct).padding(8.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .font_family(platform_mono_font())
                            .text_size(ui_rem(10.5))
                            .text_color(theme.text)
                            .truncate()
                            .child(info.public_key.fingerprint_sha256.clone()),
                    )
                    .child(
                        div()
                            .font_family(platform_mono_font())
                            .text_size(ui_rem(10.0))
                            .text_color(theme.text_muted)
                            .truncate()
                            .child(info.public_key.openssh_public_key.clone()),
                    ),
            ),
        );
    }

    col = col.child(Divider::horizontal(ct)).child(SectionHeader::new(
        view.msg(SshKey::KeymgrCopyidSelectTarget),
        ct,
    ));

    let connected_sessions: Vec<&LiveSshSession> =
        live_sessions.iter().filter(|s| s.is_connected()).collect();

    if connected_sessions.is_empty() && saved_profiles.is_empty() && imported_profiles.is_empty() {
        col = col.child(
            Banner::new(
                "ssh-keymgr-no-targets",
                view.msg(SshKey::KeymgrCopyidNoTargets),
                ct,
            )
            .tone(Tone::Neutral)
            .motion(motion),
        );
        return col.into_any_element();
    }

    if !connected_sessions.is_empty() {
        col = col.child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(view.msg(SshKey::KeymgrCopyidLiveSessions)),
        );
        for (idx, session) in connected_sessions.iter().enumerate() {
            let target = CopyIdTarget::LiveSession {
                session_id: session.session_id(),
                label: session.profile().display_name(),
                address: session.profile().display_address(),
            };
            let is_selected = km.selected_target.as_ref() == Some(&target);
            let sel_sink = Rc::clone(sink);
            let click_target = target;
            col = col.child(
                SelectableCard::new(("ssh-keymgr-live-tgt", idx), is_selected, ct)
                    .padding(8.0)
                    .check_icon(IconName::Check)
                    .compact_check(true)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        sel_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::SelectCopyIdTarget(click_target.clone()),
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(
                        div()
                            .w_full()
                            .pr(ui_rem(22.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(ui_rem(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(StatusDot::from_tone(Tone::Success, ct).size(6.5))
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
                                                    .text_color(theme.text)
                                                    .truncate()
                                                    .child(session.profile().display_name()),
                                            )
                                            .child(
                                                div()
                                                    .font_family(platform_mono_font())
                                                    .text_size(ui_rem(10.5))
                                                    .text_color(theme.text_muted)
                                                    .truncate()
                                                    .child(session.profile().display_address()),
                                            ),
                                    ),
                            )
                            .child(
                                Badge::new(view.msg(SshKey::KeymgrCopyidBadgeLive), ct)
                                    .tone(Tone::Success),
                            ),
                    ),
            );
        }
    }

    if !saved_profiles.is_empty() || !imported_profiles.is_empty() {
        col = col.child(
            div()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(view.msg(SshKey::KeymgrCopyidSavedHosts)),
        );
        let all_hosts = saved_profiles
            .iter()
            .map(|p| (p, false))
            .chain(imported_profiles.iter().map(|p| (p, true)));

        for (idx, (profile, is_imported)) in all_hosts.enumerate() {
            let target = CopyIdTarget::Profile {
                profile_id: profile.id.clone(),
                label: profile.display_name(),
                address: profile.display_address(),
                is_imported,
            };
            let is_selected = km.selected_target.as_ref() == Some(&target);
            let sel_sink = Rc::clone(sink);
            let click_target = target;
            let badge_lbl = if is_imported {
                view.msg(SshKey::KeymgrCopyidBadgeConfig)
            } else {
                view.msg(SshKey::KeymgrCopyidBadgeSaved)
            };

            col = col.child(
                SelectableCard::new(("ssh-keymgr-prof-tgt", idx), is_selected, ct)
                    .padding(8.0)
                    .check_icon(IconName::Check)
                    .compact_check(true)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        sel_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SshUiMessage::SelectCopyIdTarget(click_target.clone()),
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(
                        div()
                            .w_full()
                            .pr(ui_rem(22.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(ui_rem(8.0))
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
                                            .text_color(theme.text)
                                            .truncate()
                                            .child(profile.display_name()),
                                    )
                                    .child(
                                        div()
                                            .font_family(platform_mono_font())
                                            .text_size(ui_rem(10.5))
                                            .text_color(theme.text_muted)
                                            .truncate()
                                            .child(profile.display_address()),
                                    ),
                            )
                            .child(Badge::new(badge_lbl, ct)),
                    ),
            );
        }
    }

    col.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "key manager save path field renderer accepts label, value, placeholder, dialog defaults, UI state, view, motion, and sink"
)]
fn render_km_save_path_field(
    label: impl Into<SharedString>,
    value: &str,
    placeholder: impl Into<SharedString>,
    initial_dir: PathBuf,
    suggested_name: Option<String>,
    ui_state: &SshUiState,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let field = KeyManagerField::Filename;
    let focus = SshInputFocus::KeyManager(field);
    let is_focused = ui_state.focused_input == Some(focus);
    let (sel_anchor, sel_cursor) = ui_state.input_selection(focus);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let browse_sink = Rc::clone(sink);

    let input = TextInput::new(("ssh-keymgr-field", field as usize), value.to_string(), ct)
        .selection(sel_anchor, sel_cursor)
        .placeholder(placeholder.into())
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
                .child(label.into()),
        )
        .child(
            browse_save_file_input_row(
                "ssh-keymgr-filename-path",
                input,
                initial_dir,
                suggested_name,
                view.i18n,
                ct,
                move |chosen, window, cx| {
                    browse_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::SetKeyGenFilename(chosen),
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

#[allow(
    clippy::too_many_arguments,
    reason = "key manager text field renderer accepts label, field, value, placeholder, UI state, theme, motion, and sink"
)]
fn render_km_text_field(
    label: impl Into<SharedString>,
    field: KeyManagerField,
    value: &str,
    placeholder: impl Into<SharedString>,
    ui_state: &SshUiState,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let focus = SshInputFocus::KeyManager(field);
    let is_focused = ui_state.focused_input == Some(focus);
    let (sel_anchor, sel_cursor) = ui_state.input_selection(focus);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);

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
                .child(label.into()),
        )
        .child(
            TextInput::new(("ssh-keymgr-field", field as usize), value.to_string(), ct)
                .selection(sel_anchor, sel_cursor)
                .placeholder(placeholder.into())
                .focused(is_focused)
                .size(ControlSize::Md)
                .motion(motion)
                .on_focus(move |window, cx| {
                    focus_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SshUiMessage::FocusInput(Some(focus)),
                        ),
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
                }),
        )
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "key manager secret field renderer accepts label, field, value, visibility, placeholder, UI state, view, motion, and sink"
)]
fn render_km_secret_field(
    label: impl Into<SharedString>,
    field: KeyManagerField,
    value: &str,
    visible: bool,
    placeholder: impl Into<SharedString>,
    ui_state: &SshUiState,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let focus = SshInputFocus::KeyManager(field);
    let is_focused = ui_state.focused_input == Some(focus);
    let (sel_anchor, sel_cursor) = ui_state.input_selection(focus);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let vis_sink = Rc::clone(sink);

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
                .child(label.into()),
        )
        .child(
            SecretInput::new(
                ("ssh-keymgr-field", field as usize),
                value.to_string(),
                visible,
                IconName::Eye,
                IconName::EyeOff,
                ct,
            )
            .selection(sel_anchor, sel_cursor)
            .placeholder(placeholder.into())
            .focused(is_focused)
            .size(ControlSize::Md)
            .reveal_tooltips(
                view.msg(SshKey::TooltipShowSecret),
                view.msg(SshKey::TooltipHideSecret),
            )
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
            })
            .on_toggle_reveal(move |window, cx| {
                vis_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        SshUiMessage::ToggleKeyGenPassphraseVisibility,
                    ),
                    window,
                    cx,
                );
            }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::{CredentialReadOptions, InMemoryCredentialStore};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-plugin-ssh-keymgr-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn key_manager_generates_ed25519_saves_passphrase_to_vault_and_lists_temp_dir() {
        let dir = unique_temp_dir("gen-list");
        let store = Arc::new(InMemoryCredentialStore::new());

        let mut km = KeyManagerUiState::new();
        km.set_algorithm(KeyAlgorithmSpec::Ed25519);
        assert_eq!(km.filename, "id_ed25519");
        km.comment = "ops@pawsh".into();
        km.passphrase = "s3cr3t-pass!".into();
        km.confirm_passphrase = "mismatch".into();
        km.validate_generate(&dir).unwrap_err();

        km.confirm_passphrase = "s3cr3t-pass!".into();
        km.save_passphrase_to_vault = true;
        let req = km
            .validate_generate(&dir)
            .expect("valid generation request");
        let key_path = req.private_key_path.clone();

        let (generated, saved_vault) =
            run_generate_key_pair(req, Some(Arc::clone(&store) as Arc<dyn CredentialStore>))
                .await
                .expect("generate key pair");
        assert!(generated.encrypted);
        assert!(saved_vault);
        assert!(generated.info.fingerprint_sha256.starts_with("SHA256:"));
        assert!(key_path.exists());
        assert!(public_key_path_for(&key_path).exists());

        // Passphrase stored cleanly under CredentialKey::key_passphrase(&key_path).
        let cred_key = CredentialKey::key_passphrase(&key_path);
        let stored = store
            .get(&cred_key, &CredentialReadOptions::default())
            .await
            .expect("load stored passphrase")
            .expect("passphrase present");
        assert_eq!(stored.expose(), "s3cr3t-pass!");

        // Scanning temp dir discovers the generated key with encrypted flag + fingerprint.
        let mut runtime = KeyManagerRuntime {
            ssh_dir_override: Some(dir.clone()),
            ..Default::default()
        };
        runtime.scan_now();
        assert_eq!(runtime.keys.len(), 1);
        assert!(runtime.keys[0].is_encrypted);
        assert_eq!(
            runtime.keys[0].public_key.fingerprint_sha256,
            generated.info.fingerprint_sha256
        );
        assert_eq!(runtime.keys[0].public_key.comment, "ops@pawsh");

        // Attempting to regenerate at the same filename without overwrite confirmation is blocked.
        assert!(km.target_key_exists(&dir));
        km.validate_generate(&dir).unwrap_err();
        km.overwrite_confirmed = true;
        km.validate_generate(&dir).unwrap();

        // Zeroize wipes secrets from UI state.
        km.zeroize_secrets();
        assert_eq!(km.passphrase, "");
        assert_eq!(km.confirm_passphrase, "");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn algorithm_switch_updates_default_filename_and_rejects_path_traversal() {
        let dir = unique_temp_dir("alg-path");
        let mut km = KeyManagerUiState::new();
        assert_eq!(km.filename, "id_ed25519");

        km.set_algorithm(KeyAlgorithmSpec::Rsa4096);
        assert_eq!(km.filename, "id_rsa");

        km.set_algorithm(KeyAlgorithmSpec::EcdsaP384);
        assert_eq!(km.filename, "id_ecdsa");

        // Custom filename is preserved when switching algorithms.
        km.filename = "id_prod_deploy".into();
        km.filename_customized = true;
        km.set_algorithm(KeyAlgorithmSpec::Ed25519);
        assert_eq!(km.filename, "id_prod_deploy");

        // Path traversal is rejected.
        km.filename = "../escape_key".into();
        km.resolve_target_key_path(&dir).unwrap_err();

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_id_validation_requires_key_and_target() {
        let dir = unique_temp_dir("copyid-val");
        let generated = SshKeyManager::generate_and_save(
            KeyAlgorithmSpec::Ed25519,
            &dir.join("id_ed25519"),
            "dev@pawsh",
            None,
            true,
        )
        .unwrap();
        let keys = SshKeyManager::list_ssh_dir_keys(&dir);
        assert_eq!(keys.len(), 1);
        assert_eq!(
            keys[0].public_key.fingerprint_sha256,
            generated.info.fingerprint_sha256
        );

        let mut km = KeyManagerUiState::new();
        // Missing target -> Err
        km.validate_copy_id(&keys).unwrap_err();

        // Empty key list -> Err even with target
        let target = CopyIdTarget::Profile {
            profile_id: ProfileId::from_slug("prod-1"),
            label: "prod".into(),
            address: "deploy@10.0.0.1".into(),
            is_imported: false,
        };
        km.selected_target = Some(target.clone());
        km.validate_copy_id(&[]).unwrap_err();

        // Valid key + target -> Ok
        let (sel_key, sel_target) = km.validate_copy_id(&keys).expect("valid copy_id");
        assert_eq!(sel_key.path, dir.join("id_ed25519"));
        assert_eq!(sel_target, target);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn copy_id_handles_disconnected_live_session_and_formats_banners() {
        let generated =
            SshKeyManager::generate(KeyAlgorithmSpec::Ed25519, "copy@pawsh", None).unwrap();
        let registry = Arc::new(SshSessionRegistry::new());
        let sid = SessionId::new();
        let profile = Arc::new(SshProfile::new("prod-api", "10.0.0.10", "deploy"));
        registry.register(LiveSshSession::new_detached(sid, profile));

        // Detached session is not connected -> clean error without panicking.
        let target = CopyIdTarget::LiveSession {
            session_id: sid,
            label: "prod-api".into(),
            address: "deploy@10.0.0.10".into(),
        };
        let err = run_copy_id(
            &generated.public_key_openssh,
            &target,
            &registry,
            None,
            SshConnectOptions::default(),
        )
        .await
        .expect_err("detached session must return clean error");
        assert!(err.contains("no longer connected"));

        // Invalid public key string fails cleanly before touching network.
        let bad_key = run_copy_id(
            "not-a-valid-key",
            &target,
            &registry,
            None,
            SshConnectOptions::default(),
        )
        .await
        .expect_err("invalid public key must fail");
        assert!(bad_key.contains("invalid SSH public key"));

        let added = format_copy_id_outcome_banner(CopyIdOutcome::Added, "deploy@10.0.0.10");
        assert_eq!(added.tone, KeyManagerBannerTone::Success);
        assert!(added.message.contains("deploy@10.0.0.10"));

        let present =
            format_copy_id_outcome_banner(CopyIdOutcome::AlreadyPresent, "deploy@10.0.0.10");
        assert_eq!(present.tone, KeyManagerBannerTone::Info);
        assert!(present.message.contains("deploy@10.0.0.10"));
    }
}
