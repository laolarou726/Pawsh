//! Embedded static asset source (`PawshAssets`) implementing [`gpui_kit::AssetSource`]
//! with support for dynamic plugin-contributed SVG icons and fallback to
//! [`gpui_kit::assets::Assets`] for bundled `gpui-component` icons.

use crate::icons::IconName;
use gpui_kit::{AssetSource, Result, SharedString};
use parking_lot::RwLock;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Embedded asset provider registered on `gpui_kit::application().with_assets(...)`.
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
        match gpui_kit::assets::Assets.load(path) {
            Ok(Some(bytes)) => Ok(Some(bytes)),
            Ok(None) | Err(_) => Ok(None),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_start_matches('/');
        let mut seen: HashSet<SharedString> = HashSet::new();
        let mut items: Vec<SharedString> = Vec::new();

        for icon in IconName::ALL {
            let asset = icon.asset_path();
            if prefix.is_empty() || asset.starts_with(prefix) {
                let s = SharedString::from(asset);
                if seen.insert(s.clone()) {
                    items.push(s);
                }
            }
        }

        for key in self.plugin_svgs.read().keys() {
            if prefix.is_empty() || key.starts_with(prefix) {
                let s = SharedString::from(key.clone());
                if seen.insert(s.clone()) {
                    items.push(s);
                }
            }
        }

        if let Ok(kit_items) = gpui_kit::assets::Assets.list(path) {
            for s in kit_items {
                if seen.insert(s.clone()) {
                    items.push(s);
                }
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
        const DEMO_SVG: &[u8] = b"<svg viewBox=\"0 0 24 24\"></svg>";
        let assets = PawshAssets::new();
        let listed = assets.list("icons/").unwrap();
        assert!(
            listed.len() >= IconName::ALL.len(),
            "expected at least {} icons, got {}",
            IconName::ALL.len(),
            listed.len()
        );

        for icon in IconName::ALL {
            let path = icon.asset_path();
            assert!(
                listed.iter().any(|item| item.as_ref() == path),
                "listed icons missing {path}"
            );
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

        // Bundled gpui-kit icon fallback must also resolve cleanly.
        assert!(assets.load("icons/check.svg").unwrap().is_some());
        assert!(assets.load("icons/close.svg").unwrap().is_some());

        assets.register_svg("icons/plugin-demo.svg", DEMO_SVG);
        assert_eq!(
            assets.load("icons/plugin-demo.svg").unwrap().as_deref(),
            Some(DEMO_SVG)
        );
        assert!(assets.load("icons/does-not-exist.svg").unwrap().is_none());
    }
}
