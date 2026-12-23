//! TaskDeck：Android / Flutter / C# / Rust 工程构建操作台。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod detector;
mod env;
mod icons;
mod install;
mod instance;
mod model;
mod picker;
mod runner;
mod shell_menu;
mod store;
mod update;
mod version;

use std::path::PathBuf;

use cpui::{Appearance, Bitmap, Options};

/// 窗口图标：与 exe 资源用的是同一套产物，见 `scripts/make-icon.ps1`。
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

/// 启动参数里要加进来的目录。
///
/// 资源管理器右键菜单传的是 `--add "<目录>"`；直接把自己的快捷方式拖到目录上也行，
/// 裸路径一并收下。文件、不存在的路径直接忽略。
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
    out.retain(|path| path.is_dir());
    out
}

fn main() -> Result<(), cpui::Error> {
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
