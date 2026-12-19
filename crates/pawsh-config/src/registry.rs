use crate::model::Theme;
use std::collections::BTreeMap;

/// Registry managing built-in curated themes and user-customized themes.
///
/// Phase 2 (`config-theme`) expands [`ThemeRegistry::with_builtins`] with all 8
/// exact themes from `docs/design-spec.md`, plus TOML/JSON import/export helpers.
#[derive(Clone, Debug)]
pub struct ThemeRegistry {
    themes: BTreeMap<String, Theme>,
}

impl Default for ThemeRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl ThemeRegistry {
    /// Constructs a registry populated with all built-in Pawsh themes.
    pub fn with_builtins() -> Self {
        let mut themes = BTreeMap::new();
        let default_theme = Theme::pawsh_obsidian();
        themes.insert(default_theme.id.clone(), default_theme);
        Self { themes }
    }

    pub fn get(&self, id: &str) -> Option<&Theme> {
        self.themes.get(id)
    }

    pub fn get_or_default(&self, id: &str) -> Theme {
        self.themes
            .get(id)
            .cloned()
            .unwrap_or_else(Theme::pawsh_obsidian)
    }

    pub fn list(&self) -> Vec<&Theme> {
        self.themes.values().collect()
    }

    pub fn upsert(&mut self, theme: Theme) {
        self.themes.insert(theme.id.clone(), theme);
    }

    /// Removes a user-defined theme. Built-in themes cannot be deleted.
    pub fn remove_custom(&mut self, id: &str) -> bool {
        match self.themes.get(id) {
            Some(t) if !t.builtin => self.themes.remove(id).is_some(),
            _ => false,
        }
    }

    /// Creates a mutable custom copy of an existing theme with a new id and display name.
    pub fn duplicate(&mut self, source_id: &str, new_id: String, new_name: String) -> Option<Theme> {
        let mut copy = self.themes.get(source_id)?.clone();
        copy.id = new_id;
        copy.name = new_name;
        copy.builtin = false;
        self.themes.insert(copy.id.clone(), copy.clone());
        Some(copy)
    }
}
