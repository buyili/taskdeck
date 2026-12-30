//! 配置持久化：默认 `%APPDATA%\TaskDeck\config.json`。
//! Debug 与 Release 共用同一份：调试时加的工程，正式版打开就能看到。
//! 早期 Debug 构建写的 `config.debug.json` 不再写，只在读不到主配置时兜底读一次。
//!
//! exe 同目录（或其上图两级）放 `.portable` 的绿色版，把配置放在标记所在目录
//! （真·绿色软件）；`target\debug` 与 `target\release` 因此在工程根共用一份。
//! 更新替换文件时 `update.rs` 的脚本会排除这些 `config*.json`，配置不会被覆盖。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::install;
use crate::model::CustomCommand;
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
    /// 「安装」的目标设备序列号（`adb -s <serial>`）。只存序列号：设备拔掉后
    /// 仍留着，下次插上一眼还是它；空值表示不指定，交给 Gradle 装到所有设备。
    #[serde(default)]
    pub install_device: Option<String>,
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
    /// 按工程 id 保存的自定义动作；路径不在当前工程列表时会在下次保存时清理。
    #[serde(default)]
    pub custom_commands: std::collections::HashMap<String, Vec<CustomCommand>>,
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
            custom_commands: std::collections::HashMap::new(),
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

/// 读配置文本：先读共用的 `config.json`，没有就兜底读早期 Debug 那份。
/// 只读不写，第一次保存自然会落到 `config.json`，老数据不会凭空消失。
fn read_saved(folder: &Path) -> Option<String> {
    std::fs::read_to_string(folder.join(version::config_file()))
        .or_else(|_| std::fs::read_to_string(folder.join(version::LEGACY_DEBUG_CONFIG)))
        .ok()
}

pub fn load() -> Saved {
    match read_saved(&dir()) {
        Some(text) => serde_json::from_str(&text).unwrap_or_default(),
        None => Saved::default(),
    }
}

pub fn save(saved: &Saved) -> Result<(), String> {
    let folder = dir();
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("无法创建配置目录 {}：{error}", folder.display()))?;
    let text =
        serde_json::to_string_pretty(saved).map_err(|error| format!("无法序列化配置：{error}"))?;
    let path = folder.join(version::config_file());
    std::fs::write(&path, text).map_err(|error| format!("无法保存配置 {}：{error}", path.display()))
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
            install_device: Some("emulator-5554".to_string()),
        });
        let text = serde_json::to_string(&saved).expect("序列化");
        let back: Saved = serde_json::from_str(&text).expect("反序列化");
        assert!(back.query_flutter_devices);
        assert_eq!(back.projects[0].run_target.as_deref(), Some("windows"));
        assert_eq!(back.projects[0].install_device.as_deref(), Some("emulator-5554"));
    }

    #[test]
    fn run_terminal_switch_defaults_to_on_for_old_configs() {
        // 旧配置里没有这个字段，点「运行」应该照开终端窗口
        let saved: Saved = serde_json::from_str(r#"{"projects":[]}"#).expect("旧配置要能读");
        assert!(saved.run_in_terminal);
        assert!(Saved::default().run_in_terminal);
    }

    #[test]
    fn custom_commands_default_on_old_configs_and_round_trip() {
        let old: Saved = serde_json::from_str(r#"{"projects":[]}"#).expect("旧配置要能读");
        assert!(old.custom_commands.is_empty());

        let mut saved = Saved::default();
        saved.custom_commands.insert(
            "D:\\demo".to_string(),
            vec![CustomCommand {
                id: 7,
                label: "测试".to_string(),
                program: "cargo".to_string(),
                args: vec!["test".to_string()],
            }],
        );
        let text = serde_json::to_string(&saved).expect("序列化");
        let back: Saved = serde_json::from_str(&text).expect("反序列化");
        assert_eq!(back.custom_commands, saved.custom_commands);
    }

    #[test]
    fn old_project_entries_default_to_no_target() {
        // 旧配置里没有 run_target / query_flutter_devices，不能让整份配置读不出来
        let saved: Saved =
            serde_json::from_str(r#"{"projects":[{"path":"D:\\demo","name":"demo"}]}"#)
                .expect("旧配置要能读");
        assert!(saved.projects[0].run_target.is_none());
        // 旧配置里也没有安装设备，按「不指定」读，Gradle 照旧装到所有设备
        assert!(saved.projects[0].install_device.is_none());
        assert!(!saved.query_flutter_devices);
    }

    #[test]
    fn legacy_debug_config_is_read_when_main_config_is_missing() {
        // 共用配置后，早期 Debug 那份不能凭空消失：读不到 config.json 就兜底读它
        let folder = temp_dir("store-legacy");
        std::fs::write(
            folder.join(version::LEGACY_DEBUG_CONFIG),
            r#"{"projects":[{"path":"D:\\old","name":"old"}]}"#,
        )
        .expect("写旧配置");
        let text = read_saved(&folder).expect("兜底要能读到");
        let saved: Saved = serde_json::from_str(&text).expect("旧配置要能解析");
        assert_eq!(saved.projects[0].path, r"D:\old");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn main_config_wins_over_legacy_one() {
        let folder = temp_dir("store-both");
        std::fs::write(
            folder.join(version::LEGACY_DEBUG_CONFIG),
            r#"{"projects":[{"path":"D:\\old","name":"old"}]}"#,
        )
        .expect("写旧配置");
        std::fs::write(
            folder.join(version::config_file()),
            r#"{"projects":[{"path":"D:\\new","name":"new"}]}"#,
        )
        .expect("写主配置");
        let text = read_saved(&folder).expect("要能读到主配置");
        let saved: Saved = serde_json::from_str(&text).expect("主配置要能解析");
        assert_eq!(saved.projects[0].path, r"D:\new");
        let _ = std::fs::remove_dir_all(&folder);
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("taskdeck-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }
}
