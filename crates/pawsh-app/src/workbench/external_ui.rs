//! Native GPUI renderers for external plugin declarative UI panels (`DECLARATIVE_UI`),
//! external status-bar items (`STATUS_BAR`), and the env-isolation-safe `TerminalBridge`
//! implementation (`TERMINAL_READ` / `TERMINAL_WRITE`) for `P6.1`.

use crate::i18n::ExternalPluginKey;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, Checkbox, ControlSize, Divider, DrawerContainer,
    DrawerDock, IconButton, ListRow, TextEditState, TextInput, Tone,
};
use pawsh_core::I18nSnapshot;
use pawsh_motion::{MotionPolicy, SmoothScrollExt};
use pawsh_plugin_api::{CommandId, HostAction};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::{HostActionSink, I18nUiExt, WhenExt, ui_rem};
use rustc_hash::FxHasher;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Feature-independent declarative UI panel snapshot rendered natively in GPUI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalPanelUi {
    pub plugin_id: String,
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub children: Vec<ExternalPanelNodeUi>,
}

/// Visual tone for declarative UI badges, buttons, and status items.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalToneUi {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}

impl ExternalToneUi {
    #[inline]
    pub const fn to_component_tone(self) -> Tone {
        match self {
            Self::Neutral => Tone::Neutral,
            Self::Accent => Tone::Accent,
            Self::Success => Tone::Success,
            Self::Warning => Tone::Warning,
            Self::Danger => Tone::Danger,
        }
    }
}

/// Declarative text typography style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalTextStyleUi {
    Headline,
    Body,
    Muted,
    Code,
}

/// Interactive list row inside a declarative UI panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalListItemUi {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub badge: Option<String>,
    pub badge_tone: ExternalToneUi,
    pub command: Option<String>,
    pub payload: Option<String>,
}

/// Form field inside a declarative UI panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalFormFieldUi {
    pub name: String,
    pub label: String,
    pub placeholder: Option<String>,
    pub value: String,
    pub kind: ExternalFormFieldKindUi,
    pub options: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalFormFieldKindUi {
    Text,
    Checkbox,
    Select,
}

/// Declarative UI tree node rendered natively with Pawsh components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalPanelNodeUi {
    Text {
        text: String,
        style: ExternalTextStyleUi,
        tone: ExternalToneUi,
    },
    Badge {
        label: String,
        tone: ExternalToneUi,
    },
    Button {
        id: String,
        label: String,
        command: String,
        payload: Option<String>,
        tone: ExternalToneUi,
        disabled: bool,
    },
    List {
        id: String,
        items: Vec<ExternalListItemUi>,
        empty_text: Option<String>,
    },
    Form {
        id: String,
        submit_label: String,
        command: String,
        fields: Vec<ExternalFormFieldUi>,
    },
    Divider,
    Row {
        children: Vec<Self>,
    },
    Column {
        children: Vec<Self>,
    },
}

/// Feature-independent status-bar item contributed by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalStatusItemUi {
    pub plugin_id: String,
    pub id: String,
    pub text: String,
    pub icon: Option<String>,
    pub tooltip: Option<String>,
    pub tone: ExternalToneUi,
    pub click_command: Option<String>,
}

/// Live form input & focus state for the currently open external declarative panel drawer.
#[derive(Clone, Debug, Default)]
pub struct ActiveExternalDrawerState {
    pub plugin_id: String,
    pub panel_id: String,
    pub panel: Option<ExternalPanelUi>,
    pub text_fields: BTreeMap<String, TextEditState>,
    pub checkbox_fields: BTreeMap<String, bool>,
    pub focused_field: Option<String>,
}

impl ActiveExternalDrawerState {
    pub fn open(panel: ExternalPanelUi) -> Self {
        let mut state = Self {
            plugin_id: panel.plugin_id.clone(),
            panel_id: panel.id.clone(),
            panel: Some(panel),
            text_fields: BTreeMap::new(),
            checkbox_fields: BTreeMap::new(),
            focused_field: None,
        };
        state.sync_form_defaults();
        state
    }

    pub fn update_panel(&mut self, panel: ExternalPanelUi) {
        self.panel = Some(panel);
        self.sync_form_defaults();
    }

    fn sync_form_defaults(&mut self) {
        if let Some(panel) = self.panel.clone() {
            for node in &panel.children {
                self.seed_node_fields(node);
            }
        }
    }

    fn seed_node_fields(&mut self, node: &ExternalPanelNodeUi) {
        match node {
            ExternalPanelNodeUi::Form { id, fields, .. } => {
                for field in fields {
                    let key = form_field_key(id, &field.name);
                    match field.kind {
                        ExternalFormFieldKindUi::Text => {
                            self.text_fields
                                .entry(key)
                                .or_insert_with(|| TextEditState::new(field.value.clone()));
                        }
                        ExternalFormFieldKindUi::Select => {
                            let initial = if field.value.is_empty() {
                                field.options.first().cloned().unwrap_or_default()
                            } else {
                                field.value.clone()
                            };
                            self.text_fields
                                .entry(key)
                                .or_insert_with(|| TextEditState::new(initial));
                        }
                        ExternalFormFieldKindUi::Checkbox => {
                            let default_checked =
                                matches!(field.value.as_str(), "true" | "1" | "yes");
                            self.checkbox_fields.entry(key).or_insert(default_checked);
                        }
                    }
                }
            }
            ExternalPanelNodeUi::Row { children } | ExternalPanelNodeUi::Column { children } => {
                for child in children {
                    self.seed_node_fields(child);
                }
            }
            _ => {}
        }
    }

    pub fn clear_input_focus(&mut self) {
        if let Some(key) = self.focused_field.take()
            && let Some(ed) = self.text_fields.get_mut(&key)
        {
            ed.collapse_selection();
        }
    }
}

/// Interactive actions emitted by the external declarative UI drawer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExternalPanelAction {
    Close,
    FocusField(String),
    SetFieldSelection {
        field_key: String,
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearField(String),
    ToggleCheckbox(String),
    SelectFieldOption {
        field_key: String,
        value: String,
    },
    InvokeCommand {
        plugin_id: String,
        command: String,
        payload: String,
    },
    SubmitForm {
        plugin_id: String,
        form_id: String,
        command: String,
    },
}

pub type ExternalPanelCallback = Rc<dyn Fn(ExternalPanelAction, &mut Window, &mut gpui_kit::App)>;

#[inline]
pub fn form_field_key(form_id: &str, field_name: &str) -> String {
    format!("{form_id}::{field_name}")
}

#[inline]
fn stable_hash(key: &str) -> u64 {
    let mut h = FxHasher::default();
    key.hash(&mut h);
    h.finish()
}

fn map_icon_name(icon: Option<&str>) -> IconName {
    match icon.map_or("", str::trim) {
        "terminal" => IconName::Terminal,
        "server" => IconName::Server,
        "shield" | "shield-check" => IconName::ShieldCheck,
        "shield-alert" => IconName::ShieldAlert,
        "globe" => IconName::Globe,
        "folder" => IconName::Folder,
        "file" | "note" | "notes" => IconName::FileText,
        "activity" | "clock" | "uptime" => IconName::Activity,
        "zap" => IconName::Zap,
        "bell" => IconName::Bell,
        "tag" | "bookmark" => IconName::Bookmark,
        "code" => IconName::Code,
        _ => IconName::Puzzle,
    }
}

/// Renders an external plugin's declarative UI panel inside a native GPUI right drawer.
pub fn render_external_declarative_drawer(
    drawer: &ActiveExternalDrawerState,
    width_px: f32,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_action: &ExternalPanelCallback,
) -> AnyElement {
    let comp = &theme.components;
    let dm = comp.metrics;
    let muted_fg = if comp.high_contrast {
        comp.text
    } else {
        theme.text_muted
    };

    let Some(panel) = &drawer.panel else {
        return div().into_any_element();
    };

    let close_cb = Rc::clone(on_action);
    let title = if panel.title.trim().is_empty() {
        i18n.msg_shared(ExternalPluginKey::ExtDrawerTitleFallback)
    } else {
        SharedString::from(panel.title.clone())
    };

    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(dm.modal_header_px))
        .py(ui_rem(dm.modal_header_py))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(8.0))
                .child(render_icon(IconName::PanelRight, ICON_INLINE, theme.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(ui_rem(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .truncate()
                                .child(title),
                        )
                        .when_some(panel.subtitle.clone(), |d, sub| {
                            d.child(
                                div()
                                    .text_size(ui_rem(10.5))
                                    .text_color(muted_fg)
                                    .truncate()
                                    .child(sub),
                            )
                        }),
                ),
        )
        .child(
            IconButton::new("ext-drawer-close", IconName::Close, comp)
                .variant(ButtonVariant::Ghost)
                .box_size(24.0)
                .icon_size(ICON_SM)
                .tooltip(i18n.msg_shared(ExternalPluginKey::ExtDrawerClose))
                .motion(motion)
                .on_click(move |window, cx| {
                    close_cb(ExternalPanelAction::Close, window, cx);
                }),
        );

    let mut content = div()
        .id("ext-declarative-drawer-scroll")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(ui_rem(dm.modal_body_px))
        .py(ui_rem(dm.modal_body_py))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0));

    for (idx, node) in panel.children.iter().enumerate() {
        let ctx = DeclarativeNodeRenderCtx {
            plugin_id: &panel.plugin_id,
            drawer,
            i18n,
            theme,
            motion,
            on_action,
        };
        content = content.child(render_declarative_node(&ctx, node, idx));
    }

    let inner = div()
        .size_full()
        .bg(theme.surface)
        .border_l_1()
        .border_color(if comp.high_contrast {
            comp.border_overlay
        } else {
            theme.divider_hairline
        })
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(header)
        .child(content.smooth_scroll());

    DrawerContainer::new(DrawerDock::Right, width_px, 1.0, comp)
        .child(inner)
        .into_any_element()
}

struct DeclarativeNodeRenderCtx<'a> {
    plugin_id: &'a str,
    drawer: &'a ActiveExternalDrawerState,
    i18n: &'a I18nSnapshot,
    theme: &'a ResolvedTheme,
    motion: MotionPolicy,
    on_action: &'a ExternalPanelCallback,
}

fn render_declarative_node(
    ctx: &DeclarativeNodeRenderCtx<'_>,
    node: &ExternalPanelNodeUi,
    ordinal: usize,
) -> AnyElement {
    let plugin_id = ctx.plugin_id;
    let drawer = ctx.drawer;
    let i18n = ctx.i18n;
    let theme = ctx.theme;
    let motion = ctx.motion;
    let on_action = ctx.on_action;
    let comp = &theme.components;
    let muted_fg = if comp.high_contrast {
        comp.text
    } else {
        theme.text_muted
    };

    match node {
        ExternalPanelNodeUi::Text { text, style, tone } => {
            let text_color = match tone {
                ExternalToneUi::Neutral => {
                    if *style == ExternalTextStyleUi::Muted {
                        muted_fg
                    } else {
                        theme.text
                    }
                }
                ExternalToneUi::Accent => comp.accent,
                ExternalToneUi::Success => comp.success,
                ExternalToneUi::Warning => comp.warning,
                ExternalToneUi::Danger => comp.danger,
            };
            match style {
                ExternalTextStyleUi::Headline => div()
                    .w_full()
                    .text_size(ui_rem(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(text_color)
                    .child(text.clone())
                    .into_any_element(),
                ExternalTextStyleUi::Body => div()
                    .w_full()
                    .text_size(ui_rem(11.5))
                    .text_color(text_color)
                    .child(text.clone())
                    .into_any_element(),
                ExternalTextStyleUi::Muted => div()
                    .w_full()
                    .text_size(ui_rem(10.5))
                    .text_color(text_color)
                    .child(text.clone())
                    .into_any_element(),
                ExternalTextStyleUi::Code => div()
                    .w_full()
                    .px(ui_rem(8.0))
                    .py(ui_rem(6.0))
                    .rounded(ui_rem(comp.radius_sm))
                    .bg(theme.term_bg)
                    .border_1()
                    .border_color(if comp.high_contrast {
                        comp.border_overlay
                    } else {
                        theme.divider_hairline
                    })
                    .font_family("monospace")
                    .text_size(ui_rem(11.0))
                    .text_color(if *tone == ExternalToneUi::Neutral {
                        theme.term_fg
                    } else {
                        text_color
                    })
                    .child(text.clone())
                    .into_any_element(),
            }
        }
        ExternalPanelNodeUi::Badge { label, tone } => Badge::new(label.clone(), comp)
            .tone(tone.to_component_tone())
            .size(ControlSize::Xs)
            .into_any_element(),
        ExternalPanelNodeUi::Button {
            id,
            label,
            command,
            payload,
            tone,
            disabled,
        } => {
            let pid = plugin_id.to_string();
            let cmd = command.clone();
            let pay = payload.clone().unwrap_or_else(|| "{}".to_string());
            let cb = Rc::clone(on_action);
            let variant = match tone {
                ExternalToneUi::Accent => ButtonVariant::Primary,
                ExternalToneUi::Danger => ButtonVariant::Danger,
                ExternalToneUi::Success | ExternalToneUi::Warning => ButtonVariant::Subtle,
                ExternalToneUi::Neutral => ButtonVariant::Secondary,
            };
            let mut btn = Button::new(
                (
                    "ext-ui-btn",
                    stable_hash(&format!("{plugin_id}:{id}:{ordinal}")),
                ),
                label.clone(),
                comp,
            )
            .variant(variant)
            .size(ControlSize::Sm)
            .disabled(*disabled)
            .motion(motion);
            if !*disabled {
                btn = btn.on_click(move |window, cx| {
                    cb(
                        ExternalPanelAction::InvokeCommand {
                            plugin_id: pid.clone(),
                            command: cmd.clone(),
                            payload: pay.clone(),
                        },
                        window,
                        cx,
                    );
                });
            }
            btn.into_any_element()
        }
        ExternalPanelNodeUi::List {
            id,
            items,
            empty_text,
        } => {
            let mut card = Card::new(comp).padding(8.0).gap(4.0).motion(motion);
            if items.is_empty() {
                let empty_label = empty_text
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map_or_else(
                        || i18n.msg_shared(ExternalPluginKey::ExtDrawerEmptyList),
                        |s| SharedString::from(s.to_string()),
                    );
                card = card.child(
                    div()
                        .w_full()
                        .py(ui_rem(4.0))
                        .text_size(ui_rem(11.0))
                        .text_color(muted_fg)
                        .child(empty_label),
                );
                return card.into_any_element();
            }
            for (i, item) in items.iter().enumerate() {
                let row_hash = stable_hash(&format!("{plugin_id}:{id}:{}:{i}", item.id));
                let mut row = ListRow::new(("ext-ui-list-row", row_hash), item.title.clone(), comp)
                    .motion(motion);
                if let Some(sub) = &item.subtitle {
                    row = row.subtitle(sub.clone());
                }
                if let Some(badge) = &item.badge {
                    row = row.trailing(
                        Badge::new(badge.clone(), comp)
                            .tone(item.badge_tone.to_component_tone())
                            .size(ControlSize::Xs),
                    );
                }
                if let Some(cmd) = &item.command {
                    let pid = plugin_id.to_string();
                    let cmd_c = cmd.clone();
                    let pay_c = item.payload.clone().unwrap_or_else(|| "{}".to_string());
                    let cb = Rc::clone(on_action);
                    row = row.on_click(move |window, cx| {
                        cb(
                            ExternalPanelAction::InvokeCommand {
                                plugin_id: pid.clone(),
                                command: cmd_c.clone(),
                                payload: pay_c.clone(),
                            },
                            window,
                            cx,
                        );
                    });
                }
                card = card.child(row);
            }
            card.into_any_element()
        }
        ExternalPanelNodeUi::Form {
            id,
            submit_label,
            command,
            fields,
        } => {
            let mut form_card = Card::new(comp).padding(10.0).gap(8.0).motion(motion);
            for field in fields {
                let key = form_field_key(id, &field.name);
                let field_hash = stable_hash(&format!("{plugin_id}:{key}"));
                match field.kind {
                    ExternalFormFieldKindUi::Text => {
                        let fallback = TextEditState::new(field.value.clone());
                        let state = drawer.text_fields.get(&key).unwrap_or(&fallback);
                        let is_focused = drawer.focused_field.as_deref() == Some(key.as_str());
                        let focus_key = key.clone();
                        let sel_key = key.clone();
                        let clear_key = key.clone();
                        let focus_cb = Rc::clone(on_action);
                        let sel_cb = Rc::clone(on_action);
                        let clear_cb = Rc::clone(on_action);

                        let mut input = TextInput::new(
                            ("ext-ui-field", field_hash),
                            state.text().to_string(),
                            comp,
                        )
                        .state(state)
                        .focused(is_focused)
                        .size(ControlSize::Sm)
                        .clear_icon(IconName::Close)
                        .motion(motion)
                        .on_focus(move |window, cx| {
                            focus_cb(
                                ExternalPanelAction::FocusField(focus_key.clone()),
                                window,
                                cx,
                            );
                        })
                        .on_selection_change(move |anchor, cursor, window, cx| {
                            sel_cb(
                                ExternalPanelAction::SetFieldSelection {
                                    field_key: sel_key.clone(),
                                    anchor,
                                    cursor,
                                },
                                window,
                                cx,
                            );
                        })
                        .on_clear(move |window, cx| {
                            clear_cb(
                                ExternalPanelAction::ClearField(clear_key.clone()),
                                window,
                                cx,
                            );
                        });
                        if let Some(ph) = &field.placeholder {
                            input = input.placeholder(ph.clone());
                        }
                        form_card = form_card.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(ui_rem(4.0))
                                .child(
                                    div()
                                        .text_size(ui_rem(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text)
                                        .child(field.label.clone()),
                                )
                                .child(input),
                        );
                    }
                    ExternalFormFieldKindUi::Select => {
                        let current_val = drawer
                            .text_fields
                            .get(&key)
                            .map_or(field.value.as_str(), TextEditState::text);
                        let mut opts_row = div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(ui_rem(4.0));
                        for (opt_idx, opt) in field.options.iter().enumerate() {
                            let is_selected = current_val == opt.as_str();
                            let opt_key = key.clone();
                            let opt_val = opt.clone();
                            let opt_cb = Rc::clone(on_action);
                            let opt_hash =
                                stable_hash(&format!("{plugin_id}:{key}:opt:{opt_idx}:{opt}"));
                            opts_row = opts_row.child(
                                Button::new(("ext-ui-select-opt", opt_hash), opt.clone(), comp)
                                    .variant(if is_selected {
                                        ButtonVariant::Primary
                                    } else {
                                        ButtonVariant::Secondary
                                    })
                                    .size(ControlSize::Xs)
                                    .motion(motion)
                                    .on_click(move |window, cx| {
                                        opt_cb(
                                            ExternalPanelAction::SelectFieldOption {
                                                field_key: opt_key.clone(),
                                                value: opt_val.clone(),
                                            },
                                            window,
                                            cx,
                                        );
                                    }),
                            );
                        }
                        form_card = form_card.child(
                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap(ui_rem(4.0))
                                .child(
                                    div()
                                        .text_size(ui_rem(11.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text)
                                        .child(field.label.clone()),
                                )
                                .child(opts_row),
                        );
                    }
                    ExternalFormFieldKindUi::Checkbox => {
                        let checked = drawer.checkbox_fields.get(&key).copied().unwrap_or(false);
                        let chk_cb = Rc::clone(on_action);
                        form_card = form_card.child(
                            Checkbox::new(
                                ("ext-ui-chk", field_hash),
                                checked,
                                IconName::Check,
                                comp,
                            )
                            .label(field.label.clone())
                            .motion(motion)
                            .on_toggle(move |window, cx| {
                                chk_cb(
                                    ExternalPanelAction::ToggleCheckbox(key.clone()),
                                    window,
                                    cx,
                                );
                            }),
                        );
                    }
                }
            }

            let submit_text = if submit_label.trim().is_empty() {
                i18n.msg_shared(ExternalPluginKey::ExtDrawerSubmit)
            } else {
                SharedString::from(submit_label.clone())
            };
            let sub_pid = plugin_id.to_string();
            let sub_fid = id.clone();
            let sub_cmd = command.clone();
            let sub_cb = Rc::clone(on_action);
            form_card = form_card.child(
                div().w_full().flex().justify_end().child(
                    Button::new(
                        (
                            "ext-ui-form-submit",
                            stable_hash(&format!("{plugin_id}:{id}")),
                        ),
                        submit_text,
                        comp,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        sub_cb(
                            ExternalPanelAction::SubmitForm {
                                plugin_id: sub_pid.clone(),
                                form_id: sub_fid.clone(),
                                command: sub_cmd.clone(),
                            },
                            window,
                            cx,
                        );
                    }),
                ),
            );
            form_card.into_any_element()
        }
        ExternalPanelNodeUi::Divider => Divider::horizontal(comp).into_any_element(),
        ExternalPanelNodeUi::Row { children } => {
            let mut row = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0));
            for (i, child) in children.iter().enumerate() {
                row = row.child(render_declarative_node(
                    ctx,
                    child,
                    ordinal.saturating_mul(31).saturating_add(i),
                ));
            }
            row.into_any_element()
        }
        ExternalPanelNodeUi::Column { children } => {
            let mut col = div().w_full().flex().flex_col().gap(ui_rem(6.0));
            for (i, child) in children.iter().enumerate() {
                col = col.child(render_declarative_node(
                    ctx,
                    child,
                    ordinal.saturating_mul(31).saturating_add(i),
                ));
            }
            col.into_any_element()
        }
    }
}

/// Renders a compact accessory strip of status-bar items contributed by external plugins (`STATUS_BAR`).
pub fn render_external_status_strip(
    items: &[ExternalStatusItemUi],
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    if items.is_empty() {
        return None;
    }
    let comp = &theme.components;
    let mut row = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(10.0))
        .py(ui_rem(3.0))
        .bg(theme.control_bg)
        .border_t_1()
        .border_color(if comp.high_contrast {
            comp.border_overlay
        } else {
            theme.divider_hairline
        })
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0));

    for item in items {
        let icon = map_icon_name(item.icon.as_deref());
        let tone = item.tone.to_component_tone();
        let pill_hash = stable_hash(&format!("{}:{}", item.plugin_id, item.id));
        if let Some(cmd) = &item.click_command {
            let cmd_id = CommandId::new(cmd.clone());
            let click_sink = sink.clone();
            let mut btn = Button::new(("ext-status-btn", pill_hash), item.text.clone(), comp)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(icon)
                .motion(motion)
                .on_click(move |window, cx| {
                    click_sink(HostAction::InvokeCommand(cmd_id.clone()), window, cx);
                });
            if let Some(tip) = &item.tooltip {
                btn = btn.tooltip(tip.clone());
            }
            row = row.child(btn);
        } else {
            row = row.child(
                Badge::new(item.text.clone(), comp)
                    .tone(tone)
                    .icon(icon)
                    .size(ControlSize::Xs),
            );
        }
    }

    Some(row.into_any_element())
}

// --- Conversions from `pawsh_plugin_runtime` (compiled only when `external-plugins` enabled) ---

#[cfg(feature = "external-plugins")]
pub fn map_runtime_tone(tone: pawsh_plugin_runtime::ExternalTone) -> ExternalToneUi {
    match tone {
        pawsh_plugin_runtime::ExternalTone::Neutral => ExternalToneUi::Neutral,
        pawsh_plugin_runtime::ExternalTone::Accent => ExternalToneUi::Accent,
        pawsh_plugin_runtime::ExternalTone::Success => ExternalToneUi::Success,
        pawsh_plugin_runtime::ExternalTone::Warning => ExternalToneUi::Warning,
        pawsh_plugin_runtime::ExternalTone::Danger => ExternalToneUi::Danger,
    }
}

#[cfg(feature = "external-plugins")]
pub fn map_declarative_panel(panel: &pawsh_plugin_runtime::DeclarativePanel) -> ExternalPanelUi {
    ExternalPanelUi {
        plugin_id: panel.owner.to_string(),
        id: panel.id.clone(),
        title: panel.title.clone(),
        subtitle: panel.subtitle.clone(),
        children: panel.nodes.iter().map(map_declarative_node).collect(),
    }
}

#[cfg(feature = "external-plugins")]
fn map_declarative_node(node: &pawsh_plugin_runtime::DeclarativeNode) -> ExternalPanelNodeUi {
    use pawsh_plugin_runtime::{DeclarativeFormFieldKind, DeclarativeNode};
    match node {
        DeclarativeNode::Text {
            text,
            tone,
            bold,
            monospace,
        } => ExternalPanelNodeUi::Text {
            text: text.clone(),
            style: if *monospace {
                ExternalTextStyleUi::Code
            } else if *bold {
                ExternalTextStyleUi::Headline
            } else {
                ExternalTextStyleUi::Body
            },
            tone: map_runtime_tone(*tone),
        },
        DeclarativeNode::Badge { label, tone } => ExternalPanelNodeUi::Badge {
            label: label.clone(),
            tone: map_runtime_tone(*tone),
        },
        DeclarativeNode::Button {
            id,
            label,
            action_command,
            payload_json,
            tone,
            disabled,
        } => ExternalPanelNodeUi::Button {
            id: id.clone(),
            label: label.clone(),
            command: action_command.clone(),
            payload: payload_json.clone(),
            tone: map_runtime_tone(*tone),
            disabled: *disabled,
        },
        DeclarativeNode::List {
            id,
            items,
            empty_text,
        } => ExternalPanelNodeUi::List {
            id: id.clone(),
            items: items
                .iter()
                .map(|it| ExternalListItemUi {
                    id: it.id.clone(),
                    title: it.title.clone(),
                    subtitle: it.subtitle.clone(),
                    badge: it.badge.clone(),
                    badge_tone: map_runtime_tone(it.badge_tone),
                    command: it.action_command.clone(),
                    payload: it.payload_json.clone(),
                })
                .collect(),
            empty_text: empty_text.clone(),
        },
        DeclarativeNode::Form {
            id,
            submit_label,
            submit_command,
            fields,
        } => ExternalPanelNodeUi::Form {
            id: id.clone(),
            submit_label: submit_label.clone(),
            command: submit_command.clone(),
            fields: fields
                .iter()
                .map(|f| ExternalFormFieldUi {
                    name: f.name.clone(),
                    label: f.label.clone(),
                    placeholder: f.placeholder.clone(),
                    value: f.value.clone(),
                    kind: match f.kind {
                        DeclarativeFormFieldKind::Text => ExternalFormFieldKindUi::Text,
                        DeclarativeFormFieldKind::Select => ExternalFormFieldKindUi::Select,
                        DeclarativeFormFieldKind::Checkbox => ExternalFormFieldKindUi::Checkbox,
                    },
                    options: f.options.clone(),
                })
                .collect(),
        },
        DeclarativeNode::Divider => ExternalPanelNodeUi::Divider,
        DeclarativeNode::Row { children } => ExternalPanelNodeUi::Row {
            children: children.iter().map(map_declarative_node).collect(),
        },
        DeclarativeNode::Column { children } => ExternalPanelNodeUi::Column {
            children: children.iter().map(map_declarative_node).collect(),
        },
    }
}

#[cfg(feature = "external-plugins")]
pub fn collect_external_status_items(
    ext_host: &pawsh_plugin_runtime::ExternalPluginHost,
) -> Vec<ExternalStatusItemUi> {
    ext_host
        .status_segments()
        .into_iter()
        .map(|seg| ExternalStatusItemUi {
            plugin_id: seg.owner.to_string(),
            id: seg.id,
            text: seg.text,
            icon: seg.icon,
            tooltip: seg.tooltip,
            tone: map_runtime_tone(seg.tone),
            click_command: seg.click_command,
        })
        .collect()
}

/// Active session snapshot shared lock-safely with [`WorkbenchExternalTerminalBridge`].
#[cfg(feature = "external-plugins")]
#[derive(Clone, Debug, Default)]
pub struct ExternalTerminalSessionSnapshot {
    pub active_session_id: Option<pawsh_core::SessionId>,
    pub sessions: std::collections::HashMap<pawsh_core::SessionId, ExternalSessionBridgeMeta>,
}

#[cfg(feature = "external-plugins")]
#[derive(Clone, Debug)]
pub struct ExternalSessionBridgeMeta {
    pub title: String,
    pub transport_id: String,
    pub cwd: Option<String>,
    pub env_tag: Option<String>,
    /// True when `pawsh.env_isolation` resolved a protected style requiring confirmation
    /// (`EnvironmentVisualStyle::require_broadcast_confirm`), even if `target.env_tag` was `None`.
    pub protected_env_guard: bool,
}

/// Env-isolation-safe `TerminalBridge` wired into `ExternalPluginHost`.
///
/// Security invariants:
/// - `TERMINAL_READ` always passes scrollback through `pawsh_core::SecretRedactor` before slicing.
/// - `TERMINAL_WRITE` strictly refuses writes targeting any `PROD`/`STAGING` protected session.
#[cfg(feature = "external-plugins")]
pub struct WorkbenchExternalTerminalBridge {
    pub workers: std::sync::Arc<
        parking_lot::RwLock<
            std::collections::HashMap<
                pawsh_core::SessionId,
                pawsh_term::worker::SessionWorkerHandle,
            >,
        >,
    >,
    pub snapshot: std::sync::Arc<parking_lot::RwLock<ExternalTerminalSessionSnapshot>>,
}

#[cfg(feature = "external-plugins")]
fn terminal_denied(reason: impl Into<String>) -> pawsh_plugin_runtime::RuntimeError {
    pawsh_plugin_runtime::RuntimeError::TerminalDenied {
        plugin_id: pawsh_core::PluginId::from("pawsh.external_runtime"),
        reason: reason.into(),
    }
}

#[cfg(feature = "external-plugins")]
impl pawsh_plugin_runtime::TerminalBridge for WorkbenchExternalTerminalBridge {
    fn read_scrollback(
        &self,
        session_id: Option<&str>,
        max_lines: usize,
    ) -> Result<pawsh_plugin_runtime::ExternalScrollbackResponse, pawsh_plugin_runtime::RuntimeError>
    {
        let (sid, _meta) = self.resolve_session(session_id)?;
        let worker = self.workers.read().get(&sid).cloned().ok_or_else(|| {
            terminal_denied(format!(
                "terminal worker for session '{sid}' is not running"
            ))
        })?;
        let raw = worker.export_plain_text(pawsh_term::ExportScope::All);
        let redactor = pawsh_core::SecretRedactor::default();
        let bounded_max = max_lines.clamp(1, pawsh_plugin_runtime::MAX_TERMINAL_READ_LINES);
        let (text, _line_count, _redacted) =
            crate::workbench::ipc_handler::redact_and_tail_scrollback(raw, bounded_max, &redactor);
        let lines: Vec<String> = text.lines().map(ToString::to_string).collect();
        Ok(pawsh_plugin_runtime::ExternalScrollbackResponse {
            session_id: Some(sid.to_string()),
            lines,
        })
    }

    fn write_text(
        &self,
        session_id: Option<&str>,
        text: &str,
    ) -> Result<(), pawsh_plugin_runtime::RuntimeError> {
        let (sid, meta) = self.resolve_session(session_id)?;
        let tag_label = meta.env_tag.as_deref().unwrap_or("protected");
        let is_protected_tag = meta.env_tag.as_deref().is_some_and(|tag| {
            matches!(
                tag.trim().to_ascii_lowercase().as_str(),
                "prod" | "production" | "prd" | "staging" | "stage" | "stg"
            )
        });
        if meta.protected_env_guard || is_protected_tag {
            return Err(terminal_denied(format!(
                "refused TERMINAL_WRITE into protected '{tag_label}' environment session"
            )));
        }
        let worker = self.workers.read().get(&sid).cloned().ok_or_else(|| {
            terminal_denied(format!(
                "terminal worker for session '{sid}' is not running"
            ))
        })?;
        worker.write_bytes(text.as_bytes().to_vec());
        Ok(())
    }

    fn active_session_info(&self) -> Option<pawsh_plugin_runtime::ExternalSessionInfo> {
        let guard = self.snapshot.read();
        let sid = guard.active_session_id?;
        let meta = guard.sessions.get(&sid)?;
        Some(pawsh_plugin_runtime::ExternalSessionInfo {
            session_id: sid.to_string(),
            title: meta.title.clone(),
            transport_id: meta.transport_id.clone(),
            cwd: meta.cwd.clone(),
            env_tag: meta.env_tag.clone(),
        })
    }
}

#[cfg(feature = "external-plugins")]
impl WorkbenchExternalTerminalBridge {
    fn resolve_session(
        &self,
        requested: Option<&str>,
    ) -> Result<
        (pawsh_core::SessionId, ExternalSessionBridgeMeta),
        pawsh_plugin_runtime::RuntimeError,
    > {
        let guard = self.snapshot.read();
        if let Some(req) = requested.map(str::trim).filter(|s| !s.is_empty()) {
            for (sid, meta) in &guard.sessions {
                if sid.to_string() == req {
                    return Ok((*sid, meta.clone()));
                }
            }
            return Err(terminal_denied(format!("session '{req}' not found")));
        }
        let sid = guard
            .active_session_id
            .ok_or_else(|| terminal_denied("no active terminal session available"))?;
        let meta = guard
            .sessions
            .get(&sid)
            .cloned()
            .ok_or_else(|| terminal_denied("active terminal session metadata unavailable"))?;
        Ok((sid, meta))
    }
}
