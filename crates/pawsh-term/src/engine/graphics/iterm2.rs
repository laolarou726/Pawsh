//! Pure-Rust iTerm2 `OSC 1337;File=[args]:<base64>` header parser.

use super::codec::decode_base64_bounded;
use super::f32_ceil_to_usize;

// ============================================================================
// iTerm2 Inline Images Parser (`OSC 1337;File=[args]:<base64>`)
// ============================================================================

/// Parsed iTerm2 dimension specification (`auto`, `N` cells, `Npx`, `N%`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ITerm2Dimension {
    #[default]
    Auto,
    Cells(f32),
    Pixels(f32),
    Percent(f32),
}

impl ITerm2Dimension {
    fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            return Self::Auto;
        }
        if let Some(px_str) = trimmed.strip_suffix("px")
            && let Ok(v) = px_str.trim().parse::<f32>()
            && v.is_finite()
            && v > 0.0
        {
            return Self::Pixels(v);
        }
        if let Some(pct_str) = trimmed.strip_suffix('%')
            && let Ok(v) = pct_str.trim().parse::<f32>()
            && v.is_finite()
            && v > 0.0
        {
            return Self::Percent(v.min(100.0));
        }
        if let Ok(v) = trimmed.parse::<f32>()
            && v.is_finite()
            && v > 0.0
        {
            return Self::Cells(v);
        }
        Self::Auto
    }

    pub(crate) fn resolve_cells(self, cell_px: u32, viewport_cells: usize) -> Option<usize> {
        let cells = match self {
            Self::Auto => return None,
            Self::Cells(n) => f32_ceil_to_usize(n),
            Self::Pixels(px_val) => f32_ceil_to_usize(px_val / (cell_px.max(1) as f32)),
            Self::Percent(pct) => f32_ceil_to_usize((viewport_cells.max(1) as f32) * (pct / 100.0)),
        };
        Some(cells.max(1))
    }
}

/// Parsed iTerm2 `OSC 1337;File=...` metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct ITerm2FileArgs {
    pub name: Option<String>,
    pub size: Option<usize>,
    pub width: ITerm2Dimension,
    pub height: ITerm2Dimension,
    pub preserve_aspect_ratio: bool,
    pub inline: bool,
}

impl Default for ITerm2FileArgs {
    fn default() -> Self {
        Self {
            name: None,
            size: None,
            width: ITerm2Dimension::Auto,
            height: ITerm2Dimension::Auto,
            preserve_aspect_ratio: true,
            inline: false,
        }
    }
}

/// Parses `File=[key=val;...]:<base64>` (the payload after `OSC 1337;`).
pub fn parse_iterm2_file_payload(payload: &[u8]) -> Option<(ITerm2FileArgs, &[u8])> {
    let rest = payload.strip_prefix(b"File=")?;
    let colon_pos = memchr::memchr(b':', rest)?;
    let args_bytes = &rest[..colon_pos];
    let b64_bytes = &rest[colon_pos + 1..];
    let args_str = std::str::from_utf8(args_bytes).ok()?;

    let mut args = ITerm2FileArgs::default();
    for part in args_str.split(';').filter(|s| !s.is_empty()) {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        match k.trim() {
            "name" => {
                if let Ok(decoded) = decode_base64_bounded(v.as_bytes(), 1024)
                    && let Ok(name) = String::from_utf8(decoded)
                {
                    args.name = Some(name);
                }
            }
            "size" => {
                args.size = v.trim().parse::<usize>().ok();
            }
            "width" => {
                args.width = ITerm2Dimension::parse(v);
            }
            "height" => {
                args.height = ITerm2Dimension::parse(v);
            }
            "preserveAspectRatio" => {
                args.preserve_aspect_ratio = v.trim() != "0";
            }
            "inline" => {
                args.inline = v.trim() == "1";
            }
            _ => {}
        }
    }

    Some((args, b64_bytes))
}
