use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Persisted enable/disable states and namespaced plugin settings tables in `config.toml`.
///
/// Core treats every plugin's settings entry as an opaque `toml::Value`; each plugin owns
/// serialization and validation of its own schema under `[plugins.settings."<plugin-id>"]`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct PluginsConfig {
    /// Per-plugin enable/disable overrides keyed by `PluginId` string (e.g. `"pawsh.ssh"`).
    /// Absence of an entry defers to the plugin manifest's `enabled_by_default`.
    #[serde(default)]
    pub enabled: BTreeMap<String, bool>,
    /// Per-plugin namespaced configuration tables keyed by `PluginId` string.
    #[serde(default)]
    #[schemars(with = "crate::schema::PluginSettingsMapSchema")]
    pub settings: BTreeMap<String, toml::Value>,
}

impl PluginsConfig {
    /// Returns whether `plugin_id` is enabled, falling back to `default_enabled` if unset.
    #[inline]
    pub fn is_enabled(&self, plugin_id: &str, default_enabled: bool) -> bool {
        self.enabled
            .get(plugin_id)
            .copied()
            .unwrap_or(default_enabled)
    }

    /// Sets the persisted enabled state for `plugin_id`.
    pub fn set_enabled(&mut self, plugin_id: impl Into<String>, enabled: bool) {
        self.enabled.insert(plugin_id.into(), enabled);
    }

    /// Returns the raw `toml::Value` settings table for `plugin_id`, if present.
    pub fn raw_settings(&self, plugin_id: &str) -> Option<&toml::Value> {
        self.settings.get(plugin_id)
    }

    /// Deserializes typed plugin settings `T` from `[plugins.settings.<plugin_id>]`,
    /// returning `T::default()` if absent or unparseable.
    pub fn get_typed<T>(&self, plugin_id: &str) -> T
    where
        T: Default + for<'de> Deserialize<'de>,
    {
        self.settings
            .get(plugin_id)
            .and_then(|val| val.clone().try_into::<T>().ok())
            .unwrap_or_default()
    }

    /// Serializes typed plugin settings `T` into `[plugins.settings.<plugin_id>]`.
    pub fn set_typed<T: Serialize>(
        &mut self,
        plugin_id: impl Into<String>,
        value: &T,
    ) -> Result<(), toml::ser::Error> {
        let toml_val = toml::Value::try_from(value)?;
        self.settings.insert(plugin_id.into(), toml_val);
        Ok(())
    }

    /// Stores a raw `toml::Value` directly under `[plugins.settings.<plugin_id>]`.
    pub fn set_raw(&mut self, plugin_id: impl Into<String>, value: toml::Value) {
        self.settings.insert(plugin_id.into(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct SamplePluginCfg {
        count: u32,
        label: String,
    }

    #[test]
    fn typed_plugin_settings_roundtrip() {
        let mut plugins = PluginsConfig::default();
        assert!(plugins.is_enabled("pawsh.ssh", true));
        plugins.set_enabled("pawsh.ssh", false);
        assert!(!plugins.is_enabled("pawsh.ssh", true));

        let sample = SamplePluginCfg {
            count: 7,
            label: "hello".to_string(),
        };
        plugins.set_typed("com.example.demo", &sample).unwrap();
        let loaded: SamplePluginCfg = plugins.get_typed("com.example.demo");
        assert_eq!(loaded, sample);
    }
}
