//! 判断当前跑的是安装版还是绿色（便携）版，以及便携版的配置落在哪。
//!
//! 判据只有一个可靠的来源：NSIS 安装包会把安装目录写进
//! `HKLM\Software\TaskDeck` 的 `InstallDir`（见 `packaging/windows/installer.nsi`）。
//! 当前 exe 所在目录等于它 → 安装版；否则是解压即用的绿色版。
//!
//! exe 同目录放一个空的 `.portable` 标记文件，等于显式声明「我是绿色版」：
//! 既跳过注册表查询，也让配置改放 exe 同目录（真·绿色软件，U 盘可用）。
//!
//! 分支式的“安装版 / 便携版”行为都集中在这里，更新流程据此选 setup.exe 还是 zip。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// 便携标记文件：exe 同目录放一个空文件即可。
pub const MARKER: &str = ".portable";

/// 覆盖替换时不能碰的配置文件名，替换脚本会照这个名单排除。
pub const CONFIG_FILES: [&str; 2] = ["config.json", "config.debug.json"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 由 NSIS 安装包安装，注册表里能查到 InstallDir。
    Installed,
    /// 解压即用的绿色版。
    Portable,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Installed => "安装版",
            Mode::Portable => "便携版",
        }
    }
}

/// 当前 exe 所在目录。
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
}

/// 是否有 `.portable` 标记（exe 同目录或其上图两级都算，见 `config_beside_exe`）。
pub fn has_marker() -> bool {
    exe_dir()
        .map(|dir| marker_dir_upwards(&dir, PORTABLE_SEARCH_UP).is_some())
        .unwrap_or(false)
}

/// 读注册表里的安装目录。`reg.exe` 输出形如：
/// `    InstallDir    REG_SZ    C:\Program Files\TaskDeck`
pub fn registry_install_dir() -> Option<PathBuf> {
    let mut command = Command::new("reg");
    command
        .args(["query", r"HKLM\Software\TaskDeck", "/v", "InstallDir"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    no_window(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        if let Some((_, value)) = line.split_once("REG_SZ") {
            let value = value.trim();
            if !value.is_empty() {
                return Some(PathBuf::from(value));
            }
        }
    }
    None
}

/// 当前运行形态。
pub fn mode() -> Mode {
    classify(
        has_marker(),
        registry_install_dir().as_deref(),
        exe_dir().as_deref(),
    )
}

/// 抽出来单测：只看「有没有标记」「注册表值」「当前目录」三个输入。
fn classify(marker: bool, installed: Option<&Path>, current: Option<&Path>) -> Mode {
    if marker {
        return Mode::Portable;
    }
    match (installed, current) {
        (Some(installed), Some(current)) if same_path(installed, current) => Mode::Installed,
        _ => Mode::Portable,
    }
}

/// 路径比较：统一分隔符、去掉结尾反斜杠、忽略大小写。
fn same_path(left: &Path, right: &Path) -> bool {
    fn norm(path: &Path) -> String {
        path.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    }
    norm(left) == norm(right)
}

/// 从 `exe` 目录往上找 `.portable`，最多看 `levels` 层上级（含 exe 目录本身），
/// 返回标记所在目录。
fn marker_dir_upwards(exe: &Path, levels: usize) -> Option<PathBuf> {
    let mut current = Some(exe);
    for _ in 0..=levels {
        let dir = current?;
        if dir.join(MARKER).is_file() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

/// 配置该放在哪：exe 同目录或上面两级目录里有 `.portable`，就放到标记所在目录。
///
/// 往上找是为了 Debug 与 Release 共用同一份配置：`target\debug\taskdeck.exe`
/// 与 `target\release\taskdeck.exe` 都是工程根的下两级，在工程根放一个
/// `.portable`，两个构建就都写工程根下的 `config.json`。
pub fn config_beside_exe() -> Option<PathBuf> {
    exe_dir().and_then(|dir| marker_dir_upwards(&dir, PORTABLE_SEARCH_UP))
}

/// 向上找标记的层数：exe 目录 → 父目录 → 祖父目录。
const PORTABLE_SEARCH_UP: usize = 2;

/// 目标目录能不能被写：绿色版可能被放在 Program Files 之类无权限的位置。
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(".taskdeck-write-probe");
    match std::fs::write(&probe, b"1") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// 子进程不弹黑框。
pub fn no_window(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_forces_portable() {
        let installed = PathBuf::from(r"C:\Program Files\TaskDeck");
        assert_eq!(
            classify(true, Some(&installed), Some(&installed)),
            Mode::Portable
        );
    }

    #[test]
    fn same_dir_is_installed() {
        let installed = PathBuf::from(r"C:\Program Files\TaskDeck");
        let current = PathBuf::from(r"c:\program files\taskdeck\");
        assert_eq!(
            classify(false, Some(&installed), Some(&current)),
            Mode::Installed
        );
    }

    #[test]
    fn other_dir_is_portable() {
        let installed = PathBuf::from(r"C:\Program Files\TaskDeck");
        let current = PathBuf::from(r"D:\Tools\TaskDeck-0.3.0");
        assert_eq!(
            classify(false, Some(&installed), Some(&current)),
            Mode::Portable
        );
    }

    #[test]
    fn no_registry_is_portable() {
        let current = PathBuf::from(r"D:\Tools\TaskDeck");
        assert_eq!(classify(false, None, Some(&current)), Mode::Portable);
    }

    #[test]
    fn marker_in_parent_dir_is_found() {
        // target\debug 与 target\release 都是工程根的下两级：标记放工程根即可共用配置
        let root = temp_dir("marker-parent");
        let exe = root.join("target").join("debug");
        std::fs::create_dir_all(&exe).expect("建目录");
        std::fs::write(root.join(MARKER), b"").expect("写标记");
        assert_eq!(marker_dir_upwards(&exe, PORTABLE_SEARCH_UP), Some(root.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn marker_too_far_up_is_ignored() {
        // 再往上（第三级上级）就不算，避免误认别人目录里的标记
        let root = temp_dir("marker-far");
        let exe = root.join("a").join("b").join("c").join("d");
        std::fs::create_dir_all(&exe).expect("建目录");
        std::fs::write(root.join(MARKER), b"").expect("写标记");
        assert_eq!(marker_dir_upwards(&exe, PORTABLE_SEARCH_UP), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("taskdeck-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("建临时目录");
        dir
    }
}
