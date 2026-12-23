//! TaskDeck：Android / Flutter / C# / Rust 工程构建操作台。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod detector;
mod env;
mod icons;
mod install;
mod model;
mod picker;
mod runner;
mod store;
mod update;
mod version;

use cpui::{Appearance, Bitmap, Options};

/// 窗口图标：与 exe 资源用的是同一套产物，见 `scripts/make-icon.ps1`。
const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn main() -> Result<(), cpui::Error> {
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

    cpui::run(options, app::TaskDeck::new(saved))
}
