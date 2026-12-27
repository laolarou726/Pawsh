//! Validated declarative UI schema (`DECLARATIVE_UI` capability) for external WASM and Lua
//! plugins, rendered natively in Pawsh's GPUI workbench using Pawsh design tokens.

use crate::api::{ExternalTone, RuntimeError};
use pawsh_core::PluginId;
use serde::{Deserialize, Deserializer, Serialize};

/// Deserializes a JSON sequence OR an empty JSON object `{}` (common when Lua tables are
/// empty, because Lua does not distinguish empty arrays from empty maps).
fn deserialize_vec_or_empty_map<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum SeqOrEmptyMap<T> {
        Seq(Vec<T>),
        EmptyMap(serde_json::Map<String, serde_json::Value>),
    }
    match SeqOrEmptyMap::<T>::deserialize(deserializer)? {
        SeqOrEmptyMap::Seq(v) => Ok(v),
        SeqOrEmptyMap::EmptyMap(map) if map.is_empty() => Ok(Vec::new()),
        SeqOrEmptyMap::EmptyMap(_) => Err(serde::de::Error::custom(
            "expected a list (or empty Lua table {})",
        )),
    }
}

/// Maximum allowed nesting depth for `Row` / `Column` containers in a declarative panel.
pub const MAX_DECLARATIVE_UI_DEPTH: usize = 8;
/// Maximum total nodes permitted across a single declarative panel.
pub const MAX_DECLARATIVE_UI_NODES: usize = 256;
/// Maximum UTF-8 byte length for any single text/label/value field.
pub const MAX_DECLARATIVE_TEXT_BYTES: usize = 4096;

/// Surface placement requested by an external plugin declarative panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclarativePlacement {
    #[default]
    RightDrawer,
    BottomPanel,
    Modal,
}

/// Interactive row item inside [`DeclarativeNode::List`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativeListItem {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub badge: Option<String>,
    #[serde(default)]
    pub badge_tone: ExternalTone,
    #[serde(default)]
    pub action_command: Option<String>,
    #[serde(default)]
    pub payload_json: Option<String>,
}

/// Field control kind inside [`DeclarativeNode::Form`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeclarativeFormFieldKind {
    #[default]
    Text,
    Checkbox,
    Select,
}

/// Single form input inside [`DeclarativeNode::Form`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativeFormField {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub kind: DeclarativeFormFieldKind,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub placeholder: Option<String>,
    #[serde(default, deserialize_with = "deserialize_vec_or_empty_map")]
    pub options: Vec<String>,
}

/// Single node in an external plugin's declarative UI tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DeclarativeNode {
    Text {
        text: String,
        #[serde(default)]
        tone: ExternalTone,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        monospace: bool,
    },
    Badge {
        label: String,
        #[serde(default)]
        tone: ExternalTone,
    },
    Button {
        id: String,
        label: String,
        action_command: String,
        #[serde(default)]
        payload_json: Option<String>,
        #[serde(default)]
        tone: ExternalTone,
        #[serde(default)]
        disabled: bool,
    },
    List {
        id: String,
        #[serde(default, deserialize_with = "deserialize_vec_or_empty_map")]
        items: Vec<DeclarativeListItem>,
        #[serde(default)]
        empty_text: Option<String>,
    },
    Form {
        id: String,
        #[serde(default, deserialize_with = "deserialize_vec_or_empty_map")]
        fields: Vec<DeclarativeFormField>,
        #[serde(default = "default_submit_label")]
        submit_label: String,
        submit_command: String,
    },
    Divider,
    Row {
        #[serde(default, deserialize_with = "deserialize_vec_or_empty_map")]
        children: Vec<DeclarativeNode>,
    },
    Column {
        #[serde(default, deserialize_with = "deserialize_vec_or_empty_map")]
        children: Vec<DeclarativeNode>,
    },
}

fn default_submit_label() -> String {
    "Submit".to_string()
}

/// Complete declarative UI panel contributed by an external plugin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclarativePanel {
    pub id: String,
    #[serde(default = "default_owner")]
    pub owner: PluginId,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub placement: DeclarativePlacement,
    #[serde(default, deserialize_with = "deserialize_vec_or_empty_map")]
    pub nodes: Vec<DeclarativeNode>,
}

fn default_owner() -> PluginId {
    PluginId::from("external.unknown")
}

/// Validates node bounds, text lengths, and nesting depth for a [`DeclarativePanel`].
pub fn validate_declarative_panel(panel: &DeclarativePanel) -> Result<(), RuntimeError> {
    if panel.id.trim().is_empty() || panel.title.trim().is_empty() {
        return Err(RuntimeError::InvalidArgument(
            "declarative panel requires non-empty `id` and `title`".to_string(),
        ));
    }
    check_text_len("panel.title", &panel.title)?;
    if let Some(ref sub) = panel.subtitle {
        check_text_len("panel.subtitle", sub)?;
    }
    let mut node_count = 0usize;
    for node in &panel.nodes {
        validate_node(node, 1, &mut node_count)?;
    }
    Ok(())
}

fn check_text_len(field: &str, value: &str) -> Result<(), RuntimeError> {
    if value.len() > MAX_DECLARATIVE_TEXT_BYTES {
        return Err(RuntimeError::InvalidArgument(format!(
            "declarative UI `{field}` exceeds maximum length ({MAX_DECLARATIVE_TEXT_BYTES} bytes)"
        )));
    }
    Ok(())
}

fn validate_node(
    node: &DeclarativeNode,
    depth: usize,
    node_count: &mut usize,
) -> Result<(), RuntimeError> {
    if depth > MAX_DECLARATIVE_UI_DEPTH {
        return Err(RuntimeError::InvalidArgument(format!(
            "declarative UI nesting exceeded maximum depth ({MAX_DECLARATIVE_UI_DEPTH})"
        )));
    }
    *node_count = node_count.saturating_add(1);
    if *node_count > MAX_DECLARATIVE_UI_NODES {
        return Err(RuntimeError::InvalidArgument(format!(
            "declarative UI exceeded maximum node count ({MAX_DECLARATIVE_UI_NODES})"
        )));
    }
    match node {
        DeclarativeNode::Text { text, .. } => check_text_len("text", text),
        DeclarativeNode::Badge { label, .. } => check_text_len("badge.label", label),
        DeclarativeNode::Button {
            id,
            label,
            action_command,
            payload_json,
            ..
        } => {
            if id.trim().is_empty() || label.trim().is_empty() || action_command.trim().is_empty() {
                return Err(RuntimeError::InvalidArgument(
                    "declarative button requires non-empty `id`, `label`, and `action_command`"
                        .to_string(),
                ));
            }
            check_text_len("button.label", label)?;
            if let Some(payload) = payload_json {
                check_text_len("button.payload_json", payload)?;
            }
            Ok(())
        }
        DeclarativeNode::List {
            id,
            items,
            empty_text,
        } => {
            if id.trim().is_empty() {
                return Err(RuntimeError::InvalidArgument(
                    "declarative list requires non-empty `id`".to_string(),
                ));
            }
            if items.len() > 128 {
                return Err(RuntimeError::InvalidArgument(
                    "declarative list exceeds maximum of 128 items".to_string(),
                ));
            }
            for item in items {
                check_text_len("list.item.title", &item.title)?;
                if let Some(ref sub) = item.subtitle {
                    check_text_len("list.item.subtitle", sub)?;
                }
            }
            if let Some(empty) = empty_text {
                check_text_len("list.empty_text", empty)?;
            }
            Ok(())
        }
        DeclarativeNode::Form {
            id,
            fields,
            submit_label,
            submit_command,
        } => {
            if id.trim().is_empty() || submit_command.trim().is_empty() {
                return Err(RuntimeError::InvalidArgument(
                    "declarative form requires non-empty `id` and `submit_command`".to_string(),
                ));
            }
            if fields.len() > 32 {
                return Err(RuntimeError::InvalidArgument(
                    "declarative form exceeds maximum of 32 fields".to_string(),
                ));
            }
            check_text_len("form.submit_label", submit_label)?;
            for f in fields {
                if f.name.trim().is_empty() || f.label.trim().is_empty() {
                    return Err(RuntimeError::InvalidArgument(
                        "declarative form field requires non-empty `name` and `label`".to_string(),
                    ));
                }
                check_text_len("form.field.label", &f.label)?;
                check_text_len("form.field.value", &f.value)?;
            }
            Ok(())
        }
        DeclarativeNode::Divider => Ok(()),
        DeclarativeNode::Row { children } | DeclarativeNode::Column { children } => {
            for child in children {
                validate_node(child, depth + 1, node_count)?;
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_declarative_panel_and_rejects_excessive_nesting() {
        let valid = DeclarativePanel {
            id: "notes".to_string(),
            owner: PluginId::from("com.example.notes"),
            title: "Quick Notes".to_string(),
            subtitle: Some("Session scratchpad".to_string()),
            placement: DeclarativePlacement::RightDrawer,
            nodes: vec![
                DeclarativeNode::Badge {
                    label: "3 notes".to_string(),
                    tone: ExternalTone::Accent,
                },
                DeclarativeNode::Form {
                    id: "add_form".to_string(),
                    fields: vec![DeclarativeFormField {
                        name: "body".to_string(),
                        label: "Note".to_string(),
                        kind: DeclarativeFormFieldKind::Text,
                        value: String::new(),
                        placeholder: Some("Write a note...".to_string()),
                        options: Vec::new(),
                    }],
                    submit_label: "Add".to_string(),
                    submit_command: "ext.notes.add".to_string(),
                },
            ],
        };
        validate_declarative_panel(&valid).unwrap();

        // Nesting beyond MAX_DECLARATIVE_UI_DEPTH must fail cleanly.
        let mut deep = DeclarativeNode::Divider;
        for _ in 0..=MAX_DECLARATIVE_UI_DEPTH {
            deep = DeclarativeNode::Column {
                children: vec![deep],
            };
        }
        let invalid = DeclarativePanel {
            nodes: vec![deep],
            ..valid
        };
        assert!(matches!(
            validate_declarative_panel(&invalid),
            Err(RuntimeError::InvalidArgument(_))
        ));
    }
}
