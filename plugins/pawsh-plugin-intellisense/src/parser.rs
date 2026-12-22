//! Dialect-aware shell tokenizer, active command-line parser, replacement span calculator,
//! and shell-safe escaping utilities.
//!
//! Handles:
//! - Dialect-specific escaping (`\` in POSIX/Fish, `` ` `` in PowerShell, `^` in CMD) so Windows
//!   paths (`C:\Users\foo`, `.\src`, `..\`) are preserved intact without backslash stripping.
//! - Balanced subshells & command substitutions (`(...)`, `$(...)`, `` `...` ``): closed
//!   substitutions remain single arguments, while unclosed ones scope the active segment inside.
//! - Command separators (`|`, `|&`, `&&`, `||`, `;`, `&`) without falsely splitting FD
//!   redirections (`2>&1`, `>&2`, `<&-`, `&>`).
//! - Redirection separation (`>foo.txt`, `>> log.txt`, `2>err.log`).
//! - Leading `KEY=VALUE` env assignments and command wrappers (`sudo`, `doas`, `env`, `time`,
//!   `nohup`, `nice`, `watch`, `command`, `builtin`, `exec`, `timeout`, `xargs`, `strace`,
//!   `setsid`, `stdbuf`, `wsl`) with per-wrapper flag/arg arity.
//! - Inline flag values (`--output=ya`), space-separated flag values (via caller-supplied
//!   per-command arity predicate), short flag clusters (`-xzf`), `--` end-of-options markers,
//!   and environment variable references (`$VAR`, `${VAR`, `$env:VAR`, `%VAR`).

use crate::types::{CompletionItem, ShellDialect, strip_windows_exec_ext};

/// Active quote context enclosing the cursor at the end of the line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum QuoteState {
    #[default]
    None,
    Single,
    Double,
}

/// Syntax variant of an environment variable reference being completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EnvVarStyle {
    /// `$VAR` (POSIX, Fish, PowerShell).
    Dollar,
    /// `${VAR` (POSIX, PowerShell).
    DollarBrace,
    /// `$env:VAR` (PowerShell).
    PowerShellEnv,
    /// `%VAR` (Windows CMD).
    CmdPercent,
}

/// A scanned token within the active simple command segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellToken {
    pub start_byte: usize,
    pub end_byte: usize,
    pub raw: String,
    pub unquoted: String,
    pub quote_state: QuoteState,
    /// `true` when the token began with or contained shell quotes.
    pub was_quoted: bool,
    /// `true` when this token is a file redirection operator (`>`, `>>`, `<`, `2>`, `&>`, etc.).
    pub is_redirection_op: bool,
    /// `true` when this token is a file-descriptor duplication/close (`2>&1`, `>&2`, `<&-`).
    pub is_fd_dup: bool,
}

/// A flag already entered earlier on the active command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnteredFlag {
    pub flag: String,
    pub inline_value: Option<String>,
}

/// Structural classification of the token currently at the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActiveTokenKind {
    /// First non-env, non-wrapper token (executable or builtin name).
    Command,
    /// Subcommand or positional argument following a resolved command.
    SubcommandOrArg {
        /// Count of non-flag, non-redirection completed tokens after `command_name`
        /// (pre-spec heuristic; engine refines with exact per-flag arity).
        raw_positional_index: usize,
    },
    /// Long option (`--...`), bare `-`, or PowerShell `-Param`.
    LongFlag { prefix: String },
    /// Single-dash short flag or cluster (`-l`, `-la`, `-xzvf`, or single-dash flags like `-name`).
    ShortFlagCluster {
        raw: String,
        flags_before_cursor: Vec<char>,
    },
    /// Value argument for a flag — inline (`--output=ya`) or separated (`--output ya` / `-xzf `).
    FlagValue {
        flag_token: String,
        /// Byte offset of `=` for inline `--flag=val`; `None` for space-separated values.
        eq_byte_offset: Option<usize>,
        value_prefix: String,
        value_start_byte: usize,
    },
    /// Environment variable reference (`$HOME`, `${PA`, `$env:US`, `%PA`).
    EnvVar {
        sigil_start_byte: usize,
        style: EnvVarStyle,
        prefix: String,
    },
    /// Path target for an I/O redirection (`>foo.txt`, `>> `, `2>err`).
    RedirTarget {
        op: String,
        path_prefix: String,
        path_start_byte: usize,
    },
    /// Cursor follows a standalone `--` end-of-options marker (flags must NOT be suggested).
    AfterDoubleDash { prefix: String },
}

/// Fully parsed command-line state ending at the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCommandLine {
    pub dialect: ShellDialect,
    /// Byte offset where the active simple command segment begins (after leading whitespace).
    pub segment_start_byte: usize,
    /// Exact raw slice of the active simple command segment up to the cursor.
    pub segment_raw: String,
    /// Byte offset where the active token starts (or `line.len()` when following trailing space).
    pub token_start_byte: usize,
    /// Default replacement start byte for accepting a completion at the cursor.
    pub replace_start_byte: usize,
    /// Exact raw slice of the active token (empty on trailing space).
    pub token_raw: String,
    /// Unquoted active token value used for matching.
    pub token_unquoted: String,
    /// `true` when cursor follows unquoted whitespace starting a new token.
    pub trailing_space: bool,
    /// Leading `KEY=VALUE` env assignments before the command.
    pub env_assignments: Vec<String>,
    /// Wrapper commands unwrapped before `command_name` (e.g. `["sudo"]`).
    pub wrappers: Vec<String>,
    /// Resolved executable/builtin name when cursor is past the command token.
    pub command_name: Option<String>,
    /// Completed arguments strictly after `command_name` (excluding redirection op+target & fd-dup tokens).
    pub prev_args: Vec<String>,
    /// All completed tokens in the active command segment (excluding the active token).
    pub completed_tokens: Vec<ShellToken>,
    /// Flags already passed before the active token (before any `--`).
    pub entered_flags: Vec<EnteredFlag>,
    /// `true` if a standalone unquoted `--` appeared before the active token.
    pub after_double_dash: bool,
    /// Structural role of the active token at the cursor.
    pub active_kind: ActiveTokenKind,
    /// Open quote state at the cursor (`None`, `Single`, `Double`).
    pub quote_state: QuoteState,
    /// `true` if the active token has an unclosed single or double quote.
    pub in_open_quote: bool,
    /// `true` if the active command segment starts with `#` (comment).
    pub is_comment: bool,
}

impl ParsedCommandLine {
    /// Returns `true` when the active token is a flag (`LongFlag` or `ShortFlagCluster`).
    #[inline]
    pub const fn is_flag_position(&self) -> bool {
        matches!(
            self.active_kind,
            ActiveTokenKind::LongFlag { .. } | ActiveTokenKind::ShortFlagCluster { .. }
        )
    }

    /// Returns `true` if a flag matching `short` or `long` has already been entered before the
    /// cursor (also inspecting combined short clusters like `-la` on POSIX/Fish when
    /// `allow_short_clusters` is `true`).
    pub fn has_entered_flag(
        &self,
        short: Option<&str>,
        long: Option<&str>,
        allow_short_clusters: bool,
    ) -> bool {
        for entered in &self.entered_flags {
            if long.is_some_and(|l| entered.flag == l) || short.is_some_and(|s| entered.flag == s) {
                return true;
            }
            if allow_short_clusters
                && self.dialect.uses_backslash_escape()
                && entered.inline_value.is_none()
                && let Some(s) = short
                && let Some(short_ch) = single_short_flag_char(s)
                && is_short_cluster_token(&entered.flag)
                && entered.flag[1..].contains(short_ch)
            {
                return true;
            }
        }
        false
    }

    /// Refines `active_kind` from `SubcommandOrArg` into `FlagValue` when the immediately
    /// preceding argument is a value-taking flag (such as `-o`, `--output`, or a short flag
    /// cluster ending in a value-taking flag such as `tar -xzf `).
    ///
    /// `flag_takes_value` is queried with exact flag tokens (e.g. `"--output"` or `"-f"`)
    /// derived from the resolved command/subcommand specification.
    pub fn resolve_separated_flag_value(&mut self, flag_takes_value: impl Fn(&str) -> bool) {
        if !matches!(self.active_kind, ActiveTokenKind::SubcommandOrArg { .. }) {
            return;
        }
        if self.after_double_dash {
            return;
        }
        let Some(prev) = self.prev_args.last() else {
            return;
        };
        if !prev.starts_with('-') || prev == "-" || prev == "--" || prev.contains('=') {
            return;
        }

        // Exact flag match (`--output`, `-o`, `-name`, `-File`, etc.).
        if flag_takes_value(prev) {
            self.active_kind = ActiveTokenKind::FlagValue {
                flag_token: prev.clone(),
                eq_byte_offset: None,
                value_prefix: self.token_unquoted.clone(),
                value_start_byte: self.token_start_byte,
            };
            self.replace_start_byte = self.token_start_byte;
            return;
        }

        // Combined POSIX short cluster whose final flag takes a value (e.g. `tar -xzf ` -> `-f`).
        if self.dialect.uses_backslash_escape()
            && is_short_cluster_token(prev)
            && let Some(last_ch) = prev.chars().last()
        {
            let mut single = String::with_capacity(2);
            single.push('-');
            single.push(last_ch);
            if flag_takes_value(&single) {
                self.active_kind = ActiveTokenKind::FlagValue {
                    flag_token: single,
                    eq_byte_offset: None,
                    value_prefix: self.token_unquoted.clone(),
                    value_start_byte: self.token_start_byte,
                };
                self.replace_start_byte = self.token_start_byte;
            }
        }
    }
}

#[inline]
fn single_short_flag_char(short: &str) -> Option<char> {
    let mut chars = short.chars();
    if chars.next() != Some('-') {
        return None;
    }
    let ch = chars.next()?;
    if chars.next().is_none() && ch.is_ascii_alphanumeric() {
        Some(ch)
    } else {
        None
    }
}

#[inline]
fn is_short_cluster_token(tok: &str) -> bool {
    tok.len() >= 3
        && tok.starts_with('-')
        && !tok.starts_with("--")
        && tok[1..].bytes().all(|b| b.is_ascii_alphanumeric())
}

// ---------------------------------------------------------------------------
// Wrapper Metadata
// ---------------------------------------------------------------------------

struct WrapperSpec {
    name: &'static str,
    value_flags: &'static [&'static str],
    /// Number of mandatory non-flag positional arguments consumed before the wrapped command
    /// (e.g. `timeout 10s cmd` has `positional_args = 1`).
    positional_args: usize,
    /// When `true`, also skips `KEY=VALUE` tokens immediately following this wrapper (`env`).
    skips_env_assignments: bool,
    /// When `true`, skips a standalone `--` separator before the wrapped command.
    skips_double_dash: bool,
}

const WRAPPER_SPECS: &[WrapperSpec] = &[
    WrapperSpec {
        name: "sudo",
        value_flags: &[
            "-u", "-g", "-C", "-h", "-p", "-r", "-t", "-T", "-U", "-D", "-R", "--user", "--group",
            "--prompt", "--chdir",
        ],
        positional_args: 0,
        skips_env_assignments: true,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "doas",
        value_flags: &["-u", "-C"],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "env",
        value_flags: &[
            "-u",
            "--unset",
            "-C",
            "--chdir",
            "-S",
            "--split-string",
            "-P",
        ],
        positional_args: 0,
        skips_env_assignments: true,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "time",
        value_flags: &["-f", "-o", "--format", "--output"],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "nohup",
        value_flags: &[],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "nice",
        value_flags: &["-n", "--adjustment"],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "watch",
        value_flags: &["-n", "--interval", "-d", "--differences"],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "command",
        value_flags: &[],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "builtin",
        value_flags: &[],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "exec",
        value_flags: &["-a"],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "timeout",
        value_flags: &["-k", "--kill-after", "-s", "--signal"],
        positional_args: 1,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "xargs",
        value_flags: &[
            "-I",
            "-L",
            "-n",
            "-P",
            "-d",
            "-E",
            "-s",
            "-a",
            "--arg-file",
            "--max-args",
            "--max-lines",
            "--max-procs",
            "--replace",
            "--delimiter",
            "--eof",
        ],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "strace",
        value_flags: &["-e", "-o", "-p", "-s", "-u", "-P", "-E"],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "setsid",
        value_flags: &[],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "stdbuf",
        value_flags: &["-i", "-o", "-e", "--input", "--output", "--error"],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
    WrapperSpec {
        name: "wsl",
        value_flags: &[
            "-d",
            "--distribution",
            "-u",
            "--user",
            "--cd",
            "--shell-type",
        ],
        positional_args: 0,
        skips_env_assignments: false,
        skips_double_dash: true,
    },
];

fn lookup_wrapper(token: &str) -> Option<&'static WrapperSpec> {
    let base = token.rsplit(['/', '\\']).next().unwrap_or(token);
    let normalized = strip_windows_exec_ext(base);
    WRAPPER_SPECS
        .iter()
        .find(|w| w.name.eq_ignore_ascii_case(normalized))
}

// ---------------------------------------------------------------------------
// Primary Entry Point
// ---------------------------------------------------------------------------

/// Parses `line_before_cursor` under `dialect` into a [`ParsedCommandLine`].
pub fn parse_command_line(line: &str, dialect: ShellDialect) -> ParsedCommandLine {
    let seg_start = find_active_segment_start(line, dialect);
    let seg_slice = &line[seg_start..];
    let leading_ws = seg_slice.len() - seg_slice.trim_start().len();
    let effective_seg_start = seg_start + leading_ws;
    let segment_raw = line[effective_seg_start..].to_string();
    let is_comment = segment_raw.starts_with('#');

    let tokens = scan_shell_tokens(line, effective_seg_start, dialect);
    let last_quote_state = tokens
        .last()
        .map_or(QuoteState::None, |t| t.quote_state);
    let in_open_quote = last_quote_state != QuoteState::None;
    let trailing_space = !in_open_quote && line.chars().last().is_some_and(char::is_whitespace);

    let (completed_slice, active_token): (&[ShellToken], Option<&ShellToken>) =
        if trailing_space || tokens.is_empty() {
            (&tokens[..], None)
        } else {
            let split = tokens.len() - 1;
            (&tokens[..split], Some(&tokens[split]))
        };

    let (token_start_byte, token_raw, token_unquoted, active_was_quoted) = match active_token {
        Some(tok) => (
            tok.start_byte,
            tok.raw.clone(),
            tok.unquoted.clone(),
            tok.was_quoted,
        ),
        None => (line.len(), String::new(), String::new(), false),
    };

    // Unwrap leading env assignments & command wrappers (preserving wrapper itself as the active
    // command if the user is actively typing a flag for that wrapper, e.g. `sudo -u` or `wsl --`).
    let (env_assignments, wrappers, cmd_idx_opt) =
        unwrap_prefixes(completed_slice, active_token, trailing_space, dialect);

    let (command_name, prev_args, entered_flags, after_double_dash) =
        if let Some(cmd_idx) = cmd_idx_opt {
            let cmd_name = completed_slice[cmd_idx].unquoted.clone();
            let (args, flags, saw_dd) =
                extract_args_and_flags(&completed_slice[cmd_idx + 1..]);
            (Some(cmd_name), args, flags, saw_dd)
        } else {
            (None, Vec::new(), Vec::new(), false)
        };

    let (active_kind, replace_start_byte) = classify_active_token(
        dialect,
        completed_slice,
        command_name.as_deref(),
        &prev_args,
        after_double_dash,
        token_start_byte,
        &token_raw,
        &token_unquoted,
        active_was_quoted,
        last_quote_state,
    );

    ParsedCommandLine {
        dialect,
        segment_start_byte: effective_seg_start,
        segment_raw,
        token_start_byte,
        replace_start_byte,
        token_raw,
        token_unquoted,
        trailing_space,
        env_assignments,
        wrappers,
        command_name,
        prev_args,
        completed_tokens: completed_slice.to_vec(),
        entered_flags,
        after_double_dash,
        active_kind,
        quote_state: last_quote_state,
        in_open_quote,
        is_comment,
    }
}

/// Convenience helper combining [`parse_command_line`] and
/// [`ParsedCommandLine::resolve_separated_flag_value`].
pub fn parse_command_line_with_arity(
    line: &str,
    dialect: ShellDialect,
    flag_takes_value: impl Fn(&str, &str) -> bool,
) -> ParsedCommandLine {
    let mut parsed = parse_command_line(line, dialect);
    if let Some(cmd) = parsed.command_name.clone() {
        parsed.resolve_separated_flag_value(|flag| flag_takes_value(&cmd, flag));
    }
    parsed
}

// ---------------------------------------------------------------------------
// Stage 1: Active Simple Command Segment Boundary Finder
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct SubshellFrame {
    outer_seg_start: usize,
    outer_in_double: bool,
}

fn find_active_segment_start(line: &str, dialect: ShellDialect) -> usize {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut seg_start = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut paren_stack: Vec<SubshellFrame> = Vec::new();
    let mut backtick_frame: Option<SubshellFrame> = None;

    while i < len {
        let b = bytes[i];

        if in_single {
            match dialect {
                ShellDialect::Posix => {
                    if b == b'\'' {
                        in_single = false;
                    }
                }
                ShellDialect::Fish => {
                    if b == b'\\' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if b == b'\'' {
                        in_single = false;
                    }
                }
                ShellDialect::PowerShell => {
                    if b == b'\'' {
                        if i + 1 < len && bytes[i + 1] == b'\'' {
                            i += 2;
                            continue;
                        }
                        in_single = false;
                    }
                }
                ShellDialect::Cmd => {
                    in_single = false;
                }
            }
            i += 1;
            continue;
        }

        if in_double {
            match dialect {
                ShellDialect::Posix | ShellDialect::Fish => {
                    if b == b'\\' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if b == b'"' {
                        in_double = false;
                        i += 1;
                        continue;
                    }
                    // `$(` starts a command substitution even inside double quotes!
                    if b == b'$' && i + 1 < len && bytes[i + 1] == b'(' {
                        paren_stack.push(SubshellFrame {
                            outer_seg_start: seg_start,
                            outer_in_double: true,
                        });
                        in_double = false;
                        i += 2;
                        seg_start = i;
                        continue;
                    }
                    if dialect == ShellDialect::Posix && b == b'`' {
                        if let Some(frame) = backtick_frame.take() {
                            seg_start = frame.outer_seg_start;
                            in_double = frame.outer_in_double;
                        } else {
                            backtick_frame = Some(SubshellFrame {
                                outer_seg_start: seg_start,
                                outer_in_double: true,
                            });
                            in_double = false;
                            seg_start = i + 1;
                        }
                        i += 1;
                        continue;
                    }
                }
                ShellDialect::PowerShell => {
                    if b == b'`' && i + 1 < len {
                        i += 2;
                        continue;
                    }
                    if b == b'"' {
                        in_double = false;
                        i += 1;
                        continue;
                    }
                    if b == b'$' && i + 1 < len && bytes[i + 1] == b'(' {
                        paren_stack.push(SubshellFrame {
                            outer_seg_start: seg_start,
                            outer_in_double: true,
                        });
                        in_double = false;
                        i += 2;
                        seg_start = i;
                        continue;
                    }
                }
                ShellDialect::Cmd => {
                    if b == b'"' {
                        in_double = false;
                    }
                }
            }
            i += 1;
            continue;
        }

        // Unquoted context — dialect-specific escaping first.
        match dialect {
            ShellDialect::Posix | ShellDialect::Fish if b == b'\\' => {
                i += if i + 1 < len { 2 } else { 1 };
                continue;
            }
            ShellDialect::PowerShell if b == b'`' => {
                i += if i + 1 < len { 2 } else { 1 };
                continue;
            }
            ShellDialect::Cmd if b == b'^' => {
                i += if i + 1 < len { 2 } else { 1 };
                continue;
            }
            _ => {}
        }

        // Quotes.
        if b == b'"' {
            in_double = true;
            i += 1;
            continue;
        }
        if b == b'\'' && dialect != ShellDialect::Cmd {
            in_single = true;
            i += 1;
            continue;
        }

        // Subshells & command substitutions.
        if b == b'$'
            && i + 1 < len
            && bytes[i + 1] == b'('
            && dialect != ShellDialect::Cmd
        {
            paren_stack.push(SubshellFrame {
                outer_seg_start: seg_start,
                outer_in_double: false,
            });
            i += 2;
            seg_start = i;
            continue;
        }
        if b == b'(' && dialect != ShellDialect::Cmd {
            paren_stack.push(SubshellFrame {
                outer_seg_start: seg_start,
                outer_in_double: false,
            });
            i += 1;
            seg_start = i;
            continue;
        }
        if b == b')' && dialect != ShellDialect::Cmd {
            if let Some(frame) = paren_stack.pop() {
                seg_start = frame.outer_seg_start;
                in_double = frame.outer_in_double;
            }
            i += 1;
            continue;
        }
        if b == b'`' && dialect == ShellDialect::Posix {
            if let Some(frame) = backtick_frame.take() {
                seg_start = frame.outer_seg_start;
                in_double = frame.outer_in_double;
            } else {
                backtick_frame = Some(SubshellFrame {
                    outer_seg_start: seg_start,
                    outer_in_double: false,
                });
                seg_start = i + 1;
            }
            i += 1;
            continue;
        }

        // Statement & pipeline separators (strictly respecting FD redirections like `2>&1`, `&>`).
        match b {
            b';' => {
                seg_start = i + 1;
            }
            b'|' => {
                if i + 1 < len && (bytes[i + 1] == b'|' || bytes[i + 1] == b'&') {
                    i += 2;
                    seg_start = i;
                    continue;
                }
                seg_start = i + 1;
            }
            b'&' => {
                // `&&` logical AND separator.
                if i + 1 < len && bytes[i + 1] == b'&' {
                    i += 2;
                    seg_start = i;
                    continue;
                }
                // `2>&1`, `>&2`, `<&0`, `<&-` FD duplication — NOT a separator!
                if i > 0 && matches!(bytes[i - 1], b'>' | b'<') {
                    i += 1;
                    continue;
                }
                // `&>` / `&>>` combined stdout+stderr redirection — NOT a separator!
                if i + 1 < len && bytes[i + 1] == b'>' {
                    i += 2;
                    if i < len && bytes[i] == b'>' {
                        i += 1;
                    }
                    continue;
                }
                // Bare `&` background operator (or PowerShell call operator `& cmd`).
                seg_start = i + 1;
            }
            _ => {}
        }

        i += 1;
    }

    seg_start
}

// ---------------------------------------------------------------------------
// Stage 2: Dialect-Aware Shell Token Scanner
// ---------------------------------------------------------------------------

fn scan_shell_tokens(line: &str, start_offset: usize, dialect: ShellDialect) -> Vec<ShellToken> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut i = start_offset;

    while i < len {
        // Skip whitespace.
        while i < len {
            let Some(ch) = line[i..].chars().next() else {
                break;
            };
            if ch.is_whitespace() {
                i += ch.len_utf8();
            } else {
                break;
            }
        }
        if i >= len {
            break;
        }

        // Check for unquoted redirection operator or FD duplication at token start.
        if let Some((op_end, is_fd_dup)) = match_redirection_at(line, i, dialect) {
            let raw = line[i..op_end].to_string();
            out.push(ShellToken {
                start_byte: i,
                end_byte: op_end,
                unquoted: raw.clone(),
                raw,
                quote_state: QuoteState::None,
                was_quoted: false,
                is_redirection_op: !is_fd_dup,
                is_fd_dup,
            });
            i = op_end;
            continue;
        }

        let tok_start = i;
        let mut unquoted = String::new();
        let mut quote_state = QuoteState::None;
        let mut was_quoted = false;
        let mut subst_paren_depth = 0usize;
        let mut in_backtick = false;

        while i < len {
            let Some(ch) = line[i..].chars().next() else {
                break;
            };
            let ch_len = ch.len_utf8();

            if quote_state == QuoteState::None && subst_paren_depth == 0 && !in_backtick {
                if ch.is_whitespace() {
                    break;
                }
                // Stop token right before an unquoted attached redirection operator (e.g. `foo>bar`).
                if i > tok_start && match_redirection_at(line, i, dialect).is_some() {
                    // Do not split mid-word digits like `file2>out` unless preceded by whitespace;
                    // only split directly on `>` / `<` / `&>`.
                    if matches!(ch, '>' | '<')
                        || (ch == '&' && i + 1 < len && bytes[i + 1] == b'>')
                    {
                        break;
                    }
                }
            }

            // Inside closed command substitution $(...) or `...` — preserve verbatim inside token.
            if subst_paren_depth > 0 {
                unquoted.push(ch);
                if ch == '(' {
                    subst_paren_depth += 1;
                } else if ch == ')' {
                    subst_paren_depth -= 1;
                }
                i += ch_len;
                continue;
            }
            if in_backtick {
                unquoted.push(ch);
                if ch == '`' {
                    in_backtick = false;
                }
                i += ch_len;
                continue;
            }

            match quote_state {
                QuoteState::Single => {
                    match dialect {
                        ShellDialect::Posix => {
                            if ch == '\'' {
                                quote_state = QuoteState::None;
                            } else {
                                unquoted.push(ch);
                            }
                            i += ch_len;
                        }
                        ShellDialect::Fish => {
                            if ch == '\\' && i + 1 < len {
                                if let Some(next_ch) = line[i + 1..].chars().next()
                                    && matches!(next_ch, '\'' | '\\')
                                {
                                    unquoted.push(next_ch);
                                    i += 1 + next_ch.len_utf8();
                                    continue;
                                }
                                unquoted.push(ch);
                                i += ch_len;
                            } else if ch == '\'' {
                                quote_state = QuoteState::None;
                                i += ch_len;
                            } else {
                                unquoted.push(ch);
                                i += ch_len;
                            }
                        }
                        ShellDialect::PowerShell => {
                            if ch == '\'' {
                                if i + 1 < len && bytes[i + 1] == b'\'' {
                                    unquoted.push('\'');
                                    i += 2;
                                } else {
                                    quote_state = QuoteState::None;
                                    i += 1;
                                }
                            } else {
                                unquoted.push(ch);
                                i += ch_len;
                            }
                        }
                        ShellDialect::Cmd => {
                            quote_state = QuoteState::None;
                            unquoted.push(ch);
                            i += ch_len;
                        }
                    }
                }
                QuoteState::Double => match dialect {
                    ShellDialect::Posix | ShellDialect::Fish => {
                        if ch == '"' {
                            quote_state = QuoteState::None;
                            i += 1;
                        } else if ch == '\\' && i + 1 < len {
                            if let Some(next_ch) = line[i + 1..].chars().next()
                                && matches!(next_ch, '"' | '\\' | '$' | '`')
                            {
                                unquoted.push(next_ch);
                                i += 1 + next_ch.len_utf8();
                            } else {
                                unquoted.push(ch);
                                i += 1;
                            }
                        } else if ch == '$' && i + 1 < len && bytes[i + 1] == b'(' {
                            subst_paren_depth = 1;
                            unquoted.push_str("$(");
                            i += 2;
                        } else {
                            unquoted.push(ch);
                            i += ch_len;
                        }
                    }
                    ShellDialect::PowerShell => {
                        if ch == '"' {
                            quote_state = QuoteState::None;
                            i += 1;
                        } else if ch == '`' && i + 1 < len {
                            if let Some(next_ch) = line[i + 1..].chars().next() {
                                unquoted.push(next_ch);
                                i += 1 + next_ch.len_utf8();
                            } else {
                                unquoted.push(ch);
                                i += 1;
                            }
                        } else if ch == '$' && i + 1 < len && bytes[i + 1] == b'(' {
                            subst_paren_depth = 1;
                            unquoted.push_str("$(");
                            i += 2;
                        } else {
                            unquoted.push(ch);
                            i += ch_len;
                        }
                    }
                    ShellDialect::Cmd => {
                        if ch == '"' {
                            if i + 1 < len && bytes[i + 1] == b'"' {
                                unquoted.push('"');
                                i += 2;
                            } else {
                                quote_state = QuoteState::None;
                                i += 1;
                            }
                        } else {
                            unquoted.push(ch);
                            i += ch_len;
                        }
                    }
                },
                QuoteState::None => match ch {
                    '"' => {
                        quote_state = QuoteState::Double;
                        was_quoted = true;
                        i += 1;
                    }
                    '\'' if dialect != ShellDialect::Cmd => {
                        quote_state = QuoteState::Single;
                        was_quoted = true;
                        i += 1;
                    }
                    '\\' if dialect.uses_backslash_escape() => {
                        if i + 1 < len
                            && let Some(next_ch) = line[i + 1..].chars().next()
                        {
                            unquoted.push(next_ch);
                            i += 1 + next_ch.len_utf8();
                        } else {
                            // Trailing lone backslash at end of line.
                            i += 1;
                        }
                    }
                    '`' if dialect == ShellDialect::PowerShell => {
                        if i + 1 < len
                            && let Some(next_ch) = line[i + 1..].chars().next()
                        {
                            unquoted.push(next_ch);
                            i += 1 + next_ch.len_utf8();
                        } else {
                            i += 1;
                        }
                    }
                    '`' if dialect == ShellDialect::Posix => {
                        in_backtick = true;
                        unquoted.push('`');
                        i += 1;
                    }
                    '^' if dialect == ShellDialect::Cmd => {
                        if i + 1 < len
                            && let Some(next_ch) = line[i + 1..].chars().next()
                        {
                            unquoted.push(next_ch);
                            i += 1 + next_ch.len_utf8();
                        } else {
                            i += 1;
                        }
                    }
                    '$' if dialect != ShellDialect::Cmd && i + 1 < len && bytes[i + 1] == b'(' => {
                        subst_paren_depth = 1;
                        unquoted.push_str("$(");
                        i += 2;
                    }
                    _ => {
                        unquoted.push(ch);
                        i += ch_len;
                    }
                },
            }
        }

        out.push(ShellToken {
            start_byte: tok_start,
            end_byte: i,
            raw: line[tok_start..i].to_string(),
            unquoted,
            quote_state,
            was_quoted,
            is_redirection_op: false,
            is_fd_dup: false,
        });
    }

    out
}

/// Matches a redirection operator (`>`, `>>`, `<`, `<<`, `<<<`, `2>`, `2>>`, `&>`, `&>>`)
/// or FD duplication (`2>&1`, `>&2`, `<&-`, `1>&2`) starting at byte `pos`.
///
/// Returns `Some((end_byte, is_fd_dup))`.
fn match_redirection_at(line: &str, pos: usize, dialect: ShellDialect) -> Option<(usize, bool)> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    if pos >= len {
        return None;
    }

    // `&>` / `&>>` (POSIX/Fish)
    if bytes[pos] == b'&'
        && dialect != ShellDialect::Cmd
        && pos + 1 < len
        && bytes[pos + 1] == b'>'
    {
        let mut end = pos + 2;
        if end < len && bytes[end] == b'>' {
            end += 1;
        }
        return Some((end, false));
    }

    // Optional single FD digit prefix (`0`..`9`) immediately before `>` or `<`.
    let mut cur = pos;
    if bytes[cur].is_ascii_digit()
        && cur + 1 < len
        && matches!(bytes[cur + 1], b'>' | b'<')
    {
        cur += 1;
    }

    match bytes[cur] {
        b'>' => {
            if cur + 1 < len && bytes[cur + 1] == b'&' {
                // `2>&1`, `>&2`, `>&-`
                let mut end = cur + 2;
                if end < len && (bytes[end].is_ascii_digit() || bytes[end] == b'-') {
                    end += 1;
                    return Some((end, true));
                }
                // `>&file` in bash/zsh redirects stdout+stderr to file.
                return Some((end, false));
            }
            if cur + 1 < len && (bytes[cur + 1] == b'>' || bytes[cur + 1] == b'|') {
                return Some((cur + 2, false));
            }
            Some((cur + 1, false))
        }
        b'<' => {
            if cur + 1 < len && bytes[cur + 1] == b'&' {
                let mut end = cur + 2;
                if end < len && (bytes[end].is_ascii_digit() || bytes[end] == b'-') {
                    end += 1;
                }
                return Some((end, true));
            }
            if cur + 2 < len && bytes[cur + 1] == b'<' && bytes[cur + 2] == b'<' {
                return Some((cur + 3, false));
            }
            if cur + 1 < len && (bytes[cur + 1] == b'<' || bytes[cur + 1] == b'>') {
                return Some((cur + 2, false));
            }
            Some((cur + 1, false))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Stage 3: Env Assignment & Wrapper Unwrapping
// ---------------------------------------------------------------------------

fn unwrap_prefixes(
    completed: &[ShellToken],
    active_token: Option<&ShellToken>,
    trailing_space: bool,
    dialect: ShellDialect,
) -> (Vec<String>, Vec<String>, Option<usize>) {
    let mut env_assignments = Vec::new();
    let mut wrappers = Vec::new();
    let mut idx = 0usize;

    while idx < completed.len() {
        let tok = &completed[idx];

        // Skip leading redirections (`>out.txt cmd` is valid POSIX).
        if tok.is_fd_dup {
            idx += 1;
            continue;
        }
        if tok.is_redirection_op {
            idx += if idx + 1 < completed.len() { 2 } else { 1 };
            continue;
        }

        // Skip `KEY=VALUE` assignments (unquoted).
        if !tok.was_quoted && is_env_assignment(&tok.unquoted) {
            env_assignments.push(tok.unquoted.clone());
            idx += 1;
            continue;
        }

        // Check command wrappers (`sudo`, `doas`, `env`, `timeout`, ...).
        if let Some(wrapper) = lookup_wrapper(&tok.unquoted) {
            let wrapper_idx = idx;
            let mut scan = idx + 1;
            let mut missing_wrapper_flag_val = false;

            // Consume wrapper flags and their required values.
            while scan < completed.len() {
                let cur = &completed[scan];
                if cur.is_fd_dup {
                    scan += 1;
                    continue;
                }
                if cur.is_redirection_op {
                    scan += if scan + 1 < completed.len() { 2 } else { 1 };
                    continue;
                }
                if wrapper.skips_double_dash && !cur.was_quoted && cur.unquoted == "--" {
                    scan += 1;
                    break;
                }
                if wrapper.skips_env_assignments
                    && !cur.was_quoted
                    && is_env_assignment(&cur.unquoted)
                {
                    env_assignments.push(cur.unquoted.clone());
                    scan += 1;
                    continue;
                }
                if !cur.was_quoted && cur.unquoted.starts_with('-') && cur.unquoted.len() >= 2 {
                    let flag = cur.unquoted.as_str();
                    scan += 1;
                    if !flag.contains('=') && wrapper.value_flags.contains(&flag) {
                        if scan < completed.len() {
                            scan += 1;
                        } else {
                            missing_wrapper_flag_val = true;
                        }
                    }
                    continue;
                }
                break;
            }

            // Consume mandatory positional args (e.g. `timeout 10s cmd`).
            let mut pos_needed = wrapper.positional_args;
            while pos_needed > 0 && scan < completed.len() {
                let cur = &completed[scan];
                if cur.is_fd_dup {
                    scan += 1;
                    continue;
                }
                if cur.is_redirection_op {
                    scan += if scan + 1 < completed.len() { 2 } else { 1 };
                    continue;
                }
                scan += 1;
                pos_needed -= 1;
            }

            // If we reached the end of `completed` without finding a wrapped command:
            // - When the user is typing a flag for the wrapper (`sudo -`, `wsl --`), or filling
            //   a wrapper's own flag value (`sudo -u `), or still in `timeout `'s duration arg,
            //   treat the wrapper itself as `command_name` so wrapper flags/args complete!
            // - Otherwise (e.g. `sudo `, `sudo gi`, `sudo -u root gi`), unwrap and let the
            //   active token complete as `Command`!
            if scan >= completed.len() {
                let active_is_wrapper_flag = active_token.is_some_and(|a| {
                    !a.was_quoted
                        && a.unquoted.starts_with('-')
                        && (dialect != ShellDialect::Cmd || a.unquoted.starts_with('-'))
                });
                if missing_wrapper_flag_val || pos_needed > 0 || active_is_wrapper_flag {
                    return (env_assignments, wrappers, Some(wrapper_idx));
                }
                // Special case: `wsl -e ` / `wsl --exec ` starts the wrapped command next;
                // plain `wsl ` without `-e` could be typing a WSL flag or command — unwrapping
                // when `trailing_space` lets commands complete cleanly unless `-` is typed.
                let _ = trailing_space;
                wrappers.push(tok.unquoted.clone());
                return (env_assignments, wrappers, None);
            }

            wrappers.push(tok.unquoted.clone());
            idx = scan;
            continue;
        }

        return (env_assignments, wrappers, Some(idx));
    }

    (env_assignments, wrappers, None)
}

fn extract_args_and_flags(
    tokens: &[ShellToken],
) -> (Vec<String>, Vec<EnteredFlag>, bool) {
    let mut prev_args = Vec::with_capacity(tokens.len());
    let mut entered_flags = Vec::new();
    let mut after_double_dash = false;
    let mut skip_redir_target = false;

    for tok in tokens {
        if skip_redir_target {
            skip_redir_target = false;
            continue;
        }
        if tok.is_fd_dup {
            continue;
        }
        if tok.is_redirection_op {
            skip_redir_target = true;
            continue;
        }

        if !after_double_dash && !tok.was_quoted && tok.unquoted == "--" {
            after_double_dash = true;
            prev_args.push(tok.unquoted.clone());
            continue;
        }

        if !after_double_dash
            && !tok.was_quoted
            && tok.unquoted.starts_with('-')
            && tok.unquoted.len() >= 2
        {
            if let Some((flag, val)) = tok.unquoted.split_once('=') {
                entered_flags.push(EnteredFlag {
                    flag: flag.to_string(),
                    inline_value: Some(val.to_string()),
                });
            } else {
                entered_flags.push(EnteredFlag {
                    flag: tok.unquoted.clone(),
                    inline_value: None,
                });
            }
        }

        prev_args.push(tok.unquoted.clone());
    }

    (prev_args, entered_flags, after_double_dash)
}

// ---------------------------------------------------------------------------
// Stage 4: Active Token Classification
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn classify_active_token(
    dialect: ShellDialect,
    completed: &[ShellToken],
    command_name: Option<&str>,
    prev_args: &[String],
    after_double_dash: bool,
    token_start_byte: usize,
    token_raw: &str,
    token_unquoted: &str,
    active_was_quoted: bool,
    quote_state: QuoteState,
) -> (ActiveTokenKind, usize) {
    // 1. Redirection target (`>foo.txt`, `>> `, `2>err.log`).
    if let Some(prev) = completed.last()
        && prev.is_redirection_op
    {
        return (
            ActiveTokenKind::RedirTarget {
                op: prev.unquoted.clone(),
                path_prefix: token_unquoted.to_string(),
                path_start_byte: token_start_byte,
            },
            token_start_byte,
        );
    }

    // 2. Environment variable reference (`$VAR`, `${VAR`, `$env:VAR`, `%VAR`) — never inside
    //    single quotes (which disable expansion in POSIX/Fish/PowerShell).
    if quote_state != QuoteState::Single
        && !token_raw.is_empty()
        && let Some((sigil_start, style, prefix)) =
            detect_trailing_env_var(token_raw, token_start_byte, dialect)
    {
        return (
            ActiveTokenKind::EnvVar {
                sigil_start_byte: sigil_start,
                style,
                prefix,
            },
            sigil_start,
        );
    }

    // 3. Command position.
    if command_name.is_none() {
        return (ActiveTokenKind::Command, token_start_byte);
    }

    // 4. After `--` end-of-options marker: positional arguments only (no flags).
    if after_double_dash {
        return (
            ActiveTokenKind::AfterDoubleDash {
                prefix: token_unquoted.to_string(),
            },
            token_start_byte,
        );
    }

    // 5. Inline flag value (`--output=ya`, `--output="ya`, `--file="My Doc`, `-o=json`).
    if !token_raw.starts_with(['"', '\''])
        && token_raw.starts_with('-')
        && let Some(eq_rel) = token_raw.find('=')
        && eq_rel >= 2
    {
        let flag_part = &token_raw[..eq_rel];
        if !flag_part.contains(char::is_whitespace) && !flag_part.contains(['"', '\'']) {
            let value_start_byte = token_start_byte + eq_rel + 1;
            let raw_val = &token_raw[eq_rel + 1..];
            let value_prefix = unquote_inline_value(raw_val, dialect);
            return (
                ActiveTokenKind::FlagValue {
                    flag_token: flag_part.to_string(),
                    eq_byte_offset: Some(token_start_byte + eq_rel),
                    value_prefix,
                    value_start_byte,
                },
                value_start_byte,
            );
        }
    }

    // 6. Long flag or short flag cluster (only when active token was NOT quoted).
    if !active_was_quoted && token_raw.starts_with('-') {
        if token_unquoted == "-"
            || token_unquoted.starts_with("--")
            || dialect.is_windows_shell()
        {
            return (
                ActiveTokenKind::LongFlag {
                    prefix: token_unquoted.to_string(),
                },
                token_start_byte,
            );
        }
        let flags_before_cursor: Vec<char> = token_unquoted[1..].chars().collect();
        return (
            ActiveTokenKind::ShortFlagCluster {
                raw: token_unquoted.to_string(),
                flags_before_cursor,
            },
            token_start_byte,
        );
    }

    // 7. Subcommand or positional argument.
    let raw_positional_index = prev_args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .count();
    (
        ActiveTokenKind::SubcommandOrArg {
            raw_positional_index,
        },
        token_start_byte,
    )
}

/// Detects an incomplete environment variable reference at the tail of `token_raw`.
fn detect_trailing_env_var(
    token_raw: &str,
    token_start_byte: usize,
    dialect: ShellDialect,
) -> Option<(usize, EnvVarStyle, String)> {
    let bytes = token_raw.as_bytes();
    if dialect == ShellDialect::Cmd {
        // An odd number of `%` bytes means an unclosed `%VAR` reference is open.
        let mut odd_pct = false;
        for &b in bytes {
            if b == b'%' {
                odd_pct = !odd_pct;
            }
        }
        if odd_pct && let Some(rel) = token_raw.rfind('%') {
            let rest = &token_raw[rel + 1..];
            if rest
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Some((
                    token_start_byte + rel,
                    EnvVarStyle::CmdPercent,
                    rest.to_string(),
                ));
            }
        }
        return None;
    }

    // Scan for the rightmost unescaped `$`.
    let rel = token_raw.rfind('$')?;
    let esc = dialect.escape_char() as u8;
    if rel > 0 {
        let mut back_count = 0usize;
        let mut p = rel;
        while p > 0 && bytes[p - 1] == esc {
            back_count += 1;
            p -= 1;
        }
        if back_count % 2 == 1 {
            return None;
        }
    }

    let after = &token_raw[rel + 1..];
    if after.starts_with('(') {
        return None;
    }

    // PowerShell `$env:PREFIX` (byte-safe check so `$中文` never panics on non-ASCII boundaries)
    if dialect == ShellDialect::PowerShell
        && after
            .as_bytes()
            .get(..4)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"env:"))
    {
        let rest = &after[4..];
        if rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Some((
                token_start_byte + rel,
                EnvVarStyle::PowerShellEnv,
                rest.to_string(),
            ));
        }
        return None;
    }

    // `${PREFIX` (unclosed brace)
    if let Some(rest) = after.strip_prefix('{') {
        if rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Some((
                token_start_byte + rel,
                EnvVarStyle::DollarBrace,
                rest.to_string(),
            ));
        }
        return None;
    }

    // `$PREFIX` (empty or valid identifier chars, first char not a digit so `$1` is ignored)
    if after.is_empty()
        || (after
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && after
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    {
        return Some((
            token_start_byte + rel,
            EnvVarStyle::Dollar,
            after.to_string(),
        ));
    }

    None
}

fn unquote_inline_value(raw: &str, dialect: ShellDialect) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let tokens = scan_shell_tokens(raw, 0, dialect);
    tokens
        .into_iter()
        .next()
        .map_or_else(|| raw.to_string(), |t| t.unquoted)
}

/// Returns `true` if `token` is a valid `KEY=VALUE` environment variable assignment.
pub fn is_env_assignment(token: &str) -> bool {
    let Some((key, _)) = token.split_once('=') else {
        return false;
    };
    !key.is_empty()
        && key
            .bytes()
            .enumerate()
            .all(|(i, b)| (b.is_ascii_alphabetic() || b == b'_') || (i > 0 && b.is_ascii_digit()))
}

// ---------------------------------------------------------------------------
// Replacement Byte Calculation & Dialect-Aware Shell Escaping
// ---------------------------------------------------------------------------

/// Computes the exact minimal terminal input bytes required to replace
/// `line_before_cursor[replace_start_byte..]` with `insert_text` (plus optional trailing space).
///
/// - When the existing slice is an exact prefix of the target text, emits **zero `0x7f` DEL bytes**
///   and sends only the remaining UTF-8 suffix.
/// - Otherwise emits the minimal count of `0x7f` DEL bytes to erase only the diverging suffix
///   before writing the replacement tail.
pub fn compute_replacement_bytes(
    line_before_cursor: &str,
    replace_start_byte: usize,
    insert_text: &str,
    append_space: bool,
) -> Vec<u8> {
    let safe_start = clamp_to_char_boundary(line_before_cursor, replace_start_byte);
    let existing = &line_before_cursor[safe_start..];

    let target = if append_space && !insert_text.ends_with(' ') {
        let mut s = String::with_capacity(insert_text.len() + 1);
        s.push_str(insert_text);
        s.push(' ');
        s
    } else {
        insert_text.to_string()
    };

    let mut common_chars = 0usize;
    let mut target_byte_offset = 0usize;
    for (ec, tc) in existing.chars().zip(target.chars()) {
        if ec == tc {
            common_chars += 1;
            target_byte_offset += tc.len_utf8();
        } else {
            break;
        }
    }

    let erase_chars = existing.chars().count().saturating_sub(common_chars);
    let suffix = &target[target_byte_offset..];

    let mut bytes = Vec::with_capacity(erase_chars + suffix.len());
    bytes.resize(erase_chars, 0x7f);
    bytes.extend_from_slice(suffix.as_bytes());
    bytes
}

/// Computes replacement bytes for accepting `item` against `parsed`.
pub fn compute_item_replacement_bytes(
    line_before_cursor: &str,
    parsed: &ParsedCommandLine,
    item: &CompletionItem,
) -> Vec<u8> {
    let start = if let Some(explicit) = item.replace_start_byte {
        explicit
    } else if item.replace_segment {
        parsed.segment_start_byte
    } else {
        parsed.replace_start_byte
    };
    compute_replacement_bytes(line_before_cursor, start, &item.insert_text, item.append_space)
}

fn clamp_to_char_boundary(s: &str, mut byte_idx: usize) -> usize {
    if byte_idx >= s.len() {
        return s.len();
    }
    while byte_idx > 0 && !s.is_char_boundary(byte_idx) {
        byte_idx -= 1;
    }
    byte_idx
}

/// Escapes or quotes `text` safely for `dialect` while respecting an active `quote_state`.
///
/// - When inside an open quote (`QuoteState::Double` or `QuoteState::Single`), preserves the
///   opening quote, escapes internal special characters, and keeps the quote open when
///   `keep_quote_open_for_dir == true` so chained directory navigation (e.g. `cd "My Doc` ->
///   `cd "My Documents/`) continues seamlessly.
/// - When unquoted on POSIX/Fish, preserves leading `~/` outside quotes (so tilde expansion still
///   runs!) and uses backslash escaping when `keep_quote_open_for_dir == true` (so both immediate
///   Enter and chained descending work).
/// - On PowerShell/CMD, never treats `\` as an escape character.
pub fn escape_for_shell(
    text: &str,
    dialect: ShellDialect,
    quote_state: QuoteState,
    keep_quote_open_for_dir: bool,
) -> String {
    match quote_state {
        QuoteState::Double => {
            let mut out = String::with_capacity(text.len() + 4);
            out.push('"');
            for ch in text.chars() {
                match dialect {
                    ShellDialect::Posix | ShellDialect::Fish => {
                        if matches!(ch, '"' | '\\' | '$' | '`') {
                            out.push('\\');
                        }
                        out.push(ch);
                    }
                    ShellDialect::PowerShell => {
                        if matches!(ch, '"' | '`' | '$') {
                            out.push('`');
                        }
                        out.push(ch);
                    }
                    ShellDialect::Cmd => {
                        if ch == '"' {
                            out.push('"');
                        }
                        out.push(ch);
                    }
                }
            }
            if !keep_quote_open_for_dir {
                out.push('"');
            }
            out
        }
        QuoteState::Single => {
            let mut out = String::with_capacity(text.len() + 4);
            out.push('\'');
            for ch in text.chars() {
                if ch == '\'' {
                    match dialect {
                        ShellDialect::Posix => out.push_str("'\\''"),
                        ShellDialect::Fish => out.push_str("\\'"),
                        ShellDialect::PowerShell => out.push_str("''"),
                        ShellDialect::Cmd => out.push('\''),
                    }
                } else if dialect == ShellDialect::Fish && ch == '\\' {
                    out.push_str("\\\\");
                } else {
                    out.push(ch);
                }
            }
            if !keep_quote_open_for_dir {
                out.push('\'');
            }
            out
        }
        QuoteState::None => {
            if !needs_shell_escaping(text, dialect) {
                return text.to_string();
            }

            match dialect {
                ShellDialect::Posix | ShellDialect::Fish => {
                    // Backslash-escape when chaining a directory OR preserving leading `~/`.
                    if keep_quote_open_for_dir || text.starts_with("~/") {
                        let (prefix, rest) = if let Some(after) = text.strip_prefix("~/") {
                            ("~/", after)
                        } else {
                            ("", text)
                        };
                        let mut out = String::with_capacity(text.len() + 6);
                        out.push_str(prefix);
                        for ch in rest.chars() {
                            if is_posix_special(ch) {
                                out.push('\\');
                            }
                            out.push(ch);
                        }
                        out
                    } else {
                        let mut out = String::with_capacity(text.len() + 4);
                        out.push('"');
                        for ch in text.chars() {
                            if matches!(ch, '"' | '\\' | '$' | '`') {
                                out.push('\\');
                            }
                            out.push(ch);
                        }
                        out.push('"');
                        out
                    }
                }
                ShellDialect::PowerShell => {
                    if keep_quote_open_for_dir {
                        let mut out = String::with_capacity(text.len() + 6);
                        for ch in text.chars() {
                            if is_powershell_special(ch) {
                                out.push('`');
                            }
                            out.push(ch);
                        }
                        out
                    } else {
                        let mut out = String::with_capacity(text.len() + 4);
                        out.push('"');
                        for ch in text.chars() {
                            if matches!(ch, '"' | '`' | '$') {
                                out.push('`');
                            }
                            out.push(ch);
                        }
                        out.push('"');
                        out
                    }
                }
                ShellDialect::Cmd => {
                    let mut out = String::with_capacity(text.len() + 4);
                    out.push('"');
                    for ch in text.chars() {
                        if ch == '"' {
                            out.push('"');
                        }
                        out.push(ch);
                    }
                    out.push('"');
                    out
                }
            }
        }
    }
}

fn needs_shell_escaping(text: &str, dialect: ShellDialect) -> bool {
    match dialect {
        ShellDialect::Posix | ShellDialect::Fish => text.chars().any(is_posix_special),
        ShellDialect::PowerShell => text.chars().any(is_powershell_special),
        ShellDialect::Cmd => text.chars().any(is_cmd_special),
    }
}

#[inline]
fn is_posix_special(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t'
            | '"'
            | '\''
            | '\\'
            | '$'
            | '`'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '&'
            | ';'
            | '|'
            | '<'
            | '>'
            | '*'
            | '?'
            | '#'
            | '!'
    )
}

#[inline]
fn is_powershell_special(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t'
            | '\''
            | '"'
            | '$'
            | '`'
            | '('
            | ')'
            | '{'
            | '}'
            | '&'
            | ';'
            | '|'
            | '<'
            | '>'
            | '#'
            | '@'
            | ','
    )
}

#[inline]
fn is_cmd_special(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t' | '"' | '&' | '|' | '<' | '>' | '^' | '(' | ')' | '%' | '!'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::CompletionKind;

    #[test]
    fn preserves_windows_backslashes_in_powershell_and_cmd() {
        for dialect in [ShellDialect::PowerShell, ShellDialect::Cmd] {
            let p1 = parse_command_line(r"cd C:\Users\luoli\Doc", dialect);
            assert_eq!(p1.command_name.as_deref(), Some("cd"));
            assert_eq!(p1.token_raw, r"C:\Users\luoli\Doc");
            assert_eq!(p1.token_unquoted, r"C:\Users\luoli\Doc");
            assert!(!p1.in_open_quote);

            let p2 = parse_command_line(r"cd .\src\ma", dialect);
            assert_eq!(p2.command_name.as_deref(), Some("cd"));
            assert_eq!(p2.token_unquoted, r".\src\ma");

            let p3 = parse_command_line(r"cd ..\Cargo", dialect);
            assert_eq!(p3.token_unquoted, r"..\Cargo");
        }

        // POSIX still interprets `\` as an escape character.
        let posix = parse_command_line(r"cd My\ Dir/sub", ShellDialect::Posix);
        assert_eq!(posix.token_unquoted, "My Dir/sub");
    }

    #[test]
    fn fd_redirections_never_split_command_segment_and_file_redirs_classify_target() {
        let fd = parse_command_line("cargo test 2>&1 --no", ShellDialect::Posix);
        assert_eq!(fd.command_name.as_deref(), Some("cargo"));
        assert_eq!(fd.prev_args, vec!["test"]);
        assert_eq!(
            fd.active_kind,
            ActiveTokenKind::LongFlag {
                prefix: "--no".to_string()
            }
        );

        let fd2 = parse_command_line("cmd >&2 | grep -i ", ShellDialect::Posix);
        assert_eq!(fd2.command_name.as_deref(), Some("grep"));
        assert_eq!(fd2.prev_args, vec!["-i"]);
        assert!(fd2.trailing_space);

        // Attached redirection `>foo.txt` separates op and path cleanly.
        let attached = parse_command_line("echo hi >foo.txt", ShellDialect::Posix);
        assert_eq!(attached.command_name.as_deref(), Some("echo"));
        assert_eq!(
            attached.active_kind,
            ActiveTokenKind::RedirTarget {
                op: ">".to_string(),
                path_prefix: "foo.txt".to_string(),
                path_start_byte: 9,
            }
        );
        assert_eq!(attached.replace_start_byte, 9);

        // Spaced redirection `2>> ` classifies as RedirTarget with empty prefix.
        let spaced = parse_command_line("make build 2>> ", ShellDialect::Posix);
        assert_eq!(spaced.command_name.as_deref(), Some("make"));
        assert_eq!(
            spaced.active_kind,
            ActiveTokenKind::RedirTarget {
                op: "2>>".to_string(),
                path_prefix: String::new(),
                path_start_byte: 15,
            }
        );

        // Combined `&>err.log` does not split on `&`.
        let comb = parse_command_line("cargo check &>err.lo", ShellDialect::Posix);
        assert_eq!(comb.command_name.as_deref(), Some("cargo"));
        assert_eq!(
            comb.active_kind,
            ActiveTokenKind::RedirTarget {
                op: "&>".to_string(),
                path_prefix: "err.lo".to_string(),
                path_start_byte: 14,
            }
        );

        // `|&` pipes both stdout and stderr into the next segment.
        let pipe_both = parse_command_line("cargo check |& rg err", ShellDialect::Posix);
        assert_eq!(pipe_both.command_name.as_deref(), Some("rg"));
        assert_eq!(pipe_both.token_unquoted, "err");
    }

    #[test]
    fn balanced_subshells_keep_outer_command_while_unclosed_scope_inside() {
        let closed = parse_command_line("echo $(date +%F) /etc/ho", ShellDialect::Posix);
        assert_eq!(closed.command_name.as_deref(), Some("echo"));
        assert_eq!(closed.prev_args, vec!["$(date +%F)"]);
        assert_eq!(closed.token_unquoted, "/etc/ho");

        let closed_bt = parse_command_line("echo `date` /var/lo", ShellDialect::Posix);
        assert_eq!(closed_bt.command_name.as_deref(), Some("echo"));
        assert_eq!(closed_bt.prev_args, vec!["`date`"]);
        assert_eq!(closed_bt.token_unquoted, "/var/lo");

        let open_sub = parse_command_line("echo $(git st", ShellDialect::Posix);
        assert_eq!(open_sub.command_name.as_deref(), Some("git"));
        assert_eq!(open_sub.token_unquoted, "st");
        assert_eq!(open_sub.segment_raw, "git st");

        let open_in_dq = parse_command_line("echo \"$(git ch", ShellDialect::Posix);
        assert_eq!(open_in_dq.command_name.as_deref(), Some("git"));
        assert_eq!(open_in_dq.token_unquoted, "ch");

        let closed_in_dq = parse_command_line("echo \"$(date)\" /tmp/a", ShellDialect::Posix);
        assert_eq!(closed_in_dq.command_name.as_deref(), Some("echo"));
        assert_eq!(closed_in_dq.token_unquoted, "/tmp/a");
    }

    #[test]
    fn wrappers_and_env_assignments_unwrap_with_correct_arity() {
        let sudo = parse_command_line("RUST_LOG=debug sudo -u root git commit -m \"hi\"", ShellDialect::Posix);
        assert_eq!(sudo.env_assignments, vec!["RUST_LOG=debug"]);
        assert_eq!(sudo.wrappers, vec!["sudo"]);
        assert_eq!(sudo.command_name.as_deref(), Some("git"));
        assert_eq!(sudo.prev_args, vec!["commit", "-m"]);
        assert_eq!(sudo.token_unquoted, "hi");

        let timeout = parse_command_line("timeout -s KILL 30s cargo te", ShellDialect::Posix);
        assert_eq!(timeout.wrappers, vec!["timeout"]);
        assert_eq!(timeout.command_name.as_deref(), Some("cargo"));
        assert_eq!(timeout.token_unquoted, "te");

        let doas = parse_command_line("doas -u ops systemctl res", ShellDialect::Posix);
        assert_eq!(doas.wrappers, vec!["doas"]);
        assert_eq!(doas.command_name.as_deref(), Some("systemctl"));
        assert_eq!(doas.token_unquoted, "res");

        // Typing a flag directly on `sudo` keeps `sudo` as the command!
        let sudo_flag = parse_command_line("sudo -", ShellDialect::Posix);
        assert_eq!(sudo_flag.command_name.as_deref(), Some("sudo"));
        assert_eq!(
            sudo_flag.active_kind,
            ActiveTokenKind::LongFlag {
                prefix: "-".to_string()
            }
        );

        // Typing command after `sudo ` enters Command position.
        let sudo_cmd = parse_command_line("sudo pac", ShellDialect::Posix);
        assert_eq!(sudo_cmd.wrappers, vec!["sudo"]);
        assert_eq!(sudo_cmd.command_name, None);
        assert_eq!(sudo_cmd.active_kind, ActiveTokenKind::Command);
        assert_eq!(sudo_cmd.token_unquoted, "pac");
    }

    #[test]
    fn inline_flag_values_short_clusters_and_double_dash_parse_cleanly() {
        // Inline `--output=ya` sets replace_start_byte right after `=`.
        let inline = parse_command_line("kubectl get pods --output=ya", ShellDialect::Posix);
        assert_eq!(inline.command_name.as_deref(), Some("kubectl"));
        assert_eq!(
            inline.active_kind,
            ActiveTokenKind::FlagValue {
                flag_token: "--output".to_string(),
                eq_byte_offset: Some(25),
                value_prefix: "ya".to_string(),
                value_start_byte: 26,
            }
        );
        assert_eq!(inline.replace_start_byte, 26);
        assert_eq!(
            compute_replacement_bytes("kubectl get pods --output=ya", inline.replace_start_byte, "yaml", true),
            b"ml ".to_vec()
        );

        // Short cluster `-xzv`.
        let cluster = parse_command_line("tar -xzv", ShellDialect::Posix);
        assert_eq!(
            cluster.active_kind,
            ActiveTokenKind::ShortFlagCluster {
                raw: "-xzv".to_string(),
                flags_before_cursor: vec!['x', 'z', 'v'],
            }
        );

        // Separated short cluster ending in value-taking flag (`tar -xzf ` -> `-f`).
        let mut tar_val = parse_command_line("tar -xzf ar", ShellDialect::Posix);
        tar_val.resolve_separated_flag_value(|flag| flag == "-f" || flag == "--file");
        assert_eq!(
            tar_val.active_kind,
            ActiveTokenKind::FlagValue {
                flag_token: "-f".to_string(),
                eq_byte_offset: None,
                value_prefix: "ar".to_string(),
                value_start_byte: 9,
            }
        );
        assert!(tar_val.has_entered_flag(Some("-x"), None, true));
        assert!(tar_val.has_entered_flag(Some("-z"), None, true));
        assert!(tar_val.has_entered_flag(Some("-f"), None, true));
        assert!(!tar_val.has_entered_flag(Some("-v"), None, true));

        // After `--`, flags must NOT trigger.
        let dd = parse_command_line("git commit --amend -- -not-a-flag", ShellDialect::Posix);
        assert!(dd.after_double_dash);
        assert!(!dd.is_flag_position());
        assert_eq!(
            dd.active_kind,
            ActiveTokenKind::AfterDoubleDash {
                prefix: "-not-a-flag".to_string()
            }
        );
        assert!(dd.has_entered_flag(None, Some("--amend"), true));
    }

    #[test]
    fn env_var_detection_handles_posix_brace_powershell_and_cmd() {
        let p1 = parse_command_line("echo $HO", ShellDialect::Posix);
        assert_eq!(
            p1.active_kind,
            ActiveTokenKind::EnvVar {
                sigil_start_byte: 5,
                style: EnvVarStyle::Dollar,
                prefix: "HO".to_string(),
            }
        );
        assert_eq!(p1.replace_start_byte, 5);

        let p2 = parse_command_line("cat /tmp/${US", ShellDialect::Posix);
        assert_eq!(
            p2.active_kind,
            ActiveTokenKind::EnvVar {
                sigil_start_byte: 9,
                style: EnvVarStyle::DollarBrace,
                prefix: "US".to_string(),
            }
        );
        assert_eq!(p2.replace_start_byte, 9);

        // Single quotes suppress env var expansion.
        let sq = parse_command_line("echo '$HO", ShellDialect::Posix);
        assert!(!matches!(sq.active_kind, ActiveTokenKind::EnvVar { .. }));

        // PowerShell `$env:PA`.
        let ps = parse_command_line("Write-Output $env:PA", ShellDialect::PowerShell);
        assert_eq!(
            ps.active_kind,
            ActiveTokenKind::EnvVar {
                sigil_start_byte: 13,
                style: EnvVarStyle::PowerShellEnv,
                prefix: "PA".to_string(),
            }
        );

        // CMD `%USER`.
        let cmd = parse_command_line("echo %USER", ShellDialect::Cmd);
        assert_eq!(
            cmd.active_kind,
            ActiveTokenKind::EnvVar {
                sigil_start_byte: 5,
                style: EnvVarStyle::CmdPercent,
                prefix: "USER".to_string(),
            }
        );
    }

    #[test]
    fn escaping_and_replacement_handle_open_quotes_tilde_and_powershell() {
        // Open double quote + dir keeps quote open for chaining.
        let open_dir = escape_for_shell("My Documents/", ShellDialect::Posix, QuoteState::Double, true);
        assert_eq!(open_dir, "\"My Documents/");

        // Open double quote + file closes quote cleanly.
        let open_file = escape_for_shell("My File.txt", ShellDialect::Posix, QuoteState::Double, false);
        assert_eq!(open_file, "\"My File.txt\"");

        // Unquoted POSIX dir with space uses backslash escape (Enter & chaining both work!).
        let posix_dir = escape_for_shell("My Docs/", ShellDialect::Posix, QuoteState::None, true);
        assert_eq!(posix_dir, r"My\ Docs/");

        // Tilde path keeps `~/` unquoted so shell tilde expansion still runs!
        let tilde_file = escape_for_shell("~/My Docs/a.txt", ShellDialect::Posix, QuoteState::None, false);
        assert_eq!(tilde_file, r"~/My\ Docs/a.txt");

        // PowerShell preserves `\` and escapes spaces with backtick when chaining dirs.
        let ps_dir = escape_for_shell(r"C:\Program Files\", ShellDialect::PowerShell, QuoteState::None, true);
        assert_eq!(ps_dir, r"C:\Program` Files\");
        let ps_reparsed = parse_command_line(&format!("cd {ps_dir}"), ShellDialect::PowerShell);
        assert_eq!(ps_reparsed.token_unquoted, r"C:\Program Files\");

        // Item replacement honors explicit `replace_start_byte` (e.g. `$HO` -> `$HOME`).
        let parsed = parse_command_line("echo /tmp/$HO", ShellDialect::Posix);
        let item = CompletionItem::new("$HOME", "$HOME", CompletionKind::EnvVar)
            .with_append_space(false)
            .with_replace_start_byte(Some(parsed.replace_start_byte));
        assert_eq!(
            compute_item_replacement_bytes("echo /tmp/$HO", &parsed, &item),
            b"ME".to_vec()
        );

        // PowerShell single-dash parameters classify as LongFlag rather than short clusters,
        // and `wsl.exe -d Ubuntu -- git st` unwraps cleanly to `git`.
        let ps_flag = parse_command_line("Get-ChildItem -Rec", ShellDialect::PowerShell);
        assert_eq!(
            ps_flag.active_kind,
            ActiveTokenKind::LongFlag {
                prefix: "-Rec".to_string()
            }
        );
        let wsl_wrap = parse_command_line("wsl.exe -d Ubuntu -- git st", ShellDialect::PowerShell);
        assert_eq!(wsl_wrap.wrappers, vec!["wsl.exe"]);
        assert_eq!(wsl_wrap.command_name.as_deref(), Some("git"));
        assert_eq!(wsl_wrap.token_unquoted, "st");

        // UTF-8 multibyte fuzzy replacement counts characters, not raw bytes.
        let utf8 = parse_command_line("cd 中文目", ShellDialect::Posix);
        assert_eq!(
            compute_replacement_bytes("cd 中文目", utf8.replace_start_byte, "中文目录/", false),
            "录/".as_bytes().to_vec()
        );

        // PowerShell `$中文` never panics on non-ASCII char boundary in `$env:` detection.
        let ps_cjk = parse_command_line("echo $中文", ShellDialect::PowerShell);
        assert_eq!(ps_cjk.command_name.as_deref(), Some("echo"));

        // Quoted inline flag values (`--output="ya`, `--file="My Doc`, `--message="hi`) parse cleanly.
        let quoted_eq = parse_command_line("kubectl get pods --output=\"ya", ShellDialect::Posix);
        assert_eq!(
            quoted_eq.active_kind,
            ActiveTokenKind::FlagValue {
                flag_token: "--output".to_string(),
                eq_byte_offset: Some(25),
                value_prefix: "ya".to_string(),
                value_start_byte: 26,
            }
        );
        assert_eq!(quoted_eq.quote_state, QuoteState::Double);
        let quoted_msg = parse_command_line("git commit --message=\"hi", ShellDialect::Posix);
        assert!(matches!(
            quoted_msg.active_kind,
            ActiveTokenKind::FlagValue { ref flag_token, ref value_prefix, .. }
                if flag_token == "--message" && value_prefix == "hi"
        ));
    }
}
