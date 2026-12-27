//! English (`en`) and Simplified Chinese (`zh-CN`) translation bundles for `pawsh.telemetry`.

use pawsh_core::TranslationBundle;

pawsh_core::define_catalog! {
    pub catalog TelemetryKey (namespace = "telemetry", catalog = "telemetry") {
        TabTitle => "tab.title",
        HeaderTitle => "header.title",
        SectionDisplay => "section.display",
        SectionMetrics => "section.metrics",
        SectionSampling => "section.sampling",
        SectionLive => "section.live",
        ToggleEnabledTitle => "toggle.enabled.title",
        ToggleCpuTitle => "toggle.cpu.title",
        ToggleMemTitle => "toggle.mem.title",
        ToggleNetTitle => "toggle.net.title",
        ToggleCpuModelTitle => "toggle.cpu_model.title",
        ToggleLoadUptimeTitle => "toggle.load_uptime.title",
        ToggleRemoteTitle => "toggle.remote.title",
        ToggleRemoteDesc => "toggle.remote.desc",
        FieldPosition => "field.position",
        FieldStyle => "field.style",
        FieldInterval => "field.interval",
        PositionTopBar => "position.top_bar",
        PositionBottomBar => "position.bottom_bar",
        PositionStatusBar => "position.status_bar",
        StyleCompact => "style.compact",
        StyleBars => "style.bars",
        StyleDetailed => "style.detailed",
        StyleMinimal => "style.minimal",
        BadgeLocal => "badge.local",
        BadgeSsh => "badge.ssh",
        MetricCpu => "metric.cpu",
        MetricMem => "metric.mem",
        MetricLoad => "metric.load",
        MetricUp => "metric.up",
        MetricCores => "metric.cores" (fn metric_cores(count)),
        StatusCollecting => "status.collecting",
        StatusUnsupported => "status.unsupported",
        StatusUnavailable => "status.unavailable",
        CmdToggle => "cmd.toggle",
        CmdToggleDesc => "cmd.toggle_desc",
        CmdCycleStyle => "cmd.cycle_style",
        CmdCycleStyleDesc => "cmd.cycle_style_desc",
        CmdCyclePosition => "cmd.cycle_position",
        CmdCyclePositionDesc => "cmd.cycle_position_desc",
        CmdOpenSettings => "cmd.open_settings",
        CmdOpenSettingsDesc => "cmd.open_settings_desc",
    }
}

pawsh_core::define_catalog! {
    pub catalog TelemetryCmdKey (namespace = "cmd", catalog = "cmd") {
        ToggleTitle => "telemetry.toggle.title",
        ToggleDesc => "telemetry.toggle.desc",
        CycleStyleTitle => "telemetry.cycle_style.title",
        CycleStyleDesc => "telemetry.cycle_style.desc",
        CyclePositionTitle => "telemetry.cycle_position.title",
        CyclePositionDesc => "telemetry.cycle_position.desc",
        OpenSettingsTitle => "telemetry.open_settings.title",
        OpenSettingsDesc => "telemetry.open_settings.desc",
    }
}

pub const TELEMETRY_BUNDLE_EN: TranslationBundle = TelemetryKey::BUNDLE_EN;
pub const TELEMETRY_BUNDLE_ZH_CN: TranslationBundle = TelemetryKey::BUNDLE_ZH_CN;
pub const TELEMETRY_CMD_BUNDLE_EN: TranslationBundle = TelemetryCmdKey::BUNDLE_EN;
pub const TELEMETRY_CMD_BUNDLE_ZH_CN: TranslationBundle = TelemetryCmdKey::BUNDLE_ZH_CN;

pub const TELEMETRY_BUNDLES: &[TranslationBundle] =
    pawsh_core::concat_bundles!(TelemetryKey::BUNDLES, TelemetryCmdKey::BUNDLES);

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{I18nRegistry, Locale};

    #[test]
    fn telemetry_catalogs_are_valid() {
        pawsh_core::assert_catalog_valid!(TelemetryKey);
        pawsh_core::assert_catalog_valid!(TelemetryCmdKey);
    }

    #[test]
    fn metric_cores_formats_in_both_locales() {
        let reg = I18nRegistry::new();
        reg.register_bundles(
            &pawsh_core::PluginId::from(crate::PLUGIN_ID),
            TELEMETRY_BUNDLES,
        );
        assert_eq!(
            reg.snapshot().fmt(TelemetryKey::metric_cores(16usize)),
            "16C"
        );
        reg.set_locale(Locale::ZhCn);
        assert_eq!(
            reg.snapshot().fmt(TelemetryKey::metric_cores(16usize)),
            "16核"
        );
    }
}
