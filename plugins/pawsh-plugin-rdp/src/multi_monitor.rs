//! Multi-Monitor Layout configuration, strict MS-RDPBCGR / MS-RDPEDISP validation, and PDU
//! builders for `"pawsh.rdp"`.
//!
//! Converts Pawsh's [`RdpMonitorLayoutMode`] + [`RdpMonitorSpec`] definitions into:
//! - GCC Client Monitor Data ([`ironrdp_pdu::gcc::ClientMonitorData`] / [`MonitorDef`]) and
//!   GCC Client Monitor Extended Data ([`ironrdp_pdu::gcc::ClientMonitorExtendedData`]) for
//!   initial session negotiation (`ironrdp_connector::Config::monitor_layout`).
//! - Dynamic Display Control layouts ([`ironrdp_displaycontrol::pdu::DisplayControlMonitorLayout`])
//!   for live mid-session topology updates over `DisplayControlClient`.

use crate::config::{MAX_RDP_HEIGHT, MAX_RDP_WIDTH, MIN_RDP_DIMENSION, clamp_rdp_dimensions};
use crate::i18n::RdpKey;
use ironrdp_displaycontrol::pdu::{
    DeviceScaleFactor, DisplayControlMonitorLayout, MonitorLayoutEntry,
    MonitorOrientation as DispMonitorOrientation,
};
use ironrdp_pdu::gcc::{
    ClientMonitorData, ClientMonitorExtendedData, ExtendedMonitorInfo, MONITOR_COUNT_MAX,
    Monitor as GccMonitor, MonitorFlags, MonitorOrientation as GccMonitorOrientation,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Alias for IronRDP's GCC monitor definition (`TS_MONITOR_DEF`, inclusive right/bottom bounds).
pub type MonitorDef = GccMonitor;

/// Maximum monitors permitted per MS-RDPBCGR 2.2.1.3.6 (`16`).
pub const MAX_RDP_MONITORS: usize = MONITOR_COUNT_MAX;

/// Maximum virtual desktop bounding width matching `pawsh_core::DesktopBackBuffer` (`8192`).
pub const MAX_VIRTUAL_DESKTOP_WIDTH: u32 = pawsh_core::MAX_DESKTOP_WIDTH;

/// Maximum virtual desktop bounding height matching `pawsh_core::DesktopBackBuffer` (`4320`).
pub const MAX_VIRTUAL_DESKTOP_HEIGHT: u32 = pawsh_core::MAX_DESKTOP_HEIGHT;

/// Minimum allowed DPI scale factor in percent (`100%`).
pub const MIN_MONITOR_SCALE_PERCENT: u16 = 100;

/// Maximum allowed DPI scale factor in percent (`500%`).
pub const MAX_MONITOR_SCALE_PERCENT: u16 = 500;

const fn default_monitor_scale() -> u16 {
    100
}

/// Geometry and DPI specification of one virtual monitor inside a multi-monitor RDP layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RdpMonitorSpec {
    pub left: i32,
    pub top: i32,
    pub width: u16,
    pub height: u16,
    #[serde(default)]
    pub is_primary: bool,
    #[serde(default = "default_monitor_scale")]
    pub scale_factor_percent: u16,
}

impl RdpMonitorSpec {
    pub const fn new_primary(width: u16, height: u16, scale_factor_percent: u16) -> Self {
        Self {
            left: 0,
            top: 0,
            width,
            height,
            is_primary: true,
            scale_factor_percent,
        }
    }

    pub const fn new_secondary(
        left: i32,
        top: i32,
        width: u16,
        height: u16,
        scale_factor_percent: u16,
    ) -> Self {
        Self {
            left,
            top,
            width,
            height,
            is_primary: false,
            scale_factor_percent,
        }
    }

    /// Exclusive `(left, top, right, bottom)` bounds in `i64` virtual desktop coordinates.
    #[inline]
    pub fn bounds(&self) -> (i64, i64, i64, i64) {
        let l = i64::from(self.left);
        let t = i64::from(self.top);
        let r = l + i64::from(self.width);
        let b = t + i64::from(self.height);
        (l, t, r, b)
    }

    #[inline]
    pub fn overlaps(&self, other: &Self) -> bool {
        let (l1, t1, r1, b1) = self.bounds();
        let (l2, t2, r2, b2) = other.bounds();
        l1 < r2 && l2 < r1 && t1 < b2 && t2 < b1
    }

    /// Returns `true` iff two monitors share a positive-length horizontal or vertical edge
    /// (rejecting diagonal corner-only contact with zero shared edge length).
    #[inline]
    pub fn touches(&self, other: &Self) -> bool {
        let (l1, t1, r1, b1) = self.bounds();
        let (l2, t2, r2, b2) = other.bounds();
        let x_touch = r1 == l2 || r2 == l1;
        let y_overlap_strict = t1 < b2 && t2 < b1;
        let y_touch = b1 == t2 || b2 == t1;
        let x_overlap_strict = l1 < r2 && l2 < r1;
        (x_touch && y_overlap_strict) || (y_touch && x_overlap_strict)
    }
}

/// Configurable multi-monitor topology mode persisted on [`crate::config::RdpProfile`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum RdpMonitorLayoutMode {
    /// Single desktop monitor (standard behavior; omits GCC `ClientMonitorData`).
    #[default]
    Single,
    /// Two identical monitors placed side-by-side (`(0, 0)` and `(w, 0)`).
    DualHorizontal,
    /// Two identical monitors stacked vertically (`(0, 0)` and `(0, h)`).
    DualVertical,
    /// Explicit custom topology (`1..=16` monitors, validated strictly against MS-RDPBCGR/DISP).
    Custom { monitors: Vec<RdpMonitorSpec> },
}

impl RdpMonitorLayoutMode {
    #[inline]
    pub const fn is_multi_monitor(&self) -> bool {
        !matches!(self, Self::Single)
    }

    #[inline]
    pub const fn index(&self) -> usize {
        match self {
            Self::Single => 0,
            Self::DualHorizontal => 1,
            Self::DualVertical => 2,
            Self::Custom { .. } => 3,
        }
    }

    /// Maps a UI segmented-control index (`0..=3`) onto a mode (using sensible dual defaults for Custom).
    pub fn from_index(idx: usize, fallback_w: u16, fallback_h: u16, dpi: u16) -> Self {
        match idx {
            1 => Self::DualHorizontal,
            2 => Self::DualVertical,
            3 => {
                let (w, h) = clamp_rdp_dimensions(fallback_w, fallback_h);
                Self::Custom {
                    monitors: vec![
                        RdpMonitorSpec::new_primary(w, h, dpi),
                        RdpMonitorSpec::new_secondary(i32::from(w), 0, w, h, dpi),
                    ],
                }
            }
            _ => Self::Single,
        }
    }

    #[inline]
    pub const fn message_key(&self) -> RdpKey {
        match self {
            Self::Single => RdpKey::MonitorSingle,
            Self::DualHorizontal => RdpKey::MonitorDualHorizontal,
            Self::DualVertical => RdpKey::MonitorDualVertical,
            Self::Custom { .. } => RdpKey::MonitorCustom,
        }
    }

    /// Resolves this layout mode into a validated list of [`RdpMonitorSpec`] entries.
    pub fn resolve_monitors(
        &self,
        base_width: u16,
        base_height: u16,
        dpi_scale_percent: u16,
    ) -> Result<Vec<RdpMonitorSpec>, RdpMonitorLayoutError> {
        let (w, h) = clamp_rdp_dimensions(base_width, base_height);
        let scale = dpi_scale_percent.clamp(MIN_MONITOR_SCALE_PERCENT, MAX_MONITOR_SCALE_PERCENT);
        let monitors = match self {
            Self::Single => vec![RdpMonitorSpec::new_primary(w, h, scale)],
            Self::DualHorizontal => vec![
                RdpMonitorSpec::new_primary(w, h, scale),
                RdpMonitorSpec::new_secondary(i32::from(w), 0, w, h, scale),
            ],
            Self::DualVertical => vec![
                RdpMonitorSpec::new_primary(w, h, scale),
                RdpMonitorSpec::new_secondary(0, i32::from(h), w, h, scale),
            ],
            Self::Custom { monitors } => monitors.clone(),
        };
        validate_monitor_specs(&monitors)?;
        Ok(monitors)
    }
}

/// Deterministic validation errors for multi-monitor layouts.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum RdpMonitorLayoutError {
    #[error("monitor layout must define at least 1 monitor")]
    Empty,
    #[error("monitor layout has {count} monitors, exceeding MS-RDPBCGR limit of {max}")]
    TooManyMonitors { count: usize, max: usize },
    #[error("monitor layout must include a primary monitor")]
    MissingPrimary,
    #[error("monitor layout has {count} primary monitors (exactly 1 required)")]
    MultiplePrimaries { count: usize },
    #[error("primary monitor must be positioned at (0, 0), got ({left}, {top})")]
    PrimaryNotAtOrigin { left: i32, top: i32 },
    #[error(
        "monitor #{index} dimensions {width}x{height} invalid (even width {MIN_RDP_DIMENSION}..={MAX_RDP_WIDTH}, height {MIN_RDP_DIMENSION}..={MAX_RDP_HEIGHT})"
    )]
    InvalidDimensions {
        index: usize,
        width: u16,
        height: u16,
    },
    #[error("monitor #{index} scale factor {scale}% out of range (100..=500)")]
    InvalidScaleFactor { index: usize, scale: u16 },
    #[error("monitors #{first} and #{second} overlap")]
    OverlappingMonitors { first: usize, second: usize },
    #[error("monitor #{index} is not adjacent to the remaining monitor layout")]
    DisconnectedMonitor { index: usize },
    #[error(
        "bounding virtual desktop {width}x{height} exceeds supported desktop backbuffer limit ({MAX_RDP_WIDTH}x{MAX_RDP_HEIGHT})"
    )]
    VirtualDesktopTooLarge { width: u64, height: u64 },
    #[error("failed to encode MS-RDPEDISP monitor layout: {0}")]
    DisplayControlEncode(String),
}

/// Validates a slice of [`RdpMonitorSpec`] entries against MS-RDPBCGR & MS-RDPEDISP rules.
pub fn validate_monitor_specs(monitors: &[RdpMonitorSpec]) -> Result<(), RdpMonitorLayoutError> {
    if monitors.is_empty() {
        return Err(RdpMonitorLayoutError::Empty);
    }
    if monitors.len() > MAX_RDP_MONITORS {
        return Err(RdpMonitorLayoutError::TooManyMonitors {
            count: monitors.len(),
            max: MAX_RDP_MONITORS,
        });
    }

    let mut primary_count = 0usize;
    for (idx, m) in monitors.iter().enumerate() {
        if !(MIN_RDP_DIMENSION..=MAX_RDP_WIDTH).contains(&m.width)
            || !m.width.is_multiple_of(2)
            || !(MIN_RDP_DIMENSION..=MAX_RDP_HEIGHT).contains(&m.height)
        {
            return Err(RdpMonitorLayoutError::InvalidDimensions {
                index: idx,
                width: m.width,
                height: m.height,
            });
        }
        if !(MIN_MONITOR_SCALE_PERCENT..=MAX_MONITOR_SCALE_PERCENT)
            .contains(&m.scale_factor_percent)
        {
            return Err(RdpMonitorLayoutError::InvalidScaleFactor {
                index: idx,
                scale: m.scale_factor_percent,
            });
        }
        if m.is_primary {
            primary_count += 1;
            if m.left != 0 || m.top != 0 {
                return Err(RdpMonitorLayoutError::PrimaryNotAtOrigin {
                    left: m.left,
                    top: m.top,
                });
            }
        }
    }

    if primary_count == 0 {
        return Err(RdpMonitorLayoutError::MissingPrimary);
    }
    if primary_count > 1 {
        return Err(RdpMonitorLayoutError::MultiplePrimaries {
            count: primary_count,
        });
    }

    // Pairwise non-overlap check.
    for (i, a) in monitors.iter().enumerate() {
        for (j, b) in monitors.iter().enumerate().skip(i + 1) {
            if a.overlaps(b) {
                return Err(RdpMonitorLayoutError::OverlappingMonitors {
                    first: i,
                    second: j,
                });
            }
        }
    }

    // Connectivity / adjacency check for multi-monitor layouts (required by MS-RDPEDISP).
    if monitors.len() > 1 {
        let mut visited = vec![false; monitors.len()];
        if let Some(primary_idx) = monitors.iter().position(|m| m.is_primary) {
            visited[primary_idx] = true;
            let mut stack = vec![primary_idx];
            while let Some(cur) = stack.pop() {
                for (next_idx, next_mon) in monitors.iter().enumerate() {
                    if !visited[next_idx] && monitors[cur].touches(next_mon) {
                        visited[next_idx] = true;
                        stack.push(next_idx);
                    }
                }
            }
        }
        if let Some(disconnected) = visited.iter().position(|&v| !v) {
            return Err(RdpMonitorLayoutError::DisconnectedMonitor {
                index: disconnected,
            });
        }
    }

    // Virtual desktop bounding box check (bounded by Pawsh's DesktopBackBuffer 8192x4320 cap).
    let (_, _, total_w, total_h) = compute_virtual_desktop_bounds(monitors);
    if total_w > u64::from(MAX_RDP_WIDTH) || total_h > u64::from(MAX_RDP_HEIGHT) {
        return Err(RdpMonitorLayoutError::VirtualDesktopTooLarge {
            width: total_w,
            height: total_h,
        });
    }

    Ok(())
}

/// Computes `(min_left, min_top, total_width, total_height)` spanning all monitors.
pub fn compute_virtual_desktop_bounds(monitors: &[RdpMonitorSpec]) -> (i64, i64, u64, u64) {
    if monitors.is_empty() {
        return (0, 0, 0, 0);
    }
    let (min_l, min_t, max_r, max_b) = monitors.iter().map(RdpMonitorSpec::bounds).fold(
        (i64::MAX, i64::MAX, i64::MIN, i64::MIN),
        |(al, at, ar, ab), (l, t, r, b)| (al.min(l), at.min(t), ar.max(r), ab.max(b)),
    );
    let width = u64::try_from(max_r.saturating_sub(min_l)).unwrap_or(0);
    let height = u64::try_from(max_b.saturating_sub(min_t)).unwrap_or(0);
    (min_l, min_t, width, height)
}

/// Computes the virtual desktop `(width, height)` clamped to `MAX_RDP_WIDTH × MAX_RDP_HEIGHT`
/// for `Config::desktop_size`.
pub fn virtual_desktop_size_u16(monitors: &[RdpMonitorSpec]) -> (u16, u16) {
    let (_, _, w, h) = compute_virtual_desktop_bounds(monitors);
    let w_u16 = u16::try_from(w.min(u64::from(MAX_RDP_WIDTH))).unwrap_or(MAX_RDP_WIDTH);
    let h_u16 = u16::try_from(h.min(u64::from(MAX_RDP_HEIGHT))).unwrap_or(MAX_RDP_HEIGHT);
    (w_u16 & !1u16, h_u16)
}

/// Builds GCC [`MonitorDef`] (`ironrdp_pdu::gcc::Monitor`) entries (inclusive right/bottom coords).
pub fn build_gcc_monitor_defs(
    monitors: &[RdpMonitorSpec],
) -> Result<Vec<MonitorDef>, RdpMonitorLayoutError> {
    validate_monitor_specs(monitors)?;
    let mut defs = Vec::with_capacity(monitors.len());
    for m in monitors {
        let right = m.left.saturating_add(i32::from(m.width)).saturating_sub(1);
        let bottom = m.top.saturating_add(i32::from(m.height)).saturating_sub(1);
        let flags = if m.is_primary {
            MonitorFlags::PRIMARY
        } else {
            MonitorFlags::empty()
        };
        defs.push(GccMonitor {
            left: m.left,
            top: m.top,
            right,
            bottom,
            flags,
        });
    }
    Ok(defs)
}

/// Builds GCC [`ClientMonitorData`] ready for `ironrdp_connector::Config::monitor_layout`.
pub fn build_client_monitor_data(
    monitors: &[RdpMonitorSpec],
) -> Result<ClientMonitorData, RdpMonitorLayoutError> {
    Ok(ClientMonitorData {
        monitors: build_gcc_monitor_defs(monitors)?,
    })
}

/// Builds GCC [`ClientMonitorExtendedData`] matching `build_client_monitor_data` monitor order.
pub fn build_client_monitor_extended_data(
    monitors: &[RdpMonitorSpec],
) -> Result<ClientMonitorExtendedData, RdpMonitorLayoutError> {
    validate_monitor_specs(monitors)?;
    let extended_monitors_info = monitors
        .iter()
        .map(|m| {
            let desktop_scale_factor = u32::from(m.scale_factor_percent);
            let device_scale_factor =
                DeviceScaleFactor::from_desktop_scale_factor(desktop_scale_factor).value();
            let orientation = if m.height > m.width {
                GccMonitorOrientation::Portrait
            } else {
                GccMonitorOrientation::Landscape
            };
            ExtendedMonitorInfo {
                physical_width: 0,
                physical_height: 0,
                orientation,
                desktop_scale_factor,
                device_scale_factor,
            }
        })
        .collect();
    Ok(ClientMonitorExtendedData {
        extended_monitors_info,
    })
}

/// Builds an MS-RDPEDISP [`DisplayControlMonitorLayout`] for live `DisplayControlClient` updates.
pub fn build_display_control_layout(
    monitors: &[RdpMonitorSpec],
) -> Result<DisplayControlMonitorLayout, RdpMonitorLayoutError> {
    validate_monitor_specs(monitors)?;
    let mut entries = Vec::with_capacity(monitors.len());
    for m in monitors {
        let w = u32::from(m.width);
        let h = u32::from(m.height);
        let orientation = if h > w {
            DispMonitorOrientation::Portrait
        } else {
            DispMonitorOrientation::Landscape
        };
        let scale = u32::from(m.scale_factor_percent);
        let dev_scale = DeviceScaleFactor::from_desktop_scale_factor(scale);
        let base = if m.is_primary {
            MonitorLayoutEntry::new_primary(w, h)
        } else {
            MonitorLayoutEntry::new_secondary(w, h)
        }
        .map_err(|err| RdpMonitorLayoutError::DisplayControlEncode(err.to_string()))?;

        let entry = base
            .with_position(m.left, m.top)
            .map_err(|err| RdpMonitorLayoutError::DisplayControlEncode(err.to_string()))?
            .with_orientation(orientation)
            .with_desktop_scale_factor(scale)
            .map_err(|err| RdpMonitorLayoutError::DisplayControlEncode(err.to_string()))?
            .with_device_scale_factor(dev_scale);
        entries.push(entry);
    }

    DisplayControlMonitorLayout::new(&entries)
        .map_err(|err| RdpMonitorLayoutError::DisplayControlEncode(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_gcc_monitor_defs_extended_data_and_disp_layout_for_dual_horizontal_and_vertical() {
        let horiz = RdpMonitorLayoutMode::DualHorizontal
            .resolve_monitors(1920, 1080, 125)
            .expect("dual horizontal");
        assert_eq!(horiz.len(), 2);
        assert_eq!(virtual_desktop_size_u16(&horiz), (3840, 1080));

        let gcc_data = build_client_monitor_data(&horiz).expect("gcc data");
        assert_eq!(gcc_data.monitors.len(), 2);
        assert_eq!(gcc_data.monitors[0].left, 0);
        assert_eq!(gcc_data.monitors[0].top, 0);
        assert_eq!(gcc_data.monitors[0].right, 1919);
        assert_eq!(gcc_data.monitors[0].bottom, 1079);
        assert_eq!(gcc_data.monitors[0].flags, MonitorFlags::PRIMARY);
        assert_eq!(gcc_data.monitors[1].left, 1920);
        assert_eq!(gcc_data.monitors[1].right, 3839);
        assert_eq!(gcc_data.monitors[1].flags, MonitorFlags::empty());

        let ext = build_client_monitor_extended_data(&horiz).expect("gcc extended");
        assert_eq!(ext.extended_monitors_info.len(), 2);
        assert_eq!(ext.extended_monitors_info[0].desktop_scale_factor, 125);

        let disp = build_display_control_layout(&horiz).expect("disp layout");
        assert_eq!(disp.monitors().len(), 2);
        assert_eq!(disp.desktop_size(), (3840, 1080));

        let vert = RdpMonitorLayoutMode::DualVertical
            .resolve_monitors(1600, 900, 100)
            .expect("dual vertical");
        let disp_v = build_display_control_layout(&vert).expect("disp vertical");
        assert_eq!(disp_v.desktop_size(), (1600, 1800));
    }

    #[test]
    fn validates_all_multi_monitor_edge_cases_deterministically() {
        // 1. Empty rejected.
        assert_eq!(
            validate_monitor_specs(&[]),
            Err(RdpMonitorLayoutError::Empty)
        );

        // 2. >16 monitors rejected.
        let mut seventeen = vec![RdpMonitorSpec::new_primary(800, 600, 100)];
        for i in 1..17i32 {
            seventeen.push(RdpMonitorSpec::new_secondary(i * 800, 0, 800, 600, 100));
        }
        assert_eq!(
            validate_monitor_specs(&seventeen),
            Err(RdpMonitorLayoutError::TooManyMonitors { count: 17, max: 16 })
        );

        // 3. Missing primary rejected.
        assert_eq!(
            validate_monitor_specs(&[RdpMonitorSpec::new_secondary(0, 0, 1280, 720, 100)]),
            Err(RdpMonitorLayoutError::MissingPrimary)
        );

        // 4. Multiple primaries rejected.
        assert_eq!(
            validate_monitor_specs(&[
                RdpMonitorSpec::new_primary(1280, 720, 100),
                RdpMonitorSpec::new_primary(1280, 720, 100),
            ]),
            Err(RdpMonitorLayoutError::MultiplePrimaries { count: 2 })
        );

        // 5. Primary not at (0, 0) rejected.
        let bad_origin = RdpMonitorSpec {
            left: 100,
            top: 0,
            width: 1280,
            height: 720,
            is_primary: true,
            scale_factor_percent: 100,
        };
        assert_eq!(
            validate_monitor_specs(&[bad_origin]),
            Err(RdpMonitorLayoutError::PrimaryNotAtOrigin { left: 100, top: 0 })
        );

        // 6. Odd width or out-of-range dimensions rejected.
        assert!(matches!(
            validate_monitor_specs(&[RdpMonitorSpec::new_primary(1365, 768, 100)]),
            Err(RdpMonitorLayoutError::InvalidDimensions { .. })
        ));
        assert!(matches!(
            validate_monitor_specs(&[RdpMonitorSpec::new_primary(100, 768, 100)]),
            Err(RdpMonitorLayoutError::InvalidDimensions { .. })
        ));
        assert!(matches!(
            validate_monitor_specs(&[RdpMonitorSpec::new_primary(1920, 5000, 100)]),
            Err(RdpMonitorLayoutError::InvalidDimensions { .. })
        ));

        // 7. Overlapping monitors rejected.
        assert_eq!(
            validate_monitor_specs(&[
                RdpMonitorSpec::new_primary(1920, 1080, 100),
                RdpMonitorSpec::new_secondary(1900, 0, 1920, 1080, 100),
            ]),
            Err(RdpMonitorLayoutError::OverlappingMonitors {
                first: 0,
                second: 1,
            })
        );

        // 8. Disconnected / floating secondary monitor rejected.
        assert_eq!(
            validate_monitor_specs(&[
                RdpMonitorSpec::new_primary(1920, 1080, 100),
                RdpMonitorSpec::new_secondary(2500, 0, 1920, 1080, 100),
            ]),
            Err(RdpMonitorLayoutError::DisconnectedMonitor { index: 1 })
        );

        // 9. Negative-left secondary monitor adjacent to primary at (0,0) succeeds!
        let left_secondary = vec![
            RdpMonitorSpec::new_primary(1920, 1080, 100),
            RdpMonitorSpec::new_secondary(-1280, 0, 1280, 1080, 100),
        ];
        validate_monitor_specs(&left_secondary).unwrap();
        let disp = build_display_control_layout(&left_secondary).expect("left secondary disp");
        assert_eq!(disp.desktop_size(), (3200, 1080));
    }

    #[test]
    fn rejects_virtual_desktop_exceeding_backbuffer_cap_and_diagonal_corner_only_adjacency() {
        // 1. Virtual desktop width exceeding 8192 (MAX_RDP_WIDTH) is rejected.
        let too_wide = vec![
            RdpMonitorSpec::new_primary(4096, 2160, 100),
            RdpMonitorSpec::new_secondary(4096, 0, 4098, 2160, 100),
        ];
        assert_eq!(
            validate_monitor_specs(&too_wide),
            Err(RdpMonitorLayoutError::VirtualDesktopTooLarge {
                width: 8194,
                height: 2160,
            })
        );
        assert!(matches!(
            RdpMonitorLayoutMode::DualHorizontal.resolve_monitors(4200, 1080, 100),
            Err(RdpMonitorLayoutError::VirtualDesktopTooLarge {
                width: 8400,
                height: 1080,
            })
        ));

        // 2. Virtual desktop height exceeding 4320 (MAX_RDP_HEIGHT) is rejected.
        let too_tall = vec![
            RdpMonitorSpec::new_primary(1920, 2160, 100),
            RdpMonitorSpec::new_secondary(0, 2160, 1920, 2161, 100),
        ];
        assert_eq!(
            validate_monitor_specs(&too_tall),
            Err(RdpMonitorLayoutError::VirtualDesktopTooLarge {
                width: 1920,
                height: 4321,
            })
        );
        assert!(matches!(
            RdpMonitorLayoutMode::DualVertical.resolve_monitors(1920, 2400, 100),
            Err(RdpMonitorLayoutError::VirtualDesktopTooLarge {
                width: 1920,
                height: 4800,
            })
        ));

        // 3. Exact 8192x4320 2x2 grid fits DesktopBackBuffer cap and passes.
        let exact_cap = vec![
            RdpMonitorSpec::new_primary(4096, 2160, 100),
            RdpMonitorSpec::new_secondary(4096, 0, 4096, 2160, 100),
            RdpMonitorSpec::new_secondary(0, 2160, 4096, 2160, 100),
            RdpMonitorSpec::new_secondary(4096, 2160, 4096, 2160, 100),
        ];
        validate_monitor_specs(&exact_cap).expect("exact 8192x4320 cap should pass");
        assert_eq!(virtual_desktop_size_u16(&exact_cap), (8192, 4320));

        // 4. Diagonal corner-kissing monitors have zero shared edge and MUST be rejected.
        let primary = RdpMonitorSpec::new_primary(1920, 1080, 100);
        let diag_br = RdpMonitorSpec::new_secondary(1920, 1080, 1920, 1080, 100);
        let diag_tl = RdpMonitorSpec::new_secondary(-1280, -720, 1280, 720, 100);
        assert!(!primary.touches(&diag_br));
        assert!(!diag_br.touches(&primary));
        assert!(!primary.touches(&diag_tl));
        assert_eq!(
            validate_monitor_specs(&[primary, diag_br]),
            Err(RdpMonitorLayoutError::DisconnectedMonitor { index: 1 })
        );
        assert_eq!(
            validate_monitor_specs(&[primary, diag_tl]),
            Err(RdpMonitorLayoutError::DisconnectedMonitor { index: 1 })
        );

        // 5. Positive-length shared vertical and horizontal edges (even staggered) still pass.
        let staggered_right = RdpMonitorSpec::new_secondary(1920, 540, 1280, 1080, 100);
        assert!(primary.touches(&staggered_right));
        validate_monitor_specs(&[primary, staggered_right]).expect("shared vertical edge passes");

        let staggered_above = RdpMonitorSpec::new_secondary(500, -720, 1280, 720, 100);
        assert!(primary.touches(&staggered_above));
        validate_monitor_specs(&[primary, staggered_above]).expect("shared horizontal edge passes");
    }
}
