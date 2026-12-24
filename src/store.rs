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
    /// 这个工程「运行」时用的目标 id（`flutter run -d <id>`）。只存 id，
    /// 名字和类别按当前平台目录重新解析，平台没了就作废。
    #[serde(default)]
    pub run_target: Option<String>,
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
    /// 同时跑几个任务（设置页可调 1–4）。缺字段的旧配置按 2 读。
    #[serde(default = "default_parallel")]
    pub max_parallel: u32,
    /// 选中 Flutter 工程时自动查一次 `flutter devices`。默认关：
    /// 查询要起一个 Flutter 进程，不该在用户没要求时反复跑。
    #[serde(default)]
    pub query_flutter_devices: bool,
    /// 「运行」类动作是否放独立终端窗口里跑（能按 r 热重载、q 退出）。默认开：
    /// 缺字段的旧配置按开读，这才是人们点「运行」期待的样子。
    #[serde(default = "default_run_in_terminal")]
    pub run_in_terminal: bool,
}

fn version() -> u32 {
    1
}

fn default_parallel() -> u32 {
    2
}

fn default_left() -> f32 {
    240.0
}

fn default_console() -> f32 {
    260.0
}

fn default_run_in_terminal() -> bool {
    true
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
            max_parallel: default_parallel(),
            query_flutter_devices: false,
            run_in_terminal: default_run_in_terminal(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_without_the_parallel_field_reads_as_two() {
        // 旧配置没有 max_parallel，不能让整个配置解析失败退回默认值
        let saved: Saved = serde_json::from_str(r#"{"projects":[]}"#).expect("旧配置要能读");
        assert_eq!(saved.max_parallel, 2);
    }

    #[test]
    fn parallel_limit_round_trips() {
        let mut saved = Saved::default();
        saved.max_parallel = 3;
        let text = serde_json::to_string(&saved).expect("序列化");
        let back: Saved = serde_json::from_str(&text).expect("反序列化");
        assert_eq!(back.max_parallel, 3);
    }

    #[test]
    fn run_target_and_device_query_round_trip() {
        let mut saved = Saved::default();
        saved.query_flutter_devices = true;
        saved.projects.push(SavedProject {
            path: "D:\\demo".to_string(),
            name: "demo".to_string(),
            module: None,
            pin_root: None,
            run_target: Some("windows".to_string()),
        });
        let text = serde_json::to_string(&saved).expect("序列化");
        let back: Saved = serde_json::from_str(&text).expect("反序列化");
        assert!(back.query_flutter_devices);
        assert_eq!(back.projects[0].run_target.as_deref(), Some("windows"));
    }

    #[test]
    fn run_terminal_switch_defaults_to_on_for_old_configs() {
        // 旧配置里没有这个字段，点「运行」应该照开终端窗口
        let saved: Saved = serde_json::from_str(r#"{"projects":[]}"#).expect("旧配置要能读");
        assert!(saved.run_in_terminal);
        assert!(Saved::default().run_in_terminal);
    }

    #[test]
    fn old_project_entries_default_to_no_target() {
        // 旧配置里没有 run_target / query_flutter_devices，不能让整份配置读不出来
        let saved: Saved = serde_json::from_str(
            r#"{"projects":[{"path":"D:\\demo","name":"demo"}]}"#,
        )
        .expect("旧配置要能读");
        assert!(saved.projects[0].run_target.is_none());
        assert!(!saved.query_flutter_devices);
    }
}
