//! Declarative UI schema and builder helpers (`DECLARATIVE_UI` capability) rendered natively
//! in Pawsh's GPUI workbench using Pawsh design tokens, `DensityMetrics`, and High-Contrast themes.

use crate::types::Tone;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

/// Surface placement for an external plugin declarative panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelPlacement {
    #[default]
    RightDrawer,
    BottomPanel,
    Modal,
}

/// Complete declarative UI panel specification owned by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativePanel {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub placement: PanelPlacement,
    #[serde(default)]
    pub nodes: Vec<DeclarativeNode>,
}

impl DeclarativePanel {
    /// Creates a new declarative panel defaulting to the right drawer.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            placement: PanelPlacement::RightDrawer,
            nodes: Vec::new(),
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub const fn placement(mut self, placement: PanelPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn push(mut self, node: DeclarativeNode) -> Self {
        self.nodes.push(node);
        self
    }

    pub fn nodes(mut self, nodes: Vec<DeclarativeNode>) -> Self {
        self.nodes = nodes;
        self
    }
}

/// Interactive list item inside [`DeclarativeNode::List`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListItem {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default)]
    pub badge_tone: Tone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_json: Option<String>,
}

impl ListItem {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            badge: None,
            badge_tone: Tone::Neutral,
            action_command: None,
            payload_json: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn badge(mut self, badge: impl Into<String>, tone: Tone) -> Self {
        self.badge = Some(badge.into());
        self.badge_tone = tone;
        self
    }

    pub fn action(mut self, command_id: impl Into<String>, payload_json: Option<String>) -> Self {
        self.action_command = Some(command_id.into());
        self.payload_json = payload_json;
        self
    }
}

/// Field type inside [`DeclarativeNode::Form`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormFieldKind {
    #[default]
    Text,
    Checkbox,
    Select,
}

/// Single form input inside [`DeclarativeNode::Form`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormField {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub kind: FormFieldKind,
    #[serde(default)]
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default)]
    pub options: Vec<String>,
}

impl FormField {
    pub fn text(name: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            label: label.into(),
            kind: FormFieldKind::Text,
            value: String::new(),
            placeholder: None,
            options: Vec::new(),
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }
}

/// Tree node rendered natively by Pawsh's declarative GPUI panel renderer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeclarativeNode {
    Text {
        text: String,
        #[serde(default)]
        tone: Tone,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        monospace: bool,
    },
    Badge {
        label: String,
        #[serde(default)]
        tone: Tone,
    },
    Button {
        id: String,
        label: String,
        action_command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload_json: Option<String>,
        #[serde(default)]
        tone: Tone,
        #[serde(default)]
        disabled: bool,
    },
    List {
        id: String,
        #[serde(default)]
        items: Vec<ListItem>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        empty_text: Option<String>,
    },
    Form {
        id: String,
        #[serde(default)]
        fields: Vec<FormField>,
        #[serde(default = "default_submit_label")]
        submit_label: String,
        submit_command: String,
    },
    Divider,
    Row {
        #[serde(default)]
        children: Vec<DeclarativeNode>,
    },
    Column {
        #[serde(default)]
        children: Vec<DeclarativeNode>,
    },
}

fn default_submit_label() -> String {
    "Submit".to_string()
}

impl DeclarativeNode {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            tone: Tone::Neutral,
            bold: false,
            monospace: false,
        }
    }

    pub fn heading(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            tone: Tone::Neutral,
            bold: true,
            monospace: false,
        }
    }

    pub fn code(text: impl Into<String>) -> Self {
        Self::Text {
            text: text.into(),
            tone: Tone::Accent,
            bold: false,
            monospace: true,
        }
    }

    pub fn badge(label: impl Into<String>, tone: Tone) -> Self {
        Self::Badge {
            label: label.into(),
            tone,
        }
    }

    pub fn button(
        id: impl Into<String>,
        label: impl Into<String>,
        action_command: impl Into<String>,
    ) -> Self {
        Self::Button {
            id: id.into(),
            label: label.into(),
            action_command: action_command.into(),
            payload_json: None,
            tone: Tone::Accent,
            disabled: false,
        }
    }

    pub fn list(id: impl Into<String>, items: Vec<ListItem>) -> Self {
        Self::List {
            id: id.into(),
            items,
            empty_text: None,
        }
    }

    pub fn form(
        id: impl Into<String>,
        fields: Vec<FormField>,
        submit_label: impl Into<String>,
        submit_command: impl Into<String>,
    ) -> Self {
        Self::Form {
            id: id.into(),
            fields,
            submit_label: submit_label.into(),
            submit_command: submit_command.into(),
        }
    }

    pub fn row(children: Vec<Self>) -> Self {
        Self::Row { children }
    }

    pub fn column(children: Vec<Self>) -> Self {
        Self::Column { children }
    }
}
