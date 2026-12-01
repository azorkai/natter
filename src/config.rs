//! Non-secret settings, stored as JSON in the platform config directory
//! (`%APPDATA%\natter`, `~/Library/Application Support/natter`, `~/.config/natter`).
//! Tokens are never written here; see [`crate::secrets`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WorkspaceEntry {
    pub team_id: String,
    pub team_name: String,
    pub user_id: String,
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub workspaces: Vec<WorkspaceEntry>,
    pub active: Option<String>,
    pub theme: ThemePref,
    pub notifications: bool,
    /// team id → starred conversation ids (natter-local; Slack's stars API is deprecated).
    pub starred: BTreeMap<String, BTreeSet<String>>,
    /// Remembered OAuth client id for "Sign in with Slack".
    pub client_id: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            workspaces: Vec::new(),
            active: None,
            theme: ThemePref::System,
            notifications: true,
            starred: BTreeMap::new(),
            client_id: None,
        }
    }
}

pub fn dirs() -> Option<directories::ProjectDirs> {
    directories::ProjectDirs::from("dev", "azorkai", "natter")
}

pub fn config_path() -> Option<PathBuf> {
    dirs().map(|d| d.config_dir().join("config.json"))
}

/// Cache of users and channels per workspace (names and avatars only).
pub fn cache_dir() -> Option<PathBuf> {
    dirs().map(|d| d.cache_dir().to_path_buf())
}

impl Config {
    pub fn load_from(path: &Path) -> Config {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                log::warn!("config unreadable ({e}); starting fresh");
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        // Write then rename, so a crash never leaves half a file.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, path).map_err(|e| e.to_string())
    }

    pub fn upsert_workspace(&mut self, entry: WorkspaceEntry) {
        match self
            .workspaces
            .iter_mut()
            .find(|w| w.team_id == entry.team_id)
        {
            Some(w) => *w = entry,
            None => self.workspaces.push(entry),
        }
    }

    pub fn remove_workspace(&mut self, team_id: &str) {
        self.workspaces.retain(|w| w.team_id != team_id);
        self.starred.remove(team_id);
        if self.active.as_deref() == Some(team_id) {
            self.active = self.workspaces.first().map(|w| w.team_id.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_no_secrets() {
        let dir = std::env::temp_dir().join(format!("natter-config-test-{}", std::process::id()));
        let path = dir.join("config.json");
        let mut c = Config::default();
        c.upsert_workspace(WorkspaceEntry {
            team_id: "T1".into(),
            team_name: "Acme".into(),
            user_id: "U1".into(),
            ..Default::default()
        });
        c.starred
            .entry("T1".into())
            .or_default()
            .insert("C1".into());
        c.save_to(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("xox"), "no tokens in the config file");
        assert_eq!(Config::load_from(&path), c);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn broken_file_starts_fresh() {
        let dir = std::env::temp_dir().join(format!("natter-config-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, "{not json").unwrap();
        assert_eq!(Config::load_from(&path), Config::default());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn removing_the_active_workspace_picks_another() {
        let mut c = Config::default();
        for id in ["T1", "T2"] {
            c.upsert_workspace(WorkspaceEntry {
                team_id: id.into(),
                ..Default::default()
            });
        }
        c.active = Some("T1".into());
        c.remove_workspace("T1");
        assert_eq!(c.active.as_deref(), Some("T2"));
        assert_eq!(c.workspaces.len(), 1);
    }
}
