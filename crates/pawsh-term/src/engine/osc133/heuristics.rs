const MAX_HEURISTIC_PROMPT_CHARS: usize = 200;

/// Returns `true` if `prefix` resembles an interactive confirmation, password prompt,
/// prose sentence, or other non-shell line where IntelliSense must stay silent.
fn looks_like_interactive_or_non_shell_prefix(prefix: &str, allow_status_question: bool) -> bool {
    const PATTERNS: &[&str] = &[
        "[y/n]",
        "(y/n)",
        "(yes/no)",
        "[yes/no]",
        "yes/no/[fingerprint]",
        "(y/n/a)",
        "[y/n/q]",
        "[y/n/a]",
        "password:",
        "password ",
        "passphrase",
        "'s password",
        "verification code",
        "enter pin",
        "pin:",
        "passcode:",
        "passcode ",
        "otp:",
        "2fa",
        "mfa",
        "totp",
        "secret:",
        "token:",
        "api key",
        "private key",
        "login:",
        "username:",
        "continue?",
        "proceed?",
        "overwrite?",
        "are you sure",
        "do you want to",
        "press any key",
        "press enter",
        ", ",
    ];
    let lower = prefix.to_ascii_lowercase();
    if PATTERNS.iter().any(|pat| lower.contains(pat)) {
        return true;
    }
    if !allow_status_question
        && lower.contains("? ")
        && !prefix.contains(['@', '/', '\\', '~', ':'])
    {
        return true;
    }
    false
}

#[inline]
fn has_windows_drive_start(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
}

/// Finds the byte offset of a Windows drive path (`X:\` or `X:/`) or UNC path (`\\`)
/// at the start of `s`, after whitespace, or after a non-ASCII glyph (e.g. Nerd Font icon).
fn find_windows_path_offset(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    for (idx, ch) in s.char_indices() {
        let valid_lead = idx == 0
            || s[..idx]
                .chars()
                .next_back()
                .is_some_and(|prev| prev.is_whitespace() || !prev.is_ascii());
        if !valid_lead {
            continue;
        }
        if ch.is_ascii_alphabetic()
            && idx + 2 < bytes.len()
            && bytes[idx + 1] == b':'
            && (bytes[idx + 2] == b'\\' || bytes[idx + 2] == b'/')
        {
            return Some(idx);
        }
        if ch == '\\' && idx + 1 < bytes.len() && bytes[idx + 1] == b'\\' {
            return Some(idx);
        }
    }
    None
}

#[inline]
fn is_nerd_font_icon(ch: char) -> bool {
    matches!(ch, '\u{e000}'..='\u{f8ff}' | '\u{f0000}'..='\u{ffffd}' | '\u{100000}'..='\u{10fffd}')
}

/// Strips an optional leading virtual-env tag such as `(.venv) `.
fn strip_leading_venv_tag(s: &str) -> &str {
    if let Some(after_open) = s.strip_prefix('(')
        && let Some(close_idx) = after_open.find(") ")
        && close_idx > 0
        && !after_open[..close_idx].contains('\n')
    {
        return &after_open[close_idx + 2..];
    }
    s
}

#[inline]
fn looks_like_prompt_segment(trimmed: &str) -> bool {
    trimmed.contains(['@', '/', '~', ':', ']', ')']) || !trimmed.contains(char::is_whitespace)
}

#[inline]
fn looks_like_root_prompt_segment(trimmed: &str) -> bool {
    trimmed.contains(['@', '/', '~', ':', ']', ')'])
        || trimmed.starts_with("root")
        || trimmed.starts_with("sh-")
        || trimmed.starts_with("bash-")
        || trimmed.starts_with("ash-")
}

fn is_valid_dollar_prompt(prefix: &str) -> bool {
    if prefix.chars().count() > MAX_HEURISTIC_PROMPT_CHARS
        || looks_like_interactive_or_non_shell_prefix(prefix, false)
    {
        return false;
    }
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return true;
    }
    if prefix.ends_with(' ') {
        looks_like_prompt_segment(trimmed)
    } else {
        !matches!(
            prefix.chars().last(),
            Some('\\' | '$' | '(' | '"' | '\'' | '?' | '=')
        )
    }
}

fn is_valid_hash_prompt(prefix: &str) -> bool {
    if prefix.chars().count() > MAX_HEURISTIC_PROMPT_CHARS
        || looks_like_interactive_or_non_shell_prefix(prefix, false)
        || prefix.ends_with(['=', '-'])
    {
        return false;
    }
    let trimmed = prefix.trim();
    if trimmed.is_empty() || looks_like_root_prompt_segment(trimmed) {
        return true;
    }
    // Single-token root host prompts such as `alpine# `, `openwrt# `, `prod-01# `.
    !prefix.ends_with(' ')
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn is_valid_percent_prompt(prefix: &str) -> bool {
    if prefix.chars().count() > MAX_HEURISTIC_PROMPT_CHARS
        || looks_like_interactive_or_non_shell_prefix(prefix, false)
    {
        return false;
    }
    let trimmed = prefix.trim();
    if trimmed.is_empty() {
        return true;
    }
    if matches!(trimmed.chars().last(), Some('0'..='9' | '.' | '%')) {
        return false;
    }
    if prefix.ends_with(' ') {
        looks_like_prompt_segment(trimmed)
    } else {
        true
    }
}

fn is_valid_gt_prompt(prefix: &str) -> bool {
    if prefix.chars().count() > MAX_HEURISTIC_PROMPT_CHARS
        || looks_like_interactive_or_non_shell_prefix(prefix, false)
    {
        return false;
    }
    if prefix.ends_with(['-', '=', '>', '[']) {
        return false;
    }
    let body = strip_leading_venv_tag(prefix).trim_start();
    if body.is_empty() {
        return false;
    }
    if body == "PS"
        || body.starts_with("PS ")
        || has_windows_drive_start(body)
        || body.starts_with("\\\\")
        || find_windows_path_offset(body).is_some()
    {
        return true;
    }
    let trimmed_end = body.trim_end();
    if trimmed_end.ends_with("╰─")
        || trimmed_end.ends_with("└─")
        || trimmed_end.ends_with('╰')
        || trimmed_end.ends_with('└')
    {
        return true;
    }
    !body.contains("://") && body.contains(['@', '/', '\\', '~'])
}

/// Parses Oh-My-Zsh `robbyrussell`-style prompts (`➜  ~ cmd`, `➜  proj git:(main) cmd`,
/// `➜  proj git:(main) ✗ cmd`), returning the byte offset immediately after the prompt prefix
/// (where user command input begins).
fn parse_robbyrussell_prompt_end(line: &str, after_arrow: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    let len = bytes.len();
    let mut pos = after_arrow;
    // Skip spaces between `➜` and the directory segment.
    while pos < len && bytes[pos] == b' ' {
        pos += 1;
    }
    if pos >= len {
        return None;
    }

    // Consume directory segment token (must be terminated by whitespace).
    let dir_start = pos;
    while pos < len && !bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    if pos == dir_start || pos >= len {
        return None;
    }
    if line[..pos].chars().count() > MAX_HEURISTIC_PROMPT_CHARS {
        return None;
    }
    while pos < len && bytes[pos] == b' ' {
        pos += 1;
    }

    // Optional VCS status tag: `git:(branch)`, `hg:(branch)`, `svn:(rev)` followed by space.
    let rem = &line[pos..];
    if rem.starts_with("git:(") || rem.starts_with("hg:(") || rem.starts_with("svn:(") {
        let mut vcs_end = pos;
        while vcs_end < len && !bytes[vcs_end].is_ascii_whitespace() {
            vcs_end += 1;
        }
        if vcs_end < len && line[..vcs_end].chars().count() <= MAX_HEURISTIC_PROMPT_CHARS {
            pos = vcs_end;
            while pos < len && bytes[pos] == b' ' {
                pos += 1;
            }
        }
    }

    // Optional dirty indicator (`✗ `, `✘ `, `⚡ `) followed by space.
    for dirty in ["✗ ", "✘ ", "⚡ "] {
        if line[pos..].starts_with(dirty)
            && line[..pos + dirty.len()].chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
        {
            pos += dirty.len();
            while pos < len && bytes[pos] == b' ' {
                pos += 1;
            }
            break;
        }
    }

    Some(pos)
}

/// Strictly locates a recognized interactive shell prompt delimiter (fallback when OSC 133 B is
/// absent). Returns `(delimiter_start_byte, input_start_byte)` or `None` when the line does not
/// clearly start with a shell prompt.
pub(crate) fn find_heuristic_prompt_split(line: &str) -> Option<(usize, usize)> {
    if line.is_empty() {
        return None;
    }

    // Track the earliest valid shell prompt match as `(delimiter_start_byte, input_start_byte)`.
    let mut best: Option<(usize, usize)> = None;
    let mut record = |start: usize, after: usize| {
        if best.is_none_or(|(prev_start, _)| start < prev_start) {
            best = Some((start, after));
        }
    };

    for delim in ["❯ ", "λ ", "› ", "» ", "➔ ", "➤ ", "▶ ", "▸ "] {
        if let Some(idx) = line.find(delim) {
            let prefix = &line[..idx];
            if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
                && !looks_like_interactive_or_non_shell_prefix(prefix, true)
            {
                record(idx, idx + delim.len());
            }
        }
    }

    if let Some(idx) = line.find("➜ ") {
        let prefix = &line[..idx];
        if prefix.trim().is_empty() {
            let after_arrow = idx + "➜ ".len();
            if line[after_arrow..].starts_with(' ') {
                if let Some(after) = parse_robbyrussell_prompt_end(line, after_arrow) {
                    // Use `after` for both prefix-end and input-start so CWD hint extraction sees
                    // the directory segment between `➜  ` and the command.
                    record(after, after);
                }
            } else {
                record(idx, after_arrow);
            }
        } else if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
            && !looks_like_interactive_or_non_shell_prefix(prefix, true)
        {
            record(idx, idx + "➜ ".len());
        }
    }

    for (idx, _) in line.match_indices("$ ") {
        if is_valid_dollar_prompt(&line[..idx]) {
            record(idx, idx + 2);
            break;
        }
    }

    for (idx, _) in line.match_indices("# ") {
        if is_valid_hash_prompt(&line[..idx]) {
            record(idx, idx + 2);
            break;
        }
    }

    for (idx, _) in line.match_indices("% ") {
        if is_valid_percent_prompt(&line[..idx]) {
            record(idx, idx + 2);
            break;
        }
    }

    for (idx, _) in line.match_indices("> ") {
        if is_valid_gt_prompt(&line[..idx]) {
            record(idx, idx + 2);
            break;
        }
    }

    // Handle `cmd.exe` prompts without a trailing space, e.g. `C:\Users\dev>dir`
    // or `(.venv) C:\Users\dev>cargo test`.
    let body = strip_leading_venv_tag(line);
    let body_offset = line.len() - body.len();
    if has_windows_drive_start(body)
        && let Some(rel_gt) = body.find('>')
    {
        let prefix = &line[..body_offset + rel_gt];
        if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
            && !looks_like_interactive_or_non_shell_prefix(prefix, false)
            && !prefix.ends_with(['-', '=', '>', '['])
        {
            let mut after = body_offset + rel_gt + 1;
            if line[after..].starts_with(' ') {
                after += 1;
            }
            record(body_offset + rel_gt, after);
        }
    }

    // Fallback for weaker `→ ` arrow prompts (avoid stealing splits from `main → origin ❯ cmd`).
    if best.is_none()
        && let Some(idx) = line.find("→ ")
    {
        let prefix = &line[..idx];
        if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
            && !looks_like_interactive_or_non_shell_prefix(prefix, true)
        {
            best = Some((idx, idx + "→ ".len()));
        }
    }

    // Fallback for Powerline / Agnoster / Powerlevel10k segmented prompts (`user@host  ~  cmd`):
    // pick the LAST Powerline terminator within `MAX_HEURISTIC_PROMPT_CHARS`.
    if best.is_none() {
        let mut last_pl: Option<(usize, usize)> = None;
        for delim in ["\u{e0b0} ", "\u{e0b4} ", "\u{e0b8} ", "\u{e0bc} "] {
            for (idx, _) in line.match_indices(delim) {
                let prefix = &line[..idx];
                if prefix.chars().count() <= MAX_HEURISTIC_PROMPT_CHARS
                    && !looks_like_interactive_or_non_shell_prefix(prefix, true)
                    && last_pl.is_none_or(|(prev_idx, _)| idx > prev_idx)
                {
                    last_pl = Some((idx, idx + delim.len()));
                }
            }
        }
        best = last_pl;
    }

    best
}

/// Returns `true` when `line` resembles the upper header line of a multi-line shell prompt
/// (e.g. Starship `~/app on  main`, Powerlevel10k `╭─ user@host ~/proj`, Kali `┌──(u㉿h)-[~]`).
pub(crate) fn looks_like_multiline_prompt_header(prev_line: &str, cur_prefix: &str) -> bool {
    let trimmed_prev = prev_line.trim();
    if trimmed_prev.is_empty() || trimmed_prev.chars().count() > MAX_HEURISTIC_PROMPT_CHARS {
        return false;
    }
    let cur_t = cur_prefix.trim();
    if cur_t.chars().count() > 16 {
        return false;
    }
    let cur_has_multiline_marker = cur_t.is_empty()
        || cur_t.contains(['╰', '└', '❯', '➜', 'λ', '›', '»'])
        || matches!(cur_t, "$" | "#" | "%" | ">");
    if !cur_has_multiline_marker {
        return false;
    }
    cur_t.contains(['╰', '└'])
        || trimmed_prev.contains(['┌', '╭', '@', '\u{e0b0}', '\u{e0b4}'])
        || trimmed_prev.contains(" on ")
        || trimmed_prev.contains(" in ")
        || trimmed_prev.contains("git:")
        || trimmed_prev.chars().any(is_nerd_font_icon)
}

/// Extracts the primary executable and first non-flag subcommand token from a command line,
/// skipping leading `KEY=VAL` environment assignments and common wrappers (`sudo`, `env`, `time`).
fn parse_command_head(cmd: &str) -> Option<(&str, Option<&str>, bool)> {
    let mut iter = cmd.split_whitespace();
    let mut saw_sudo_shell = false;
    while let Some(tok) = iter.next() {
        // Skip leading `KEY=VAL` assignments.
        if let Some((k, _)) = tok.split_once('=')
            && !k.is_empty()
            && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            continue;
        }
        let base = tok.rsplit(['/', '\\']).next().unwrap_or(tok);
        if base.eq_ignore_ascii_case("sudo") {
            let mut next_tok = iter.next();
            while let Some(arg) = next_tok {
                if arg == "-i" || arg == "-s" || arg == "--login" || arg == "--shell" {
                    saw_sudo_shell = true;
                    next_tok = iter.next();
                } else if matches!(arg, "-u" | "-g" | "-C" | "-n" | "-p" | "-h") {
                    let _ = iter.next();
                    next_tok = iter.next();
                } else if arg.starts_with('-') {
                    next_tok = iter.next();
                } else {
                    let sub_base = arg.rsplit(['/', '\\']).next().unwrap_or(arg);
                    let first_sub = iter.find(|t| !t.starts_with('-'));
                    return Some((sub_base, first_sub, saw_sudo_shell));
                }
            }
            return saw_sudo_shell.then_some(("sudo", None, true));
        }
        if matches!(
            base.to_ascii_lowercase().as_str(),
            "env" | "time" | "command" | "exec" | "nice"
        ) {
            continue;
        }
        let first_sub = iter.find(|t| !t.starts_with('-'));
        return Some((base, first_sub, saw_sudo_shell));
    }
    None
}

/// Returns `true` when `cmd` is an interactive remote or WSL session launcher (`ssh`, `mosh`,
/// `telnet`, `wsl`, `docker exec`, `podman exec`, `kubectl exec`) run inside a local terminal.
pub fn is_interactive_remote_command(cmd: &str) -> bool {
    let Some((exe, sub, _)) = parse_command_head(cmd) else {
        return false;
    };
    let lower = exe.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "ssh" | "ssh.exe" | "mosh" | "slogin" | "telnet" | "telnet.exe" | "wsl" | "wsl.exe"
    ) {
        return true;
    }
    if matches!(
        lower.as_str(),
        "docker" | "docker.exe" | "podman" | "podman.exe" | "kubectl" | "kubectl.exe"
    ) && sub.is_some_and(|s| s.eq_ignore_ascii_case("exec") || s.eq_ignore_ascii_case("attach"))
    {
        return true;
    }
    false
}

/// Returns `true` when `cmd` launches an interactive remote session or nested subshell where the
/// outer shell's OSC 133 `Running` block remains active while an inner prompt is displayed.
pub fn is_interactive_subshell_command(cmd: &str) -> bool {
    if is_interactive_remote_command(cmd) {
        return true;
    }
    let Some((exe, _, saw_sudo_shell)) = parse_command_head(cmd) else {
        return false;
    };
    if saw_sudo_shell {
        return true;
    }
    matches!(
        exe.to_ascii_lowercase().as_str(),
        "su" | "bash" | "zsh" | "fish" | "sh" | "dash" | "ash" | "tmux" | "screen"
    )
}

/// Returns `true` when `cmd` consists solely of password-masking glyphs (e.g. `****`, `••••`),
/// ensuring masked interactive secret prompts are never recorded into command history.
pub(crate) fn looks_like_masked_secret_input(cmd: &str) -> bool {
    let trimmed = cmd.trim();
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|ch| matches!(ch, '*' | '•' | '●' | '◦' | '·' | '▪'))
}

/// Extracts a best-effort local/remote CWD hint directly from a shell prompt prefix (never inspecting
/// Pawsh's own `std::env::current_dir()`). Returns `None` for truncated paths containing `...`.
pub(crate) fn extract_cwd_hint_from_prompt_prefix(prefix: &str) -> Option<String> {
    let trimmed = strip_leading_venv_tag(prefix).trim();
    if trimmed.is_empty() {
        return None;
    }

    // Case A: Windows drive/UNC path (PowerShell, cmd.exe, icon-prefixed prompts).
    let win_body = trimmed.strip_prefix("PS ").map_or(trimmed, str::trim_start);
    if let Some(start) = find_windows_path_offset(win_body) {
        let mut path = &win_body[start..];
        for stop in [" (", " [", " on ", " git:"] {
            if let Some(pos) = path.find(stop) {
                path = &path[..pos];
            }
        }
        if let Some((icon_pos, _)) = path.char_indices().find(|&(_, ch)| is_nerd_font_icon(ch)) {
            path = &path[..icon_pos];
        }
        let cleaned = path.trim_end_matches(|c: char| c.is_whitespace() || c == '>');
        if !cleaned.is_empty() && !cleaned.contains("...") {
            return Some(cleaned.to_string());
        }
        return None;
    }

    // Case B: Unix `user@host:~/path` or `user@host:/path` (including bracketed `[user@host:~/path]`).
    if let Some(colon_idx) = trimmed.rfind(':') {
        let after_colon = &trimmed[colon_idx + 1..];
        if after_colon.starts_with('~') || after_colon.starts_with('/') {
            let raw_cand = after_colon.split_whitespace().next().unwrap_or("");
            let candidate = raw_cand.trim_end_matches(|c: char| {
                matches!(c, ']' | ')' | '$' | '#' | '%' | '>' | ':') || is_nerd_font_icon(c)
            });
            if !candidate.is_empty() && !candidate.contains("...") {
                return Some(candidate.to_string());
            }
            return None;
        }
    }

    // Case C: Standalone Unix path token (e.g. `user@mac ~ `, `[user@host ~]`,
    // `[root@host /etc/nginx]`, `┌──(user㉿kali)-[~]`, `user@host  ~/app `).
    for tok in trimmed.split_whitespace().rev() {
        if tok.starts_with("git:")
            || tok.starts_with("hg:")
            || tok.starts_with("svn:")
            || (tok.starts_with('(') && tok.ends_with(')'))
        {
            continue;
        }
        let inner = if let Some(lbr) = tok.rfind('[')
            && let Some(rbr) = tok[lbr + 1..].find(']')
        {
            &tok[lbr + 1..lbr + 1 + rbr]
        } else {
            tok
        };
        let cleaned = inner
            .trim_start_matches(|c: char| matches!(c, '[' | '(') || is_nerd_font_icon(c))
            .trim_end_matches(|c: char| {
                matches!(c, ']' | ')' | '$' | '#' | '%' | '>' | ':') || is_nerd_font_icon(c)
            });
        if (cleaned == "~" || cleaned.starts_with("~/") || cleaned.starts_with('/'))
            && !cleaned.contains("...")
        {
            return Some(cleaned.to_string());
        }
    }

    None
}
