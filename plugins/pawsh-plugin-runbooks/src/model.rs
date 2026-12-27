//! Domain types, parameter aggregation, curated starter runbooks, and persisted preferences for
//! `pawsh.runbooks`.

use pawsh_core::{TemplateVarSpec, extract_interactive_vars, unix_epoch_ms};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use uuid::Uuid;

/// Hard size cap for imported Markdown runbooks, Warp workflow YAML files, and local JSON store (4 MiB).
pub const MAX_RUNBOOK_FILE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum number of executable steps permitted inside a single runbook.
pub const MAX_RUNBOOK_STEPS: usize = 256;

/// Maximum number of runbooks stored in a library or sync bundle.
pub const MAX_RUNBOOKS_COUNT: usize = 1_024;

/// Default right-docked Runbooks drawer width in logical pixels (at 1.0x UI scale).
pub const DEFAULT_DRAWER_WIDTH_PX: f32 = 390.0;
pub const MIN_DRAWER_WIDTH_PX: f32 = 280.0;
pub const MAX_DRAWER_WIDTH_PX: f32 = 580.0;

/// Origin format of a stored runbook (surfaced as a compact badge in the drawer).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunbookSourceFormat {
    #[default]
    NativeMarkdown,
    WarpYaml,
    Builtin,
    Manual,
}

impl RunbookSourceFormat {
    #[must_use]
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::NativeMarkdown => "MD",
            Self::WarpYaml => "WARP",
            Self::Builtin => "STARTER",
            Self::Manual => "CUSTOM",
        }
    }
}

/// Conflict resolution policy when importing runbooks whose name or ID collides with an existing one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunbookImportConflictPolicy {
    /// Keep existing runbook and skip colliding incoming entries.
    Skip,
    /// Replace existing runbook in place.
    Overwrite,
    /// Import colliding entries under a unique suffixed name (`"Name (2)"`).
    #[default]
    Rename,
}

impl RunbookImportConflictPolicy {
    pub const ALL: [Self; 3] = [Self::Rename, Self::Skip, Self::Overwrite];

    #[must_use]
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&p| p == self).unwrap_or(0)
    }

    #[must_use]
    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or_default()
    }
}

/// Transient per-step execution status tracked in the drawer session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StepRunStatus {
    #[default]
    Idle,
    Copied,
    Inserted,
    Executed,
}

/// Parameter metadata declared explicitly (e.g. from Warp YAML `arguments` or frontmatter)
/// and/or inferred from `{{var|...}}` placeholders across all steps in a runbook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunbookParam {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

impl RunbookParam {
    #[must_use]
    pub fn from_var_spec(spec: TemplateVarSpec) -> Self {
        Self {
            name: spec.name,
            prompt: spec.prompt,
            default_value: spec.default_value,
            choices: spec.choices,
        }
    }

    #[must_use]
    pub fn display_label(&self) -> &str {
        self.prompt
            .as_deref()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or(&self.name)
    }

    #[must_use]
    pub fn is_choice(&self) -> bool {
        !self.choices.is_empty()
    }

    #[must_use]
    pub fn effective_default(&self) -> &str {
        self.default_value
            .as_deref()
            .or_else(|| self.choices.first().map(String::as_str))
            .unwrap_or("")
    }
}

/// Single ordered executable step inside a [`Runbook`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunbookStep {
    #[serde(default = "new_step_id")]
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default = "default_shell_language")]
    pub language: String,
    pub command: String,
}

fn new_step_id() -> String {
    Uuid::new_v4().simple().to_string()
}

fn default_shell_language() -> String {
    "bash".to_string()
}

impl RunbookStep {
    #[must_use]
    pub fn new(
        title: impl Into<String>,
        notes: impl Into<String>,
        language: impl Into<String>,
        command: impl Into<String>,
    ) -> Self {
        let lang = language.into();
        Self {
            id: new_step_id(),
            title: title.into(),
            notes: notes.into(),
            language: if lang.trim().is_empty() {
                default_shell_language()
            } else {
                lang.trim().to_string()
            },
            command: command.into(),
        }
    }
}

/// Interactive multi-step terminal runbook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runbook {
    #[serde(default = "new_runbook_id")]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default)]
    pub source_format: RunbookSourceFormat,
    #[serde(default)]
    pub params: Vec<RunbookParam>,
    #[serde(default)]
    pub steps: Vec<RunbookStep>,
    #[serde(default)]
    pub updated_at_ms: u64,
}

fn new_runbook_id() -> String {
    Uuid::new_v4().simple().to_string()
}

impl Runbook {
    /// Returns the ordered, deduplicated list of effective interactive parameters combining
    /// explicitly declared [`Self::params`] (e.g. Warp `arguments`) with every placeholder
    /// discovered across [`Self::steps`].
    #[must_use]
    pub fn effective_params(&self) -> Vec<RunbookParam> {
        let mut order: Vec<String> = Vec::new();
        let mut by_name: HashMap<String, RunbookParam> = HashMap::new();

        for declared in &self.params {
            let key = declared.name.trim();
            if key.is_empty() {
                continue;
            }
            if !by_name.contains_key(key) {
                order.push(key.to_string());
                by_name.insert(key.to_string(), declared.clone());
            }
        }

        let empty_defaults = BTreeMap::new();
        for step in &self.steps {
            for spec in extract_interactive_vars(&step.command, &empty_defaults) {
                if let Some(existing) = by_name.get_mut(&spec.name) {
                    if existing.prompt.is_none() && spec.prompt.is_some() {
                        existing.prompt = spec.prompt;
                    }
                    if existing.choices.is_empty() && !spec.choices.is_empty() {
                        existing.choices = spec.choices;
                    }
                    if existing.default_value.is_none() && spec.default_value.is_some() {
                        existing.default_value = spec.default_value;
                    }
                } else {
                    order.push(spec.name.clone());
                    by_name.insert(spec.name.clone(), RunbookParam::from_var_spec(spec));
                }
            }
        }

        order
            .into_iter()
            .filter_map(|name| by_name.remove(&name))
            .collect()
    }

    /// Returns default parameter values map derived from [`Self::effective_params`].
    #[must_use]
    pub fn default_param_values(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for param in self.effective_params() {
            let def = param.effective_default().to_string();
            if !def.is_empty() {
                map.insert(param.name, def);
            }
        }
        map
    }

    /// Returns `true` if `query` (case-insensitive multi-token substring) matches this runbook's
    /// name, description, tags, author, or any step title/command.
    #[must_use]
    pub fn matches_filter(&self, query: &str, active_tag: Option<&str>) -> bool {
        if let Some(tag) = active_tag
            && !tag.is_empty()
            && !self.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
        {
            return false;
        }
        let tokens: Vec<String> = query
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return true;
        }
        let mut haystack = format!(
            "{} {} {} {}",
            self.name,
            self.description,
            self.tags.join(" "),
            self.author.as_deref().unwrap_or("")
        );
        for step in &self.steps {
            haystack.push(' ');
            haystack.push_str(&step.title);
            haystack.push(' ');
            haystack.push_str(&step.command);
        }
        let lower = haystack.to_ascii_lowercase();
        tokens.iter().all(|tok| lower.contains(tok))
    }
}

/// Parses comma-separated tags cleanly, trimming whitespace and deduplicating case-insensitively.
#[must_use]
pub fn parse_tags_csv(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split(',') {
        let trimmed = part.trim();
        if !trimmed.is_empty() && !out.iter().any(|t: &String| t.eq_ignore_ascii_case(trimmed)) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// Lightweight TOML preferences stored under `[plugins.settings."pawsh.runbooks"]` in `config.toml`.
///
/// The actual runbooks collection lives in `<config_root>/runbooks.json` so large Markdown
/// runbooks never bloat `config.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunbooksConfig {
    #[serde(default)]
    pub drawer_open: bool,
    #[serde(default = "default_drawer_width")]
    pub drawer_width_px: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_runbook_id: Option<String>,
    #[serde(default)]
    pub conflict_policy: RunbookImportConflictPolicy,
}

const fn default_drawer_width() -> f32 {
    DEFAULT_DRAWER_WIDTH_PX
}

impl Default for RunbooksConfig {
    fn default() -> Self {
        Self {
            drawer_open: false,
            drawer_width_px: DEFAULT_DRAWER_WIDTH_PX,
            selected_runbook_id: None,
            conflict_policy: RunbookImportConflictPolicy::Rename,
        }
    }
}

impl RunbooksConfig {
    #[must_use]
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let mut cfg = raw
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.drawer_width_px = cfg
            .drawer_width_px
            .clamp(MIN_DRAWER_WIDTH_PX, MAX_DRAWER_WIDTH_PX);
        cfg
    }
}

/// Curated starter runbooks seeded when no persisted `runbooks.json` exists yet.
#[must_use]
pub fn default_starter_runbooks() -> Vec<Runbook> {
    let now = unix_epoch_ms();
    vec![
        Runbook {
            id: "builtin.deploy.rollout".to_string(),
            name: "Deploy Service Rollout".to_string(),
            description: "Step-by-step parameterized deployment verification and rollout checklist."
                .to_string(),
            tags: vec!["deploy".into(), "kubernetes".into(), "ops".into()],
            author: Some("Pawsh".to_string()),
            source_format: RunbookSourceFormat::Builtin,
            params: Vec::new(),
            steps: vec![
                RunbookStep {
                    id: "builtin.deploy.rollout.step1".to_string(),
                    title: "Inspect cluster context and target pods".to_string(),
                    notes: "Confirm the active cluster and inspect current pod readiness before applying changes."
                        .to_string(),
                    language: "bash".to_string(),
                    command: "kubectl --context {{env|Environment|choice:dev,staging,prod|dev}} -n {{namespace|Namespace|default}} get pods -l app={{service|Service name|api}}"
                        .to_string(),
                },
                RunbookStep {
                    id: "builtin.deploy.rollout.step2".to_string(),
                    title: "Trigger rolling restart".to_string(),
                    notes: "Restarts pods gracefully in the selected environment (guarded on staging/prod sessions)."
                        .to_string(),
                    language: "bash".to_string(),
                    command: "kubectl --context {{env}} -n {{namespace}} rollout restart deployment/{{service}}"
                        .to_string(),
                },
                RunbookStep {
                    id: "builtin.deploy.rollout.step3".to_string(),
                    title: "Watch rollout completion".to_string(),
                    notes: "Blocks until all replicas report Ready or the rollout times out."
                        .to_string(),
                    language: "bash".to_string(),
                    command: "kubectl --context {{env}} -n {{namespace}} rollout status deployment/{{service}} --timeout=180s"
                        .to_string(),
                },
            ],
            updated_at_ms: now,
        },
        Runbook {
            id: "builtin.ops.host_triage".to_string(),
            name: "Server Health Triage".to_string(),
            description: "Read-only diagnostics for CPU, disk pressure, and recent service logs on a remote host."
                .to_string(),
            tags: vec!["triage".into(), "linux".into(), "ssh".into()],
            author: Some("Pawsh".to_string()),
            source_format: RunbookSourceFormat::Builtin,
            params: Vec::new(),
            steps: vec![
                RunbookStep {
                    id: "builtin.ops.host_triage.step1".to_string(),
                    title: "Check uptime, memory, and disk usage".to_string(),
                    notes: "Captures load averages, available RAM, and mounted filesystem utilization for {{host}}."
                        .to_string(),
                    language: "sh".to_string(),
                    command: "echo '=== {{host}} ({{date}}) ===' && uptime && free -h && df -hT"
                        .to_string(),
                },
                RunbookStep {
                    id: "builtin.ops.host_triage.step2".to_string(),
                    title: "Tail systemd service logs".to_string(),
                    notes: "Inspects the latest log lines for the target systemd unit."
                        .to_string(),
                    language: "sh".to_string(),
                    command: "journalctl -u {{unit|Systemd unit|nginx}} -n {{lines|Line count|100}} --no-pager"
                        .to_string(),
                },
            ],
            updated_at_ms: now,
        },
        Runbook {
            id: "builtin.git.release_check".to_string(),
            name: "Git Release Pre-Flight".to_string(),
            description: "Verify clean working tree, inspect recent commits, and prepare a release tag."
                .to_string(),
            tags: vec!["git".into(), "release".into()],
            author: Some("Pawsh".to_string()),
            source_format: RunbookSourceFormat::Builtin,
            params: Vec::new(),
            steps: vec![
                RunbookStep {
                    id: "builtin.git.release_check.step1".to_string(),
                    title: "Inspect git status and recent commits".to_string(),
                    notes: "Ensure no untracked changes exist in {{cwd}} before tagging."
                        .to_string(),
                    language: "bash".to_string(),
                    command: "git status -sb && git log -n 10 --oneline".to_string(),
                },
                RunbookStep {
                    id: "builtin.git.release_check.step2".to_string(),
                    title: "Create annotated release tag".to_string(),
                    notes: "Creates an annotated tag locally without pushing.".to_string(),
                    language: "bash".to_string(),
                    command: "git tag -a {{version|Release tag|v1.0.0}} -m 'Release {{version}} ({{date}})'"
                        .to_string(),
                },
            ],
            updated_at_ms: now,
        },
    ]
}
