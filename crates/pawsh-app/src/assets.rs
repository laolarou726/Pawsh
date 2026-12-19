//! Embedded static asset source (`PawshAssets`) implementing [`gpui::AssetSource`]
//! so all vector SVG icons load instantaneously from memory with zero disk dependencies.

use crate::icons::IconName;
use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

/// Embedded asset provider registered on `gpui_platform::application().with_assets(PawshAssets)`.
#[derive(Clone, Copy, Debug, Default)]
pub struct PawshAssets;

impl AssetSource for PawshAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = IconName::from_asset_path(path) {
            return Ok(Some(Cow::Borrowed(icon.svg_bytes())));
        }
        Ok(None)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let prefix = path.trim_start_matches('/');
        let items = IconName::ALL
            .iter()
            .map(|icon| icon.asset_path())
            .filter(|asset| prefix.is_empty() || asset.starts_with(prefix))
            .map(SharedString::from)
            .collect();
        Ok(items)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pawsh_assets_loads_and_lists_every_embedded_icon() {
        let assets = PawshAssets;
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
            assert!(xml.contains("viewBox=\"0 0 24 24\""), "{path} missing 24x24 viewBox");
            assert!(xml.ends_with("</svg>"), "{path} missing </svg> close tag");
        }

        assert!(assets.load("icons/does-not-exist.svg").unwrap().is_none());
    }
}
