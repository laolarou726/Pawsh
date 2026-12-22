//! Single-pass `{name}` and ICU/CLDR `{count, plural, zero {...} one {...} other {...}}`
//! template formatter and static placeholder validator.

use super::locale::{Locale, PluralCategory};
use super::text::FormatArg;
use std::fmt::Write as _;

/// Single-pass `{name}` placeholder interpolator preserving unknown placeholders verbatim.
///
/// Kept for full backward compatibility with string-slice argument lists; evaluates plural blocks
/// under [`Locale::En`]. Prefer [`format_template_with_locale`] or `I18nSnapshot::fmt` for
/// locale-aware pluralization and zero-allocation integer arguments.
pub fn interpolate_template(template: &str, args: &[(&str, &str)]) -> String {
    if args.is_empty() || !template.contains('{') {
        return template.to_string();
    }
    if args.len() <= 8 {
        let mut stack_args: [(&str, FormatArg<'_>); 8] = [("", FormatArg::Str("")); 8];
        for (slot, &(k, v)) in stack_args.iter_mut().zip(args.iter()) {
            *slot = (k, FormatArg::Str(v));
        }
        return format_template_with_locale(Locale::En, template, &stack_args[..args.len()]);
    }
    let heap_args: Vec<(&str, FormatArg<'_>)> = args
        .iter()
        .map(|&(k, v)| (k, FormatArg::Str(v)))
        .collect();
    format_template_with_locale(Locale::En, template, &heap_args)
}

/// Formats `template` using [`FormatArg`] values under [`Locale::En`].
pub fn format_template(template: &str, args: &[(&str, FormatArg<'_>)]) -> String {
    format_template_with_locale(Locale::En, template, args)
}

/// Single-pass locale-aware template formatter supporting:
/// - Named placeholders `{name}` with direct `fmt::Write` formatting (no temp `String`s).
/// - Inline ICU/CLDR plural blocks: `{count, plural, zero {...} one {# item} other {# items}}`,
///   where `#` expands to the numeric count and nested `{other}` placeholders also interpolate.
/// - Safe preservation of literal double-brace snippets (`{{var}}`) and unknown `{placeholders}`.
pub fn format_template_with_locale(
    locale: Locale,
    template: &str,
    args: &[(&str, FormatArg<'_>)],
) -> String {
    if args.is_empty() || !template.contains('{') {
        return template.to_string();
    }

    let extra: usize = args.iter().map(|(_, v)| v.estimated_len()).sum();
    let mut out = String::with_capacity(template.len().saturating_add(extra));
    write_formatted(locale, template, args, None, &mut out);
    out
}

fn write_formatted(
    locale: Locale,
    template: &str,
    args: &[(&str, FormatArg<'_>)],
    plural_count: Option<u64>,
    out: &mut String,
) {
    let bytes = template.as_bytes();
    let mut idx = 0usize;

    while idx < bytes.len() {
        let b = bytes[idx];

        if b == b'#'
            && let Some(count) = plural_count
        {
            let _ = write!(out, "{count}");
            idx += 1;
            continue;
        }

        if b == b'{' {
            // Preserve literal double-brace snippet syntax (`{{var}}`) verbatim.
            if idx + 1 < bytes.len()
                && bytes[idx + 1] == b'{'
                && let Some(rel_end) = template[idx + 2..].find("}}")
            {
                let end = idx + 2 + rel_end + 2;
                out.push_str(&template[idx..end]);
                idx = end;
                continue;
            }

            if let Some(close_idx) = find_matching_close_brace(template, idx) {
                let inner = &template[idx + 1..close_idx];
                if let Some(comma_idx) = inner.find(',') {
                    if try_write_plural_expr(locale, inner, comma_idx, args, out) {
                        idx = close_idx + 1;
                        continue;
                    }
                } else if let Some((_, val)) = args.iter().find(|&&(k, _)| k == inner) {
                    val.write_to(out);
                    idx = close_idx + 1;
                    continue;
                }
            }
        }

        let ch = template[idx..]
            .chars()
            .next()
            .expect("valid utf-8 boundary");
        out.push(ch);
        idx += ch.len_utf8();
    }
}

/// Finds the byte index of the `}` matching the `{` at `open_idx`, respecting nested braces.
fn find_matching_close_brace(s: &str, open_idx: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn try_write_plural_expr(
    locale: Locale,
    inner: &str,
    first_comma: usize,
    args: &[(&str, FormatArg<'_>)],
    out: &mut String,
) -> bool {
    let var_name = inner[..first_comma].trim();
    let rest = &inner[first_comma + 1..];
    let Some(second_comma) = rest.find(',') else {
        return false;
    };
    let kind = rest[..second_comma].trim();
    if kind != "plural" {
        return false;
    }
    let Some((_, arg_val)) = args.iter().find(|&&(k, _)| k == var_name) else {
        return false;
    };
    let Some(count) = arg_val.as_plural_count() else {
        return false;
    };

    let branches_str = &rest[second_comma + 1..];
    let Ok(branches) = parse_plural_branches(branches_str) else {
        return false;
    };

    let selected = select_plural_branch(locale, count, &branches);
    let Some(branch_body) = selected else {
        return false;
    };

    write_formatted(locale, branch_body, args, Some(count), out);
    true
}

struct PluralBranches<'a> {
    zero: Option<&'a str>,
    one: Option<&'a str>,
    other: Option<&'a str>,
}

fn select_plural_branch<'a>(
    locale: Locale,
    count: u64,
    branches: &PluralBranches<'a>,
) -> Option<&'a str> {
    if count == 0
        && let Some(z) = branches.zero
    {
        return Some(z);
    }
    match locale.plural_category(count) {
        PluralCategory::Zero => branches.zero.or(branches.other),
        PluralCategory::One => branches.one.or(branches.other),
        PluralCategory::Other => branches.other,
    }
}

fn parse_plural_branches(raw: &str) -> Result<PluralBranches<'_>, String> {
    let mut branches = PluralBranches {
        zero: None,
        one: None,
        other: None,
    };
    let bytes = raw.as_bytes();
    let mut idx = 0usize;

    while idx < bytes.len() {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= bytes.len() {
            break;
        }
        let label_start = idx;
        while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() && bytes[idx] != b'{' {
            idx += 1;
        }
        let label = &raw[label_start..idx];
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx += 1;
        }
        if idx >= bytes.len() || bytes[idx] != b'{' {
            return Err(format!(
                "expected '{{' after plural selector `{label}`"
            ));
        }
        let Some(close_idx) = find_matching_close_brace(raw, idx) else {
            return Err(format!("unclosed plural branch `{label}`"));
        };
        let body = &raw[idx + 1..close_idx];
        match label {
            "zero" | "=0" => branches.zero = Some(body),
            "one" | "=1" => branches.one = Some(body),
            "other" => branches.other = Some(body),
            other => {
                return Err(format!("unsupported plural selector `{other}`"));
            }
        }
        idx = close_idx + 1;
    }

    if branches.other.is_none() {
        return Err("plural expression requires an `other { ... }` branch".to_string());
    }
    Ok(branches)
}

/// Validates template syntax and returns all placeholder variable names referenced by `template`
/// (including variables in `{var, plural, ...}` expressions and nested branches, while ignoring
/// literal double-brace `{{snippet}}` tokens).
pub fn validate_template_placeholders(template: &str) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    collect_placeholders(template, &mut names)?;
    Ok(names)
}

fn collect_placeholders(template: &str, out: &mut Vec<String>) -> Result<(), String> {
    let bytes = template.as_bytes();
    let mut idx = 0usize;

    while idx < bytes.len() {
        if bytes[idx] == b'{' {
            // Skip literal double-brace tokens (`{{var}}`) verbatim.
            if idx + 1 < bytes.len() && bytes[idx + 1] == b'{' {
                let Some(rel_end) = template[idx + 2..].find("}}") else {
                    return Err("unclosed double-brace literal `{{`".to_string());
                };
                idx = idx + 2 + rel_end + 2;
                continue;
            }
            let Some(close_idx) = find_matching_close_brace(template, idx) else {
                return Err("unclosed `{` placeholder".to_string());
            };
            let inner = &template[idx + 1..close_idx];
            if let Some(first_comma) = inner.find(',') {
                let var_name = inner[..first_comma].trim();
                if var_name.is_empty() {
                    return Err("empty plural variable name".to_string());
                }
                let rest = &inner[first_comma + 1..];
                let Some(second_comma) = rest.find(',') else {
                    return Err(format!("malformed plural expression `{inner}`"));
                };
                let kind = rest[..second_comma].trim();
                if kind != "plural" {
                    return Err(format!("unsupported format directive `{kind}`"));
                }
                let branches = parse_plural_branches(&rest[second_comma + 1..])?;
                out.push(var_name.to_string());
                for branch in [branches.zero, branches.one, branches.other]
                    .into_iter()
                    .flatten()
                {
                    collect_placeholders(branch, out)?;
                }
            } else {
                let name = inner.trim();
                if name.is_empty() {
                    return Err("empty `{}` placeholder".to_string());
                }
                if name != inner {
                    return Err(format!(
                        "whitespace inside placeholder `{{{inner}}}` is not allowed"
                    ));
                }
                out.push(name.to_string());
            }
            idx = close_idx + 1;
            continue;
        }
        idx += 1;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_placeholders_integers_and_preserves_unknown_and_double_braces() {
        let out = format_template_with_locale(
            Locale::En,
            "Hello {user} (#{attempt}) {{literal}} {unknown}",
            &[
                ("user", FormatArg::from("alice")),
                ("attempt", FormatArg::from(3u32)),
            ],
        );
        assert_eq!(out, "Hello alice (#3) {{literal}} {unknown}");
    }

    #[test]
    fn formats_cldr_plurals_for_en_and_zh_cn() {
        let en_tpl = "{count, plural, one {# snippet} other {# snippets}}";
        assert_eq!(
            format_template_with_locale(Locale::En, en_tpl, &[("count", FormatArg::from(0usize))]),
            "0 snippets"
        );
        assert_eq!(
            format_template_with_locale(Locale::En, en_tpl, &[("count", FormatArg::from(1usize))]),
            "1 snippet"
        );
        assert_eq!(
            format_template_with_locale(Locale::En, en_tpl, &[("count", FormatArg::from(42usize))]),
            "42 snippets"
        );

        let zero_tpl =
            "{theme} · {count, plural, zero {Core Mode} one {# plugin active} other {# plugins active}}";
        assert_eq!(
            format_template_with_locale(
                Locale::En,
                zero_tpl,
                &[
                    ("theme", FormatArg::from("Obsidian")),
                    ("count", FormatArg::from(0usize)),
                ]
            ),
            "Obsidian · Core Mode"
        );
        assert_eq!(
            format_template_with_locale(
                Locale::En,
                zero_tpl,
                &[
                    ("theme", FormatArg::from("Obsidian")),
                    ("count", FormatArg::from(1usize)),
                ]
            ),
            "Obsidian · 1 plugin active"
        );
        assert_eq!(
            format_template_with_locale(
                Locale::En,
                zero_tpl,
                &[
                    ("theme", FormatArg::from("Obsidian")),
                    ("count", FormatArg::from(5usize)),
                ]
            ),
            "Obsidian · 5 plugins active"
        );

        let zh_tpl = "{theme} · {count, plural, zero {纯核心模式} other {已启用 # 个插件}}";
        assert_eq!(
            format_template_with_locale(
                Locale::ZhCn,
                zh_tpl,
                &[
                    ("theme", FormatArg::from("Obsidian")),
                    ("count", FormatArg::from(0usize)),
                ]
            ),
            "Obsidian · 纯核心模式"
        );
        assert_eq!(
            format_template_with_locale(
                Locale::ZhCn,
                zh_tpl,
                &[
                    ("theme", FormatArg::from("Obsidian")),
                    ("count", FormatArg::from(1usize)),
                ]
            ),
            "Obsidian · 已启用 1 个插件"
        );
    }

    #[test]
    fn validates_placeholders_and_plural_syntax() {
        let vars = validate_template_placeholders(
            "{theme} · {count, plural, zero {None} one {# item in {folder}} other {# items in {folder}}} {{var}}",
        )
        .unwrap();
        assert!(vars.contains(&"theme".to_string()));
        assert!(vars.contains(&"count".to_string()));
        assert!(vars.contains(&"folder".to_string()));
        assert!(!vars.contains(&"var".to_string()));

        assert!(validate_template_placeholders("{count, plural, one {# only}}").is_err());
        assert!(validate_template_placeholders("unclosed {foo").is_err());
    }
}
