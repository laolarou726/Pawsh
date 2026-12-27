//! Kitty Graphics Protocol (`APC G <key=val,...>;<base64> ST`) parser and command handlers:
//! `a=t`, `a=T`, `a=p`, `a=d`, `a=q`, `a=f` (frame), `a=a` (animation control), `a=c` (compose),
//! `U=1` (Unicode virtual placements), and `t=d|f|t|s` transmission media.

use std::sync::Arc;
use std::time::Instant;

use pawsh_core::{
    ImagePlacement, ImageSourceRect, InlineImageData, InlineImageFormat,
    MAX_GRAPHICS_PAYLOAD_BYTES, MAX_INLINE_IMAGE_BYTES,
};

use super::animation::{
    AnimationFrame, AnimationPlaybackState, ImageAnimation, MAX_ANIMATION_FRAMES_PER_IMAGE,
    check_image_animation_cap, compose_rgba_rect,
};
use super::codec::{decode_base64_bounded, decompress_zlib_bounded};
use super::image_decode::{decode_png, decode_raw_rgb, decode_raw_rgba};
use super::media::load_kitty_medium_payload;
use super::placeholders::VirtualPlacement;
use super::{
    CursorAdvance, GraphicsCommandOutcome, GraphicsError, InlineGraphicsStore, PlacementContext,
    compute_cell_span, u64_to_i64_sat,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KittyAction {
    Transmit,
    TransmitAndDisplay,
    Put,
    Delete,
    Query,
    Frame,
    Animate,
    Compose,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct KittyParams {
    pub(super) action: Option<KittyAction>,
    pub(super) format: u32,
    pub(super) medium: u8,
    pub(super) compression: Option<u8>,
    /// `s=`: pixel width (for `a=t/T/f`) or animation state `1|2|3` (for `a=a`).
    pub(super) width: u32,
    /// `v=`: pixel height (for `a=t/T/f`) or loop count (for `a=a`).
    pub(super) height: u32,
    /// `S=`: bytes to read from `t=f/t/s`.
    pub(super) data_size: usize,
    /// `O=`: byte offset for `t=f/t/s`.
    pub(super) data_offset: usize,
    pub(super) image_id: u32,
    pub(super) image_number: u32,
    pub(super) placement_id: u32,
    pub(super) more_chunks: bool,
    pub(super) quiet: u8,
    /// `c=`: cell columns (`a=T/p`), base frame (`a=f`), current frame (`a=a`), dest frame (`a=c`).
    pub(super) cols: u32,
    /// `r=`: cell rows (`a=T/p`), frame number (`a=f/a`), source frame (`a=c`).
    pub(super) rows: u32,
    /// `x=`: source x (`a=T/p`), dest x (`a=f/c`), column/min-id (`a=d`).
    pub(super) src_x: u32,
    /// `y=`: source y (`a=T/p`), dest y (`a=f/c`), row/max-id (`a=d`).
    pub(super) src_y: u32,
    pub(super) src_w: u32,
    pub(super) src_h: u32,
    /// `X=`: cell offset x (`a=T/p`), compose mode `0|1` (`a=f`), source x (`a=c`).
    pub(super) offset_x: u32,
    /// `Y=`: cell offset y (`a=T/p`), background RGBA (`a=f`), source y (`a=c`).
    pub(super) offset_y: u32,
    /// `z=`: z-index (`a=T/p/d`) or frame gap in ms (`a=f/a`).
    pub(super) z_index: i32,
    /// `true` when `z=` was explicitly supplied in the control header.
    pub(super) has_z: bool,
    /// `C=1`: no cursor movement (`a=T/p`) or overwrite composition (`a=c`).
    pub(super) no_cursor_move: bool,
    /// `U=1`: create a Unicode virtual placement (`a=T/p`).
    pub(super) unicode_placeholder: bool,
    pub(super) delete_selector: u8,
}

impl Default for KittyParams {
    fn default() -> Self {
        Self {
            action: None,
            format: 32,
            medium: b'd',
            compression: None,
            width: 0,
            height: 0,
            data_size: 0,
            data_offset: 0,
            image_id: 0,
            image_number: 0,
            placement_id: 0,
            more_chunks: false,
            quiet: 0,
            cols: 0,
            rows: 0,
            src_x: 0,
            src_y: 0,
            src_w: 0,
            src_h: 0,
            offset_x: 0,
            offset_y: 0,
            z_index: 0,
            has_z: false,
            no_cursor_move: false,
            unicode_placeholder: false,
            delete_selector: b'a',
        }
    }
}

pub(super) struct PendingKittyTransfer {
    pub(super) params: KittyParams,
    pub(super) raw_bytes: Vec<u8>,
}

fn parse_kitty_params(control: &[u8]) -> Result<KittyParams, GraphicsError> {
    let raw = std::str::from_utf8(control)
        .map_err(|_| GraphicsError::InvalidParameters("non-UTF8 Kitty control data"))?;
    let mut p = KittyParams::default();

    for pair in raw.split(',').filter(|s| !s.is_empty()) {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        match k {
            "a" => {
                p.action = match v {
                    "t" => Some(KittyAction::Transmit),
                    "T" => Some(KittyAction::TransmitAndDisplay),
                    "p" => Some(KittyAction::Put),
                    "d" => Some(KittyAction::Delete),
                    "q" => Some(KittyAction::Query),
                    "f" => Some(KittyAction::Frame),
                    "a" => Some(KittyAction::Animate),
                    "c" => Some(KittyAction::Compose),
                    _ => return Err(GraphicsError::InvalidParameters("unknown Kitty action")),
                };
            }
            "f" => {
                p.format = v
                    .parse::<u32>()
                    .map_err(|_| GraphicsError::InvalidParameters("invalid f"))?;
            }
            "t" => {
                p.medium = *v
                    .as_bytes()
                    .first()
                    .ok_or(GraphicsError::InvalidParameters("empty t"))?;
            }
            "o" => {
                p.compression = v.as_bytes().first().copied();
            }
            "s" => p.width = v.parse::<u32>().unwrap_or(0),
            "v" => p.height = v.parse::<u32>().unwrap_or(0),
            "S" => p.data_size = v.parse::<usize>().unwrap_or(0),
            "O" => p.data_offset = v.parse::<usize>().unwrap_or(0),
            "i" => p.image_id = v.parse::<u32>().unwrap_or(0),
            "I" => p.image_number = v.parse::<u32>().unwrap_or(0),
            "p" => p.placement_id = v.parse::<u32>().unwrap_or(0),
            "m" => p.more_chunks = v == "1",
            "q" => p.quiet = v.parse::<u8>().unwrap_or(0),
            "c" => p.cols = v.parse::<u32>().unwrap_or(0),
            "r" => p.rows = v.parse::<u32>().unwrap_or(0),
            "x" => p.src_x = v.parse::<u32>().unwrap_or(0),
            "y" => p.src_y = v.parse::<u32>().unwrap_or(0),
            "w" => p.src_w = v.parse::<u32>().unwrap_or(0),
            "h" => p.src_h = v.parse::<u32>().unwrap_or(0),
            "X" => p.offset_x = v.parse::<u32>().unwrap_or(0),
            "Y" => p.offset_y = v.parse::<u32>().unwrap_or(0),
            "z" => {
                p.z_index = v.parse::<i32>().unwrap_or(0);
                p.has_z = true;
            }
            "C" => p.no_cursor_move = v == "1",
            "U" => p.unicode_placeholder = v == "1",
            "d" => {
                if let Some(&sel) = v.as_bytes().first() {
                    p.delete_selector = sel;
                }
            }
            _ => {}
        }
    }

    Ok(p)
}

fn format_kitty_ok(image_id: u32, placement_id: u32, quiet: u8) -> Option<Vec<u8>> {
    if quiet >= 1 || image_id == 0 {
        return None;
    }
    if placement_id != 0 {
        Some(format!("\x1b_Gi={image_id},p={placement_id};OK\x1b\\").into_bytes())
    } else {
        Some(format!("\x1b_Gi={image_id};OK\x1b\\").into_bytes())
    }
}

fn format_kitty_error(
    image_id: u32,
    placement_id: u32,
    quiet: u8,
    always_reply_on_query: bool,
    err: &GraphicsError,
) -> Option<Vec<u8>> {
    if quiet >= 2 || (image_id == 0 && !always_reply_on_query) {
        return None;
    }
    let code = match err {
        GraphicsError::MissingImage => "ENOENT",
        GraphicsError::PayloadTooLarge
        | GraphicsError::DecompressionLimitExceeded
        | GraphicsError::BudgetExceeded => "EFBIG",
        GraphicsError::UnsupportedFormat(_) | GraphicsError::UnsupportedMedium => "ENOTSUP",
        _ => "EINVAL",
    };
    if image_id != 0 && placement_id != 0 {
        Some(format!("\x1b_Gi={image_id},p={placement_id};{code}:{err}\x1b\\").into_bytes())
    } else if image_id != 0 {
        Some(format!("\x1b_Gi={image_id};{code}:{err}\x1b\\").into_bytes())
    } else {
        Some(format!("\x1b_G;{code}:{err}\x1b\\").into_bytes())
    }
}

fn decode_kitty_pixels(
    params: KittyParams,
    raw_bytes: Vec<u8>,
) -> Result<(InlineImageFormat, u32, u32, Vec<u8>), GraphicsError> {
    let media_bytes = load_kitty_medium_payload(
        params.medium,
        raw_bytes,
        params.data_size,
        params.data_offset,
        MAX_GRAPHICS_PAYLOAD_BYTES,
    )?;

    let mut payload_bytes = if params.compression == Some(b'z') {
        decompress_zlib_bounded(&media_bytes, MAX_INLINE_IMAGE_BYTES)?
    } else if params.compression.is_some() {
        return Err(GraphicsError::UnsupportedFormat(
            "unsupported Kitty compression",
        ));
    } else {
        media_bytes
    };

    // On macOS/BSD, POSIX `shm_open` + `ftruncate` rounds `st_size` up to OS page size.
    // When `t=s` omits `S=` on uncompressed raw RGB/RGBA, trim page-alignment padding safely.
    if params.medium == b's' && params.data_size == 0 && params.compression.is_none() {
        let expected_raw = match params.format {
            32 => (params.width as usize)
                .checked_mul(params.height as usize)
                .and_then(|n| n.checked_mul(4)),
            24 => (params.width as usize)
                .checked_mul(params.height as usize)
                .and_then(|n| n.checked_mul(3)),
            _ => None,
        };
        if let Some(exp) = expected_raw
            && exp > 0
            && payload_bytes.len() > exp
        {
            payload_bytes.truncate(exp);
        }
    }

    match params.format {
        32 => decode_raw_rgba(params.width, params.height, payload_bytes)
            .map(|(w, h, rgba)| (InlineImageFormat::Rgba8, w, h, rgba)),
        24 => decode_raw_rgb(params.width, params.height, &payload_bytes)
            .map(|(w, h, rgba)| (InlineImageFormat::Rgb8, w, h, rgba)),
        100 => decode_png(&payload_bytes).map(|(w, h, rgba)| (InlineImageFormat::Png, w, h, rgba)),
        _ => Err(GraphicsError::UnsupportedFormat("unsupported Kitty f=")),
    }
}

impl InlineGraphicsStore {
    /// Processes a Kitty Graphics Protocol APC payload (`<control>[;<base64>]`, after `\x1b_G`).
    pub(crate) fn handle_kitty_apc(
        &mut self,
        payload: &[u8],
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        self.in_alt_screen = ctx.in_alt_screen;
        let (control_bytes, b64_bytes) = match memchr::memchr(b';', payload) {
            Some(semi) => (&payload[..semi], &payload[semi + 1..]),
            None => (payload, &[][..]),
        };

        let chunk_params = match parse_kitty_params(control_bytes) {
            Ok(p) => p,
            Err(err) => {
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(0, 0, 0, false, &err),
                    cursor_advance: None,
                };
            }
        };

        // Continuation chunk for an in-flight multi-chunk Kitty transfer (`m=1` .. `m=0`).
        let is_continuation = self.pending_kitty.as_ref().is_some_and(|pending| {
            !matches!(
                chunk_params.action,
                Some(
                    KittyAction::Delete
                        | KittyAction::Put
                        | KittyAction::Animate
                        | KittyAction::Compose
                )
            ) && (chunk_params.image_id == 0
                || pending.params.image_id == 0
                || chunk_params.image_id == pending.params.image_id)
        });
        if !is_continuation {
            self.pending_kitty = None;
        }
        if let Some(mut pending) = self.pending_kitty.take() {
            let chunk_res = decode_base64_bounded(
                b64_bytes,
                MAX_GRAPHICS_PAYLOAD_BYTES.saturating_sub(pending.raw_bytes.len()),
            );
            match chunk_res {
                Ok(decoded) => {
                    pending.raw_bytes.extend_from_slice(&decoded);
                }
                Err(err) => {
                    let is_query = pending.params.action == Some(KittyAction::Query);
                    return GraphicsCommandOutcome {
                        mutated: false,
                        pty_reply: format_kitty_error(
                            pending.params.image_id,
                            pending.params.placement_id,
                            pending.params.quiet,
                            is_query,
                            &err,
                        ),
                        cursor_advance: None,
                    };
                }
            }
            if chunk_params.more_chunks {
                self.pending_kitty = Some(pending);
                return GraphicsCommandOutcome::default();
            }
            return self.finalize_kitty_transfer(pending.params, pending.raw_bytes, ctx);
        }

        let action = chunk_params.action.unwrap_or(KittyAction::Transmit);
        match action {
            KittyAction::Delete => self.handle_kitty_delete(chunk_params, ctx),
            KittyAction::Put => self.handle_kitty_put(chunk_params, ctx),
            KittyAction::Animate => self.handle_kitty_animate(chunk_params),
            KittyAction::Compose => self.handle_kitty_compose(chunk_params),
            KittyAction::Transmit
            | KittyAction::TransmitAndDisplay
            | KittyAction::Query
            | KittyAction::Frame => {
                let decoded = match decode_base64_bounded(b64_bytes, MAX_GRAPHICS_PAYLOAD_BYTES) {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        return GraphicsCommandOutcome {
                            mutated: false,
                            pty_reply: format_kitty_error(
                                chunk_params.image_id,
                                chunk_params.placement_id,
                                chunk_params.quiet,
                                action == KittyAction::Query,
                                &err,
                            ),
                            cursor_advance: None,
                        };
                    }
                };
                if chunk_params.more_chunks {
                    let mut p = chunk_params;
                    p.action = Some(action);
                    self.pending_kitty = Some(PendingKittyTransfer {
                        params: p,
                        raw_bytes: decoded,
                    });
                    return GraphicsCommandOutcome::default();
                }
                let mut p = chunk_params;
                p.action = Some(action);
                self.finalize_kitty_transfer(p, decoded, ctx)
            }
        }
    }

    fn finalize_kitty_transfer(
        &mut self,
        params: KittyParams,
        raw_bytes: Vec<u8>,
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        let action = params.action.unwrap_or(KittyAction::Transmit);
        if action == KittyAction::Frame {
            return self.handle_kitty_frame(params, raw_bytes);
        }

        let is_query = action == KittyAction::Query;
        let (format, width_px, height_px, rgba) = match decode_kitty_pixels(params, raw_bytes) {
            Ok(img) => img,
            Err(err) => {
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(
                        params.image_id,
                        params.placement_id,
                        params.quiet,
                        is_query,
                        &err,
                    ),
                    cursor_advance: None,
                };
            }
        };

        // Query action validates support without storing or placing the image.
        if is_query {
            let reply_id = if params.image_id != 0 {
                params.image_id
            } else {
                params.image_number
            };
            let reply = if params.quiet >= 1 {
                None
            } else if reply_id != 0 {
                format_kitty_ok(reply_id, params.placement_id, params.quiet)
            } else {
                Some(b"\x1b_G;OK\x1b\\".to_vec())
            };
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: reply,
                cursor_advance: None,
            };
        }

        let requested_id = if params.image_id != 0 {
            params.image_id
        } else {
            params.image_number
        };
        let stored = match self.store_image(requested_id, format, width_px, height_px, rgba) {
            Ok(img) => img,
            Err(err) => {
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(
                        requested_id,
                        params.placement_id,
                        params.quiet,
                        false,
                        &err,
                    ),
                    cursor_advance: None,
                };
            }
        };

        if action == KittyAction::Transmit {
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_ok(stored.id, params.placement_id, params.quiet),
                cursor_advance: None,
            };
        }

        // TransmitAndDisplay (`a=T`) — supports both standard and `U=1` virtual placements.
        if params.unicode_placeholder {
            let vp = self.build_virtual_placement(&stored, params, ctx);
            let pid = vp.placement_id;
            self.insert_virtual_placement(vp);
            return GraphicsCommandOutcome {
                mutated: true,
                pty_reply: format_kitty_ok(stored.id, pid, params.quiet),
                cursor_advance: None,
            };
        }

        let (placement, advance) = self.build_kitty_placement(&stored, params, ctx);
        self.insert_placement(placement);
        GraphicsCommandOutcome {
            mutated: true,
            pty_reply: format_kitty_ok(stored.id, params.placement_id, params.quiet),
            cursor_advance: advance,
        }
    }

    fn handle_kitty_put(
        &mut self,
        params: KittyParams,
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        let image_id = if params.image_id != 0 {
            params.image_id
        } else {
            params.image_number
        };
        let tick = self.next_tick();
        let Some(stored) = self.images.get_mut(&image_id).map(|entry| {
            entry.last_access_tick = tick;
            Arc::clone(&entry.data)
        }) else {
            let err = GraphicsError::MissingImage;
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(
                    image_id,
                    params.placement_id,
                    params.quiet,
                    false,
                    &err,
                ),
                cursor_advance: None,
            };
        };

        if params.unicode_placeholder {
            let vp = self.build_virtual_placement(&stored, params, ctx);
            let pid = vp.placement_id;
            self.insert_virtual_placement(vp);
            return GraphicsCommandOutcome {
                mutated: true,
                pty_reply: format_kitty_ok(stored.id, pid, params.quiet),
                cursor_advance: None,
            };
        }

        let (placement, advance) = self.build_kitty_placement(&stored, params, ctx);
        self.insert_placement(placement);
        GraphicsCommandOutcome {
            mutated: true,
            pty_reply: format_kitty_ok(stored.id, params.placement_id, params.quiet),
            cursor_advance: advance,
        }
    }

    fn handle_kitty_frame(
        &mut self,
        params: KittyParams,
        raw_bytes: Vec<u8>,
    ) -> GraphicsCommandOutcome {
        let image_id = if params.image_id != 0 {
            params.image_id
        } else {
            params.image_number
        };

        let Some((root_w, root_h, root_format, current_img_bytes, existing_frames)) =
            self.images.get(&image_id).map(|e| {
                (
                    e.data.width_px,
                    e.data.height_px,
                    e.data.format,
                    e.total_bytes(),
                    e.animation.as_ref().map_or(1, ImageAnimation::frame_count),
                )
            })
        else {
            let err = GraphicsError::MissingImage;
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                cursor_advance: None,
            };
        };

        // Decode incoming frame payload (allowing empty payload for solid-color/base-copy frames).
        let incoming = if raw_bytes.is_empty() && params.medium == b'd' {
            None
        } else {
            let mut effective = params;
            if effective.format != 100 && effective.width == 0 && effective.height == 0 {
                effective.width = root_w;
                effective.height = root_h;
            }
            match decode_kitty_pixels(effective, raw_bytes) {
                Ok((_, fw, fh, frgba)) => Some((fw, fh, frgba)),
                Err(err) => {
                    return GraphicsCommandOutcome {
                        mutated: false,
                        pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                        cursor_advance: None,
                    };
                }
            }
        };

        let target_frame_num = params.rows; // `r=` (1-indexed; 0 or > count appends new frame)
        let is_edit_existing =
            target_frame_num >= 1 && (target_frame_num as usize) <= existing_frames;
        let frame_bytes = (root_w as usize)
            .saturating_mul(root_h as usize)
            .saturating_mul(4);

        if !is_edit_existing {
            if existing_frames >= MAX_ANIMATION_FRAMES_PER_IMAGE {
                let err = GraphicsError::BudgetExceeded;
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                    cursor_advance: None,
                };
            }
            // Enforce per-image & session memory caps strictly before adding the frame!
            let next_img_total = current_img_bytes.saturating_add(frame_bytes);
            if let Err(err) = check_image_animation_cap(next_img_total, self.max_bytes) {
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                    cursor_advance: None,
                };
            }
            if !self.evict_lru_excluding(image_id, frame_bytes) {
                let err = GraphicsError::BudgetExceeded;
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                    cursor_advance: None,
                };
            }
        }

        // Build the composed frame canvas (either from base frame `c=`, target existing frame, or `Y=` bg).
        let base_rgba = {
            let Some(entry) = self.images.get(&image_id) else {
                let err = GraphicsError::MissingImage;
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                    cursor_advance: None,
                };
            };
            if is_edit_existing {
                let existing = if target_frame_num == 1 {
                    Some(Arc::clone(&entry.data))
                } else {
                    entry
                        .animation
                        .as_ref()
                        .and_then(|a| a.frame_data(&entry.data, target_frame_num))
                };
                existing.map_or_else(|| vec![0u8; frame_bytes], |d| d.rgba.as_ref().to_vec())
            } else if params.cols > 0 {
                // `c=` specifies 1-indexed base frame to copy from.
                let base = if params.cols == 1 {
                    Some(Arc::clone(&entry.data))
                } else {
                    entry
                        .animation
                        .as_ref()
                        .and_then(|a| a.frame_data(&entry.data, params.cols))
                };
                base.map_or_else(|| vec![0u8; frame_bytes], |d| d.rgba.as_ref().to_vec())
            } else if params.offset_y != 0 {
                // `Y=` is 32-bit RGBA background fill color.
                let bg = params.offset_y.to_be_bytes();
                let mut buf = vec![0u8; frame_bytes];
                for px in buf.as_chunks_mut::<4>().0 {
                    *px = bg;
                }
                buf
            } else {
                vec![0u8; frame_bytes]
            }
        };

        let mut canvas = base_rgba;
        if let Some((fw, fh, frgba)) = incoming {
            let overwrite = params.offset_x == 1; // `X=1` overwrites pixels; `X=0` alpha-blends
            if let Err(err) = compose_rgba_rect(
                &mut canvas,
                root_w,
                root_h,
                params.src_x,
                params.src_y,
                &frgba,
                fw,
                fh,
                0,
                0,
                fw,
                fh,
                overwrite,
            ) {
                return GraphicsCommandOutcome {
                    mutated: false,
                    pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                    cursor_advance: None,
                };
            }
        }

        let content_rev = self.next_image_revision;
        self.next_image_revision = self.next_image_revision.saturating_add(1);
        let Some(frame_img) =
            InlineImageData::new(image_id, content_rev, root_format, root_w, root_h, canvas)
        else {
            let err = GraphicsError::InvalidDimensions;
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                cursor_advance: None,
            };
        };
        let frame_arc = Arc::new(frame_img);
        let gap_ms = ImageAnimation::normalize_gap(params.has_z.then_some(params.z_index));
        let tick = self.next_tick();
        let now = Instant::now();

        let (reply_frame_num, visible_mutated) = {
            let Some(entry) = self.images.get_mut(&image_id) else {
                return GraphicsCommandOutcome::default();
            };
            entry.last_access_tick = tick;
            let anim = entry.animation.get_or_insert_with(ImageAnimation::default);
            if is_edit_existing {
                if target_frame_num == 1 {
                    entry.data = frame_arc;
                    if params.has_z {
                        anim.root_gap_ms = gap_ms;
                    }
                } else if let Some(slot) =
                    anim.extra_frames.get_mut((target_frame_num - 2) as usize)
                {
                    slot.data = frame_arc;
                    if params.has_z {
                        slot.gap_ms = gap_ms;
                    }
                }
                let vis = anim.current_frame + 1 == target_frame_num as usize;
                (target_frame_num, vis)
            } else {
                let added_bytes = frame_arc.byte_len();
                anim.extra_frames.push(AnimationFrame {
                    data: frame_arc,
                    gap_ms,
                });
                self.used_bytes = self.used_bytes.saturating_add(added_bytes);
                if anim.state == AnimationPlaybackState::Loading && anim.next_frame_at.is_none() {
                    anim.refresh_deadline(now);
                }
                let num = u32::try_from(anim.frame_count()).unwrap_or(u32::MAX);
                (num, false)
            }
        };

        if visible_mutated {
            self.bump_revision();
        }
        let reply = if params.quiet >= 1 {
            None
        } else {
            Some(format!("\x1b_Gi={image_id},r={reply_frame_num};OK\x1b\\").into_bytes())
        };
        GraphicsCommandOutcome {
            mutated: visible_mutated,
            pty_reply: reply,
            cursor_advance: None,
        }
    }

    fn handle_kitty_animate(&mut self, params: KittyParams) -> GraphicsCommandOutcome {
        let image_id = if params.image_id != 0 {
            params.image_id
        } else {
            params.image_number
        };
        let tick = self.next_tick();
        let now = Instant::now();
        let Some(entry) = self.images.get_mut(&image_id) else {
            let err = GraphicsError::MissingImage;
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                cursor_advance: None,
            };
        };
        entry.last_access_tick = tick;
        let anim = entry.animation.get_or_insert_with(ImageAnimation::default);
        let prev_frame = anim.current_frame;

        // `r=` + `z=`: update gap for a specific 1-indexed frame.
        if params.rows > 0 && params.has_z {
            let gap = ImageAnimation::normalize_gap(Some(params.z_index));
            anim.set_gap_ms(params.rows, gap);
        }

        // `v=`: loop count (`1` = infinite, `N >= 2` = `N - 1` loops).
        if params.height == 1 {
            anim.remaining_loops = None;
        } else if params.height >= 2 {
            anim.remaining_loops = Some(params.height - 1);
        }

        // `c=`: jump directly to 1-indexed frame.
        if params.cols >= 1 && (params.cols as usize) <= anim.frame_count() {
            anim.current_frame = (params.cols - 1) as usize;
        }

        // `s=`: animation state (`1` = stop, `2` = loading, `3` = run).
        match params.width {
            1 => {
                anim.state = AnimationPlaybackState::Stopped;
                anim.current_frame = 0;
                anim.next_frame_at = None;
            }
            2 => {
                anim.state = AnimationPlaybackState::Loading;
                anim.refresh_deadline(now);
            }
            3 => {
                anim.state = AnimationPlaybackState::Running;
                anim.refresh_deadline(now);
            }
            _ => {}
        }

        let mutated = anim.current_frame != prev_frame;
        if mutated {
            self.bump_revision();
        }
        GraphicsCommandOutcome {
            mutated,
            pty_reply: format_kitty_ok(image_id, 0, params.quiet),
            cursor_advance: None,
        }
    }

    fn handle_kitty_compose(&mut self, params: KittyParams) -> GraphicsCommandOutcome {
        let image_id = if params.image_id != 0 {
            params.image_id
        } else {
            params.image_number
        };
        let src_frame_num = params.rows; // `r=`
        let dst_frame_num = params.cols; // `c=`
        if src_frame_num == 0 || dst_frame_num == 0 {
            let err = GraphicsError::InvalidParameters("a=c requires r= and c= frame numbers");
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                cursor_advance: None,
            };
        }

        let tick = self.next_tick();
        let Some((root_w, root_h, root_format, src_arc, dst_arc)) =
            self.images.get(&image_id).map(|e| {
                let src = if src_frame_num == 1 {
                    Some(Arc::clone(&e.data))
                } else {
                    e.animation
                        .as_ref()
                        .and_then(|a| a.frame_data(&e.data, src_frame_num))
                };
                let dst = if dst_frame_num == 1 {
                    Some(Arc::clone(&e.data))
                } else {
                    e.animation
                        .as_ref()
                        .and_then(|a| a.frame_data(&e.data, dst_frame_num))
                };
                (e.data.width_px, e.data.height_px, e.data.format, src, dst)
            })
        else {
            let err = GraphicsError::MissingImage;
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                cursor_advance: None,
            };
        };

        let (Some(src_data), Some(dst_data)) = (src_arc, dst_arc) else {
            let err = GraphicsError::InvalidParameters("frame index out of range for a=c");
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                cursor_advance: None,
            };
        };

        let mut composed = dst_data.rgba.as_ref().to_vec();
        let rect_w = if params.src_w > 0 {
            params.src_w
        } else {
            root_w
        };
        let rect_h = if params.src_h > 0 {
            params.src_h
        } else {
            root_h
        };
        let overwrite = params.no_cursor_move; // `C=1` = overwrite, `C=0` = alpha blend
        if let Err(err) = compose_rgba_rect(
            &mut composed,
            root_w,
            root_h,
            params.src_x,
            params.src_y,
            &src_data.rgba,
            src_data.width_px,
            src_data.height_px,
            params.offset_x,
            params.offset_y,
            rect_w,
            rect_h,
            overwrite,
        ) {
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                cursor_advance: None,
            };
        }

        let content_rev = self.next_image_revision;
        self.next_image_revision = self.next_image_revision.saturating_add(1);
        let Some(new_img) =
            InlineImageData::new(image_id, content_rev, root_format, root_w, root_h, composed)
        else {
            let err = GraphicsError::InvalidDimensions;
            return GraphicsCommandOutcome {
                mutated: false,
                pty_reply: format_kitty_error(image_id, 0, params.quiet, false, &err),
                cursor_advance: None,
            };
        };
        let new_arc = Arc::new(new_img);

        let mut visible_mutated = false;
        if let Some(entry) = self.images.get_mut(&image_id) {
            entry.last_access_tick = tick;
            let active_idx = entry.animation.as_ref().map_or(0, |a| a.current_frame);
            if dst_frame_num == 1 {
                entry.data = new_arc;
                visible_mutated = active_idx == 0;
            } else if let Some(anim) = entry.animation.as_mut()
                && let Some(slot) = anim.extra_frames.get_mut((dst_frame_num - 2) as usize)
            {
                slot.data = new_arc;
                visible_mutated = active_idx + 1 == dst_frame_num as usize;
            }
        }

        if visible_mutated {
            self.bump_revision();
        }
        GraphicsCommandOutcome {
            mutated: visible_mutated,
            pty_reply: format_kitty_ok(image_id, 0, params.quiet),
            cursor_advance: None,
        }
    }

    fn build_virtual_placement(
        &mut self,
        image: &InlineImageData,
        params: KittyParams,
        ctx: PlacementContext,
    ) -> VirtualPlacement {
        let source_rect = ImageSourceRect {
            x: params.src_x,
            y: params.src_y,
            width: params.src_w,
            height: params.src_h,
        };
        let clamped_src = source_rect
            .clamp_to_image(image.width_px, image.height_px)
            .unwrap_or_else(|| ImageSourceRect::full(image.width_px, image.height_px));

        let (cell_w, cell_h) = ctx.effective_cell_px();
        let req_cols = (params.cols > 0).then_some(params.cols as usize);
        let req_rows = (params.rows > 0).then_some(params.rows as usize);
        let (cols, rows) = compute_cell_span(
            clamped_src.width,
            clamped_src.height,
            req_cols,
            req_rows,
            cell_w,
            cell_h,
            true,
        );
        let placement_id = if params.placement_id != 0 {
            params.placement_id
        } else {
            self.allocate_placement_id()
        };

        VirtualPlacement {
            image_id: image.id,
            placement_id,
            cols,
            rows,
            source_rect: clamped_src,
            z_index: params.z_index,
            preserve_aspect_ratio: true,
        }
    }

    fn build_kitty_placement(
        &mut self,
        image: &InlineImageData,
        params: KittyParams,
        ctx: PlacementContext,
    ) -> (ImagePlacement, Option<CursorAdvance>) {
        let source_rect = ImageSourceRect {
            x: params.src_x,
            y: params.src_y,
            width: params.src_w,
            height: params.src_h,
        };
        let clamped_src = source_rect
            .clamp_to_image(image.width_px, image.height_px)
            .unwrap_or_else(|| ImageSourceRect::full(image.width_px, image.height_px));

        let (cell_w, cell_h) = ctx.effective_cell_px();
        let req_cols = (params.cols > 0).then_some(params.cols as usize);
        let req_rows = (params.rows > 0).then_some(params.rows as usize);
        let (cols, rows) = compute_cell_span(
            clamped_src.width,
            clamped_src.height,
            req_cols,
            req_rows,
            cell_w,
            cell_h,
            true,
        );

        let placement_id = if params.placement_id != 0 {
            params.placement_id
        } else {
            self.allocate_placement_id()
        };

        let placement = ImagePlacement {
            placement_id,
            image_id: image.id,
            abs_row: u64_to_i64_sat(ctx.cursor_abs_line),
            col: ctx.cursor_col,
            cols,
            rows,
            pixel_offset_x: params.offset_x,
            pixel_offset_y: params.offset_y,
            source_rect: clamped_src,
            z_index: params.z_index,
            preserve_aspect_ratio: true,
        };

        let advance = if params.no_cursor_move {
            None
        } else {
            let max_col = ctx.screen_cols.saturating_sub(1);
            Some(CursorAdvance {
                linefeeds: rows.saturating_sub(1),
                target_col: Some(ctx.cursor_col.saturating_add(cols).min(max_col)),
            })
        };

        (placement, advance)
    }

    fn handle_kitty_delete(
        &mut self,
        params: KittyParams,
        ctx: PlacementContext,
    ) -> GraphicsCommandOutcome {
        let free_data = params.delete_selector.is_ascii_uppercase();
        let sel = params.delete_selector.to_ascii_lowercase();
        let mut mutated = false;
        let mut candidate_free_ids: Vec<u32> = Vec::new();

        match sel {
            b'a' => {
                let list = self.active_placements_mut();
                if !list.is_empty() {
                    if free_data {
                        candidate_free_ids.extend(list.iter().map(|p| p.image_id));
                    }
                    list.clear();
                    mutated = true;
                }
                if !self.virtual_placements.is_empty() {
                    self.virtual_placements.clear();
                    mutated = true;
                }
                if free_data && !self.images.is_empty() {
                    self.images.clear();
                    self.used_bytes = 0;
                    self.primary_placements.clear();
                    self.alt_placements.clear();
                    mutated = true;
                }
            }
            b'i' => {
                let target_id = if params.image_id != 0 {
                    params.image_id
                } else {
                    params.image_number
                };
                let target_pid = params.placement_id;
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    let matches = p.image_id == target_id
                        && (target_pid == 0 || p.placement_id == target_pid);
                    !matches
                });
                if list.len() != before {
                    mutated = true;
                }
                let before_vp = self.virtual_placements.len();
                self.virtual_placements.retain(|&(iid, pid), _| {
                    !(iid == target_id && (target_pid == 0 || pid == target_pid))
                });
                if self.virtual_placements.len() != before_vp {
                    mutated = true;
                }
                if free_data && target_id != 0 {
                    candidate_free_ids.push(target_id);
                }
            }
            b'c' => {
                let cur_abs = u64_to_i64_sat(ctx.cursor_abs_line);
                let cur_col = ctx.cursor_col;
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    if p.contains_cell(cur_abs, cur_col) {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'x' => {
                let target_col = params.src_x.saturating_sub(1) as usize;
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    let hit = target_col >= p.col && target_col < p.col.saturating_add(p.cols);
                    if hit {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'y' => {
                let target_abs = u64_to_i64_sat(
                    ctx.abs_line_zero
                        .saturating_add(u64::from(params.src_y.saturating_sub(1))),
                );
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    let hit = target_abs >= p.abs_row && target_abs < p.abs_bottom_excl();
                    if hit {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'p' => {
                let target_col = params.src_x.saturating_sub(1) as usize;
                let target_abs = u64_to_i64_sat(
                    ctx.abs_line_zero
                        .saturating_add(u64::from(params.src_y.saturating_sub(1))),
                );
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    if p.contains_cell(target_abs, target_col) {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'z' => {
                let target_z = params.z_index;
                let list = self.active_placements_mut();
                let before = list.len();
                list.retain(|p| {
                    if p.z_index == target_z {
                        if free_data {
                            candidate_free_ids.push(p.image_id);
                        }
                        false
                    } else {
                        true
                    }
                });
                if list.len() != before {
                    mutated = true;
                }
            }
            b'r' => {
                let min_id = params.src_x;
                let max_id = params.src_y;
                if min_id <= max_id {
                    let list = self.active_placements_mut();
                    let before = list.len();
                    list.retain(|p| {
                        let hit = p.image_id >= min_id && p.image_id <= max_id;
                        if hit {
                            if free_data {
                                candidate_free_ids.push(p.image_id);
                            }
                            false
                        } else {
                            true
                        }
                    });
                    if list.len() != before {
                        mutated = true;
                    }
                    let before_vp = self.virtual_placements.len();
                    self.virtual_placements
                        .retain(|&(iid, _), _| !(iid >= min_id && iid <= max_id));
                    if self.virtual_placements.len() != before_vp {
                        mutated = true;
                    }
                    if free_data {
                        let ids: Vec<u32> = self
                            .images
                            .keys()
                            .copied()
                            .filter(|&id| id >= min_id && id <= max_id)
                            .collect();
                        candidate_free_ids.extend(ids);
                    }
                }
            }
            b'f' => {
                // `d=f`/`d=F`: delete animation frames (keeping root image).
                let target_id = if params.image_id != 0 {
                    params.image_id
                } else {
                    params.image_number
                };
                if target_id != 0
                    && let Some(entry) = self.images.get_mut(&target_id)
                    && let Some(anim) = entry.animation.take()
                {
                    self.used_bytes = self.used_bytes.saturating_sub(anim.extra_bytes());
                    mutated = true;
                }
            }
            _ => {}
        }

        if free_data {
            for id in candidate_free_ids {
                let still_referenced = self.primary_placements.iter().any(|p| p.image_id == id)
                    || self.alt_placements.iter().any(|p| p.image_id == id)
                    || self.virtual_placements.keys().any(|&(iid, _)| iid == id);
                if !still_referenced && let Some(removed) = self.images.remove(&id) {
                    self.used_bytes = self.used_bytes.saturating_sub(removed.total_bytes());
                    mutated = true;
                }
            }
        }

        if mutated {
            self.bump_revision();
        }
        GraphicsCommandOutcome {
            mutated,
            pty_reply: None,
            cursor_advance: None,
        }
    }
}
