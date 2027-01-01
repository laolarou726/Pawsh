//! One-click Quick DB Port Templates (`PostgreSQL`, `MySQL`, `Redis`, `MongoDB`) and Custom
//! generic port forward via SSH host (`SshJumpTunnelProvider`) for `pawsh.ssh_tunnels`.

use crate::i18n::{SshTunnelsCmdKey, SshTunnelsKey};
use crate::state::TunnelsSharedState;
use crate::{PLUGIN_ID, TunnelsUiMsg};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_core::Locale;
use pawsh_plugin_api::{
    EphemeralTunnelHandle, PluginActions, SshJumpHostSummary, SshJumpTunnelError,
};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, Card, Chip, Divider, SectionHeader, StatusDot, TextInput, Toast,
    Tone,
};
use pawsh_ui::motion::MotionPolicy;
use pawsh_ui::{
    ControlSize, HostActionSink, ICON_SM, IconName, ResolvedTheme, TextEditOutcome, TextEditState,
    WorkspaceRenderView, labeled_input, render_icon, ui_rem,
};
use std::rc::Rc;
use std::sync::Arc;
use tokio::sync::Notify;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

pub const CMD_QUICK_POSTGRES: &str = "pawsh.ssh_tunnels.quick_postgres";
pub const CMD_QUICK_MYSQL: &str = "pawsh.ssh_tunnels.quick_mysql";
pub const CMD_QUICK_REDIS: &str = "pawsh.ssh_tunnels.quick_redis";
pub const CMD_QUICK_MONGODB: &str = "pawsh.ssh_tunnels.quick_mongodb";
pub const CMD_QUICK_CUSTOM: &str = "pawsh.ssh_tunnels.quick_custom";

#[inline]
const fn mono_font() -> &'static str {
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

/// Built-in Quick DB and generic port-forward templates over a selected SSH host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuickPortTemplateKind {
    Postgres,
    MySql,
    Redis,
    MongoDb,
    Custom,
}

impl QuickPortTemplateKind {
    /// The 4 built-in database quick templates.
    pub const DB_TEMPLATES: [Self; 4] = [Self::Postgres, Self::MySql, Self::Redis, Self::MongoDb];

    /// All 5 quick forward templates (4 DBs + Custom generic port).
    pub const ALL: [Self; 5] = [
        Self::Postgres,
        Self::MySql,
        Self::Redis,
        Self::MongoDb,
        Self::Custom,
    ];

    #[inline]
    pub const fn default_remote_host(self) -> &'static str {
        let _ = self;
        "127.0.0.1"
    }

    #[inline]
    pub const fn default_remote_port(self) -> u16 {
        match self {
            Self::Postgres => 5432,
            Self::MySql => 3306,
            Self::Redis => 6379,
            Self::MongoDb => 27017,
            Self::Custom => 8080,
        }
    }

    #[inline]
    pub const fn purpose_tag(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::MySql => "mysql",
            Self::Redis => "redis",
            Self::MongoDb => "mongodb",
            Self::Custom => "custom",
        }
    }

    #[inline]
    pub const fn key(self) -> SshTunnelsKey {
        match self {
            Self::Postgres => SshTunnelsKey::QuickTemplatePostgres,
            Self::MySql => SshTunnelsKey::QuickTemplateMysql,
            Self::Redis => SshTunnelsKey::QuickTemplateRedis,
            Self::MongoDb => SshTunnelsKey::QuickTemplateMongodb,
            Self::Custom => SshTunnelsKey::QuickTemplateCustom,
        }
    }

    #[inline]
    pub const fn command_id(self) -> &'static str {
        match self {
            Self::Postgres => CMD_QUICK_POSTGRES,
            Self::MySql => CMD_QUICK_MYSQL,
            Self::Redis => CMD_QUICK_REDIS,
            Self::MongoDb => CMD_QUICK_MONGODB,
            Self::Custom => CMD_QUICK_CUSTOM,
        }
    }

    #[inline]
    pub const fn cmd_title_key(self) -> SshTunnelsCmdKey {
        match self {
            Self::Postgres => SshTunnelsCmdKey::QuickPostgresTitle,
            Self::MySql => SshTunnelsCmdKey::QuickMysqlTitle,
            Self::Redis => SshTunnelsCmdKey::QuickRedisTitle,
            Self::MongoDb => SshTunnelsCmdKey::QuickMongodbTitle,
            Self::Custom => SshTunnelsCmdKey::QuickCustomTitle,
        }
    }

    #[inline]
    pub const fn cmd_desc_key(self) -> SshTunnelsCmdKey {
        match self {
            Self::Postgres => SshTunnelsCmdKey::QuickPostgresDesc,
            Self::MySql => SshTunnelsCmdKey::QuickMysqlDesc,
            Self::Redis => SshTunnelsCmdKey::QuickRedisDesc,
            Self::MongoDb => SshTunnelsCmdKey::QuickMongodbDesc,
            Self::Custom => SshTunnelsCmdKey::QuickCustomDesc,
        }
    }

    /// Formats the ready-to-use loopback endpoint copied to the clipboard (`127.0.0.1:<port>`).
    #[inline]
    pub fn format_clipboard_endpoint(local_port: u16) -> String {
        format!("127.0.0.1:{local_port}")
    }

    /// Formats a protocol-flavored connection URI hint for display/tooltips.
    #[inline]
    pub fn format_connection_uri(self, local_port: u16) -> String {
        match self {
            Self::Postgres => format!("postgres://127.0.0.1:{local_port}"),
            Self::MySql => format!("mysql://127.0.0.1:{local_port}"),
            Self::Redis => format!("redis://127.0.0.1:{local_port}"),
            Self::MongoDb => format!("mongodb://127.0.0.1:{local_port}"),
            Self::Custom => format!("127.0.0.1:{local_port}"),
        }
    }
}

/// Focusable text fields inside the Quick Forward target customization strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuickForwardField {
    RemoteHost,
    RemotePort,
}

/// Editable UI state for the Quick Forward via SSH Host card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickForwardDraft {
    pub selected_ssh_host_id: Option<String>,
    pub remote_host: TextEditState,
    pub remote_port: TextEditState,
    pub custom_expanded: bool,
    pub focused_field: Option<QuickForwardField>,
}

impl Default for QuickForwardDraft {
    fn default() -> Self {
        Self {
            selected_ssh_host_id: None,
            remote_host: TextEditState::new("127.0.0.1"),
            remote_port: TextEditState::new("8080"),
            custom_expanded: false,
            focused_field: None,
        }
    }
}

impl QuickForwardDraft {
    pub fn field_edit(&self, field: QuickForwardField) -> &TextEditState {
        match field {
            QuickForwardField::RemoteHost => &self.remote_host,
            QuickForwardField::RemotePort => &self.remote_port,
        }
    }

    pub fn field_edit_mut(&mut self, field: QuickForwardField) -> &mut TextEditState {
        match field {
            QuickForwardField::RemoteHost => &mut self.remote_host,
            QuickForwardField::RemotePort => &mut self.remote_port,
        }
    }

    pub fn set_field_selection(
        &mut self,
        field: QuickForwardField,
        anchor: Option<usize>,
        cursor: usize,
    ) {
        self.focused_field = Some(field);
        self.field_edit_mut(field).set_selection(anchor, cursor);
    }

    pub fn insert_text(&mut self, text: &str) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let is_port = matches!(field, QuickForwardField::RemotePort);
        let edit = self.field_edit_mut(field);
        let sel_len = edit.selection_range().map_or(0, |r| r.len());
        let base_len = edit.len().saturating_sub(sel_len);
        let filtered: String = if is_port {
            let take = 5usize.saturating_sub(base_len);
            text.chars()
                .filter(char::is_ascii_digit)
                .take(take)
                .collect()
        } else {
            if base_len >= 256 {
                return false;
            }
            text.chars()
                .filter(|c| !c.is_whitespace() && !c.is_control())
                .collect()
        };
        if filtered.is_empty() {
            return false;
        }
        edit.insert_str(&filtered)
    }

    pub fn handle_keystroke(
        &mut self,
        keystroke: &gpui_kit::Keystroke,
        cx: &mut gpui_kit::App,
    ) -> TextEditOutcome {
        let Some(field) = self.focused_field else {
            return TextEditOutcome::Ignored;
        };
        let is_port = matches!(field, QuickForwardField::RemotePort);
        let edit = self.field_edit_mut(field);
        if is_port {
            edit.handle_keystroke_with_filter(keystroke, cx, false, |c| c.is_ascii_digit())
        } else {
            edit.handle_keystroke(keystroke, cx, false)
        }
    }

    pub fn copy_focused_selection(&self) -> Option<String> {
        let field = self.focused_field?;
        Some(self.field_edit(field).copy_text(false).unwrap_or_default())
    }

    pub fn backspace(&mut self) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        self.field_edit_mut(field).backspace()
    }

    pub fn clear_focused(&mut self) -> bool {
        let Some(field) = self.focused_field else {
            return false;
        };
        let edit = self.field_edit_mut(field);
        if edit.is_empty() {
            return false;
        }
        edit.clear();
        true
    }

    /// Resolves effective `(remote_host, remote_port)` for `kind`.
    ///
    /// For DB templates, honors a customized remote host while always using that database's
    /// canonical port (`5432`, `3306`, `6379`, `27017`). The custom port input is reserved for
    /// [`QuickPortTemplateKind::Custom`].
    pub fn resolve_target(
        &self,
        kind: QuickPortTemplateKind,
    ) -> Result<(String, u16), SshTunnelsKey> {
        let host = {
            let trimmed = self.remote_host.text().trim();
            if trimmed.is_empty() {
                kind.default_remote_host().to_string()
            } else if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(SshTunnelsKey::QuickErrInvalidTarget);
            } else {
                trimmed.to_string()
            }
        };

        let port = match kind {
            QuickPortTemplateKind::Custom => self
                .remote_port
                .text()
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|&p| p > 0)
                .ok_or(SshTunnelsKey::QuickErrInvalidTarget)?,
            db_kind => db_kind.default_remote_port(),
        };

        Ok((host, port))
    }
}

/// Formats an [`SshJumpTunnelError`] using bilingual `en` + `zh-CN` copy for quick-forward toasts.
pub fn localize_jump_tunnel_error(err: &SshJumpTunnelError, locale: Locale) -> String {
    match err {
        SshJumpTunnelError::ServiceUnavailable => SshTunnelsKey::QuickErrSshDisabled
            .resolve(locale)
            .to_string(),
        SshJumpTunnelError::HostNotFound(id) => {
            SshTunnelsKey::quick_err_host_not_found(id).format_static(locale)
        }
        SshJumpTunnelError::InvalidTarget(detail) => {
            SshTunnelsKey::quick_err_invalid_target_detail(detail).format_static(locale)
        }
        SshJumpTunnelError::TimedOut(dur) => {
            SshTunnelsKey::quick_err_timed_out(dur.as_secs().max(1)).format_static(locale)
        }
        SshJumpTunnelError::Cancelled => {
            SshTunnelsKey::QuickErrCancelled.resolve(locale).to_string()
        }
        SshJumpTunnelError::ConnectionFailed(detail) => {
            SshTunnelsKey::quick_err_connection_failed(detail).format_static(locale)
        }
    }
}

/// Owned runtime entry for an active or starting ephemeral quick tunnel.
pub(crate) struct QuickTunnelEntry {
    pub id: String,
    pub kind: QuickPortTemplateKind,
    pub ssh_host_id: String,
    pub ssh_host_label: String,
    pub remote_host: String,
    pub remote_port: u16,
    pub local_port: Option<u16>,
    pub starting: bool,
    pub reused_live_session: bool,
    pub cancel: Arc<Notify>,
    pub handle: Option<EphemeralTunnelHandle>,
}

impl Drop for QuickTunnelEntry {
    fn drop(&mut self) {
        // `notify_one()` stores a permit even if the spawned `open_tunnel` task has not polled
        // `cancel.notified()` yet, preventing missed early cancellations.
        self.cancel.notify_one();
    }
}

impl QuickTunnelEntry {
    pub fn snapshot(&self) -> QuickTunnelSnapshot {
        QuickTunnelSnapshot {
            id: self.id.clone(),
            kind: self.kind,
            ssh_host_id: self.ssh_host_id.clone(),
            ssh_host_label: self.ssh_host_label.clone(),
            remote_host: self.remote_host.clone(),
            remote_port: self.remote_port,
            local_port: self.local_port,
            starting: self.starting,
            reused_live_session: self.reused_live_session,
        }
    }

    pub fn is_alive(&self) -> bool {
        self.starting
            || self
                .handle
                .as_ref()
                .is_some_and(EphemeralTunnelHandle::is_alive)
    }
}

/// Read-only snapshot of an active/starting ephemeral quick tunnel for UI rendering and tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickTunnelSnapshot {
    pub id: String,
    pub kind: QuickPortTemplateKind,
    pub ssh_host_id: String,
    pub ssh_host_label: String,
    pub remote_host: String,
    pub remote_port: u16,
    pub local_port: Option<u16>,
    pub starting: bool,
    pub reused_live_session: bool,
}

impl QuickTunnelSnapshot {
    pub fn local_endpoint(&self) -> Option<String> {
        self.local_port
            .map(QuickPortTemplateKind::format_clipboard_endpoint)
    }

    pub fn endpoint_diagram(&self) -> String {
        match self.local_port {
            Some(port) => format!(
                "127.0.0.1:{port} → {}:{}",
                self.remote_host, self.remote_port
            ),
            None => format!(
                "127.0.0.1:<auto> → {}:{}",
                self.remote_host, self.remote_port
            ),
        }
    }
}

/// Bilingual confirmation / error toast shown when quick DB tunnels start, copy, or fail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickTunnelToast {
    pub title: String,
    pub message: String,
    pub copy_endpoint: Option<String>,
    pub is_error: bool,
}

fn dispatch_msg(
    sink: &HostActionSink,
    msg: TunnelsUiMsg,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the "Quick Forward via SSH Host" card (SSH host picker + 4 DB templates + Custom +
/// active quick-forward rows + confirmation toast).
pub fn render_quick_templates_section(
    draft: &QuickForwardDraft,
    shared: &TunnelsSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let ssh_available = shared.is_ssh_jump_available();
    let hosts: Vec<SshJumpHostSummary> = shared.jump_hosts();
    let effective_host_id: Option<&str> = draft
        .selected_ssh_host_id
        .as_deref()
        .filter(|id| hosts.iter().any(|h| h.id == *id))
        .or_else(|| hosts.first().map(|h| h.id.as_str()));

    let active_quick = shared.quick_tunnels_snapshot();

    let mut card_body = div().w_full().flex().flex_col().gap(px(10.0)).child(
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(200.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(SectionHeader::new(
                        view.msg(SshTunnelsKey::QuickSectionTitle),
                        ct,
                    ))
                    .child(
                        div()
                            .text_size(ui_rem(11.0))
                            .text_color(theme.text_muted)
                            .child(view.msg(SshTunnelsKey::QuickSectionSubtitle)),
                    ),
            )
            .child(
                Button::new(
                    "ssh-tunnels-quick-customize-btn",
                    view.msg(SshTunnelsKey::QuickCustomizeTarget),
                    ct,
                )
                .variant(if draft.custom_expanded {
                    ButtonVariant::Subtle
                } else {
                    ButtonVariant::Ghost
                })
                .size(ControlSize::Xs)
                .icon(IconName::Sliders)
                .motion(motion)
                .on_click(dispatch_msg(sink, TunnelsUiMsg::QuickToggleCustom)),
            ),
    );

    if !ssh_available {
        card_body = card_body.child(
            div()
                .id("ssh-tunnels-quick-ssh-disabled")
                .w_full()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(SshTunnelsKey::QuickSshDisabled)),
        );
    } else if hosts.is_empty() {
        card_body = card_body.child(
            div()
                .id("ssh-tunnels-quick-no-hosts")
                .w_full()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(SshTunnelsKey::QuickNoHosts)),
        );
    } else {
        // 1. Via SSH Host selector chips
        let mut host_chips = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
        for (idx, host) in hosts.iter().enumerate() {
            let selected = effective_host_id == Some(host.id.as_str());
            let base = format!("{} ({})", host.name, host.display_address());
            let label = match (host.has_live_session, host.jump_host.as_deref()) {
                (true, Some(jump)) => {
                    format!(
                        "● {base} · {}",
                        view.fmt(SshTunnelsKey::quick_via_host(jump))
                    )
                }
                (true, None) => format!("● {base}"),
                (false, Some(jump)) => {
                    format!("{base} · {}", view.fmt(SshTunnelsKey::quick_via_host(jump)))
                }
                (false, None) => base,
            };
            host_chips = host_chips.child(
                Chip::new(("ssh-tunnels-quick-host", idx), label.clone(), ct)
                    .size(ControlSize::Xs)
                    .active(selected)
                    .bordered(true)
                    .max_width(340.0)
                    .tooltip(label)
                    .motion(motion)
                    .on_click(dispatch_msg(
                        sink,
                        TunnelsUiMsg::QuickSelectHost(host.id.clone()),
                    )),
            );
        }

        card_body = card_body.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(view.msg(SshTunnelsKey::QuickViaSshHost)),
                )
                .child(host_chips),
        );

        // 2. One-click Quick DB Template buttons + Custom button
        let mut template_row = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(7.0));
        for (idx, &kind) in QuickPortTemplateKind::DB_TEMPLATES.iter().enumerate() {
            let label = format!("{} :{}", view.msg(kind.key()), kind.default_remote_port());
            template_row = template_row.child(
                Button::new(("ssh-tunnels-quick-tpl", idx), label, ct)
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Zap)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, TunnelsUiMsg::QuickLaunchTemplate(kind))),
            );
        }
        template_row = template_row.child(
            Button::new(
                "ssh-tunnels-quick-tpl-custom",
                view.msg(SshTunnelsKey::QuickTemplateCustom),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::Plug)
            .motion(motion)
            .on_click(dispatch_msg(sink, TunnelsUiMsg::QuickOpenCustom)),
        );
        card_body = card_body.child(template_row);

        // 3. Optional editable Remote Host + Remote Port strip
        if draft.custom_expanded {
            card_body =
                card_body.child(render_custom_target_strip(draft, theme, motion, view, sink));
        }
    }

    // 4. Active Quick Forwards list
    if !active_quick.is_empty() {
        let mut active_list = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(Divider::horizontal(ct))
            .child(SectionHeader::new(
                view.msg(SshTunnelsKey::QuickActiveHeading),
                ct,
            ));

        for (idx, item) in active_quick.iter().enumerate() {
            active_list = active_list.child(render_active_quick_row(
                idx, item, theme, motion, view, sink,
            ));
        }
        card_body = card_body.child(active_list);
    }

    let mut root = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(Card::new(ct).padding(14.0).motion(motion).child(card_body));

    // 5. Bilingual confirmation / error Toast
    if let Some(toast_data) = shared.quick_toast() {
        let mut toast = Toast::new("ssh-tunnels-quick-toast", toast_data.message.clone(), ct)
            .title(toast_data.title.clone())
            .tone(if toast_data.is_error {
                Tone::Danger
            } else {
                Tone::Success
            })
            .icon(if toast_data.is_error {
                IconName::AlertCircle
            } else {
                IconName::Check
            })
            .full_width(true)
            .close_icon(IconName::Close)
            .dismiss_tooltip(view.msg(SshTunnelsKey::TooltipClose))
            .motion(motion)
            .on_dismiss(dispatch_msg(sink, TunnelsUiMsg::QuickDismissToast));

        if let Some(endpoint) = toast_data.copy_endpoint {
            toast = toast.action(
                view.msg(SshTunnelsKey::QuickCopyEndpoint),
                dispatch_msg(sink, TunnelsUiMsg::QuickCopyEndpoint(endpoint)),
            );
        }
        root = root.child(toast);
    }

    root.into_any_element()
}

fn render_custom_target_strip(
    draft: &QuickForwardDraft,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let host_sel_sink = Rc::clone(sink);
    let port_sel_sink = Rc::clone(sink);

    div()
        .w_full()
        .p(px(10.0))
        .rounded(px(ct.radius_sm))
        .bg(theme.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_wrap()
        .items_end()
        .gap(px(10.0))
        .child(
            div().flex_1().min_w(ui_rem(160.0)).child(labeled_input(
                view.msg(SshTunnelsKey::QuickRemoteHost),
                TextInput::from_state("ssh-tunnels-quick-remote-host", &draft.remote_host, ct)
                    .placeholder("127.0.0.1")
                    .focused(draft.focused_field == Some(QuickForwardField::RemoteHost))
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_focus(dispatch_msg(
                        sink,
                        TunnelsUiMsg::QuickFocusField(QuickForwardField::RemoteHost),
                    ))
                    .on_selection_change(move |anchor, cursor, w, cx| {
                        host_sel_sink(
                            ACTIONS.message(TunnelsUiMsg::QuickSetSelection {
                                field: QuickForwardField::RemoteHost,
                                anchor,
                                cursor,
                            }),
                            w,
                            cx,
                        );
                    }),
                ct,
            )),
        )
        .child(
            div().w(ui_rem(128.0)).flex_shrink_0().child(labeled_input(
                view.msg(SshTunnelsKey::QuickRemotePort),
                TextInput::from_state("ssh-tunnels-quick-remote-port", &draft.remote_port, ct)
                    .placeholder("8080")
                    .focused(draft.focused_field == Some(QuickForwardField::RemotePort))
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_focus(dispatch_msg(
                        sink,
                        TunnelsUiMsg::QuickFocusField(QuickForwardField::RemotePort),
                    ))
                    .on_selection_change(move |anchor, cursor, w, cx| {
                        port_sel_sink(
                            ACTIONS.message(TunnelsUiMsg::QuickSetSelection {
                                field: QuickForwardField::RemotePort,
                                anchor,
                                cursor,
                            }),
                            w,
                            cx,
                        );
                    }),
                ct,
            )),
        )
        .child(
            Button::new(
                "ssh-tunnels-quick-launch-custom",
                view.msg(SshTunnelsKey::QuickLaunchCustom),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Sm)
            .icon(IconName::Play)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                TunnelsUiMsg::QuickLaunchTemplate(QuickPortTemplateKind::Custom),
            )),
        )
        .into_any_element()
}

fn render_active_quick_row(
    idx: usize,
    item: &QuickTunnelSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let status_dot_color = if item.starting {
        theme.accent
    } else {
        theme.success
    };
    let status_text = match item.local_port {
        Some(port) => view.fmt(SshTunnelsKey::status_active_port(port)),
        None => view.msg(SshTunnelsKey::StatusStarting),
    };

    let mut actions = div().flex_shrink_0().flex().items_center().gap(px(6.0));

    if let Some(endpoint) = item.local_endpoint() {
        actions = actions.child(
            Button::new(
                ("ssh-tunnels-quick-copy", idx),
                view.msg(SshTunnelsKey::QuickCopyEndpoint),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::Copy)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                TunnelsUiMsg::QuickCopyEndpoint(endpoint),
            )),
        );
    }

    actions = actions.child(
        Button::new(
            ("ssh-tunnels-quick-stop", idx),
            view.msg(SshTunnelsKey::QuickStop),
            ct,
        )
        .variant(ButtonVariant::DangerOutline)
        .size(ControlSize::Xs)
        .icon(IconName::Square)
        .motion(motion)
        .on_click(dispatch_msg(
            sink,
            TunnelsUiMsg::QuickStopTunnel(item.id.clone()),
        )),
    );

    let via_label = view.fmt(SshTunnelsKey::quick_via_host(item.ssh_host_label.as_str()));
    let diagram = item.endpoint_diagram();

    div()
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(ct.radius_sm))
        .bg(theme.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(200.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(7.0))
                .child(
                    StatusDot::new(status_dot_color)
                        .size(6.0)
                        .pulsing(("ssh-quick-dot", idx), item.starting)
                        .motion(motion),
                )
                .child(
                    div()
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(status_dot_color)
                        .child(status_text),
                )
                .child(
                    Badge::new(view.msg(item.kind.key()), ct)
                        .tone(Tone::Accent)
                        .size(ControlSize::Xs),
                )
                .child(
                    div()
                        .min_w_0()
                        .font_family(mono_font())
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .truncate()
                        .child(diagram),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .child(render_icon(IconName::Server, ICON_SM, theme.text_muted))
                        .child(via_label),
                ),
        )
        .child(actions)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SshTunnelsPlugin, SshTunnelsUiPlugin};
    use pawsh_core::PluginId;
    use pawsh_plugin_api::{
        CommandId, EphemeralTunnelCloser, EphemeralTunnelHandle, EphemeralTunnelRequest,
        HostAction, PluginHost, PluginsConfig, ServiceRegistry, SshJumpTunnelError,
        SshJumpTunnelProvider,
    };
    use std::future::Future;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};
    use std::pin::Pin;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;

    /// Waits for `predicate` to yield `Some`, waking immediately on `shared.ui_notify()`
    /// (with a short fallback poll interval for non-revision signals) up to `timeout`.
    async fn wait_for_shared<T>(
        shared: &TunnelsSharedState,
        timeout: Duration,
        mut predicate: impl FnMut() -> Option<T>,
    ) -> Option<T> {
        let deadline = tokio::time::Instant::now() + timeout;
        let notify = shared.ui_notify();
        loop {
            let notified = notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(value) = predicate() {
                return Some(value);
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                return None;
            }
            let remaining = (deadline - now).min(Duration::from_millis(10));
            let _ = tokio::time::timeout(remaining, notified).await;
        }
    }

    struct StubCloser {
        alive: AtomicBool,
        closes: AtomicUsize,
    }

    impl StubCloser {
        fn new() -> Self {
            Self {
                alive: AtomicBool::new(true),
                closes: AtomicUsize::new(0),
            }
        }
    }

    impl EphemeralTunnelCloser for StubCloser {
        fn close(&self) {
            self.alive.store(false, Ordering::Release);
            self.closes.fetch_add(1, Ordering::AcqRel);
        }

        fn is_alive(&self) -> bool {
            self.alive.load(Ordering::Acquire)
        }
    }

    struct StubJumpProvider {
        available: AtomicBool,
        next_port: AtomicU16,
        opened: parking_lot::Mutex<Vec<(EphemeralTunnelRequest, Arc<StubCloser>)>>,
    }

    impl StubJumpProvider {
        fn new(start_port: u16) -> Self {
            Self {
                available: AtomicBool::new(true),
                next_port: AtomicU16::new(start_port),
                opened: parking_lot::Mutex::new(Vec::new()),
            }
        }
    }

    impl SshJumpTunnelProvider for StubJumpProvider {
        fn is_available(&self) -> bool {
            self.available.load(Ordering::Acquire)
        }

        fn list_hosts(&self) -> Vec<SshJumpHostSummary> {
            if !self.is_available() {
                return Vec::new();
            }
            vec![SshJumpHostSummary {
                id: "db-bastion".to_string(),
                name: "DB Bastion".to_string(),
                host: "bastion.prod".to_string(),
                port: 22,
                username: "ops".to_string(),
                jump_host: Some("edge-jump".to_string()),
                has_live_session: true,
            }]
        }

        fn open_tunnel<'a>(
            &'a self,
            req: EphemeralTunnelRequest,
            _cancel: Option<Arc<Notify>>,
        ) -> Pin<
            Box<dyn Future<Output = Result<EphemeralTunnelHandle, SshJumpTunnelError>> + Send + 'a>,
        > {
            Box::pin(async move {
                if !self.is_available() {
                    return Err(SshJumpTunnelError::ServiceUnavailable);
                }
                let port = self.next_port.fetch_add(1, Ordering::AcqRel);
                let closer = Arc::new(StubCloser::new());
                self.opened.lock().push((req.clone(), Arc::clone(&closer)));
                let closer_dyn: Arc<dyn EphemeralTunnelCloser> =
                    closer as Arc<dyn EphemeralTunnelCloser>;
                Ok(EphemeralTunnelHandle::new(
                    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
                    format!("qt-{port}"),
                    &req,
                    "DB Bastion",
                    true,
                    closer_dyn,
                ))
            })
        }
    }

    #[test]
    fn quick_db_templates_define_expected_ports_and_clipboard_formatting() {
        let cases = [
            (
                QuickPortTemplateKind::Postgres,
                5432,
                "postgres://127.0.0.1:45001",
            ),
            (
                QuickPortTemplateKind::MySql,
                3306,
                "mysql://127.0.0.1:45001",
            ),
            (
                QuickPortTemplateKind::Redis,
                6379,
                "redis://127.0.0.1:45001",
            ),
            (
                QuickPortTemplateKind::MongoDb,
                27017,
                "mongodb://127.0.0.1:45001",
            ),
        ];
        for (kind, expected_port, expected_uri) in cases {
            assert_eq!(kind.default_remote_host(), "127.0.0.1");
            assert_eq!(kind.default_remote_port(), expected_port);
            assert_eq!(
                QuickPortTemplateKind::format_clipboard_endpoint(45001),
                "127.0.0.1:45001"
            );
            assert_eq!(kind.format_connection_uri(45001), expected_uri);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn all_four_db_templates_launch_copy_endpoint_and_tear_down_on_stop() {
        let provider = Arc::new(StubJumpProvider::new(46000));
        let services = ServiceRegistry::new();
        let svc: Arc<dyn SshJumpTunnelProvider> =
            Arc::clone(&provider) as Arc<dyn SshJumpTunnelProvider>;
        services.register(PluginId::from("pawsh.ssh"), Arc::new(svc));

        let shared = Arc::new(TunnelsSharedState::new());
        shared.set_runtime_handle(tokio::runtime::Handle::current());
        shared.sync_services(&services);

        let mut ui = SshTunnelsUiPlugin::with_shared(Arc::clone(&shared));

        for (idx, kind) in QuickPortTemplateKind::DB_TEMPLATES.into_iter().enumerate() {
            let expected_local_port = 46000 + u16::try_from(idx).unwrap_or(0);
            let _ = ui.apply_message(TunnelsUiMsg::QuickLaunchTemplate(kind));

            // Wait for the spawned quick-launch task to publish the clipboard endpoint.
            // Because `launch_quick_template_async` commits active tunnel state, aggregate stats,
            // and the confirmation toast BEFORE `pending_clipboard`, all three must already be
            // visible immediately once `take_pending_clipboard()` returns `Some`.
            let copied = wait_for_shared(&shared, Duration::from_secs(5), || {
                shared.take_pending_clipboard()
            })
            .await;
            let expected_endpoint = format!("127.0.0.1:{expected_local_port}");
            assert_eq!(copied.as_deref(), Some(expected_endpoint.as_str()));

            let toast = shared.quick_toast().expect("confirmation toast set");
            assert!(!toast.is_error);
            assert_eq!(
                toast.copy_endpoint.as_deref(),
                Some(expected_endpoint.as_str())
            );
            assert!(toast.message.contains(&expected_endpoint));
            assert_eq!(shared.aggregate_stats().active_count, idx + 1);
        }

        // Verify all 4 DB ports were requested and active.
        let snaps = shared.quick_tunnels_snapshot();
        assert_eq!(snaps.len(), 4);
        assert_eq!(shared.aggregate_stats().active_count, 4);

        let opened_ports: Vec<u16> = provider
            .opened
            .lock()
            .iter()
            .map(|(req, _)| req.remote_port)
            .collect();
        assert_eq!(opened_ports, vec![5432, 3306, 6379, 27017]);

        // Copy endpoint action emits HostAction::WriteClipboard.
        let copy_actions = ui.apply_message(TunnelsUiMsg::QuickCopyEndpoint(
            "127.0.0.1:46000".to_string(),
        ));
        assert!(copy_actions.iter().any(|a| matches!(
            a,
            HostAction::WriteClipboard(text) if text == "127.0.0.1:46000"
        )));

        // Stop one tunnel -> drops its handle deterministically.
        let first_id = snaps[0].id.clone();
        ui.apply_message(TunnelsUiMsg::QuickStopTunnel(first_id));
        assert_eq!(shared.quick_tunnels_snapshot().len(), 3);
        assert!(
            !provider.opened.lock()[0].1.is_alive(),
            "stopped quick tunnel handle must be closed immediately"
        );

        // Stop all -> tears down remaining 3 handles deterministically.
        ui.apply_message(TunnelsUiMsg::StopAll);
        assert_eq!(shared.quick_tunnels_snapshot(), Vec::new());
        for (_, closer) in provider.opened.lock().iter() {
            assert!(!closer.is_alive());
        }
    }

    #[test]
    fn command_palette_registers_all_quick_db_templates_and_handles_ssh_disabled() {
        let mut host = PluginHost::new();
        let shared = Arc::new(TunnelsSharedState::new());
        let id = host
            .register(Box::new(SshTunnelsPlugin::with_shared(Arc::clone(&shared))))
            .expect("register tunnels plugin");
        host.activate_plugin(&id, &PluginsConfig::default(), std::path::Path::new("."))
            .expect("activate tunnels plugin");

        for kind in QuickPortTemplateKind::ALL {
            assert!(
                host.commands()
                    .get(&CommandId::from(kind.command_id()))
                    .is_some(),
                "command {} must be registered",
                kind.command_id()
            );
        }

        // Without pawsh.ssh active, launching a template surfaces a clear bilingual error toast.
        let mut ui = SshTunnelsUiPlugin::with_shared(Arc::clone(&shared));
        ui.apply_message(TunnelsUiMsg::QuickLaunchTemplate(
            QuickPortTemplateKind::Postgres,
        ));
        let toast = shared
            .quick_toast()
            .expect("disabled SSH must produce error toast");
        assert!(toast.is_error);

        host.deactivate_plugin(&id).expect("deactivate");
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_QUICK_POSTGRES))
                .is_none()
        );
    }

    #[test]
    fn db_template_buttons_preserve_canonical_ports_when_custom_target_expanded() {
        let mut draft = QuickForwardDraft {
            custom_expanded: true,
            ..Default::default()
        };
        draft.remote_host.set_text("rds.internal");
        // Default remote_port remains "8080" untouched.
        assert_eq!(draft.remote_port.text(), "8080");

        assert_eq!(
            draft.resolve_target(QuickPortTemplateKind::Postgres),
            Ok(("rds.internal".to_string(), 5432))
        );
        assert_eq!(
            draft.resolve_target(QuickPortTemplateKind::MySql),
            Ok(("rds.internal".to_string(), 3306))
        );
        assert_eq!(
            draft.resolve_target(QuickPortTemplateKind::Redis),
            Ok(("rds.internal".to_string(), 6379))
        );
        assert_eq!(
            draft.resolve_target(QuickPortTemplateKind::MongoDb),
            Ok(("rds.internal".to_string(), 27017))
        );
        assert_eq!(
            draft.resolve_target(QuickPortTemplateKind::Custom),
            Ok(("rds.internal".to_string(), 8080))
        );

        // Editing the custom port affects Custom only, never overriding canonical DB ports.
        draft.remote_port.set_text("9443");
        assert_eq!(
            draft.resolve_target(QuickPortTemplateKind::Custom),
            Ok(("rds.internal".to_string(), 9443))
        );
        assert_eq!(
            draft.resolve_target(QuickPortTemplateKind::Postgres),
            Ok(("rds.internal".to_string(), 5432))
        );
    }

    enum BlockingDialBehavior {
        CancelOnNotify,
        FailAfterRelease(SshJumpTunnelError),
    }

    struct BlockingStubProvider {
        behavior: parking_lot::Mutex<BlockingDialBehavior>,
        started: Arc<Notify>,
        cancelled_count: AtomicUsize,
        release_gate: Arc<Notify>,
    }

    impl BlockingStubProvider {
        fn new(behavior: BlockingDialBehavior) -> Self {
            Self {
                behavior: parking_lot::Mutex::new(behavior),
                started: Arc::new(Notify::new()),
                cancelled_count: AtomicUsize::new(0),
                release_gate: Arc::new(Notify::new()),
            }
        }
    }

    impl SshJumpTunnelProvider for BlockingStubProvider {
        fn is_available(&self) -> bool {
            true
        }

        fn list_hosts(&self) -> Vec<SshJumpHostSummary> {
            vec![SshJumpHostSummary {
                id: "slow-bastion".to_string(),
                name: "Slow Bastion".to_string(),
                host: "slow.prod".to_string(),
                port: 22,
                username: "ops".to_string(),
                jump_host: None,
                has_live_session: false,
            }]
        }

        fn open_tunnel<'a>(
            &'a self,
            _req: EphemeralTunnelRequest,
            cancel: Option<Arc<Notify>>,
        ) -> Pin<
            Box<dyn Future<Output = Result<EphemeralTunnelHandle, SshJumpTunnelError>> + Send + 'a>,
        > {
            Box::pin(async move {
                let mode = {
                    let guard = self.behavior.lock();
                    match &*guard {
                        BlockingDialBehavior::CancelOnNotify => None,
                        BlockingDialBehavior::FailAfterRelease(err) => Some(err.clone()),
                    }
                };
                match mode {
                    None => {
                        let Some(cancel_notify) = cancel else {
                            self.started.notify_one();
                            return Err(SshJumpTunnelError::ConnectionFailed(
                                "expected cancel handle".to_string(),
                            ));
                        };
                        let cancelled = cancel_notify.notified();
                        tokio::pin!(cancelled);
                        cancelled.as_mut().enable();
                        self.started.notify_one();
                        cancelled.await;
                        self.cancelled_count.fetch_add(1, Ordering::AcqRel);
                        Err(SshJumpTunnelError::Cancelled)
                    }
                    Some(err) => {
                        if let Some(cancel_notify) = cancel {
                            let cancelled = cancel_notify.notified();
                            tokio::pin!(cancelled);
                            cancelled.as_mut().enable();
                            let release = self.release_gate.notified();
                            tokio::pin!(release);
                            release.as_mut().enable();
                            self.started.notify_one();
                            tokio::select! {
                                () = cancelled => {
                                    self.cancelled_count.fetch_add(1, Ordering::AcqRel);
                                    release.await;
                                }
                                () = &mut release => {}
                            }
                        } else {
                            let release = self.release_gate.notified();
                            tokio::pin!(release);
                            release.as_mut().enable();
                            self.started.notify_one();
                            release.await;
                        }
                        Err(err)
                    }
                }
            })
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancel_while_starting_aborts_dial_suppresses_stale_toast_and_localizes_zh_cn() {
        // 1) Stopping an in-flight quick tunnel immediately signals `cancel` and leaves no error toast.
        let provider = Arc::new(BlockingStubProvider::new(
            BlockingDialBehavior::CancelOnNotify,
        ));
        let services = ServiceRegistry::new();
        let svc: Arc<dyn SshJumpTunnelProvider> =
            Arc::clone(&provider) as Arc<dyn SshJumpTunnelProvider>;
        services.register(PluginId::from("pawsh.ssh"), Arc::new(svc));

        let shared = Arc::new(TunnelsSharedState::new());
        shared.set_runtime_handle(tokio::runtime::Handle::current());
        shared.sync_services(&services);

        shared.launch_quick_template_async(
            QuickPortTemplateKind::Postgres,
            Some("slow-bastion"),
            "127.0.0.1",
            5432,
        );
        provider.started.notified().await;

        let snaps = shared.quick_tunnels_snapshot();
        assert_eq!(snaps.len(), 1);
        assert!(snaps[0].starting);
        let rev_before_stop = shared.ui_revision();
        assert!(shared.stop_quick_tunnel(&snaps[0].id));

        let cancelled = wait_for_shared(&shared, Duration::from_secs(5), || {
            (provider.cancelled_count.load(Ordering::Acquire) == 1
                && shared.ui_revision() >= rev_before_stop + 2)
                .then_some(())
        })
        .await;
        assert!(
            cancelled.is_some(),
            "stopping while starting must notify provider's cancel token and finish cleanly"
        );
        assert!(
            shared.quick_toast().is_none(),
            "user-cancelled quick tunnel must not write a stale error toast"
        );

        // 2) Deactivating while a dial fails asynchronously suppresses any post-shutdown toast.
        *provider.behavior.lock() = BlockingDialBehavior::FailAfterRelease(
            SshJumpTunnelError::ConnectionFailed("peer reset".to_string()),
        );
        shared.launch_quick_template_async(
            QuickPortTemplateKind::Redis,
            Some("slow-bastion"),
            "127.0.0.1",
            6379,
        );
        provider.started.notified().await;

        shared.stop_all_and_shutdown();
        let rev_before_release = shared.ui_revision();
        provider.release_gate.notify_one();
        let finished = wait_for_shared(&shared, Duration::from_secs(5), || {
            (shared.ui_revision() > rev_before_release).then_some(())
        })
        .await;
        assert!(
            finished.is_some(),
            "post-shutdown dial task must finish cleanly"
        );
        assert!(
            shared.quick_toast().is_none(),
            "deactivated plugin must never emit a post-shutdown error toast"
        );

        // 3) Active-plugin failure produces a localized toast matching `localize_jump_tunnel_error`,
        // and all 6 `SshJumpTunnelError` variants render proper Chinese copy under `Locale::ZhCn`.
        let err_provider = Arc::new(BlockingStubProvider::new(
            BlockingDialBehavior::FailAfterRelease(SshJumpTunnelError::TimedOut(
                Duration::from_secs(15),
            )),
        ));
        let services2 = ServiceRegistry::new();
        let svc2: Arc<dyn SshJumpTunnelProvider> =
            Arc::clone(&err_provider) as Arc<dyn SshJumpTunnelProvider>;
        services2.register(PluginId::from("pawsh.ssh"), Arc::new(svc2));

        let shared2 = Arc::new(TunnelsSharedState::new());
        shared2.set_runtime_handle(tokio::runtime::Handle::current());
        shared2.sync_services(&services2);

        shared2.launch_quick_template_async(
            QuickPortTemplateKind::MySql,
            Some("slow-bastion"),
            "127.0.0.1",
            3306,
        );
        err_provider.started.notified().await;
        err_provider.release_gate.notify_one();

        let toast = wait_for_shared(&shared2, Duration::from_secs(5), || shared2.quick_toast())
            .await
            .expect("active failure must emit error toast");
        assert!(toast.is_error);
        let expected_err = SshJumpTunnelError::TimedOut(Duration::from_secs(15));
        assert_eq!(
            toast.message,
            localize_jump_tunnel_error(&expected_err, pawsh_core::current_locale())
        );

        // Verify all 6 SshJumpTunnelError variants localize into both English and Chinese.
        let variants = [
            (SshJumpTunnelError::ServiceUnavailable, "SSH 插件未启用"),
            (
                SshJumpTunnelError::HostNotFound("bastion-1".to_string()),
                "未找到 SSH 主机",
            ),
            (
                SshJumpTunnelError::InvalidTarget("bad port".to_string()),
                "隧道目标无效",
            ),
            (
                SshJumpTunnelError::TimedOut(Duration::from_secs(15)),
                "超时（15 秒）",
            ),
            (SshJumpTunnelError::Cancelled, "已取消建立 SSH 隧道"),
            (
                SshJumpTunnelError::ConnectionFailed("auth denied".to_string()),
                "SSH 隧道连接失败",
            ),
        ];
        for (variant, expected_zh_fragment) in variants {
            let en = localize_jump_tunnel_error(&variant, Locale::En);
            let zh = localize_jump_tunnel_error(&variant, Locale::ZhCn);
            assert_ne!(en, "");
            assert!(
                zh.contains(expected_zh_fragment),
                "expected '{expected_zh_fragment}' in zh-CN localization '{zh}'"
            );
            assert_ne!(en, zh);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn quick_launch_publishes_toast_and_stats_before_clipboard() {
        let provider = Arc::new(StubJumpProvider::new(47000));
        let services = ServiceRegistry::new();
        let svc: Arc<dyn SshJumpTunnelProvider> =
            Arc::clone(&provider) as Arc<dyn SshJumpTunnelProvider>;
        services.register(PluginId::from("pawsh.ssh"), Arc::new(svc));

        let shared = Arc::new(TunnelsSharedState::new());
        shared.set_runtime_handle(tokio::runtime::Handle::current());
        shared.sync_services(&services);

        for iter in 0..16u16 {
            let kind = QuickPortTemplateKind::DB_TEMPLATES[usize::from(iter) % 4];
            let expected_endpoint = format!("127.0.0.1:{}", 47000 + iter);
            shared.set_quick_toast(None);
            shared.launch_quick_template_async(
                kind,
                Some("db-bastion"),
                kind.default_remote_host(),
                kind.default_remote_port(),
            );

            // Spin-poll `take_pending_clipboard()` aggressively on the test thread so any
            // reordering where `pending_clipboard` becomes visible before `quick_toast` or
            // `aggregate_stats` is caught deterministically.
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            let copied = loop {
                if let Some(ep) = shared.take_pending_clipboard() {
                    break ep;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "timed out waiting for quick-launch clipboard endpoint on iteration {iter}"
                );
                tokio::task::yield_now().await;
            };
            assert_eq!(copied, expected_endpoint);

            let toast = shared
                .quick_toast()
                .expect("confirmation toast must be committed before pending_clipboard");
            assert!(!toast.is_error);
            assert_eq!(
                toast.copy_endpoint.as_deref(),
                Some(expected_endpoint.as_str())
            );
            assert_eq!(
                shared.aggregate_stats().active_count,
                usize::from(iter) + 1,
                "aggregate active_count must be committed before pending_clipboard"
            );
        }

        shared.stop_all_quick_tunnels();
        assert_eq!(shared.aggregate_stats().active_count, 0);
    }
}
