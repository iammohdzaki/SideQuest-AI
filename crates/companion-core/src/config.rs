use std::fs;
use std::path::PathBuf;

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const DEFAULT_GEMINI_MODEL: &str = "gemini-3.5-flash-lite";
pub const AVAILABLE_GEMINI_MODELS: &[&str] = &[
    "gemini-3.5-flash-lite",
    "gemini-3.5-flash",
    "gemini-3.1-pro",
];

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("Could not determine config directory")]
    NoConfigDir,
    #[error("Failed to read/write config file: {0}")]
    Io(#[from] std::io::Error),
    #[error("Failed to serialize/parse config TOML: {0}")]
    Toml(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseStyle {
    ConciseHud,
    DetailedGuide,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub model: String,
    pub hints_first: bool,
    pub wiki_grounding: bool,
    pub web_search_grounding: bool,
    pub no_activate_overlay: bool,
    pub custom_wiki_url: String,
    pub response_style: ResponseStyle,
    pub overlay_opacity: f32,
    pub max_capture_edge: u32,
    pub toggle_hotkey: String,
    pub capture_hotkey: String,
    pub window_pos: Option<[f32; 2]>,
    pub window_size: [f32; 2],
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            model: DEFAULT_GEMINI_MODEL.to_string(),
            hints_first: true,
            wiki_grounding: true,
            web_search_grounding: false,
            no_activate_overlay: false,
            custom_wiki_url: String::new(),
            response_style: ResponseStyle::ConciseHud,
            overlay_opacity: 0.90,
            max_capture_edge: 1280,
            toggle_hotkey: "Alt+G".to_string(),
            capture_hotkey: "Alt+Shift+Q".to_string(),
            window_pos: None,
            window_size: [470.0, 520.0],
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Result<PathBuf, ConfigError> {
        let dirs =
            ProjectDirs::from("io", "SideQuest", "SideQuest").ok_or(ConfigError::NoConfigDir)?;
        Ok(dirs.config_dir().join("settings.toml"))
    }

    pub fn load_or_default() -> Self {
        Self::try_load().unwrap_or_default()
    }

    pub fn try_load() -> Result<Self, ConfigError> {
        let path = Self::config_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        toml::from_str(&raw).map_err(|e| ConfigError::Toml(e.to_string()))
    }

    pub fn save(&self) -> Result<(), ConfigError> {
        let path = Self::config_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let serialized =
            toml::to_string_pretty(self).map_err(|e| ConfigError::Toml(e.to_string()))?;
        fs::write(path, serialized)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_toml() {
        let cfg = AppConfig {
            model: "gemini-2.5-pro".into(),
            hints_first: false,
            overlay_opacity: 0.85,
            ..Default::default()
        };
        let s = toml::to_string_pretty(&cfg).unwrap();
        let parsed: AppConfig = toml::from_str(&s).unwrap();
        assert_eq!(parsed.model, "gemini-2.5-pro");
        assert!(!parsed.hints_first);
        assert!((parsed.overlay_opacity - 0.85).abs() < f32::EPSILON);
    }
}
