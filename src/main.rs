//! TaskDeck：Android / Flutter 工程构建操作台。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod detector;
mod env;
mod model;
mod runner;
mod store;

use cpui::{Appearance, Options};

fn main() -> Result<(), cpui::Error> {
    let saved = store::load();
    let appearance = match saved.dark {
        Some(true) => Appearance::Dark,
        Some(false) => Appearance::Light,
        None => Appearance::System,
    };

    let options = Options::new("TaskDeck — 任务台")
        .size(1100, 720)
        .min_size(880, 560)
        .centered()
        .appearance(appearance);

    cpui::run(options, app::TaskDeck::new(saved))
}
