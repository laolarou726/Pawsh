//! Bounded recursive remote filename and text content search over SFTP with glob, substring,
//! and pure-Rust linear-time NFA regex matching.

use crate::sftp::{SftpClient, SftpError, SftpFileKind, SftpMetadata, TransferCancelToken};
use crate::ssh_config::glob_match_ci;
use std::collections::VecDeque;

/// Default maximum directory traversal depth for remote SFTP searches.
pub const DEFAULT_SEARCH_MAX_DEPTH: usize = 8;

/// Default maximum matching files returned by a remote SFTP search.
pub const DEFAULT_SEARCH_MAX_RESULTS: usize = 200;

/// Default maximum remote file size scanned during text content search (2 MiB).
pub const DEFAULT_SEARCH_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Maximum matching lines collected per file to keep memory bounded on large log files.
const MAX_LINE_MATCHES_PER_FILE: usize = 64;

/// Matching strategy for remote filename or file-content search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteSearchPattern {
    Substring {
        query: String,
        case_sensitive: bool,
    },
    Glob {
        pattern: String,
        case_sensitive: bool,
    },
    Regex {
        pattern: String,
        case_sensitive: bool,
    },
}

/// Configuration for [`search_remote`] and [`SftpClient::search`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSearchOptions {
    pub root_dir: String,
    pub filename_pattern: Option<RemoteSearchPattern>,
    pub content_pattern: Option<RemoteSearchPattern>,
    pub max_depth: usize,
    pub max_results: usize,
    pub max_file_size_bytes: u64,
    pub include_hidden: bool,
}

impl RemoteSearchOptions {
    pub fn new(root_dir: impl Into<String>) -> Self {
        Self {
            root_dir: root_dir.into(),
            filename_pattern: None,
            content_pattern: None,
            max_depth: DEFAULT_SEARCH_MAX_DEPTH,
            max_results: DEFAULT_SEARCH_MAX_RESULTS,
            max_file_size_bytes: DEFAULT_SEARCH_MAX_FILE_BYTES,
            include_hidden: false,
        }
    }

    pub fn with_filename_pattern(mut self, pattern: RemoteSearchPattern) -> Self {
        self.filename_pattern = Some(pattern);
        self
    }

    pub fn with_content_pattern(mut self, pattern: RemoteSearchPattern) -> Self {
        self.content_pattern = Some(pattern);
        self
    }

    pub fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    pub fn with_max_results(mut self, max_results: usize) -> Self {
        self.max_results = max_results;
        self
    }

    pub fn with_max_file_size_bytes(mut self, max_bytes: u64) -> Self {
        self.max_file_size_bytes = max_bytes;
        self
    }

    pub fn with_include_hidden(mut self, include_hidden: bool) -> Self {
        self.include_hidden = include_hidden;
        self
    }
}

/// Single matching line within a remote file returned by text content search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteContentMatch {
    /// 1-based line number in the remote file.
    pub line_number: usize,
    pub line_text: String,
    /// Byte offset where the matched span starts in `line_text`.
    pub match_start: usize,
    /// Byte offset where the matched span ends in `line_text`.
    pub match_end: usize,
}

/// Single matching remote entry discovered by [`search_remote`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteSearchMatch {
    pub path: String,
    pub name: String,
    pub metadata: SftpMetadata,
    pub line_matches: Vec<RemoteContentMatch>,
}

/// Aggregate result returned by [`search_remote`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteSearchReport {
    pub matches: Vec<RemoteSearchMatch>,
    pub dirs_visited: usize,
    pub files_scanned: usize,
    pub truncated: bool,
    pub cancelled: bool,
}

enum CompiledMatcher {
    Substring {
        needle: String,
        needle_lower: String,
        case_sensitive: bool,
    },
    Glob {
        pattern: String,
        case_sensitive: bool,
    },
    Regex(SimpleRegex),
}

impl CompiledMatcher {
    fn compile(pattern: &RemoteSearchPattern) -> Result<Self, SftpError> {
        match pattern {
            RemoteSearchPattern::Substring {
                query,
                case_sensitive,
            } => Ok(Self::Substring {
                needle: query.clone(),
                needle_lower: query.to_ascii_lowercase(),
                case_sensitive: *case_sensitive,
            }),
            RemoteSearchPattern::Glob {
                pattern,
                case_sensitive,
            } => Ok(Self::Glob {
                pattern: pattern.clone(),
                case_sensitive: *case_sensitive,
            }),
            RemoteSearchPattern::Regex {
                pattern,
                case_sensitive,
            } => Ok(Self::Regex(
                SimpleRegex::compile(pattern, *case_sensitive)
                    .map_err(|err| SftpError::Protocol(format!("invalid search regex: {err}")))?,
            )),
        }
    }

    fn matches_name(&self, name: &str) -> bool {
        match self {
            Self::Substring {
                needle,
                needle_lower,
                case_sensitive,
            } => {
                if *case_sensitive {
                    name.contains(needle.as_str())
                } else {
                    name.to_ascii_lowercase().contains(needle_lower.as_str())
                }
            }
            Self::Glob {
                pattern,
                case_sensitive,
            } => {
                if *case_sensitive {
                    glob_match_cs(pattern, name)
                } else {
                    glob_match_ci(pattern, name)
                }
            }
            Self::Regex(re) => re.find(name).is_some(),
        }
    }

    fn find_in_line(&self, line: &str) -> Option<(usize, usize)> {
        match self {
            Self::Substring {
                needle,
                needle_lower,
                case_sensitive,
            } => {
                if needle.is_empty() {
                    return Some((0, 0));
                }
                if *case_sensitive {
                    line.find(needle.as_str()).map(|s| (s, s + needle.len()))
                } else {
                    find_substring_ci(line, needle_lower)
                }
            }
            Self::Glob {
                pattern,
                case_sensitive,
            } => {
                let matched = if *case_sensitive {
                    glob_match_cs(pattern, line)
                } else {
                    glob_match_ci(pattern, line)
                };
                matched.then_some((0, line.len()))
            }
            Self::Regex(re) => re.find(line),
        }
    }
}

/// Runs a bounded breadth-first remote search over SFTP starting at `options.root_dir`.
///
/// Honors `max_depth`, `max_results`, `max_file_size_bytes`, `include_hidden`, and cooperative
/// cancellation via `cancel`. Never traverses symlinked directories to avoid cycles.
pub async fn search_remote(
    client: &SftpClient,
    options: &RemoteSearchOptions,
    cancel: &TransferCancelToken,
) -> Result<RemoteSearchReport, SftpError> {
    let name_matcher = options
        .filename_pattern
        .as_ref()
        .map(CompiledMatcher::compile)
        .transpose()?;
    let content_matcher = options
        .content_pattern
        .as_ref()
        .map(CompiledMatcher::compile)
        .transpose()?;

    if name_matcher.is_none() && content_matcher.is_none() {
        return Err(SftpError::Protocol(
            "remote search requires at least a filename_pattern or content_pattern".to_string(),
        ));
    }

    let mut report = RemoteSearchReport::default();
    if options.max_results == 0 {
        report.truncated = true;
        return Ok(report);
    }

    let mut queue: VecDeque<(String, usize)> = VecDeque::new();
    queue.push_back((options.root_dir.clone(), 0));

    while let Some((dir, depth)) = queue.pop_front() {
        if cancel.is_cancelled() {
            report.cancelled = true;
            return Ok(report);
        }

        let entries = match client.ls(&dir).await {
            Ok(list) => list,
            Err(err) if err.is_permission_denied() || err.is_not_found() => {
                // Skip unreadable subdirectories gracefully during recursive search.
                if depth == 0 {
                    return Err(err);
                }
                continue;
            }
            Err(err) => return Err(err),
        };
        report.dirs_visited += 1;

        for entry in entries {
            if cancel.is_cancelled() {
                report.cancelled = true;
                return Ok(report);
            }
            if !options.include_hidden && entry.name.starts_with('.') {
                continue;
            }

            let is_dir = entry.metadata.kind == SftpFileKind::Directory;
            let is_file = entry.metadata.kind == SftpFileKind::File;

            if is_dir {
                if depth < options.max_depth {
                    queue.push_back((entry.path.clone(), depth + 1));
                } else {
                    report.truncated = true;
                }
            }

            let name_ok = name_matcher
                .as_ref()
                .is_none_or(|matcher| matcher.matches_name(&entry.name));

            if let Some(ref c_matcher) = content_matcher {
                if !is_file || !name_ok {
                    continue;
                }
                if entry.metadata.size > options.max_file_size_bytes {
                    continue;
                }
                let max_read = usize::try_from(options.max_file_size_bytes).unwrap_or(usize::MAX);
                let bytes = match client.read_file_bytes(&entry.path, max_read).await {
                    Ok(bytes) => bytes,
                    Err(
                        err
                        @ (SftpError::Timeout { .. } | SftpError::Closed | SftpError::Cancelled),
                    ) => {
                        return Err(err);
                    }
                    Err(_) => continue,
                };
                report.files_scanned += 1;
                // Skip likely binary files containing NUL bytes in their header/body.
                if bytes.iter().take(8192).any(|&b| b == 0) {
                    continue;
                }
                let text = String::from_utf8_lossy(&bytes);
                let line_matches = scan_text_lines(&text, c_matcher);
                if !line_matches.is_empty() {
                    report.matches.push(RemoteSearchMatch {
                        path: entry.path,
                        name: entry.name,
                        metadata: entry.metadata,
                        line_matches,
                    });
                    if report.matches.len() >= options.max_results {
                        report.truncated = true;
                        return Ok(report);
                    }
                }
            } else if name_ok {
                report.matches.push(RemoteSearchMatch {
                    path: entry.path,
                    name: entry.name,
                    metadata: entry.metadata,
                    line_matches: Vec::new(),
                });
                if report.matches.len() >= options.max_results {
                    report.truncated = true;
                    return Ok(report);
                }
            }
        }
    }

    Ok(report)
}

fn scan_text_lines(text: &str, matcher: &CompiledMatcher) -> Vec<RemoteContentMatch> {
    let mut matches = Vec::new();
    for (idx, raw_line) in text.lines().enumerate() {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if let Some((start, end)) = matcher.find_in_line(line) {
            matches.push(RemoteContentMatch {
                line_number: idx + 1,
                line_text: line.to_string(),
                match_start: start,
                match_end: end,
            });
            if matches.len() >= MAX_LINE_MATCHES_PER_FILE {
                break;
            }
        }
    }
    matches
}

fn find_substring_ci(haystack: &str, needle_lower: &str) -> Option<(usize, usize)> {
    let h_chars: Vec<(usize, char)> = haystack.char_indices().collect();
    let n_chars: Vec<char> = needle_lower.chars().collect();
    if n_chars.is_empty() {
        return Some((0, 0));
    }
    if n_chars.len() > h_chars.len() {
        return None;
    }
    for start in 0..=(h_chars.len() - n_chars.len()) {
        let matched = h_chars[start..start + n_chars.len()]
            .iter()
            .zip(n_chars.iter())
            .all(|((_, hc), nc)| hc.to_ascii_lowercase() == *nc);
        if matched {
            let byte_start = h_chars[start].0;
            let last_idx = start + n_chars.len() - 1;
            let byte_end = h_chars[last_idx].0 + h_chars[last_idx].1.len_utf8();
            return Some((byte_start, byte_end));
        }
    }
    None
}

fn glob_match_cs(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

// ============================================================================
// Pure-Rust Linear-Time Thompson NFA Regex Engine (zero external deps, ReDoS-safe)
// ============================================================================

/// Pure-Rust linear-time NFA regular expression matcher supporting standard regex syntax:
/// literals, `.`, `^`, `$`, `*`, `+`, `?`, `{n}`, `{n,}`, `{n,m}`, `[a-z0-9_]`, `[^...]`,
/// `\d`/`\D`/`\w`/`\W`/`\s`/`\S`, escapes, alternation `|`, grouping `(...)`/`(?:...)`, and `(?i)`.
#[derive(Clone, Debug)]
pub struct SimpleRegex {
    states: Vec<NfaState>,
    start: usize,
    case_sensitive: bool,
}

#[derive(Clone, Debug)]
enum CharMatcher {
    Any,
    Literal(char),
    Digit,
    NonDigit,
    Word,
    NonWord,
    Space,
    NonSpace,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
        shorthands: Vec<CharMatcher>,
    },
}

impl CharMatcher {
    fn matches(&self, ch: char, case_sensitive: bool) -> bool {
        match self {
            Self::Any => ch != '\n',
            Self::Literal(expected) => {
                if case_sensitive {
                    ch == *expected
                } else {
                    ch.eq_ignore_ascii_case(expected)
                }
            }
            Self::Digit => ch.is_ascii_digit(),
            Self::NonDigit => !ch.is_ascii_digit(),
            Self::Word => ch.is_ascii_alphanumeric() || ch == '_',
            Self::NonWord => !(ch.is_ascii_alphanumeric() || ch == '_'),
            Self::Space => ch.is_ascii_whitespace(),
            Self::NonSpace => !ch.is_ascii_whitespace(),
            Self::Class {
                negated,
                ranges,
                shorthands,
            } => {
                let cmp_ch = if case_sensitive {
                    ch
                } else {
                    ch.to_ascii_lowercase()
                };
                let in_ranges = ranges.iter().any(|&(lo, hi)| {
                    if case_sensitive {
                        ch >= lo && ch <= hi
                    } else {
                        let l = lo.to_ascii_lowercase();
                        let h = hi.to_ascii_lowercase();
                        cmp_ch >= l && cmp_ch <= h
                    }
                });
                let in_shorthands = shorthands.iter().any(|s| s.matches(ch, case_sensitive));
                let hit = in_ranges || in_shorthands;
                if *negated { !hit } else { hit }
            }
        }
    }
}

#[derive(Clone, Debug)]
enum NfaState {
    Match,
    Split(usize, usize),
    Jump(usize),
    AnchorStart(usize),
    AnchorEnd(usize),
    Consume(CharMatcher, usize),
}

#[derive(Clone, Debug)]
enum Ast {
    Empty,
    AnchorStart,
    AnchorEnd,
    Atom(CharMatcher),
    Concat(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat {
        inner: Box<Ast>,
        min: usize,
        max: Option<usize>,
    },
}

const MAX_REGEX_QUANTIFIER_EXPANSION: usize = 64;

impl SimpleRegex {
    /// Compiles a regular expression pattern into a linear-time Thompson NFA.
    pub fn compile(pattern: &str, case_sensitive: bool) -> Result<Self, String> {
        let mut effective_cs = case_sensitive;
        let pat = if let Some(rest) = pattern.strip_prefix("(?i)") {
            effective_cs = false;
            rest
        } else {
            pattern
        };

        let chars: Vec<char> = pat.chars().collect();
        let mut parser = RegexParser {
            chars: &chars,
            pos: 0,
        };
        let ast = parser.parse_alt()?;
        if parser.pos < chars.len() {
            return Err(format!(
                "unexpected character '{}' at position {}",
                chars[parser.pos], parser.pos
            ));
        }

        let mut compiler = NfaCompiler { states: Vec::new() };
        let match_state = compiler.push(NfaState::Match);
        let start = compiler.compile(&ast, match_state);
        Ok(Self {
            states: compiler.states,
            start,
            case_sensitive: effective_cs,
        })
    }

    /// Finds the leftmost match `(byte_start, byte_end)` inside `text`.
    pub fn find(&self, text: &str) -> Option<(usize, usize)> {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        for start_idx in 0..=chars.len() {
            if let Some(end_idx) = self.match_from(&chars, start_idx) {
                let byte_start = chars.get(start_idx).map_or(text.len(), |(b, _)| *b);
                let byte_end = chars.get(end_idx).map_or(text.len(), |(b, _)| *b);
                return Some((byte_start, byte_end));
            }
        }
        None
    }

    /// Returns `true` if the regex matches anywhere inside `text`.
    pub fn is_match(&self, text: &str) -> bool {
        self.find(text).is_some()
    }

    fn match_from(&self, chars: &[(usize, char)], start_idx: usize) -> Option<usize> {
        let mut current = vec![false; self.states.len()];
        let mut next = vec![false; self.states.len()];
        let mut active = Vec::new();
        let mut next_active = Vec::new();

        self.add_state(
            self.start,
            start_idx == 0,
            start_idx == chars.len(),
            &mut current,
            &mut active,
        );

        let mut best_end: Option<usize> = active
            .iter()
            .any(|&s| matches!(self.states[s], NfaState::Match))
            .then_some(start_idx);

        for (offset, &(_, ch)) in chars[start_idx..].iter().enumerate() {
            if active.is_empty() {
                break;
            }
            let next_pos = start_idx + offset + 1;
            let at_end = next_pos == chars.len();
            next.fill(false);
            next_active.clear();
            for &state in &active {
                if let NfaState::Consume(ref matcher, target) = self.states[state]
                    && matcher.matches(ch, self.case_sensitive)
                {
                    self.add_state(target, false, at_end, &mut next, &mut next_active);
                }
            }
            std::mem::swap(&mut current, &mut next);
            std::mem::swap(&mut active, &mut next_active);

            if active
                .iter()
                .any(|&s| matches!(self.states[s], NfaState::Match))
            {
                best_end = Some(next_pos);
            }
        }

        best_end
    }

    fn add_state(
        &self,
        state: usize,
        at_start: bool,
        at_end: bool,
        visited: &mut [bool],
        list: &mut Vec<usize>,
    ) {
        let mut stack = vec![state];
        while let Some(s) = stack.pop() {
            if visited[s] {
                continue;
            }
            visited[s] = true;
            match self.states[s] {
                NfaState::Jump(t) => stack.push(t),
                NfaState::Split(a, b) => {
                    stack.push(b);
                    stack.push(a);
                }
                NfaState::AnchorStart(t) => {
                    if at_start {
                        stack.push(t);
                    }
                }
                NfaState::AnchorEnd(t) => {
                    if at_end {
                        stack.push(t);
                    }
                }
                NfaState::Match | NfaState::Consume(_, _) => list.push(s),
            }
        }
    }
}

struct NfaCompiler {
    states: Vec<NfaState>,
}

impl NfaCompiler {
    fn push(&mut self, state: NfaState) -> usize {
        let id = self.states.len();
        self.states.push(state);
        id
    }

    fn compile(&mut self, ast: &Ast, next: usize) -> usize {
        match ast {
            Ast::Empty => next,
            Ast::AnchorStart => self.push(NfaState::AnchorStart(next)),
            Ast::AnchorEnd => self.push(NfaState::AnchorEnd(next)),
            Ast::Atom(matcher) => self.push(NfaState::Consume(matcher.clone(), next)),
            Ast::Concat(items) => {
                let mut target = next;
                for item in items.iter().rev() {
                    target = self.compile(item, target);
                }
                target
            }
            Ast::Alt(branches) => {
                let mut iter = branches.iter().rev();
                let Some(last) = iter.next() else {
                    return next;
                };
                let mut acc = self.compile(last, next);
                for branch in iter {
                    let b = self.compile(branch, next);
                    acc = self.push(NfaState::Split(b, acc));
                }
                acc
            }
            Ast::Repeat { inner, min, max } => {
                // Build tail first: either unbounded loop or bounded optional chain.
                let mut tail = match max {
                    None => {
                        let split = self.push(NfaState::Jump(next)); // placeholder
                        let body = self.compile(inner, split);
                        self.states[split] = NfaState::Split(body, next);
                        split
                    }
                    Some(max_count) => {
                        let opt_count = max_count.saturating_sub(*min);
                        let mut cur = next;
                        for _ in 0..opt_count {
                            let body = self.compile(inner, cur);
                            cur = self.push(NfaState::Split(body, cur));
                        }
                        cur
                    }
                };
                for _ in 0..*min {
                    tail = self.compile(inner, tail);
                }
                tail
            }
        }
    }
}

struct RegexParser<'a> {
    chars: &'a [char],
    pos: usize,
}

impl RegexParser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alt(&mut self) -> Result<Ast, String> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.next();
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap_or(Ast::Empty))
        } else {
            Ok(Ast::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Ast, String> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            items.push(self.parse_quantified()?);
        }
        match items.len() {
            0 => Ok(Ast::Empty),
            1 => Ok(items.pop().unwrap_or(Ast::Empty)),
            _ => Ok(Ast::Concat(items)),
        }
    }

    fn parse_quantified(&mut self) -> Result<Ast, String> {
        let atom = self.parse_atom()?;
        let (min, max) = match self.peek() {
            Some('*') => {
                self.next();
                // Allow optional lazy modifier `+?`/`*?` (Thompson NFA handles leftmost match).
                if self.peek() == Some('?') {
                    self.next();
                }
                (0, None)
            }
            Some('+') => {
                self.next();
                if self.peek() == Some('?') {
                    self.next();
                }
                (1, None)
            }
            Some('?') => {
                self.next();
                if self.peek() == Some('?') {
                    self.next();
                }
                (0, Some(1))
            }
            Some('{') => self.parse_brace_quantifier()?,
            _ => return Ok(atom),
        };

        if min > MAX_REGEX_QUANTIFIER_EXPANSION
            || max.is_some_and(|m| m > MAX_REGEX_QUANTIFIER_EXPANSION)
        {
            return Err(format!(
                "quantifier exceeds maximum bound of {MAX_REGEX_QUANTIFIER_EXPANSION}"
            ));
        }

        Ok(Ast::Repeat {
            inner: Box::new(atom),
            min,
            max,
        })
    }

    fn parse_brace_quantifier(&mut self) -> Result<(usize, Option<usize>), String> {
        self.next(); // consume '{'
        let min = self.parse_number()?;
        let max = match self.peek() {
            Some('}') => {
                self.next();
                Some(min)
            }
            Some(',') => {
                self.next();
                if self.peek() == Some('}') {
                    self.next();
                    None
                } else {
                    let hi = self.parse_number()?;
                    if self.next() != Some('}') {
                        return Err("unclosed '{m,n}' quantifier".to_string());
                    }
                    if hi < min {
                        return Err(format!("invalid quantifier range {{{min},{hi}}}"));
                    }
                    Some(hi)
                }
            }
            _ => return Err("malformed '{...}' quantifier".to_string()),
        };
        if self.peek() == Some('?') {
            self.next();
        }
        Ok((min, max))
    }

    fn parse_number(&mut self) -> Result<usize, String> {
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.next();
        }
        if self.pos == start {
            return Err("expected integer inside quantifier".to_string());
        }
        let s: String = self.chars[start..self.pos].iter().collect();
        s.parse::<usize>()
            .map_err(|_| format!("invalid quantifier number '{s}'"))
    }

    fn parse_atom(&mut self) -> Result<Ast, String> {
        let Some(ch) = self.next() else {
            return Ok(Ast::Empty);
        };
        match ch {
            '^' => Ok(Ast::AnchorStart),
            '$' => Ok(Ast::AnchorEnd),
            '.' => Ok(Ast::Atom(CharMatcher::Any)),
            '(' => {
                if self.peek() == Some('?') {
                    self.next();
                    if self.next() != Some(':') {
                        return Err("only non-capturing '(?:...)' groups are supported".to_string());
                    }
                }
                let inner = self.parse_alt()?;
                if self.next() != Some(')') {
                    return Err("unclosed '(' group".to_string());
                }
                Ok(inner)
            }
            '[' => self.parse_char_class(),
            '\\' => self.parse_escape().map(Ast::Atom),
            '*' | '+' | '?' => Err(format!("dangling quantifier '{ch}'")),
            literal => Ok(Ast::Atom(CharMatcher::Literal(literal))),
        }
    }

    fn parse_escape(&mut self) -> Result<CharMatcher, String> {
        let Some(ch) = self.next() else {
            return Err("trailing backslash in regex".to_string());
        };
        Ok(match ch {
            'd' => CharMatcher::Digit,
            'D' => CharMatcher::NonDigit,
            'w' => CharMatcher::Word,
            'W' => CharMatcher::NonWord,
            's' => CharMatcher::Space,
            'S' => CharMatcher::NonSpace,
            'n' => CharMatcher::Literal('\n'),
            'r' => CharMatcher::Literal('\r'),
            't' => CharMatcher::Literal('\t'),
            other => CharMatcher::Literal(other),
        })
    }

    fn parse_char_class(&mut self) -> Result<Ast, String> {
        let negated = if self.peek() == Some('^') {
            self.next();
            true
        } else {
            false
        };

        let mut ranges = Vec::new();
        let mut shorthands = Vec::new();
        let mut first = true;

        while let Some(ch) = self.next() {
            if ch == ']' && !first {
                return Ok(Ast::Atom(CharMatcher::Class {
                    negated,
                    ranges,
                    shorthands,
                }));
            }
            first = false;

            let item = if ch == '\\' {
                self.parse_escape()?
            } else {
                CharMatcher::Literal(ch)
            };

            match item {
                CharMatcher::Literal(lo) => {
                    if self.peek() == Some('-') && self.chars.get(self.pos + 1) != Some(&']') {
                        self.next(); // consume '-'
                        let Some(hi_raw) = self.next() else {
                            return Err("unclosed '[' character class".to_string());
                        };
                        let hi = if hi_raw == '\\' {
                            match self.parse_escape()? {
                                CharMatcher::Literal(c) => c,
                                _ => {
                                    return Err(
                                        "cannot use shorthand class as range endpoint".to_string()
                                    );
                                }
                            }
                        } else {
                            hi_raw
                        };
                        if hi < lo {
                            return Err(format!("invalid character range '{lo}-{hi}'"));
                        }
                        ranges.push((lo, hi));
                    } else {
                        ranges.push((lo, lo));
                    }
                }
                shorthand => shorthands.push(shorthand),
            }
        }

        Err("unclosed '[' character class".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_regex_matches_anchors_classes_alternation_and_quantifiers() {
        let re = SimpleRegex::compile(r"^ERROR\s+\[\d{2,4}\]:\s+(timeout|refused)$", true).unwrap();
        assert!(re.is_match("ERROR [504]: timeout"));
        assert!(re.is_match("ERROR  [42]: refused"));
        assert!(!re.is_match("WARN [504]: timeout"));
        assert!(!re.is_match("ERROR [5]: timeout"));

        let ci = SimpleRegex::compile(r"foo_[a-z]+", false).unwrap();
        assert_eq!(ci.find("prefix FOO_BAR suffix"), Some((7, 14)));

        let inline_ci = SimpleRegex::compile(r"(?i)hello\s+world", true).unwrap();
        assert!(inline_ci.is_match("HeLLo   WoRLD"));

        let negated = SimpleRegex::compile(r"[^0-9]+", true).unwrap();
        assert_eq!(negated.find("123abc456"), Some((3, 6)));

        SimpleRegex::compile("[unclosed", true).unwrap_err();
        SimpleRegex::compile("(unclosed", true).unwrap_err();
        SimpleRegex::compile("*dangling", true).unwrap_err();
    }

    #[test]
    fn simple_regex_avoids_catastrophic_backtracking() {
        // Classic exponential backtracking trap for naive recursive engines.
        let re = SimpleRegex::compile(r"(a+)+b", true).unwrap();
        let pathological = "a".repeat(60);
        assert!(!re.is_match(&pathological));
    }

    #[test]
    fn compiled_matcher_handles_glob_substring_and_regex() {
        let glob = CompiledMatcher::compile(&RemoteSearchPattern::Glob {
            pattern: "*.conf".into(),
            case_sensitive: false,
        })
        .unwrap();
        assert!(glob.matches_name("nginx.CONF"));
        assert!(!glob.matches_name("nginx.log"));

        let sub = CompiledMatcher::compile(&RemoteSearchPattern::Substring {
            query: "Database".into(),
            case_sensitive: false,
        })
        .unwrap();
        assert_eq!(sub.find_in_line("connect database ok"), Some((8, 16)));
    }
}
