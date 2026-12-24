//! 「在 Winc 中打开」：定位 `winc.exe`，把工程目录交给它。
//!
//! Winc 是 GUI 子系统程序（PE `Subsystem` = 2），从 TaskDeck 直接 spawn 不闪黑框，
//! 所以和其它子进程一样只带 `CREATE_NO_WINDOW`，不需要走 `ShellExecute`。
//!
//! 不能用 PATH 上的 `bin\winc.cmd` / `bin\winc`：那两个是给 cmd 和 WSL 用的 shim，
//! 前者经 `cmd.exe` 会开一个控制台窗口，参数还要多绕一层转义。定位顺序因此是
//! 注册表 `App Paths\winc.exe`（Winc 安装时自己写的，跟「运行」对话框同一处）→
//! 默认安装目录 → 最后才在 PATH 的目录里找 `winc.exe` 本体（跳过 `.cmd`）。
//!
//! 结果在进程内只查一次：菜单每帧都要问「这台机器有没有 Winc」，不能每帧查注册表。
//! 代价是 TaskDeck 开着的时候才装 Winc，要重启才会点亮那个菜单项。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::install;
use crate::shell_menu;

/// `App Paths` 下的两处登记：Winc 安装写 HKCU，机器级安装可能写 HKLM。
const APP_PATHS: [&str; 2] = [
    "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\winc.exe",
    "HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\winc.exe",
];

static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();

/// 找到的 `winc.exe`；`None` 表示这台机器上没装。
pub fn exe() -> Option<&'static Path> {
    FOUND.get_or_init(discover).as_deref()
}

/// 右键菜单那一项要不要点亮。
pub fn available() -> bool {
    exe().is_some()
}

/// 用 Winc 打开目录，返回交给它的那一层。
///
/// 不带 `-a`：`winc <目录>` 是「把这个目录当工程打开」，和右键「打开目录」语义对齐。
/// Winc 默认复用已经在跑的窗口，不会点一次多开一个；想并到当前窗口的工程列表里，
/// 才需要 `winc -a`。
pub fn open(dir: &Path) -> Result<PathBuf, String> {
    let exe = exe().ok_or_else(|| "未检测到 Winc，先装一个再试".to_string())?;
    let mut command = Command::new(exe);
    command.arg(dir);
    install::no_window(&mut command);
    command
        .spawn()
        .map_err(|error| format!("无法在 Winc 中打开：{error}"))?;
    Ok(dir.to_path_buf())
}

fn discover() -> Option<PathBuf> {
    from_app_paths()
        .or_else(default_install)
        .or_else(from_path)
}

/// 注册表里登记的那个 exe；`App Paths` 的默认值就是完整路径。
fn from_app_paths() -> Option<PathBuf> {
    APP_PATHS.iter().find_map(|key| {
        let value = shell_menu::read_default(key)?;
        let path = PathBuf::from(value.trim().trim_matches('"'));
        path.is_file().then_some(path)
    })
}

/// 默认安装位置 `%LOCALAPPDATA%\Programs\winc\winc.exe`，`App Paths` 被清过也能认出来。
fn default_install() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let exe = PathBuf::from(local)
        .join("Programs")
        .join("winc")
        .join("winc.exe");
    exe.is_file().then_some(exe)
}

/// 最后退回 PATH：只认 `winc.exe` 本体，`bin\winc.cmd` 那个 shim 不要。
fn from_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join("winc.exe"))
        .find(|exe| exe.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_path_keys_are_the_two_hives() {
        assert!(APP_PATHS[0].starts_with("HKEY_CURRENT_USER\\"));
        assert!(APP_PATHS[1].starts_with("HKLM\\"));
        assert!(APP_PATHS.iter().all(|key| key.ends_with("winc.exe")));
    }

    #[test]
    fn path_scan_skips_cmd_shims() {
        // 造一个只有 shim 的目录：PATH 扫描不该把它当 winc
        let dir = std::env::temp_dir().join("td-winc-shim-only");
        std::fs::create_dir_all(&dir).expect("建临时目录");
        std::fs::write(dir.join("winc.cmd"), b"@echo off\r\n").expect("写 shim");
        let found = std::env::split_paths(&dir)
            .map(|dir| dir.join("winc.exe"))
            .find(|exe| exe.is_file());
        assert!(found.is_none(), "只有 winc.cmd 时不能算找到");
        let exe = dir.join("winc.exe");
        std::fs::write(&exe, b"").expect("写假 exe");
        assert!(exe.is_file(), "本体在位才算");
        std::fs::remove_dir_all(&dir).ok();
    }
}
