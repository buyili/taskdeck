//! TaskDeck：Android / Flutter / C# / Rust 工程构建操作台。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod detector;
mod env;
mod history;
mod icons;
mod install;
mod instance;
mod launch;
mod model;
mod picker;
mod runner;
mod schedule;
mod settings;
mod shell_menu;
mod store;
mod update;
mod version;
mod winc;

use std::path::{Path, PathBuf};

use cpui::{Appearance, Bitmap, Options};

/// 窗口图标：与 exe 资源用的是同一套产物，见 `scripts/make-icon.ps1`。
/// Debug 用橙色底那张 `icon-debug.png`，任务栏里跟正式版分得开。
#[cfg(debug_assertions)]
const ICON_PNG: &[u8] = include_bytes!("../assets/icon-debug.png");
#[cfg(not(debug_assertions))]
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// 右键菜单给过来的是路径：本身是目录就用它，是文件就从它所在目录往上找最近的可识别
/// 工程根（右键 `src\main.rs` 也能落到 `Cargo.toml` 那一层），都找不到就用父目录。
fn project_dir(path: &Path) -> Option<PathBuf> {
    if path.is_dir() {
        return Some(path.to_path_buf());
    }
    if !path.is_file() {
        return None;
    }
    let mut probe = path.parent();
    // 只往上找四层，避免一路扫到盘根
    for _ in 0..4 {
        let Some(dir) = probe else { break };
        if detector::detect(dir).kind.is_known() {
            return Some(dir.to_path_buf());
        }
        probe = dir.parent();
    }
    path.parent().map(Path::to_path_buf)
}

/// 启动参数里要加进来的目录。
///
/// 资源管理器右键菜单传的是 `--add "<路径>"`，路径可能是个文件；直接把自己的快捷方式
/// 拖到目录上也行，裸路径一并收下。不存在的路径直接忽略。
fn launch_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().to_string();
        if text.eq_ignore_ascii_case("--add") {
            if let Some(path) = args.next() {
                out.push(PathBuf::from(path));
            }
            continue;
        }
        if let Some(rest) = text.strip_prefix("--add=") {
            out.push(PathBuf::from(rest));
            continue;
        }
        if text.starts_with('-') {
            continue;
        }
        out.push(PathBuf::from(arg));
    }
    out.iter().filter_map(|path| project_dir(path)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_directory_resolves_to_itself() {
        let dir = std::env::temp_dir();
        assert_eq!(project_dir(&dir), Some(dir));
    }

    #[test]
    fn a_file_resolves_to_its_project_root() {
        // 用仓库自己当样本：src\main.rs 往上应该找到 D:\...\TaskDeck（有 Cargo.toml）
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let file = manifest.join("src").join("main.rs");
        assert_eq!(project_dir(&file), Some(manifest));
    }

    #[test]
    fn a_plain_file_falls_back_to_its_folder() {
        let base = std::env::temp_dir().join("td-launch-dir");
        std::fs::create_dir_all(&base).expect("建临时目录");
        let file = base.join("note.txt");
        std::fs::write(&file, b"x").expect("写临时文件");
        assert_eq!(project_dir(&file), Some(base.clone()));
        assert_eq!(project_dir(&base.join("nope")), None);
        std::fs::remove_dir_all(&base).ok();
    }
}

/// 启动参数里有 `--tee <日志>` 就返回那个路径。
///
/// 这是给独立控制台窗口里的管道用的抄写员（见 `runner::start_console`）：
/// 自己就是 exe，不额外依赖别的工具，编码也不会被二次转码。
fn tee_target() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg.to_string_lossy() == "--tee" {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

fn main() -> Result<(), cpui::Error> {
    // 抄写员模式：把 stdin 抄进日志和屏幕，然后就退出，不开窗口也不碰单实例
    if let Some(log) = tee_target() {
        let _ = runner::tee(&log);
        return Ok(());
    }

    let dirs = launch_dirs();

    // 已经有一个窗口在跑就把目录转过去，本进程直接退出（和 ADBTools 一样的单实例）。
    let Some((initial, incoming)) = instance::claim(dirs) else {
        return Ok(());
    };

    let saved = store::load();
    let appearance = match saved.dark {
        Some(true) => Appearance::Dark,
        Some(false) => Appearance::Light,
        None => Appearance::System,
    };

    let mut options = Options::new(&version::title())
        .size(1100, 720)
        .min_size(880, 560)
        .centered()
        .appearance(appearance);
    if let Ok(icon) = Bitmap::from_png(ICON_PNG) {
        options = options.icon(icon);
    }

    cpui::run(options, app::TaskDeck::new(saved, initial, incoming))
}
