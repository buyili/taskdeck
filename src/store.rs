//! 配置持久化：默认 `%APPDATA%\TaskDeck\config.json`。
//! Debug 构建写 `config.debug.json`，调试期间的工程列表不会污染正式版配置。
//!
//! exe 同目录放了 `.portable` 的绿色版，把配置放在 exe 旁边（真·绿色软件）；
//! 更新替换文件时 `update.rs` 的脚本会排除这些 `config*.json`，配置不会被覆盖。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::install;
use crate::version;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedProject {
    pub path: String,
    pub name: String,
    #[serde(default)]
    pub module: Option<String>,
    /// 固定下来的构建根（绝对路径）。目录自己不像工程、识别时下探到了某个子目录，
    /// 就把那个子目录记下来：以后候选变多也不会被改判成容器，按钮不会凭空消失。
    #[serde(default)]
    pub pin_root: Option<String>,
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
    /// 手动指定的 `dotnet.exe` 路径。None 表示按 PATH 查找。
    #[serde(default)]
    pub dotnet_path: Option<String>,
    /// 常用工作区：目录选择器顶部那些一键跳转的目录，最近的排前面。
    #[serde(default)]
    pub recent_dirs: Vec<String>,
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
            dotnet_path: None,
            recent_dirs: Vec::new(),
        }
    }
}

pub fn dir() -> PathBuf {
    // 显式绿色版：配置跟着 exe 走
    if let Some(portable) = install::config_beside_exe() {
        return portable;
    }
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
