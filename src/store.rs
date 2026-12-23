//! 配置持久化：`%APPDATA%\TaskDeck\config.json`。
//! Debug 构建写 `config.debug.json`，调试期间的工程列表不会污染正式版配置。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::version;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedProject {
    pub path: String,
    pub name: String,
    #[serde(default)]
    pub module: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Saved {
    #[serde(default = "version")]
    pub version: u32,
    #[serde(default)]
    pub projects: Vec<SavedProject>,
    #[serde(default = "default_left")]
    pub left_width: f32,
    #[serde(default = "default_console")]
    pub console_height: f32,
    #[serde(default)]
    pub selected: Option<String>,
    /// None 跟随系统，Some(true) 深色。
    #[serde(default)]
    pub dark: Option<bool>,
}

fn version() -> u32 {
    1
}

fn default_left() -> f32 {
    240.0
}

fn default_console() -> f32 {
    260.0
}

impl Default for Saved {
    fn default() -> Self {
        Saved {
            version: version(),
            projects: Vec::new(),
            left_width: default_left(),
            console_height: default_console(),
            selected: None,
            dark: None,
        }
    }
}

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("TaskDeck")
}

pub fn load() -> Saved {
    let path = dir().join(version::config_file());
    let Ok(text) = std::fs::read_to_string(path) else {
        return Saved::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save(saved: &Saved) {
    let folder = dir();
    let _ = std::fs::create_dir_all(&folder);
    if let Ok(text) = serde_json::to_string_pretty(saved) {
        let _ = std::fs::write(folder.join(version::config_file()), text);
    }
}
