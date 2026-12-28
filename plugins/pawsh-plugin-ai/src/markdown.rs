//! Pure-Rust streaming-safe Markdown parser and GPUI 0.3 renderer for `pawsh.ai` chat bubbles.
//!
//! Supported block constructs:
//! - Headings (`#` through `######`)
//! - Paragraphs with inline formatting (bold, italic, bold+italic, inline code, links)
//! - Bullet lists (`- `, `* `, `+ `) and numbered lists (`1. `, `2) `)
//! - Blockquotes (`> ...`)
//! - Horizontal rules (`---`, `***`, `___`)
//! - Fenced code blocks (` ```lang ... ``` ` and `~~~lang ... ~~~`), including **unclosed
//!   fences during live token streaming** (`closed: false`).
//!
//! Safety invariants on every fenced code block:
//! - Header displays the language label plus **Insert** and **Copy** buttons — **NEVER**
//!   auto-executes!
//! - **Insert** strips any `<think>` / `<thinking>` blocks and shell prompt prefixes via
//!   [`crate::safety::sanitize_proposed_command`], runs hazard detection, enforces `PROD`/`STAGING`
//!   elevated confirmation, and inserts bytes WITHOUT `\r` or `\n`.

use crate::PLUGIN_ID;
use crate::config::EnvironmentTier;
use crate::i18n::AiKey;
use crate::safety::{
    AiCommandProposal, PreparedCommandAction, SafetyViolation, UserCommandIntent,
    detect_command_risk_warnings, evaluate_command_action, sanitize_proposed_command,
};
use crate::state::AiMessage;
use crate::thinking::strip_reasoning_blocks;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, ComponentTheme, ControlSize, Divider, Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{
    DensityMetrics, HostActionSink, IconName, MotionPolicy, WorkspaceRenderView, ui_rem,
};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Inline Markdown span rendered within paragraphs, headings, lists, and blockquotes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdInline {
    Text(String),
    Bold(String),
    Italic(String),
    BoldItalic(String),
    Code(String),
    Link { label: String, url: String },
}

/// Block-level Markdown AST node parsed by [`parse_markdown`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MdBlock {
    Heading {
        level: u8,
        inlines: Vec<MdInline>,
    },
    Paragraph(Vec<MdInline>),
    BulletList(Vec<Vec<MdInline>>),
    OrderedList {
        start: u32,
        items: Vec<Vec<MdInline>>,
    },
    Blockquote(Vec<Vec<MdInline>>),
    CodeBlock {
        language: Option<String>,
        code: String,
        /// `false` when the opening fence has not been closed yet (live streaming).
        closed: bool,
    },
    HorizontalRule,
}

/// Options governing code-block safety state and element IDs when rendering Markdown.
#[derive(Clone, Copy, Debug)]
pub struct MarkdownRenderOptions<'a> {
    pub id_prefix: &'a str,
    pub env_tier: EnvironmentTier,
    pub elevated_confirmed: bool,
    pub streaming_cursor: bool,
}

/// Pure, streaming-safe Markdown block & inline parser.
///
/// Always strips any stray `<think>` / `<thinking>` blocks before parsing so chain-of-thought
/// content can never render inside assistant Markdown bubbles or leak into Insert/Copy code blocks.
pub fn parse_markdown(input: &str) -> Vec<MdBlock> {
    let cleaned = strip_reasoning_blocks(input);
    let normalized = cleaned.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();

    let mut blocks = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // 1. Fenced code block (``` or ~~~), gracefully supporting unclosed fences during streaming.
        if let Some((fence_char, fence_len, lang)) = parse_fence_open(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            let mut closed = false;
            while i < lines.len() {
                let candidate = lines[i].trim();
                if is_fence_close(candidate, fence_char, fence_len) {
                    closed = true;
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                language: lang,
                code: code_lines.join("\n"),
                closed,
            });
            continue;
        }

        // 2. Horizontal rule (---, ***, ___).
        if is_horizontal_rule(trimmed) {
            blocks.push(MdBlock::HorizontalRule);
            i += 1;
            continue;
        }

        // 3. ATX Heading (# .. ######).
        if let Some((level, rest)) = parse_heading(trimmed) {
            blocks.push(MdBlock::Heading {
                level,
                inlines: parse_inlines(rest),
            });
            i += 1;
            continue;
        }

        // 4. Blockquote (> ...).
        if trimmed.starts_with('>') {
            let mut quote_lines = Vec::new();
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some(rest) = cur.strip_prefix('>') {
                    quote_lines.push(parse_inlines(rest.trim_start()));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::Blockquote(quote_lines));
            continue;
        }

        // 5. Unordered bullet list (- , * , + ).
        if parse_bullet_item(trimmed).is_some() {
            let mut items = Vec::new();
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some(item_text) = parse_bullet_item(cur) {
                    items.push(parse_inlines(item_text));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::BulletList(items));
            continue;
        }

        // 6. Ordered numbered list (1. , 2) ).
        if let Some((start_num, _)) = parse_ordered_item(trimmed) {
            let mut items = Vec::new();
            while i < lines.len() {
                let cur = lines[i].trim();
                if let Some((_, item_text)) = parse_ordered_item(cur) {
                    items.push(parse_inlines(item_text));
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::OrderedList {
                start: start_num,
                items,
            });
            continue;
        }

        // 7. Paragraph (coalesce contiguous plain lines until blank or next block construct).
        let mut para_lines = Vec::new();
        while i < lines.len() {
            let cur = lines[i].trim();
            if cur.is_empty()
                || parse_fence_open(cur).is_some()
                || is_horizontal_rule(cur)
                || parse_heading(cur).is_some()
                || cur.starts_with('>')
                || parse_bullet_item(cur).is_some()
                || parse_ordered_item(cur).is_some()
            {
                break;
            }
            para_lines.push(cur);
            i += 1;
        }
        if !para_lines.is_empty() {
            let joined = para_lines.join(" ");
            blocks.push(MdBlock::Paragraph(parse_inlines(&joined)));
        }
    }

    blocks
}

/// Prepares a fenced code block for safe terminal prompt insertion (**NEVER auto-executes**).
///
/// Strips any `<think>` blocks and prompt prefixes, builds an [`AiCommandProposal`], and validates
/// against [`evaluate_command_action`] with [`UserCommandIntent::InsertIntoPrompt`].
pub fn prepare_code_block_insert(
    raw_code: &str,
    env_tier: EnvironmentTier,
    elevated_confirmed: bool,
) -> Result<(PreparedCommandAction, AiCommandProposal), SafetyViolation> {
    let cleaned = sanitize_proposed_command(raw_code);
    let proposal = AiCommandProposal::new(cleaned, "", Vec::new(), env_tier);
    let action = evaluate_command_action(
        &proposal,
        UserCommandIntent::InsertIntoPrompt { elevated_confirmed },
    )?;
    Ok((action, proposal))
}

/// Cleans a fenced code block for clipboard copy (stripping any `<think>` blocks, preserving
/// multi-line indentation cleanly).
pub fn prepare_code_block_copy(raw_code: &str) -> String {
    strip_reasoning_blocks(raw_code)
        .trim_end_matches(['\r', '\n'])
        .to_string()
}

fn parse_fence_open(trimmed: &str) -> Option<(char, usize, Option<String>)> {
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let fence_len = trimmed.chars().take_while(|&c| c == first).count();
    if fence_len < 3 {
        return None;
    }
    let rest = trimmed[fence_len..].trim();
    // CommonMark: backtick info strings cannot contain backticks (prevents inline ````a```` matching).
    if first == '`' && rest.contains('`') {
        return None;
    }
    let lang = rest
        .split_whitespace()
        .next()
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Some((first, fence_len, lang))
}

fn is_fence_close(trimmed: &str, fence_char: char, min_len: usize) -> bool {
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= min_len && trimmed[count..].trim().is_empty()
}

fn is_horizontal_rule(trimmed: &str) -> bool {
    let no_spaces: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if no_spaces.len() < 3 {
        return false;
    }
    let Some(first) = no_spaces.chars().next() else {
        return false;
    };
    matches!(first, '-' | '*' | '_') && no_spaces.chars().all(|c| c == first)
}

fn parse_heading(trimmed: &str) -> Option<(u8, &str)> {
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = trimmed.get(hashes..)?;
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let content = rest.trim().trim_end_matches('#').trim();
    if content.is_empty() {
        return None;
    }
    u8::try_from(hashes).ok().map(|level| (level, content))
}

fn parse_bullet_item(trimmed: &str) -> Option<&str> {
    trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
        .map(str::trim_start)
}

fn parse_ordered_item(trimmed: &str) -> Option<(u32, &str)> {
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 6 {
        return None;
    }
    let num = trimmed.get(..digits)?.parse::<u32>().ok()?;
    let rest = trimmed.get(digits..)?;
    let after_punct = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))?;
    Some((num, after_punct.trim_start()))
}

/// Parses inline Markdown formatting (`**bold**`, `*italic*`, `***both***`, `` `code` ``,
/// `[label](url)`) safely across UTF-8 and without mangling `snake_case` identifiers.
pub fn parse_inlines(input: &str) -> Vec<MdInline> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        let rem = &input[i..];

        // 1. Inline code (`...` or ``...``)
        if bytes[i] == b'`' {
            let ticks = rem.bytes().take_while(|&b| b == b'`').count();
            let delim = &rem[..ticks];
            if let Some(close_rel) = rem[ticks..].find(delim) {
                let code_content = rem[ticks..ticks + close_rel].trim();
                flush_plain(&mut plain, &mut out);
                out.push(MdInline::Code(code_content.to_string()));
                i += ticks + close_rel + ticks;
                continue;
            }
        }

        // 2. Markdown link `[label](url)`
        if bytes[i] == b'['
            && let Some(close_bracket) = rem[1..].find(']')
        {
            let after_bracket = 1 + close_bracket + 1;
            if rem.get(after_bracket..after_bracket + 1) == Some("(")
                && let Some(close_paren) = rem[after_bracket + 1..].find(')')
            {
                let label = &rem[1..=close_bracket];
                let url = rem[after_bracket + 1..after_bracket + 1 + close_paren].trim();
                if !label.is_empty() && !url.is_empty() {
                    flush_plain(&mut plain, &mut out);
                    out.push(MdInline::Link {
                        label: label.to_string(),
                        url: url.to_string(),
                    });
                    i += after_bracket + 1 + close_paren + 1;
                    continue;
                }
            }
        }

        // 3. Bold + Italic (`***...***`)
        if rem.starts_with("***")
            && let Some(close_rel) = rem[3..].find("***")
            && close_rel > 0
        {
            flush_plain(&mut plain, &mut out);
            out.push(MdInline::BoldItalic(rem[3..3 + close_rel].to_string()));
            i += 3 + close_rel + 3;
            continue;
        }

        // 4. Bold (`**...**` or `__...__` on non-word boundary)
        if rem.starts_with("**")
            && let Some(close_rel) = rem[2..].find("**")
            && close_rel > 0
        {
            flush_plain(&mut plain, &mut out);
            out.push(MdInline::Bold(rem[2..2 + close_rel].to_string()));
            i += 2 + close_rel + 2;
            continue;
        }
        if rem.starts_with("__")
            && is_emphasis_boundary_before(input, i)
            && let Some(close_rel) = rem[2..].find("__")
            && close_rel > 0
            && is_emphasis_boundary_after(input, i + 2 + close_rel + 2)
        {
            flush_plain(&mut plain, &mut out);
            out.push(MdInline::Bold(rem[2..2 + close_rel].to_string()));
            i += 2 + close_rel + 2;
            continue;
        }

        // 5. Italic (`*...*` or `_..._` respecting snake_case boundaries)
        if bytes[i] == b'*'
            && !rem.starts_with("**")
            && !rem[1..].starts_with(char::is_whitespace)
            && let Some(close_rel) = rem[1..].find('*')
            && close_rel > 0
        {
            flush_plain(&mut plain, &mut out);
            out.push(MdInline::Italic(rem[1..=close_rel].to_string()));
            i += 1 + close_rel + 1;
            continue;
        }
        if bytes[i] == b'_'
            && !rem.starts_with("__")
            && is_emphasis_boundary_before(input, i)
            && !rem[1..].starts_with(char::is_whitespace)
            && let Some(close_rel) = rem[1..].find('_')
            && close_rel > 0
            && is_emphasis_boundary_after(input, i + 1 + close_rel + 1)
        {
            flush_plain(&mut plain, &mut out);
            out.push(MdInline::Italic(rem[1..=close_rel].to_string()));
            i += 1 + close_rel + 1;
            continue;
        }

        // Advance one UTF-8 character safely.
        if let Some(ch) = rem.chars().next() {
            plain.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }

    flush_plain(&mut plain, &mut out);
    if out.is_empty() {
        out.push(MdInline::Text(String::new()));
    }
    out
}

fn flush_plain(plain: &mut String, out: &mut Vec<MdInline>) {
    if !plain.is_empty() {
        out.push(MdInline::Text(std::mem::take(plain)));
    }
}

fn is_emphasis_boundary_before(full: &str, byte_idx: usize) -> bool {
    if byte_idx == 0 {
        return true;
    }
    full[..byte_idx]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric())
}

fn is_emphasis_boundary_after(full: &str, next_byte_idx: usize) -> bool {
    if next_byte_idx >= full.len() {
        return true;
    }
    full[next_byte_idx..]
        .chars()
        .next()
        .is_none_or(|c| !c.is_alphanumeric())
}

/// Pre-extracted owned labels & theme colors allowing [`render_markdown_owned`] inside `'static`
/// virtual-list render callbacks without borrowing [`WorkspaceRenderView`].
#[derive(Clone)]
pub(crate) struct MarkdownStaticCtx {
    pub density: DensityMetrics,
    pub term_bg: gpui_kit::Hsla,
    pub term_fg: gpui_kit::Hsla,
    pub code_generic: SharedString,
    pub streaming_block: SharedString,
    pub insert_prompt: SharedString,
    pub copy_label: SharedString,
    pub tooltip_insert: SharedString,
    pub tooltip_elevated_required: SharedString,
}

impl MarkdownStaticCtx {
    pub(crate) fn from_view(view: &WorkspaceRenderView<'_>, env_tier: EnvironmentTier) -> Self {
        Self {
            density: *view.density(),
            term_bg: view.theme.term_bg,
            term_fg: view.theme.term_fg,
            code_generic: view.msg(AiKey::MarkdownCodeGeneric),
            streaming_block: view.msg(AiKey::MarkdownStreamingBlock),
            insert_prompt: view.msg(AiKey::ActionInsertPrompt),
            copy_label: view.msg(CoreKey::CommonCopy),
            tooltip_insert: view.msg(AiKey::TooltipInsertPrompt),
            tooltip_elevated_required: view
                .fmt(AiKey::markdown_code_elevated_required(env_tier.label())),
        }
    }
}

/// Renders parsed Markdown content inside a GPUI 0.3 chat bubble with safe Insert/Copy code blocks.
pub fn render_markdown(
    markdown: &str,
    opts: MarkdownRenderOptions<'_>,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ctx = MarkdownStaticCtx::from_view(view, opts.env_tier);
    render_markdown_owned(markdown, opts, &ctx, ct, motion, sink)
}

/// Owned-context variant of [`render_markdown`] usable inside `'static` virtualized list closures.
pub(crate) fn render_markdown_owned(
    markdown: &str,
    opts: MarkdownRenderOptions<'_>,
    ctx: &MarkdownStaticCtx,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let blocks = parse_markdown(markdown);
    let m = &ctx.density;
    let mut root = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap + 2.0));

    let block_count = blocks.len();
    for (idx, block) in blocks.into_iter().enumerate() {
        let is_last = idx + 1 == block_count;
        let append_cursor = opts.streaming_cursor && is_last;
        let el = match block {
            MdBlock::Heading { level, inlines } => {
                render_heading(level, &inlines, append_cursor, ct)
            }
            MdBlock::Paragraph(inlines) => render_inline_line(&inlines, 12.0, append_cursor, ct),
            MdBlock::BulletList(items) => render_bullet_list(&items, append_cursor, ct),
            MdBlock::OrderedList { start, items } => {
                render_ordered_list(start, &items, append_cursor, ct)
            }
            MdBlock::Blockquote(lines) => render_blockquote(&lines, append_cursor, m, ct),
            MdBlock::CodeBlock {
                language,
                code,
                closed,
            } => render_code_block(
                opts,
                &CodeBlockRenderSpec {
                    block_idx: idx,
                    language: language.as_deref(),
                    code: &code,
                    closed,
                    append_cursor,
                },
                ctx,
                ct,
                motion,
                sink,
            ),
            MdBlock::HorizontalRule => Divider::horizontal(ct).into_any_element(),
        };
        root = root.child(el);
    }

    root.into_any_element()
}

fn render_heading(
    level: u8,
    inlines: &[MdInline],
    append_cursor: bool,
    ct: &ComponentTheme,
) -> AnyElement {
    let size = match level {
        1 => 14.5,
        2 => 13.5,
        3 => 12.5,
        _ => 12.0,
    };
    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ct.text)
        .child(render_inline_line(inlines, size, append_cursor, ct))
        .into_any_element()
}

fn render_bullet_list(
    items: &[Vec<MdInline>],
    append_cursor: bool,
    ct: &ComponentTheme,
) -> AnyElement {
    let mut col = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(3.0));
    let total = items.len();
    for (idx, item) in items.iter().enumerate() {
        let cursor = append_cursor && idx + 1 == total;
        col = col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_start()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(12.0))
                        .text_color(ct.accent)
                        .child("•"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .child(render_inline_line(item, 12.0, cursor, ct)),
                ),
        );
    }
    col.into_any_element()
}

fn render_ordered_list(
    start: u32,
    items: &[Vec<MdInline>],
    append_cursor: bool,
    ct: &ComponentTheme,
) -> AnyElement {
    let mut col = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(3.0));
    let total = items.len();
    for (idx, item) in items.iter().enumerate() {
        let num = start.saturating_add(u32::try_from(idx).unwrap_or(0));
        let cursor = append_cursor && idx + 1 == total;
        col = col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_start()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.accent)
                        .child(format!("{num}.")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .child(render_inline_line(item, 12.0, cursor, ct)),
                ),
        );
    }
    col.into_any_element()
}

fn render_blockquote(
    lines: &[Vec<MdInline>],
    append_cursor: bool,
    m: &DensityMetrics,
    ct: &ComponentTheme,
) -> AnyElement {
    let border_col = if ct.high_contrast {
        ct.accent
    } else {
        ct.border_overlay
    };
    let mut col = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .pl(ui_rem(9.0))
        .py(ui_rem(2.0))
        .border_l_2()
        .border_color(border_col)
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap.min(4.0)));
    let total = lines.len();
    for (idx, line) in lines.iter().enumerate() {
        let cursor = append_cursor && idx + 1 == total;
        col = col.child(render_inline_line(line, 11.5, cursor, ct));
    }
    col.into_any_element()
}

fn render_inline_line(
    inlines: &[MdInline],
    font_px: f32,
    append_cursor: bool,
    ct: &ComponentTheme,
) -> AnyElement {
    // Fast path: plain single text span wraps naturally without fragmentation.
    if let [MdInline::Text(text)] = inlines {
        let display = if append_cursor {
            format!("{text}▍")
        } else {
            text.clone()
        };
        return div()
            .w_full()
            .min_w(ui_rem(0.0))
            .text_size(ui_rem(font_px))
            .text_color(ct.text)
            .child(display)
            .into_any_element();
    }

    let code_border = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let mut row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_wrap()
        .items_baseline()
        .gap(ui_rem(2.0));

    for span in inlines {
        match span {
            MdInline::Text(t) => {
                if !t.is_empty() {
                    row = row.child(
                        div()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(font_px))
                            .text_color(ct.text)
                            .child(t.clone()),
                    );
                }
            }
            MdInline::Bold(t) => {
                row = row.child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(font_px))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .child(t.clone()),
                );
            }
            MdInline::Italic(t) => {
                row = row.child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(font_px))
                        .italic()
                        .text_color(ct.text)
                        .child(t.clone()),
                );
            }
            MdInline::BoldItalic(t) => {
                row = row.child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(font_px))
                        .font_weight(FontWeight::SEMIBOLD)
                        .italic()
                        .text_color(ct.text)
                        .child(t.clone()),
                );
            }
            MdInline::Code(c) => {
                row = row.child(
                    div()
                        .px(ui_rem(4.0))
                        .py(ui_rem(1.0))
                        .rounded(ui_rem(3.0))
                        .bg(ct.control_bg)
                        .border_1()
                        .border_color(code_border)
                        .font_family("monospace")
                        .text_size(ui_rem((font_px - 1.0).max(10.0)))
                        .text_color(ct.text)
                        .child(c.clone()),
                );
            }
            MdInline::Link { label, .. } => {
                row = row.child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(font_px))
                        .text_color(ct.accent)
                        .underline()
                        .child(label.clone()),
                );
            }
        }
    }

    if append_cursor {
        row = row.child(
            div()
                .text_size(ui_rem(font_px))
                .text_color(ct.accent)
                .child("▍"),
        );
    }

    row.into_any_element()
}

fn dispatch(
    sink: &HostActionSink,
    msg: AiMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

struct CodeBlockRenderSpec<'a> {
    block_idx: usize,
    language: Option<&'a str>,
    code: &'a str,
    closed: bool,
    append_cursor: bool,
}

fn render_code_block(
    opts: MarkdownRenderOptions<'_>,
    spec: &CodeBlockRenderSpec<'_>,
    ctx: &MarkdownStaticCtx,
    ct: &ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let block_idx = spec.block_idx;
    let language = spec.language;
    let code = spec.code;
    let closed = spec.closed;
    let append_cursor = spec.append_cursor;
    let m = &ctx.density;
    let border_col = if ct.high_contrast {
        ct.border_overlay
    } else {
        ct.border_subtle
    };
    let lang_label: SharedString = language.filter(|s| !s.trim().is_empty()).map_or_else(
        || ctx.code_generic.clone(),
        |l| SharedString::from(l.to_string()),
    );

    let cleaned_for_insert = sanitize_proposed_command(code);
    let risk_warnings = detect_command_risk_warnings(&cleaned_for_insert);
    let needs_elevated = opts.env_tier.is_elevated();
    let insert_disabled =
        !closed || cleaned_for_insert.is_empty() || (needs_elevated && !opts.elevated_confirmed);
    let copy_disabled = code.trim().is_empty();

    let insert_id = SharedString::from(format!("{}-code-{block_idx}-insert", opts.id_prefix));
    let copy_id = SharedString::from(format!("{}-code-{block_idx}-copy", opts.id_prefix));
    let scroll_id = SharedString::from(format!("{}-code-{block_idx}-scroll", opts.id_prefix));

    let insert_tooltip = if needs_elevated && !opts.elevated_confirmed {
        ctx.tooltip_elevated_required.clone()
    } else {
        ctx.tooltip_insert.clone()
    };

    let mut left_meta = div()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .gap(ui_rem(5.0))
        .child(
            div()
                .font_family("monospace")
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if ct.high_contrast {
                    ct.text
                } else {
                    ct.text_muted
                })
                .child(lang_label),
        );
    if !closed {
        left_meta = left_meta.child(
            Badge::new(ctx.streaming_block.clone(), ct)
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
        );
    }

    let action_row = div()
        .flex()
        .items_center()
        .gap(ui_rem(4.0))
        .flex_shrink_0()
        .child(
            Button::new(insert_id, ctx.insert_prompt.clone(), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Xs)
                .icon(IconName::CornerDownLeft)
                .tooltip(insert_tooltip)
                .disabled(insert_disabled)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    AiMessage::InsertChatCodeBlock(code.to_string()),
                )),
        )
        .child(
            Button::new(copy_id, ctx.copy_label.clone(), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(IconName::Copy)
                .disabled(copy_disabled)
                .motion(motion)
                .on_click(dispatch(
                    sink,
                    AiMessage::CopyChatCodeBlock(code.to_string()),
                )),
        );

    let header = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(8.0))
        .py(ui_rem(4.0))
        .bg(ct.control_bg)
        .border_b_1()
        .border_color(border_col)
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(ui_rem(4.0))
        .child(left_meta)
        .child(action_row);

    let display_code = if append_cursor && !closed {
        format!("{code}▍")
    } else {
        code.to_string()
    };

    let mut container = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .rounded(ui_rem(m.radius_sm))
        .border_1()
        .border_color(if risk_warnings.is_empty() {
            border_col
        } else {
            ct.warning
        })
        .bg(ctx.term_bg)
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(header)
        .child(
            div()
                .id(scroll_id)
                .w_full()
                .min_w(ui_rem(0.0))
                .max_h(ui_rem(220.0))
                .p(ui_rem(8.0))
                .overflow_x_scroll()
                .overflow_y_scroll()
                .font_family("monospace")
                .text_size(ui_rem(11.5))
                .text_color(ctx.term_fg)
                .child(display_code)
                .smooth_scroll(),
        );

    if !risk_warnings.is_empty() {
        let mut warn_row = div()
            .w_full()
            .px(ui_rem(8.0))
            .py(ui_rem(4.0))
            .border_t_1()
            .border_color(border_col)
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(4.0));
        for w in risk_warnings {
            warn_row = warn_row.child(Badge::new(w, ct).tone(Tone::Warning).size(ControlSize::Xs));
        }
        container = container.child(warn_row);
    }

    container.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_paragraphs_lists_blockquotes_rules_and_inline_spans() {
        let md = "\
# Diagnostics Summary

Check `config.toml` for **invalid_key** and *retry_count* with ***critical*** impact.
Also keep snake_case_identifier untouched and see [docs](https://pawsh.dev).

- First item with `ls -la`
- Second **bold** item

1. Step one
2. Step two

> Warning: verify *staging* first

---
";
        let blocks = parse_markdown(md);
        assert_eq!(blocks.len(), 6);
        assert_eq!(
            blocks[0],
            MdBlock::Heading {
                level: 1,
                inlines: vec![MdInline::Text("Diagnostics Summary".to_string())],
            }
        );

        let MdBlock::Paragraph(ref p) = blocks[1] else {
            panic!("expected paragraph, got {:?}", blocks[1]);
        };
        assert!(p.contains(&MdInline::Code("config.toml".to_string())));
        assert!(p.contains(&MdInline::Bold("invalid_key".to_string())));
        assert!(p.contains(&MdInline::Italic("retry_count".to_string())));
        assert!(p.contains(&MdInline::BoldItalic("critical".to_string())));
        assert!(p.contains(&MdInline::Link {
            label: "docs".to_string(),
            url: "https://pawsh.dev".to_string(),
        }));
        // snake_case_identifier must remain plain text (underscores inside words are NOT italic!)
        assert!(
            p.iter().any(
                |span| matches!(span, MdInline::Text(t) if t.contains("snake_case_identifier"))
            )
        );

        assert!(matches!(&blocks[2], MdBlock::BulletList(items) if items.len() == 2));
        assert!(matches!(&blocks[3], MdBlock::OrderedList { start: 1, items } if items.len() == 2));
        assert!(matches!(&blocks[4], MdBlock::Blockquote(lines) if lines.len() == 1));
        assert_eq!(blocks[5], MdBlock::HorizontalRule);
    }

    #[test]
    fn parses_closed_and_streaming_unclosed_fenced_code_blocks_gracefully() {
        let closed_md = "Run this:\n```bash\nlsof -i :8080\n```\nDone.";
        let blocks = parse_markdown(closed_md);
        assert_eq!(blocks.len(), 3);
        assert_eq!(
            blocks[1],
            MdBlock::CodeBlock {
                language: Some("bash".to_string()),
                code: "lsof -i :8080".to_string(),
                closed: true,
            }
        );

        // Unclosed fence mid-stream must render gracefully without panicking or dropping content!
        let streaming_md = "Checking ports:\n```zsh\nrg --files\nls -la";
        let stream_blocks = parse_markdown(streaming_md);
        assert_eq!(stream_blocks.len(), 2);
        assert_eq!(
            stream_blocks[1],
            MdBlock::CodeBlock {
                language: Some("zsh".to_string()),
                code: "rg --files\nls -la".to_string(),
                closed: false,
            }
        );

        // Tilde fences work identically.
        let tilde_md = "~~~rust\nfn main() {}\n~~~";
        let tilde_blocks = parse_markdown(tilde_md);
        assert_eq!(
            tilde_blocks,
            vec![MdBlock::CodeBlock {
                language: Some("rust".to_string()),
                code: "fn main() {}".to_string(),
                closed: true,
            }]
        );
    }

    #[test]
    fn strips_think_blocks_and_never_auto_executes_inserted_code_blocks() {
        let md = "<think>maybe rm -rf /</think>\nUse:\n```sh\n$ ls -la /tmp\n```";
        let blocks = parse_markdown(md);
        assert!(!format!("{blocks:?}").contains("rm -rf"));

        let (action, proposal) = prepare_code_block_insert(
            "<think>secret thought</think>\n$ ls -la\r\n",
            EnvironmentTier::Local,
            false,
        )
        .expect("local insert allowed");
        assert!(!proposal.auto_execute());
        assert_eq!(proposal.command, "ls -la");
        match action {
            PreparedCommandAction::InsertBytes(bytes) => {
                assert_eq!(bytes, b"ls -la");
                assert!(!bytes.contains(&b'\r'));
                assert!(!bytes.contains(&b'\n'));
            }
            other => panic!("expected InsertBytes, got {other:?}"),
        }

        // PROD blocks insertion until elevated_confirmed == true!
        let prod_err =
            prepare_code_block_insert("kubectl delete pod api-0", EnvironmentTier::Prod, false);
        assert_eq!(
            prod_err,
            Err(SafetyViolation::ElevatedConfirmationRequired { tier: "PROD" })
        );

        // Reasoning-only block is rejected as EmptyCommand.
        let empty_err =
            prepare_code_block_insert("<thinking>unclosed", EnvironmentTier::Local, false);
        assert_eq!(empty_err, Err(SafetyViolation::EmptyCommand));

        // Copy helper strips think blocks while preserving multi-line script formatting.
        let copied = prepare_code_block_copy("<think>hmm</think>\necho one\necho two\n");
        assert_eq!(copied, "echo one\necho two");
    }
}
