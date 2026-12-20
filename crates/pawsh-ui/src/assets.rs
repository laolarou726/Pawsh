//! Embedded static asset source (`PawshAssets`) implementing [`gpui::AssetSource`]
//! with support for dynamic plugin-contributed SVG icons.

use crate::icons::IconName;
use gpui::{AssetSource, Result, SharedString};
use parking_lot::RwLock;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

/// Embedded asset provider registered on `gpui_platform::application().with_assets(...)`.
#[derive(Clone, Debug, Default)]
pub struct PawshAssets {
    plugin_svgs: Arc<RwLock<HashMap<String, &'static [u8]>>>,
}

impl PawshAssets {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a static SVG byte slice contributed by a plugin during `init()`.
    pub fn register_svg(&self, path: &str, bytes: &'static [u8]) {
        let normalized = path.trim_start_matches('/').to_string();
        self.plugin_svgs.write().insert(normalized, bytes);
    }

    /// Bulk-registers plugin SVG assets collected by `PluginHost::svg_assets()`.
    pub fn register_plugin_assets(&self, assets: &[(&'static str, &'static [u8])]) {
        if assets.is_empty() {
            return;
        }
        let mut map = self.plugin_svgs.write();
        for &(path, bytes) in assets {
            map.insert(path.trim_start_matches('/').to_string(), bytes);
        }
    }
}

impl AssetSource for PawshAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = IconName::from_asset_path(path) {
            return Ok(Some(Cow::Borrowed(icon.svg_bytes())));
        }
        let normalized = path.trim_start_matches('/');
        if let Some(&bytes) = self.plugin_svgs.read().get(normalized) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_start_matches('/');
        let mut items: Vec<SharedString> = IconName::ALL
            .iter()
            .map(|icon| icon.asset_path())
            .filter(|asset| prefix.is_empty() || asset.starts_with(prefix))
            .map(SharedString::from)
            .collect();

        for key in self.plugin_svgs.read().keys() {
            if prefix.is_empty() || key.starts_with(prefix) {
                items.push(SharedString::from(key.clone()));
            }
        }
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pawsh_assets_loads_all_core_icons_and_dynamic_plugin_svgs() {
        let assets = PawshAssets::new();
        let listed = assets.list("icons/").unwrap();
        assert_eq!(listed.len(), IconName::ALL.len());

        for icon in IconName::ALL {
            let path = icon.asset_path();
            let loaded = assets
                .load(path)
                .unwrap()
                .unwrap_or_else(|| panic!("missing embedded SVG for {path}"));
            let xml = std::str::from_utf8(&loaded).expect("icon SVG must be valid UTF-8");
            assert!(xml.starts_with("<svg "), "{path} missing <svg root");
            assert!(
                xml.contains("viewBox=\"0 0 24 24\""),
                "{path} missing 24x24 viewBox"
            );
            assert!(xml.ends_with("</svg>"), "{path} missing </svg> close tag");
        }

        const DEMO_SVG: &[u8] = b"<svg viewBox=\"0 0 24 24\"></svg>";
        assets.register_svg("icons/plugin-demo.svg", DEMO_SVG);
        assert_eq!(
            assets.load("icons/plugin-demo.svg").unwrap().as_deref(),
            Some(DEMO_SVG)
        );
        assert!(assets.load("icons/does-not-exist.svg").unwrap().is_none());
    }
}
