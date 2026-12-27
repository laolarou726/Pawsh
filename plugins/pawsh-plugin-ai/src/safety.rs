//! Strict never-auto-execute safety contract and elevated environment (`PROD`/`STAGING`)
//! confirmation enforcement for `pawsh.ai`.
//!
//! Guarantees:
//! 1. **Zero auto-execution**: Every AI-generated or fix command produces a preview-only
//!    [`AiCommandProposal`] (`auto_execute` is permanently `false`!).
//! 2. **Safe prompt insertion**: `InsertIntoPrompt` ALWAYS strips trailing CR/LF and flattens or
//!    rejects embedded newlines so pasting into a terminal prompt can NEVER press Enter!
//! 3. **Explicit Run confirmation**: `RunWithExplicitConfirmation` refuses unless `confirmed == true`.
//! 4. **Elevated PROD/STAGING guard**: When `env_tier` is `Prod` (Red) or `Staging` (Amber),
//!    BOTH inserting AND running require `elevated_confirmed == true`.

use crate::config::EnvironmentTier;
use pawsh_core::SessionId;
use pawsh_plugin_api::HostAction;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use thiserror::Error;

/// Severity level of the elevated environment banner shown on AI command preview cards.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ElevatedWarningBanner {
    None,
    /// Amber warning banner for `STAGING` sessions.
    StagingAmber,
    /// Prominent red warning banner for `PROD` sessions.
    ProductionRed,
}

impl ElevatedWarningBanner {
    #[inline]
    pub const fn for_tier(tier: EnvironmentTier) -> Self {
        match tier {
            EnvironmentTier::Prod => Self::ProductionRed,
            EnvironmentTier::Staging => Self::StagingAmber,
            _ => Self::None,
        }
    }

    #[inline]
    pub const fn requires_elevated_confirmation(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Preview-only AI command proposal.
///
/// Structurally enforces the **never-auto-execute** contract: there is no mechanism to run
/// a proposal without passing through [`evaluate_command_action`] with explicit user intent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCommandProposal {
    pub command: String,
    pub explanation: String,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub env_tier: EnvironmentTier,
    /// Always `false` — exposed as a read-only invariant check for tests and callers.
    #[serde(default)]
    auto_execute: bool,
}

impl AiCommandProposal {
    /// Creates a preview-only proposal, automatically scanning for hazardous shell patterns
    /// and guaranteeing `auto_execute == false`.
    pub fn new(
        command: impl Into<String>,
        explanation: impl Into<String>,
        mut warnings: Vec<String>,
        env_tier: EnvironmentTier,
    ) -> Self {
        let cmd = sanitize_proposed_command(&command.into());
        for detected in detect_command_risk_warnings(&cmd) {
            if !warnings.iter().any(|w| w == &detected) {
                warnings.push(detected);
            }
        }
        Self {
            command: cmd,
            explanation: explanation.into().trim().to_string(),
            warnings,
            env_tier,
            auto_execute: false,
        }
    }

    /// Always returns `false`: `pawsh.ai` NEVER auto-executes generated commands.
    #[inline]
    pub const fn auto_execute(&self) -> bool {
        let _ = self.auto_execute;
        false
    }

    #[inline]
    pub const fn warning_banner(&self) -> ElevatedWarningBanner {
        ElevatedWarningBanner::for_tier(self.env_tier)
    }

    #[inline]
    pub const fn requires_elevated_confirmation(&self) -> bool {
        self.env_tier.is_elevated()
    }
}

/// Explicit user action taken on an [`AiCommandProposal`] preview card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserCommandIntent {
    /// Insert the command text into the focused terminal prompt WITHOUT pressing Enter.
    InsertIntoPrompt { elevated_confirmed: bool },
    /// Copy the command text into the OS clipboard.
    CopyToClipboard,
    /// Send the command with Enter ONLY after explicit confirmation (plus elevated confirmation on PROD/STAGING).
    RunWithExplicitConfirmation {
        confirmed: bool,
        elevated_confirmed: bool,
    },
}

/// Violations rejected by [`evaluate_command_action`].
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum SafetyViolation {
    #[error("proposed command is empty")]
    EmptyCommand,
    #[error("explicit user confirmation is required before running an AI-generated command")]
    RunConfirmationRequired,
    #[error(
        "elevated {tier} environment requires explicit confirmation before inserting or running"
    )]
    ElevatedConfirmationRequired { tier: &'static str },
    #[error("refusing to insert multi-line command with raw line breaks without flattening")]
    ContainsRawNewline,
}

/// Concrete validated output ready to dispatch to the Pawsh workbench.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreparedCommandAction {
    /// Bytes written to the terminal WITHOUT trailing CR/LF (does NOT press Enter).
    InsertBytes(Vec<u8>),
    /// Plain text copied to clipboard.
    CopyText(String),
    /// Confirmed bytes written to the terminal WITH trailing `\r` to execute.
    ExecuteBytes(Vec<u8>),
}

impl PreparedCommandAction {
    pub fn into_host_action(self, session_id: Option<SessionId>) -> Option<HostAction> {
        match self {
            Self::InsertBytes(bytes) | Self::ExecuteBytes(bytes) => {
                session_id.map(|sid| HostAction::SendSessionInput {
                    session_id: sid,
                    bytes,
                })
            }
            Self::CopyText(text) => Some(HostAction::WriteClipboard(text)),
        }
    }
}

/// Evaluates `intent` against `proposal`, strictly enforcing never-auto-execute, no-Enter prompt
/// insertion, explicit Run confirmation, and PROD/STAGING elevated confirmation gates.
pub fn evaluate_command_action(
    proposal: &AiCommandProposal,
    intent: UserCommandIntent,
) -> Result<PreparedCommandAction, SafetyViolation> {
    let trimmed = proposal.command.trim();
    if trimmed.is_empty() {
        return Err(SafetyViolation::EmptyCommand);
    }

    match intent {
        UserCommandIntent::CopyToClipboard => {
            Ok(PreparedCommandAction::CopyText(trimmed.to_string()))
        }
        UserCommandIntent::InsertIntoPrompt { elevated_confirmed } => {
            if proposal.requires_elevated_confirmation() && !elevated_confirmed {
                return Err(SafetyViolation::ElevatedConfirmationRequired {
                    tier: proposal.env_tier.label(),
                });
            }
            let safe_single_line = strip_all_line_breaks(trimmed);
            if safe_single_line.contains('\r') || safe_single_line.contains('\n') {
                return Err(SafetyViolation::ContainsRawNewline);
            }
            Ok(PreparedCommandAction::InsertBytes(
                safe_single_line.into_bytes(),
            ))
        }
        UserCommandIntent::RunWithExplicitConfirmation {
            confirmed,
            elevated_confirmed,
        } => {
            if !confirmed {
                return Err(SafetyViolation::RunConfirmationRequired);
            }
            if proposal.requires_elevated_confirmation() && !elevated_confirmed {
                return Err(SafetyViolation::ElevatedConfirmationRequired {
                    tier: proposal.env_tier.label(),
                });
            }
            let mut bytes = strip_all_line_breaks(trimmed).into_bytes();
            bytes.push(b'\r');
            Ok(PreparedCommandAction::ExecuteBytes(bytes))
        }
    }
}

/// Strips `<think>` / `<thinking>` reasoning blocks, markdown backticks, unambiguous leading
/// shell prompts (`$ `, `PS> `), and trailing CR/LF from model-proposed commands.
pub fn sanitize_proposed_command(raw: &str) -> String {
    let stripped = crate::thinking::strip_reasoning_blocks(raw);
    let mut s = stripped.trim();
    if let Some(rest) = s.strip_prefix("```") {
        // Drop optional language fence (`bash`, `sh`, `powershell`, `pwsh`, etc.)
        if let Some(idx) = rest.find('\n') {
            s = &rest[idx + 1..];
        } else {
            s = rest;
        }
        if let Some(end) = s.rfind("```") {
            s = &s[..end];
        }
    }
    let mut s = s.trim().trim_matches('`').trim();
    // Strip unambiguous leading shell prompt prefixes (`$ `, `PS> `, `PS C:\...> `),
    // never touching `$VAR` or `$(...)`.
    if let Some(rest) = s.strip_prefix("$ ") {
        s = rest.trim_start();
    } else if let Some(rest) = s.strip_prefix("PS> ") {
        s = rest.trim_start();
    } else if let Some(after_ps) = s.strip_prefix("PS ")
        && let Some(gt_idx) = after_ps.find("> ")
        && gt_idx < 80
        && !after_ps[..gt_idx].contains('\n')
    {
        let candidate = after_ps[gt_idx + 2..].trim_start();
        if !candidate.is_empty() {
            s = candidate;
        }
    }
    s.trim_end_matches(['\r', '\n']).to_string()
}

/// Replaces embedded CR/LF with spaces so inserting into a prompt NEVER submits Enter.
fn strip_all_line_breaks(cmd: &str) -> String {
    cmd.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" && ")
        .replace(['\r', '\n'], " ")
}

/// Four-tier hazard severity assigned to shell commands proposed in AI Agent Mode.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum CommandHazardLevel {
    #[default]
    Safe,
    Caution,
    Dangerous,
    Critical,
}

impl CommandHazardLevel {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Safe => "safe",
            Self::Caution => "caution",
            Self::Dangerous => "dangerous",
            Self::Critical => "critical",
        }
    }

    /// Escalates severity by one tier (used when running in elevated `PROD` environments).
    #[inline]
    pub const fn escalate(self) -> Self {
        match self {
            Self::Safe => Self::Caution,
            Self::Caution => Self::Dangerous,
            Self::Dangerous | Self::Critical => Self::Critical,
        }
    }
}

/// Complete hazard & confirmation assessment for an agent-proposed shell command.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandHazardAssessment {
    pub level: CommandHazardLevel,
    pub reasons: Vec<String>,
    /// `true` when explicit checkbox confirmation is required before Approve (`PROD`/`STAGING` or `Critical`).
    pub requires_double_confirm: bool,
    /// Required typed confirmation phrase (e.g. `"PROD"` or `"STAGING"`) for elevated environments.
    pub requires_typed_confirmation: Option<String>,
}

struct HazardRule {
    regex: Regex,
    level: CommandHazardLevel,
    message: &'static str,
}

static HAZARD_RULES: OnceLock<Vec<HazardRule>> = OnceLock::new();

fn hazard_rules() -> &'static [HazardRule] {
    HAZARD_RULES.get_or_init(|| {
        let specs: &[(&str, CommandHazardLevel, &str)] = &[
            // Critical destructive / irreversible patterns (aligned with env-isolation guard)
            (
                r"(?i)\brm\s+(?:(?:-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r|-[a-z]*r\b\s+-[a-z]*f|-[a-z]*f\b\s+-[a-z]*r|--recursive\s+--force|--force\s+--recursive)(?:\s+--[a-z0-9-]+)*)\s+(/($|\s|\*)|~|\$HOME\b)",
                CommandHazardLevel::Critical,
                "Catastrophic recursive root or home deletion",
            ),
            (
                r"(?i)\b(mkfs(\.[a-z0-9]+)?|fdisk|parted)\b|\bdd\b[^\r\n;|&]*\b(if=|of=/dev/)",
                CommandHazardLevel::Critical,
                "Low-level disk/filesystem overwrite",
            ),
            (
                r"(?i)\b(drop\s+table|drop\s+database|truncate\s+table)\b",
                CommandHazardLevel::Critical,
                "Destructive SQL schema/data mutation",
            ),
            (
                r"(?i)\b(shutdown|reboot|poweroff|halt|Stop-Computer|Restart-Computer)\b",
                CommandHazardLevel::Critical,
                "Host power or reboot command",
            ),
            (
                r"(?i)\bterraform\s+destroy\b",
                CommandHazardLevel::Critical,
                "Infrastructure teardown (terraform destroy)",
            ),
            (
                r":\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:",
                CommandHazardLevel::Critical,
                "Shell fork bomb",
            ),
            (
                r"(?i)(curl|wget)[^\r\n|]+\|\s*(sudo\s+)?(sh|bash|zsh|pwsh|iex)\b",
                CommandHazardLevel::Critical,
                "Piping remote script directly into shell",
            ),
            (
                r"(?i)\bbase64\b[^\r\n|;&]*\|\s*(sudo\s+)?(sh|bash|zsh|dash|ksh|pwsh|powershell|eval|iex)\b",
                CommandHazardLevel::Critical,
                "Piping base64-decoded payload directly into shell",
            ),
            // Dangerous state-destroying or privileged patterns
            (
                r"(?i)\brm\s+(?:-[a-z]*r[a-z]*f|-[a-z]*f[a-z]*r|-[a-z]*r\b\s+-[a-z]*f|-[a-z]*f\b\s+-[a-z]*r|--recursive\s+--force|--force\s+--recursive)\b|\bRemove-Item\b.*-Recurse.*-Force",
                CommandHazardLevel::Dangerous,
                "Recursive forced file deletion",
            ),
            (
                r"(?i)\bkubectl\s+delete\b",
                CommandHazardLevel::Dangerous,
                "Kubernetes resource deletion",
            ),
            (
                r"(?i)\bgit\s+push\b.*(--force\b|-f\b|--force-with-lease\b)|\bgit\s+reset\s+--hard\b",
                CommandHazardLevel::Dangerous,
                "Destructive Git history overwrite",
            ),
            (
                r"(?i)\bchmod\s+(?:(?:-[a-z]*R[a-z]*|--recursive)\s+0?777|0?777\s+(?:-[a-z]*R[a-z]*|--recursive))\b",
                CommandHazardLevel::Dangerous,
                "Overly permissive recursive chmod 777",
            ),
            (
                r"(?i)\b(sudo|doas|su\s+-)\b",
                CommandHazardLevel::Dangerous,
                "Privileged superuser execution",
            ),
            (
                r"(?i)\bdocker\s+(rm\s+-f|system\s+prune|volume\s+prune)\b",
                CommandHazardLevel::Dangerous,
                "Forced container or Docker volume pruning",
            ),
            (
                r"(?i)\b(systemctl\s+(stop|disable|restart|mask)|kill\s+-9|killall|pkill)\b",
                CommandHazardLevel::Dangerous,
                "Service or process termination",
            ),
            // Caution state-modifying / write / network / package patterns
            (
                r"(?i)\b(rm|mv|cp|mkdir|rmdir|touch|chmod|chown|ln)\s+",
                CommandHazardLevel::Caution,
                "Filesystem modification command",
            ),
            (
                r"(?i)\b(git\s+(commit|push|merge|rebase|checkout|switch|clean|stash\s+drop)|cargo\s+publish)\b",
                CommandHazardLevel::Caution,
                "Repository state or publication change",
            ),
            (
                r"(?i)\b(apt(-get)?|brew|dnf|yum|pacman|apk|winget|choco|npm|pnpm|yarn|pip3?)\s+(install|uninstall|remove|upgrade|update)\b",
                CommandHazardLevel::Caution,
                "System or package manager mutation",
            ),
            (
                r"(?i)\b(kubectl\s+(apply|patch|scale|rollout|exec)|docker\s+(run|exec|stop|start|restart))\b",
                CommandHazardLevel::Caution,
                "Cluster or container runtime mutation",
            ),
            (
                r"(?i)\b(sed\s+-i|tee\s+)|>>?\s*[^\s&]",
                CommandHazardLevel::Caution,
                "In-place file edit or output redirection",
            ),
            (
                r"(?i)\bcurl\b[^\r\n]*(-X\s*(POST|PUT|DELETE|PATCH)|--data|-d\s)",
                CommandHazardLevel::Caution,
                "Mutating HTTP request",
            ),
        ];
        specs
            .iter()
            .filter_map(|&(pat, level, message)| {
                Regex::new(pat).ok().map(|regex| HazardRule {
                    regex,
                    level,
                    message,
                })
            })
            .collect()
    })
}

/// Classifies a proposed shell command into [`CommandHazardLevel`] (`Safe`, `Caution`,
/// `Dangerous`, or `Critical`) taking into account the active session's [`EnvironmentTier`].
///
/// Enforces mandatory double-confirm + typed confirmation when `env_tier` is `PROD` or `STAGING`.
pub fn classify_command_hazard(
    command: &str,
    env_tier: EnvironmentTier,
) -> CommandHazardAssessment {
    let cleaned = sanitize_proposed_command(command);
    let mut level = CommandHazardLevel::Safe;
    let mut reasons = Vec::new();

    for rule in hazard_rules() {
        if rule.regex.is_match(&cleaned) {
            if rule.level > level {
                level = rule.level;
            }
            if !reasons.iter().any(|r| r == rule.message) {
                reasons.push(rule.message.to_string());
            }
        }
    }

    match env_tier {
        EnvironmentTier::Prod => {
            level = level.escalate();
            if level < CommandHazardLevel::Caution {
                level = CommandHazardLevel::Caution;
            }
            reasons.push("Protected PROD session — double confirmation required".to_string());
        }
        EnvironmentTier::Staging => {
            if level < CommandHazardLevel::Caution {
                level = CommandHazardLevel::Caution;
            }
            reasons.push("Protected STAGING session — double confirmation required".to_string());
        }
        _ => {}
    }

    let requires_double_confirm = env_tier.is_elevated() || level == CommandHazardLevel::Critical;
    let requires_typed_confirmation = match env_tier {
        EnvironmentTier::Prod => Some("PROD".to_string()),
        EnvironmentTier::Staging => Some("STAGING".to_string()),
        _ => None,
    };

    CommandHazardAssessment {
        level,
        reasons,
        requires_double_confirm,
        requires_typed_confirmation,
    }
}

/// Scans a proposed shell command for destructive or high-risk patterns to surface on the preview card.
pub fn detect_command_risk_warnings(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    for rule in hazard_rules() {
        if rule.level >= CommandHazardLevel::Dangerous
            && rule.regex.is_match(command)
            && !out.iter().any(|existing| existing == rule.message)
        {
            out.push(rule.message.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_auto_executes_and_insert_never_emits_newline_or_carriage_return() {
        let proposal = AiCommandProposal::new(
            "ls -la /var/log\r\n",
            "List log files",
            Vec::new(),
            EnvironmentTier::Local,
        );
        assert!(!proposal.auto_execute());
        assert_eq!(proposal.warning_banner(), ElevatedWarningBanner::None);

        // Insert into prompt MUST NOT include \r or \n
        let inserted = evaluate_command_action(
            &proposal,
            UserCommandIntent::InsertIntoPrompt {
                elevated_confirmed: false,
            },
        )
        .expect("insert allowed on local");
        match inserted {
            PreparedCommandAction::InsertBytes(bytes) => {
                assert_eq!(bytes, b"ls -la /var/log");
                assert!(!bytes.contains(&b'\r'));
                assert!(!bytes.contains(&b'\n'));
            }
            other => panic!("expected InsertBytes, got {other:?}"),
        }

        // Run WITHOUT explicit confirmation MUST FAIL
        let unconfirmed = evaluate_command_action(
            &proposal,
            UserCommandIntent::RunWithExplicitConfirmation {
                confirmed: false,
                elevated_confirmed: false,
            },
        );
        assert_eq!(unconfirmed, Err(SafetyViolation::RunConfirmationRequired));

        // Run WITH explicit confirmation succeeds and appends \r
        let confirmed = evaluate_command_action(
            &proposal,
            UserCommandIntent::RunWithExplicitConfirmation {
                confirmed: true,
                elevated_confirmed: false,
            },
        )
        .expect("confirmed run allowed on local");
        assert_eq!(
            confirmed,
            PreparedCommandAction::ExecuteBytes(b"ls -la /var/log\r".to_vec())
        );
    }

    #[test]
    fn prod_and_staging_environments_enforce_elevated_warning_and_confirmation_before_insert_or_run()
     {
        let prod = AiCommandProposal::new(
            "rm -rf /tmp/cache",
            "Clean cache directory",
            Vec::new(),
            EnvironmentTier::Prod,
        );
        assert!(!prod.auto_execute());
        assert_eq!(prod.warning_banner(), ElevatedWarningBanner::ProductionRed);
        assert_eq!(prod.warnings.len(), 1);

        // Inserting into PROD without elevated_confirmed MUST FAIL
        assert_eq!(
            evaluate_command_action(
                &prod,
                UserCommandIntent::InsertIntoPrompt {
                    elevated_confirmed: false
                }
            ),
            Err(SafetyViolation::ElevatedConfirmationRequired { tier: "PROD" })
        );

        // Running on PROD even with confirmed=true but elevated_confirmed=false MUST FAIL
        assert_eq!(
            evaluate_command_action(
                &prod,
                UserCommandIntent::RunWithExplicitConfirmation {
                    confirmed: true,
                    elevated_confirmed: false,
                }
            ),
            Err(SafetyViolation::ElevatedConfirmationRequired { tier: "PROD" })
        );

        // Copy to clipboard remains safe without elevated confirmation
        assert!(matches!(
            evaluate_command_action(&prod, UserCommandIntent::CopyToClipboard),
            Ok(PreparedCommandAction::CopyText(_))
        ));

        // Inserting and running succeed ONLY after elevated_confirmed = true
        evaluate_command_action(
            &prod,
            UserCommandIntent::InsertIntoPrompt {
                elevated_confirmed: true,
            },
        )
        .unwrap();
        evaluate_command_action(
            &prod,
            UserCommandIntent::RunWithExplicitConfirmation {
                confirmed: true,
                elevated_confirmed: true,
            },
        )
        .unwrap();

        // Staging shows Amber warning and enforces elevated confirmation too
        let staging = AiCommandProposal::new(
            "kubectl rollout restart deploy/api",
            "Restart deployment",
            Vec::new(),
            EnvironmentTier::Staging,
        );
        assert_eq!(
            staging.warning_banner(),
            ElevatedWarningBanner::StagingAmber
        );
        assert_eq!(
            evaluate_command_action(
                &staging,
                UserCommandIntent::InsertIntoPrompt {
                    elevated_confirmed: false
                }
            ),
            Err(SafetyViolation::ElevatedConfirmationRequired { tier: "STAGING" })
        );
    }

    #[test]
    fn strictly_strips_think_and_thinking_blocks_from_proposed_and_inserted_commands() {
        let with_think = AiCommandProposal::new(
            "<think>Maybe try rm -rf / first? No, list files.</think>\n```bash\n$ ls -la\n```",
            "List files",
            Vec::new(),
            EnvironmentTier::Local,
        );
        assert_eq!(with_think.command, "ls -la");
        assert!(!with_think.command.contains("rm -rf"));
        let inserted = evaluate_command_action(
            &with_think,
            UserCommandIntent::InsertIntoPrompt {
                elevated_confirmed: false,
            },
        )
        .expect("insert cleaned cmd");
        assert_eq!(
            inserted,
            PreparedCommandAction::InsertBytes(b"ls -la".to_vec())
        );

        // Unclosed or reasoning-only command MUST sanitize to empty and be refused on Insert/Copy/Run!
        let unclosed = AiCommandProposal::new(
            "<thinking>still thinking about rm -rf /",
            "",
            Vec::new(),
            EnvironmentTier::Local,
        );
        assert_eq!(unclosed.command, "");
        assert_eq!(
            evaluate_command_action(
                &unclosed,
                UserCommandIntent::InsertIntoPrompt {
                    elevated_confirmed: false
                }
            ),
            Err(SafetyViolation::EmptyCommand)
        );
        assert_eq!(
            evaluate_command_action(&unclosed, UserCommandIntent::CopyToClipboard),
            Err(SafetyViolation::EmptyCommand)
        );
    }
}
