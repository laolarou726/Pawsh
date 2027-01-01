//! Per-host RFC 6238 TOTP configuration UI, keychain-backed secret helpers, and live
//! 6/8-digit code + countdown modal (`OverlayId("pawsh.ssh.totp_code")`).
//!
//! Security & performance invariants:
//! - TOTP secrets are stored EXCLUSIVELY in [`pawsh_ssh::CredentialStore`] under
//!   [`pawsh_ssh::totp_credential_key`], never in `config.toml` or `SshProfile`.
//! - Decoded secret bytes in [`TotpViewerState`] are held in [`Zeroizing<Vec<u8>>`] ONLY
//!   while the live viewer modal is open and wiped immediately on close or plugin deactivate.
//! - Uses `DensityMetrics`, `ui_rem`, semantic theme tokens (supporting all 4 High-Contrast
//!   themes), and bilingual `en` + `zh-CN` labels.

use crate::i18n::SshKey;
use crate::state::{HostDraftField, SshInputFocus, SshUiMessage, SshUiState};
use crate::ui_plugin::ACTIONS;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, div, relative,
};
use pawsh_plugin_api::HostAction;
use pawsh_ssh::{
    CredentialError, CredentialReadOptions, CredentialStore, ProfileId, TotpAlgorithm, TotpCode,
    TotpConfig, decode_base32_secret, generate_totp_at, generate_totp_now, parse_totp_input,
    totp_credential_key,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, ControlSize, Modal, SecretInput,
    SectionHeader, SegmentedControl, SegmentedItem, TextInput, Tone,
};
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::ui_rem;
use pawsh_ui::{FormField, HostActionSink, IconName, WorkspaceRenderView, labeled_input};
use std::rc::Rc;
use zeroize::Zeroizing;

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
        "Monospace"
    }
}

/// Localized error returned when loading a per-host TOTP secret from the OS keychain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TotpLoadError {
    /// The user canceled OS biometric/password verification (rendered via `SshKey::TotpVaultCanceled`).
    UserCanceled,
    /// Underlying OS keychain or Base32 decode failure message.
    Message(String),
}

/// Transient live TOTP viewer state (zeroized and cleared whenever the modal closes or
/// the SSH plugin deactivates).
#[derive(Clone, Default)]
pub struct TotpViewerState {
    pub profile_id: Option<ProfileId>,
    pub host_name: String,
    pub host_address: String,
    pub config: TotpConfig,
    pub loading: bool,
    pub secret_bytes: Option<Zeroizing<Vec<u8>>>,
    pub error: Option<TotpLoadError>,
    /// Time-step counter at which the user last copied the code (resets on code rotation).
    pub copied_counter: Option<u64>,
    /// Optional fixed Unix timestamp used strictly by deterministic layout/unit tests.
    pub fixed_unix_secs: Option<u64>,
}

impl std::fmt::Debug for TotpViewerState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TotpViewerState")
            .field("profile_id", &self.profile_id)
            .field("host_name", &self.host_name)
            .field("host_address", &self.host_address)
            .field("config", &self.config)
            .field("loading", &self.loading)
            .field("has_secret_bytes", &self.secret_bytes.is_some())
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl TotpViewerState {
    /// Opens the viewer in a loading state for `profile_id` while the keychain fetch runs off-UI-thread.
    pub fn begin_open(
        &mut self,
        profile_id: ProfileId,
        host_name: String,
        host_address: String,
        config: TotpConfig,
    ) {
        self.clear();
        self.profile_id = Some(profile_id);
        self.host_name = host_name;
        self.host_address = host_address;
        self.config = config;
        self.loading = true;
    }

    /// Populates decoded zeroized secret bytes once the background OS keychain read completes.
    pub fn apply_loaded_secret(
        &mut self,
        profile_id: &ProfileId,
        result: Result<Option<Zeroizing<Vec<u8>>>, TotpLoadError>,
    ) {
        if self.profile_id.as_ref() != Some(profile_id) {
            return;
        }
        self.loading = false;
        match result {
            Ok(Some(bytes)) => {
                self.secret_bytes = Some(bytes);
                self.error = None;
            }
            Ok(None) => {
                self.secret_bytes = None;
                self.error = None;
            }
            Err(err) => {
                self.secret_bytes = None;
                self.error = Some(err);
            }
        }
    }

    /// Computes the live RFC 6238 TOTP code snapshot (or deterministic snapshot when `fixed_unix_secs` is set).
    pub fn current_code(&self) -> Option<TotpCode> {
        let bytes = self.secret_bytes.as_deref()?;
        if let Some(ts) = self.fixed_unix_secs {
            generate_totp_at(bytes, &self.config, ts).ok()
        } else {
            generate_totp_now(bytes, &self.config).ok()
        }
    }

    /// Returns `true` when the viewer is active for a host profile.
    #[inline]
    pub fn is_open(&self) -> bool {
        self.profile_id.is_some()
    }

    /// Immediately zeroizes cached secret bytes and clears all transient viewer state.
    pub fn clear(&mut self) {
        self.profile_id = None;
        self.host_name.clear();
        self.host_address.clear();
        self.config = TotpConfig::default();
        self.loading = false;
        self.secret_bytes = None;
        self.error = None;
        self.copied_counter = None;
        self.fixed_unix_secs = None;
    }
}

/// Reads and decodes a host profile's Base32 TOTP secret from the OS keychain off the UI thread.
pub async fn load_totp_secret_from_keychain(
    store: &dyn CredentialStore,
    profile_id: &ProfileId,
    require_os_verification: bool,
) -> Result<Option<Zeroizing<Vec<u8>>>, TotpLoadError> {
    let key = totp_credential_key(profile_id);
    let opts = CredentialReadOptions::for_key(&key, require_os_verification);
    match store.get(&key, &opts).await {
        Ok(Some(secret_b32)) => decode_base32_secret(secret_b32.expose())
            .map(Some)
            .map_err(|err| TotpLoadError::Message(err.to_string())),
        Ok(None) => Ok(None),
        Err(CredentialError::UserCanceled) => Err(TotpLoadError::UserCanceled),
        Err(err) => Err(TotpLoadError::Message(err.to_string())),
    }
}

/// Renders a reusable live TOTP code + remaining-seconds countdown bar + one-click Copy card.
///
/// Used both inside [`render_totp_code_modal`] and as the embedded live preview inside the SSH
/// Host Editor when configuring a Base32 secret or `otpauth://totp/...` URI.
pub fn render_totp_code_card(
    id_prefix: &'static str,
    code: &TotpCode,
    config: &TotpConfig,
    copied: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();

    let (countdown_tone, bar_color) = if code.remaining_secs <= 3 {
        (Tone::Danger, theme.danger)
    } else if code.remaining_secs <= 7 {
        (Tone::Warning, theme.warning)
    } else {
        (Tone::Accent, theme.accent)
    };

    let raw_code = code.expose_code().to_string();
    let formatted = code.expose_formatted().to_string();
    let counter = code.counter;
    let fraction = code.remaining_fraction();
    let remaining_text = view.fmt(SshKey::totp_remaining_secs(code.remaining_secs));
    let meta_badge = format!(
        "{} · {}",
        config.algorithm.as_label(),
        config.normalized_digits()
    );

    let copy_sink = Rc::clone(sink);
    let copy_label = if copied {
        view.msg(SshKey::TotpCopied)
    } else {
        view.msg(SshKey::TotpCopyCode)
    };
    let copy_icon = if copied {
        IconName::Check
    } else {
        IconName::Copy
    };

    let issuer_line = match (config.issuer.as_deref(), config.account.as_deref()) {
        (Some(iss), Some(acct)) if !iss.is_empty() && !acct.is_empty() => {
            Some(format!("{iss} · {acct}"))
        }
        (Some(iss), _) if !iss.is_empty() => Some(iss.to_string()),
        (_, Some(acct)) if !acct.is_empty() => Some(acct.to_string()),
        _ => None,
    };

    let mut content = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(density.form_field_gap.max(6.0)));

    if let Some(sub) = issuer_line {
        content = content.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(sub),
                )
                .child(Badge::new(meta_badge, ct).tone(Tone::Neutral)),
        );
    }

    let code_row = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .id((id_prefix, 1usize))
                        .font_family(platform_mono_font())
                        .text_size(ui_rem(22.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .child(formatted),
                )
                .child(Badge::new(remaining_text, ct).tone(countdown_tone)),
        )
        .child(
            Button::new((id_prefix, 2usize), copy_label, ct)
                .variant(if copied {
                    ButtonVariant::Subtle
                } else {
                    ButtonVariant::Primary
                })
                .size(ControlSize::Sm)
                .icon(copy_icon)
                .motion(motion)
                .on_click(move |window, cx| {
                    copy_sink(HostAction::WriteClipboard(raw_code.clone()), window, cx);
                    copy_sink(
                        ACTIONS.message(SshUiMessage::MarkTotpCodeCopied(counter)),
                        window,
                        cx,
                    );
                }),
        );

    let progress_bar = div()
        .w_full()
        .h(ui_rem(5.0))
        .rounded_full()
        .overflow_hidden()
        .bg(theme.pill_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .child(
            div()
                .h_full()
                .w(relative(fraction))
                .rounded_full()
                .bg(bar_color),
        );

    content = content.child(code_row).child(progress_bar);

    Card::new(ct)
        .padding(density.card_pad.clamp(10.0, 14.0))
        .motion(motion)
        .child(content)
        .into_any_element()
}

/// Renders the per-host TOTP (RFC 6238) configuration section inside the SSH Host Editor modal.
pub fn render_host_totp_section(
    ui_state: &SshUiState,
    vault_label: &str,
    has_saved_totp_secret: bool,
    invalid_field: Option<HostDraftField>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let draft = &ui_state.host_draft;
    let toggle_sink = Rc::clone(sink);

    let mut section = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(density.form_field_gap.max(6.0)))
        .child(SectionHeader::new(view.msg(SshKey::EditorSectionTotp), ct))
        .child(
            Checkbox::new(
                "ssh-host-totp-enable-toggle",
                draft.totp_enabled,
                IconName::Check,
                ct,
            )
            .label(view.msg(SshKey::EditorTotpEnableToggle))
            .motion(motion)
            .on_toggle(move |window, cx| {
                toggle_sink(
                    ACTIONS.message(SshUiMessage::ToggleHostDraftTotpEnabled),
                    window,
                    cx,
                );
            }),
        );

    if !draft.totp_enabled {
        return section.into_any_element();
    }

    // 1. Secret / otpauth:// URI masked input (stored strictly in OS Keychain!)
    let secret_focus = SshInputFocus::HostDraft(HostDraftField::TotpSecret);
    let (sec_anchor, sec_cursor) = ui_state.input_selection(secret_focus);
    let sec_focus_sink = Rc::clone(sink);
    let sec_sel_sink = Rc::clone(sink);
    let sec_vis_sink = Rc::clone(sink);

    let secret_placeholder = if has_saved_totp_secret && !draft.clear_saved_totp_secret {
        view.msg(SshKey::EditorPlaceholderReplaceTotpSecret)
    } else {
        view.msg(SshKey::EditorPlaceholderTotpSecret)
    };

    let secret_input = SecretInput::new(
        ("ssh-host-field", HostDraftField::TotpSecret as usize),
        draft.totp_secret_input.clone(),
        draft.totp_secret_visible,
        IconName::Eye,
        IconName::EyeOff,
        ct,
    )
    .selection(sec_anchor, sec_cursor)
    .placeholder(secret_placeholder)
    .focused(ui_state.focused_input == Some(secret_focus))
    .invalid(invalid_field == Some(HostDraftField::TotpSecret))
    .size(ControlSize::Md)
    .reveal_tooltips(
        view.msg(SshKey::TooltipShowSecret),
        view.msg(SshKey::TooltipHideSecret),
    )
    .motion(motion)
    .on_focus(move |window, cx| {
        sec_focus_sink(
            ACTIONS.message(SshUiMessage::FocusInput(Some(secret_focus))),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sec_sel_sink(
            ACTIONS.message(SshUiMessage::SetInputSelection {
                focus: secret_focus,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    })
    .on_toggle_reveal(move |window, cx| {
        sec_vis_sink(
            ACTIONS.message(SshUiMessage::ToggleHostDraftTotpSecretVisibility),
            window,
            cx,
        );
    });

    section = section
        .child(FormField::new(view.msg(SshKey::EditorFieldTotpSecret), ct).child(secret_input));

    if has_saved_totp_secret && draft.totp_secret_input.is_empty() {
        let clr_sink = Rc::clone(sink);
        if draft.clear_saved_totp_secret {
            section = section.child(
                Banner::new(
                    "ssh-host-totp-secret-undo",
                    view.msg(SshKey::EditorClearTotpSecretBanner),
                    ct,
                )
                .tone(Tone::Warning)
                .motion(motion)
                .action(view.msg(SshKey::EditorUndo), move |window, cx| {
                    clr_sink(
                        ACTIONS.message(SshUiMessage::ToggleHostDraftClearSavedTotpSecret),
                        window,
                        cx,
                    );
                }),
            );
        } else {
            section = section.child(
                div()
                    .id("ssh-host-totp-secret-saved")
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(ui_rem(11.0))
                            .text_color(theme.text_muted)
                            .truncate()
                            .child(view.fmt(SshKey::saved_in_vault(vault_label))),
                    )
                    .child(
                        Button::new(
                            "ssh-host-totp-secret-clear",
                            view.msg(SshKey::EditorClear),
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            clr_sink(
                                ACTIONS.message(SshUiMessage::ToggleHostDraftClearSavedTotpSecret),
                                window,
                                cx,
                            );
                        }),
                    ),
            );
        }
    } else {
        section = section.child(
            div()
                .w_full()
                .min_w_0()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .child(view.fmt(SshKey::totp_keychain_note(vault_label))),
        );
    }

    // 2. Digits (6 / 8), Algorithm (SHA-1 / SHA-256 / SHA-512), and Period (s)
    let digits_sink = Rc::clone(sink);
    let digits_idx = usize::from(draft.totp_digits == 8);
    let digits_seg = SegmentedControl::new(
        "ssh-host-totp-digits-seg",
        vec![SegmentedItem::new("6"), SegmentedItem::new("8")],
        digits_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let digits = if idx == 1 { 8 } else { 6 };
        digits_sink(
            ACTIONS.message(SshUiMessage::SetHostDraftTotpDigits(digits)),
            window,
            cx,
        );
    });

    let alg_sink = Rc::clone(sink);
    let alg_seg = SegmentedControl::new(
        "ssh-host-totp-alg-seg",
        vec![
            SegmentedItem::new("SHA-1"),
            SegmentedItem::new("SHA-256"),
            SegmentedItem::new("SHA-512"),
        ],
        draft.totp_algorithm.to_index(),
        ct,
    )
    .size(ControlSize::Xs)
    .compact()
    .motion(motion)
    .on_change(move |idx, window, cx| {
        alg_sink(
            ACTIONS.message(SshUiMessage::SetHostDraftTotpAlgorithm(
                TotpAlgorithm::from_index(idx),
            )),
            window,
            cx,
        );
    });

    let period_focus = SshInputFocus::HostDraft(HostDraftField::TotpPeriod);
    let (per_anchor, per_cursor) = ui_state.input_selection(period_focus);
    let per_focus_sink = Rc::clone(sink);
    let per_sel_sink = Rc::clone(sink);
    let period_input = TextInput::new(
        ("ssh-host-field", HostDraftField::TotpPeriod as usize),
        draft.totp_period_secs.clone(),
        ct,
    )
    .selection(per_anchor, per_cursor)
    .placeholder(SharedString::new_static("30"))
    .focused(ui_state.focused_input == Some(period_focus))
    .invalid(invalid_field == Some(HostDraftField::TotpPeriod))
    .size(ControlSize::Md)
    .motion(motion)
    .on_focus(move |window, cx| {
        per_focus_sink(
            ACTIONS.message(SshUiMessage::FocusInput(Some(period_focus))),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        per_sel_sink(
            ACTIONS.message(SshUiMessage::SetInputSelection {
                focus: period_focus,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    });

    section = section.child(
        div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_end()
            .gap(ui_rem(10.0))
            .child(FormField::new(view.msg(SshKey::EditorTotpDigits), ct).child(digits_seg))
            .child(FormField::new(view.msg(SshKey::EditorTotpAlgorithm), ct).child(alg_seg))
            .child(div().w(ui_rem(88.0)).flex_shrink_0().child(labeled_input(
                view.msg(SshKey::EditorTotpPeriod),
                period_input,
                ct,
            ))),
    );

    // 3. Configurable Keyboard-Interactive prompt match regex
    let regex_focus = SshInputFocus::HostDraft(HostDraftField::TotpPromptRegex);
    let (re_anchor, re_cursor) = ui_state.input_selection(regex_focus);
    let re_focus_sink = Rc::clone(sink);
    let re_sel_sink = Rc::clone(sink);
    let regex_input = TextInput::new(
        ("ssh-host-field", HostDraftField::TotpPromptRegex as usize),
        draft.totp_prompt_regex.clone(),
        ct,
    )
    .selection(re_anchor, re_cursor)
    .placeholder(view.msg(SshKey::EditorPlaceholderTotpRegex))
    .focused(ui_state.focused_input == Some(regex_focus))
    .invalid(invalid_field == Some(HostDraftField::TotpPromptRegex))
    .size(ControlSize::Md)
    .motion(motion)
    .on_focus(move |window, cx| {
        re_focus_sink(
            ACTIONS.message(SshUiMessage::FocusInput(Some(regex_focus))),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        re_sel_sink(
            ACTIONS.message(SshUiMessage::SetInputSelection {
                focus: regex_focus,
                anchor,
                cursor,
            }),
            window,
            cx,
        );
    });

    section = section.child(labeled_input(
        view.msg(SshKey::EditorTotpPromptRegex),
        regex_input,
        ct,
    ));

    // 4. Live TOTP preview card when a valid Base32 secret or otpauth:// URI is typed/pasted!
    if !draft.totp_secret_input.trim().is_empty()
        && let Ok(parsed) = parse_totp_input(&draft.totp_secret_input)
        && let Ok(raw_bytes) = decode_base32_secret(parsed.secret_base32.expose())
    {
        let preview_cfg = draft.totp_preview_config();
        let maybe_code = if let Some(ts) = ui_state.totp_viewer.fixed_unix_secs {
            generate_totp_at(&raw_bytes, &preview_cfg, ts).ok()
        } else {
            generate_totp_now(&raw_bytes, &preview_cfg).ok()
        };
        if let Some(code) = maybe_code {
            let copied = ui_state.totp_viewer.copied_counter == Some(code.counter);
            section = section
                .child(
                    div()
                        .text_size(ui_rem(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(view.msg(SshKey::EditorTotpLivePreview)),
                )
                .child(render_totp_code_card(
                    "ssh-host-totp-preview",
                    &code,
                    &preview_cfg,
                    copied,
                    view,
                    sink,
                ));
        }
    }

    section.into_any_element()
}

/// Renders the standalone Z5 Live TOTP Code & Countdown sheet (`OverlayId("pawsh.ssh.totp_code")`).
pub fn render_totp_code_modal(
    viewer: &TotpViewerState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let density = view.density();
    let motion: MotionPolicy = view.effective_motion();
    let dismiss_sink = Rc::clone(sink);
    let close_sink = Rc::clone(sink);

    let host_label = if viewer.host_name.is_empty() {
        viewer.host_address.as_str()
    } else {
        viewer.host_name.as_str()
    };

    let mut body = div()
        .id("ssh-totp-modal-body")
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(ui_rem(density.form_field_gap.max(8.0)));

    if viewer.loading {
        body = body.child(
            div()
                .id("ssh-totp-modal-loading")
                .w_full()
                .py(ui_rem(6.0))
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(SshKey::TotpLoading)),
        );
    } else if let Some(ref err) = viewer.error {
        let err_text = match err {
            TotpLoadError::UserCanceled => view.msg(SshKey::TotpVaultCanceled),
            TotpLoadError::Message(msg) => SharedString::from(msg.clone()),
        };
        body = body.child(
            Banner::new("ssh-totp-modal-error", err_text, ct)
                .tone(Tone::Danger)
                .icon(IconName::ShieldAlert)
                .motion(motion),
        );
    } else if let Some(code) = viewer.current_code() {
        let copied = viewer.copied_counter == Some(code.counter);
        body = body.child(render_totp_code_card(
            "ssh-totp-modal-code",
            &code,
            &viewer.config,
            copied,
            view,
            sink,
        ));
    } else {
        body = body.child(
            Banner::new(
                "ssh-totp-modal-missing",
                view.msg(SshKey::TotpMissingSecret),
                ct,
            )
            .tone(Tone::Warning)
            .icon(IconName::ShieldAlert)
            .motion(motion),
        );
    }

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .child(
            Button::new("ssh-totp-modal-close", view.msg(SshKey::TooltipClose), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(move |window, cx| {
                    close_sink(ACTIONS.message(SshUiMessage::CloseTotpViewer), window, cx);
                }),
        );

    let exiting = view
        .active_overlay
        .is_none_or(|id| id.as_str() != crate::OVERLAY_TOTP_CODE);

    let mut modal = Modal::new("ssh-totp-modal-enter", ct)
        .width(420.0)
        .max_width(440.0)
        .max_height(460.0)
        .scrollable(true)
        .icon(IconName::ShieldCheck)
        .title(view.msg(SshKey::TotpModalTitle))
        .subtitle(view.fmt(SshKey::totp_modal_subtitle(host_label)))
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(SshKey::TooltipClose))
        .motion(motion)
        .footer(footer)
        .child(body);

    if !exiting {
        modal = modal.on_dismiss(move |window, cx| {
            dismiss_sink(ACTIONS.message(SshUiMessage::CloseTotpViewer), window, cx);
        });
    }

    let mut wrapper = div().id("ssh-totp-modal-scrim").absolute().inset_0();
    if !exiting {
        wrapper = wrapper
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }
    wrapper
        .child(modal.interactive(!exiting))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_ssh::{InMemoryCredentialStore, SecretString};
    use std::sync::Arc;

    #[tokio::test]
    async fn totp_viewer_loads_from_keychain_generates_code_and_zeroizes_on_clear() {
        let store = Arc::new(InMemoryCredentialStore::new());
        let pid = ProfileId::from_slug("prod-bastion");
        let key = totp_credential_key(&pid);
        store
            .store(&key, &SecretString::new("JBSWY3DPEHPK3PXP"))
            .await
            .unwrap();

        let loaded = load_totp_secret_from_keychain(store.as_ref(), &pid, false)
            .await
            .unwrap()
            .expect("secret bytes");

        let mut viewer = TotpViewerState::default();
        viewer.begin_open(
            pid.clone(),
            "Prod Bastion".into(),
            "ops@bastion.internal".into(),
            TotpConfig {
                enabled: true,
                digits: 6,
                period_secs: 30,
                algorithm: TotpAlgorithm::Sha1,
                issuer: Some("Corp".into()),
                account: Some("ops@corp".into()),
                prompt_regex: None,
            },
        );
        assert!(viewer.loading);
        assert!(viewer.is_open());

        viewer.apply_loaded_secret(&pid, Ok(Some(loaded)));
        assert!(!viewer.loading);
        viewer.fixed_unix_secs = Some(1_234_567_890);
        let code = viewer.current_code().expect("live code");
        assert_eq!(code.expose_code().len(), 6);
        assert_eq!(code.expose_formatted().len(), 7);
        assert_eq!(code.remaining_secs, 30);

        // Debug output must NEVER leak secret bytes
        let dbg = format!("{viewer:?}");
        assert!(!dbg.contains("JBSWY3DPEHPK3PXP"));

        // Clear immediately wipes secret bytes and marks viewer closed
        viewer.clear();
        assert!(!viewer.is_open());
        assert!(viewer.secret_bytes.is_none());
        assert!(viewer.current_code().is_none());
    }

    #[test]
    fn host_editor_otpauth_paste_populates_metadata_and_stores_secret_only_in_keychain() {
        use crate::state::{HostDraftField, SshInputFocus, SshUiMessage};
        use crate::{OVERLAY_HOST_EDITOR, OVERLAY_TOTP_CODE};
        use pawsh_plugin_api::HostAction;
        use pawsh_ssh::{
            CredentialStore, InMemoryCredentialStore, SshPluginEvent, SshTransportControl,
        };

        let store = Arc::new(InMemoryCredentialStore::new());
        let (domain, mut ui) = crate::create_plugin_with_credential_store(
            Arc::clone(&store) as Arc<dyn CredentialStore>
        );
        let shared = Arc::clone(domain.shared_state());

        ui.ui_state_mut_for_test().open_new_host();
        ui.ui_state_mut_for_test().host_draft.name = "mfa-prod".into();
        ui.ui_state_mut_for_test().host_draft.hostname = "10.88.1.5".into();
        ui.ui_state_mut_for_test().host_draft.username = "deploy".into();
        ui.handle_ssh_message_for_test(SshUiMessage::ToggleHostDraftTotpEnabled);
        ui.ui_state_mut_for_test().focused_input =
            Some(SshInputFocus::HostDraft(HostDraftField::TotpSecret));

        let uri = "otpauth://totp/CorpSSH:deploy@prod?secret=JBSWY3DPEHPK3PXP&issuer=CorpSSH&algorithm=SHA256&digits=8&period=60";
        assert!(
            ui.ui_state_mut_for_test()
                .handle_paste(uri, Some(OVERLAY_HOST_EDITOR), true,)
        );
        {
            let draft = &ui.ui_state().host_draft;
            assert!(draft.totp_enabled);
            assert_eq!(draft.totp_digits, 8);
            assert_eq!(draft.totp_period_secs, "60");
            assert_eq!(draft.totp_algorithm, TotpAlgorithm::Sha256);
            assert_eq!(draft.totp_issuer.as_deref(), Some("CorpSSH"));
            assert_eq!(draft.totp_secret_input, "JBSWY3DPEHPK3PXP");
        }

        let actions = ui.handle_ssh_message_for_test(SshUiMessage::SubmitHostEditor);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        // Secret cleared from draft and NEVER serialized into config.toml!
        assert_eq!(ui.ui_state().host_draft.totp_secret_input, "");
        let cfg_toml = toml::to_string(&shared.read().to_config()).unwrap();
        assert!(!cfg_toml.contains("JBSWY3DPEHPK3PXP"));
        assert!(cfg_toml.contains("digits = 8"));

        let saved = Arc::clone(&shared.read().saved_profiles[0]);
        assert!(
            saved
                .totp
                .as_ref()
                .is_some_and(|t| t.enabled && t.digits == 8)
        );
        assert!(ui.has_pending_totp_store_for_test(&saved.id));

        // Opening TOTP viewer opens OVERLAY_TOTP_CODE; closing wipes loaded secret.
        let open_actions =
            ui.handle_ssh_message_for_test(SshUiMessage::OpenTotpViewer(Arc::clone(&saved)));
        assert!(open_actions.iter().any(|a| matches!(
            a,
            HostAction::OpenOverlay(id) if id.as_str() == OVERLAY_TOTP_CODE
        )));
        assert!(ui.ui_state().totp_viewer.is_open());

        let close_actions = ui.handle_ssh_message_for_test(SshUiMessage::CloseTotpViewer);
        assert!(
            close_actions
                .iter()
                .any(|a| matches!(a, HostAction::CloseOverlay))
        );
        assert!(!ui.ui_state().totp_viewer.is_open());
        assert!(shared.read().totp_loaded_secret.read().is_none());

        // Dismissing FIDO2 hardware touch sends CancelHardwareTouch control to transport!
        let sid = pawsh_core::SessionId::new();
        ui.process_host_event_for_test(&pawsh_plugin_api::HostEvent::SessionTransportEvent(
            SshPluginEvent::HardwareKeyTouchRequired {
                session_id: sid,
                host: "mfa-prod".into(),
                key_type: "sk-ssh-ed25519@openssh.com".into(),
                application: "ssh:".into(),
                fingerprint: "SHA256:test".into(),
            }
            .into_plugin_event(sid),
        ));
        let cancel_actions = ui.handle_ssh_message_for_test(SshUiMessage::DismissHardwareTouch);
        assert!(cancel_actions.iter().any(|a| matches!(
            a,
            HostAction::SendTransportControl { session_id, control }
                if *session_id == sid
                    && SshTransportControl::from_transport_control(control)
                        == Some(SshTransportControl::CancelHardwareTouch)
        )));
    }

    #[tokio::test]
    async fn stale_totp_viewer_load_is_discarded_after_close_host_switch_and_deactivate() {
        use crate::state::SshUiMessage;
        use pawsh_ssh::{CredentialStore, InMemoryCredentialStore, SecretString, SshProfile};
        use std::sync::atomic::Ordering;

        let store = Arc::new(InMemoryCredentialStore::new());
        let (domain, mut ui) = crate::create_plugin_with_credential_store(
            Arc::clone(&store) as Arc<dyn CredentialStore>
        );
        let shared = Arc::clone(domain.shared_state());
        shared.write().active = true;

        let mut host_a = SshProfile::new("host-a", "10.0.0.1", "alice");
        host_a.totp = Some(TotpConfig {
            enabled: true,
            ..TotpConfig::default()
        });
        let mut host_b = SshProfile::new("host-b", "10.0.0.2", "bob");
        host_b.totp = Some(TotpConfig {
            enabled: true,
            ..TotpConfig::default()
        });
        store
            .store(
                &totp_credential_key(&host_a.id),
                &SecretString::new("JBSWY3DPEHPK3PXP"),
            )
            .await
            .unwrap();
        store
            .store(
                &totp_credential_key(&host_b.id),
                &SecretString::new("GEZDGNBVGY3TQOJQ"),
            )
            .await
            .unwrap();

        let host_a = Arc::new(host_a);
        let host_b = Arc::new(host_b);

        // 1. Open Host A, capture generation, then close before async keychain load finishes.
        ui.handle_ssh_message_for_test(SshUiMessage::OpenTotpViewer(Arc::clone(&host_a)));
        let gen_a = shared.read().totp_viewer_generation.load(Ordering::Acquire);
        assert!(shared.read().totp_viewer_open.load(Ordering::Acquire));

        ui.handle_ssh_message_for_test(SshUiMessage::CloseTotpViewer);
        assert!(!shared.read().totp_viewer_open.load(Ordering::Acquire));

        crate::ui_plugin::execute_totp_load_for_test(
            &shared,
            &(Arc::clone(&store) as Arc<dyn CredentialStore>),
            host_a.id.clone(),
            gen_a,
        )
        .await;
        assert!(
            shared.read().totp_loaded_secret.read().is_none(),
            "stale TOTP load completing after CloseTotpViewer must not retain secret bytes"
        );

        // 2. Open Host A then immediately switch to Host B: Host A's slow completion is discarded.
        ui.handle_ssh_message_for_test(SshUiMessage::OpenTotpViewer(Arc::clone(&host_a)));
        let gen_a2 = shared.read().totp_viewer_generation.load(Ordering::Acquire);
        ui.handle_ssh_message_for_test(SshUiMessage::OpenTotpViewer(Arc::clone(&host_b)));
        let gen_b = shared.read().totp_viewer_generation.load(Ordering::Acquire);
        assert!(gen_b > gen_a2);

        crate::ui_plugin::execute_totp_load_for_test(
            &shared,
            &(Arc::clone(&store) as Arc<dyn CredentialStore>),
            host_a.id.clone(),
            gen_a2,
        )
        .await;
        assert!(
            shared.read().totp_loaded_secret.read().is_none(),
            "superseded Host A load must not overwrite Host B viewer slot"
        );

        // Current generation for Host B populates cleanly.
        crate::ui_plugin::execute_totp_load_for_test(
            &shared,
            &(Arc::clone(&store) as Arc<dyn CredentialStore>),
            host_b.id.clone(),
            gen_b,
        )
        .await;
        assert!(
            shared
                .read()
                .totp_loaded_secret
                .read()
                .as_ref()
                .is_some_and(|(g, pid, res)| *g == gen_b && pid == &host_b.id && res.is_ok())
        );

        // 3. Hot-disable deactivates plugin and clears/blocks any late in-flight load.
        shared.write().active = false;
        ui.invalidate_totp_viewer_for_test();
        assert!(shared.read().totp_loaded_secret.read().is_none());
        crate::ui_plugin::execute_totp_load_for_test(
            &shared,
            &(Arc::clone(&store) as Arc<dyn CredentialStore>),
            host_b.id.clone(),
            gen_b,
        )
        .await;
        assert!(
            shared.read().totp_loaded_secret.read().is_none(),
            "late TOTP load after plugin hot-disable must be discarded"
        );
    }
}
