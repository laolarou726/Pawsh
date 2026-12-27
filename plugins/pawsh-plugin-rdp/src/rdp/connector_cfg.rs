//! Maps [`RdpProfile`], transient zeroized credentials, and initial viewport dimensions
//! onto `ironrdp_connector::Config`.

use crate::config::{
    RdpAudioMode, RdpBulkCompression, RdpGraphicsPipeline, RdpNetworkPreset, RdpProfile,
    RdpSecurityProtocol,
};
use crate::multi_monitor::{
    build_client_monitor_data, build_client_monitor_extended_data, virtual_desktop_size_u16,
};
use ironrdp_connector::{AudioPlaybackMode, BitmapConfig, Config, Credentials, DesktopSize};
use ironrdp_pdu::gcc::{ConnectionType, KeyboardType, RdpVersion};
use ironrdp_pdu::rdp::capability_sets::{
    BitmapCodecs, MajorPlatformType, RailSupportLevel, client_codecs_capabilities,
};
use ironrdp_pdu::rdp::client_info::{CompressionType, TimezoneInfo};
use pawsh_core::{DesktopSize as PawshDesktopSize, SecretString};

/// Builds a complete `ironrdp_connector::Config` from a validated [`RdpProfile`].
///
/// The password is read directly from a zeroized [`SecretString`] and passed to `Credentials`
/// without ever logging or persisting it.
pub fn build_connector_config(
    profile: &RdpProfile,
    username: String,
    domain: Option<String>,
    password: &SecretString,
    initial_viewport: PawshDesktopSize,
) -> Config {
    let (width, height) = profile.resolution_mode.resolve_dimensions(initial_viewport);

    let (enable_credssp, enable_tls, enable_standard_rdp_security) = match profile.security_protocol
    {
        RdpSecurityProtocol::Auto => (true, true, false),
        RdpSecurityProtocol::Nla => (true, false, false),
        RdpSecurityProtocol::Tls => (false, true, false),
        RdpSecurityProtocol::StandardRdp => (false, false, true),
    };

    let connection_type = match profile.network_preset {
        RdpNetworkPreset::Auto => ConnectionType::Autodetect,
        RdpNetworkPreset::Lan => ConnectionType::Lan,
        RdpNetworkPreset::Broadband | RdpNetworkPreset::Custom => ConnectionType::BroadbandHigh,
        RdpNetworkPreset::LowBandwidth => ConnectionType::BroadbandLow,
    };

    let support_dyn_vc_gfx_protocol =
        matches!(profile.graphics_pipeline, RdpGraphicsPipeline::AutoEgfx);

    let codecs = build_bitmap_codecs(profile.graphics_pipeline);

    let compression_type = resolve_bulk_compression(
        profile.bulk_compression,
        profile.network_preset,
        support_dyn_vc_gfx_protocol,
    );

    let audio_playback_mode = match profile.audio_mode {
        RdpAudioMode::Disabled => AudioPlaybackMode::Disabled,
        RdpAudioMode::PlayLocal => AudioPlaybackMode::Client,
        RdpAudioMode::PlayOnServer => AudioPlaybackMode::Server,
    };
    let enable_audio_playback = matches!(profile.audio_mode, RdpAudioMode::PlayLocal);

    let (desktop_w, desktop_h, monitor_layout, monitor_extended_layout) = if profile
        .monitor_layout
        .is_multi_monitor()
        && let Ok(monitors) =
            profile
                .monitor_layout
                .resolve_monitors(width, height, profile.dpi_scale_percent)
        && let (Ok(gcc_mon), Ok(gcc_ext)) = (
            build_client_monitor_data(&monitors),
            build_client_monitor_extended_data(&monitors),
        ) {
        let (vw, vh) = virtual_desktop_size_u16(&monitors);
        (vw, vh, Some(gcc_mon), Some(gcc_ext))
    } else {
        (width, height, None, None)
    };

    let client_name = profile
        .client_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| "pawsh".to_string(), |s| s.chars().take(15).collect());

    let platform = current_platform();
    let autologon = !username.is_empty() && !password.is_empty();
    let scale = u32::from(profile.dpi_scale_percent.clamp(100, 500));

    #[allow(
        deprecated,
        reason = "ironrdp_connector::Config still requires initializing deprecated enable_audio_playback alongside audio_playback_mode"
    )]
    Config {
        desktop_size: DesktopSize {
            width: desktop_w,
            height: desktop_h,
        },
        monitor_layout,
        desktop_scale_factor: scale,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: Some(nearest_device_scale_factor(scale)),
        monitor_extended_layout,
        relative_mouse_input: false,
        enable_tls,
        enable_credssp,
        enable_standard_rdp_security,
        credentials: Credentials::UsernamePassword {
            username,
            password: password.expose().to_string(),
        },
        domain: domain.filter(|d| !d.trim().is_empty()),
        client_build: 0,
        client_name,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_functional_keys_count: 12,
        keyboard_layout: 0x0000_0409, // en-US default layout identifier
        connection_type,
        ime_file_name: String::new(),
        bitmap: Some(BitmapConfig {
            lossy_compression: profile.lossy_compression,
            color_depth: profile.color_depth.bits(),
            codecs,
            drawing_orders: profile.bitmap_caching && !support_dyn_vc_gfx_protocol,
        }),
        dig_product_id: String::new(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_string(),
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
        platform,
        hardware_id: None,
        request_data: None,
        autologon,
        enable_audio_playback,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: Some(audio_playback_mode),
        performance_flags: profile.experience.to_performance_flags(),
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        compression_type,
        enable_server_pointer: profile.server_cursor,
        // Keep software rendering disabled so we receive `ActiveStageOutput::PointerBitmap`
        // and convert/upload cursor sprites cleanly once per shape change (zero BGRA/RGBA mismatch).
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol,
        rdp_version: RdpVersion::V10_12,
    }
}

fn build_bitmap_codecs(pipeline: RdpGraphicsPipeline) -> BitmapCodecs {
    let args: &[&str] = match pipeline {
        RdpGraphicsPipeline::AutoEgfx | RdpGraphicsPipeline::FastPathRemoteFx => {
            &["remotefx:on", "nscodec:on"]
        }
        RdpGraphicsPipeline::FastPathLegacy => &["remotefx:off", "nscodec:off"],
    };
    client_codecs_capabilities(args).unwrap_or_else(|_| BitmapCodecs(Vec::new()))
}

fn resolve_bulk_compression(
    mode: RdpBulkCompression,
    preset: RdpNetworkPreset,
    egfx_enabled: bool,
) -> Option<CompressionType> {
    match mode {
        RdpBulkCompression::Off => None,
        RdpBulkCompression::Mppc8K => Some(CompressionType::K8),
        RdpBulkCompression::Mppc64K => Some(CompressionType::K64),
        RdpBulkCompression::NcrushRdp6 => Some(CompressionType::Rdp6),
        RdpBulkCompression::XcrushRdp61 => Some(CompressionType::Rdp61),
        RdpBulkCompression::Auto => match preset {
            RdpNetworkPreset::Lan if egfx_enabled => None,
            RdpNetworkPreset::Lan
            | RdpNetworkPreset::Auto
            | RdpNetworkPreset::Broadband
            | RdpNetworkPreset::LowBandwidth
            | RdpNetworkPreset::Custom => Some(CompressionType::Rdp61),
        },
    }
}

/// Maps `desktop_scale_factor` (`100..=500`) to a valid MS-RDPBCGR `deviceScaleFactor` (`100 | 140 | 180`).
#[inline]
const fn nearest_device_scale_factor(desktop_scale: u32) -> u32 {
    if desktop_scale >= 160 {
        180
    } else if desktop_scale >= 120 {
        140
    } else {
        100
    }
}

const fn current_platform() -> MajorPlatformType {
    #[cfg(target_os = "windows")]
    {
        MajorPlatformType::WINDOWS
    }
    #[cfg(target_os = "macos")]
    {
        MajorPlatformType::MACINTOSH
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        MajorPlatformType::UNIX
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{RdpColorDepth, RdpResolutionMode, RdpResolutionPreset};
    use ironrdp_pdu::rdp::client_info::PerformanceFlags;

    #[test]
    fn maps_profile_settings_to_ironrdp_connector_config_accurately() {
        let mut profile = RdpProfile::new("win.lan", 3389);
        profile.security_protocol = RdpSecurityProtocol::Nla;
        profile.resolution_mode = RdpResolutionMode::Preset {
            preset: RdpResolutionPreset::Fhd1080,
        };
        profile.dpi_scale_percent = 150;
        profile.color_depth = RdpColorDepth::Bits24;
        profile.apply_network_preset(RdpNetworkPreset::Lan);
        profile.graphics_pipeline = RdpGraphicsPipeline::AutoEgfx;
        profile.audio_mode = RdpAudioMode::PlayOnServer;
        profile.client_name = Some("very-long-client-hostname-exceeding-15".to_string());
        profile.normalize();

        let secret = SecretString::new("s3cr3t");
        let cfg = build_connector_config(
            &profile,
            "alice".to_string(),
            Some("CORP".to_string()),
            &secret,
            PawshDesktopSize {
                width: 1280,
                height: 720,
                scale_factor_percent: 100,
            },
        );

        assert!(cfg.enable_credssp);
        assert!(!cfg.enable_tls);
        assert!(!cfg.enable_standard_rdp_security);
        assert_eq!(cfg.desktop_size.width, 1920);
        assert_eq!(cfg.desktop_size.height, 1080);
        assert_eq!(cfg.desktop_scale_factor, 150);
        assert_eq!(cfg.device_scale_factor, Some(140));
        assert_eq!(cfg.client_name.chars().count(), 15);
        assert!(cfg.support_dyn_vc_gfx_protocol);
        assert_eq!(cfg.audio_playback_mode(), AudioPlaybackMode::Server);
        assert_eq!(cfg.bitmap.as_ref().map(|b| b.color_depth), Some(24));
        assert!(
            cfg.performance_flags
                .contains(PerformanceFlags::ENABLE_FONT_SMOOTHING)
        );
        assert!(
            cfg.performance_flags
                .contains(PerformanceFlags::ENABLE_DESKTOP_COMPOSITION)
        );
        assert!(
            !cfg.performance_flags
                .contains(PerformanceFlags::DISABLE_WALLPAPER)
        );
        assert_eq!(cfg.compression_type, None); // LAN + EGFX skips legacy bulk compression
        // Verify Debug output redacts password
        let dbg = format!("{:?}", cfg.credentials);
        assert!(!dbg.contains("s3cr3t"));
    }

    #[test]
    fn fastpath_legacy_disables_egfx_and_remotefx_codecs() {
        let mut profile = RdpProfile::new("legacy.lan", 3389);
        profile.graphics_pipeline = RdpGraphicsPipeline::FastPathLegacy;
        profile.apply_network_preset(RdpNetworkPreset::LowBandwidth);
        let secret = SecretString::new("");
        let cfg = build_connector_config(
            &profile,
            String::new(),
            None,
            &secret,
            PawshDesktopSize {
                width: 1024,
                height: 768,
                scale_factor_percent: 100,
            },
        );

        assert!(!cfg.support_dyn_vc_gfx_protocol);
        assert!(cfg.bitmap.as_ref().is_some_and(|b| b.codecs.0.is_empty()));
        assert!(cfg.bitmap.as_ref().is_some_and(|b| b.drawing_orders));
        assert_eq!(cfg.compression_type, Some(CompressionType::Rdp61));
        assert!(
            cfg.performance_flags
                .contains(PerformanceFlags::DISABLE_WALLPAPER)
        );
        assert!(
            cfg.performance_flags
                .contains(PerformanceFlags::DISABLE_THEMING)
        );
    }

    #[test]
    fn maps_play_local_audio_and_multi_monitor_layout_onto_connector_config() {
        use crate::multi_monitor::RdpMonitorLayoutMode;
        use ironrdp_pdu::gcc::MonitorFlags;

        let mut profile = RdpProfile::new("multimon.corp.lan", 3389);
        profile.audio_mode = RdpAudioMode::PlayLocal;
        profile.resolution_mode = RdpResolutionMode::Preset {
            preset: RdpResolutionPreset::Fhd1080,
        };
        profile.monitor_layout = RdpMonitorLayoutMode::DualHorizontal;
        profile.dpi_scale_percent = 125;

        let secret = SecretString::new("pass");
        let cfg = build_connector_config(
            &profile,
            "bob".to_string(),
            None,
            &secret,
            PawshDesktopSize {
                width: 1280,
                height: 720,
                scale_factor_percent: 100,
            },
        );

        assert_eq!(cfg.audio_playback_mode(), AudioPlaybackMode::Client);
        assert_eq!(cfg.desktop_size.width, 3840);
        assert_eq!(cfg.desktop_size.height, 1080);
        let ml = cfg
            .monitor_layout
            .as_ref()
            .expect("monitor_layout populated");
        assert_eq!(ml.monitors.len(), 2);
        assert_eq!(ml.monitors[0].flags, MonitorFlags::PRIMARY);
        assert_eq!(ml.monitors[0].right, 1919);
        assert_eq!(ml.monitors[1].left, 1920);
        assert_eq!(ml.monitors[1].right, 3839);
        let ext = cfg
            .monitor_extended_layout
            .as_ref()
            .expect("monitor_extended_layout populated");
        assert_eq!(ext.extended_monitors_info.len(), 2);
        assert_eq!(ext.extended_monitors_info[0].desktop_scale_factor, 125);
    }
}
