//! 版本与构建类型：编译期就定下来，界面、标题栏、配置文件都读这里。

/// 语义版本号，来自 Cargo.toml。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 是否为 Debug 构建（`cargo build` 不带 `--release`）。
pub const IS_DEBUG: bool = cfg!(debug_assertions);

/// 界面上显示的渠道名。
pub const CHANNEL: &str = if cfg!(debug_assertions) { "Debug" } else { "Release" };

/// 顶栏版本标签，例如 `v0.2.0 · Release`。
pub fn label() -> String {
    format!("v{VERSION} · {CHANNEL}")
}

/// 窗口标题。Debug 构建显式标出来，避免和正式版混淆。
pub fn title() -> String {
    if IS_DEBUG {
        format!("TaskDeck {VERSION} [Debug] — 任务台")
    } else {
        format!("TaskDeck {VERSION} — 任务台")
    }
}

/// 配置文件名字。Debug 构建单独一份，测试不会污染正式配置。
pub fn config_file() -> &'static str {
    if IS_DEBUG {
        "config.debug.json"
    } else {
        "config.json"
    }
}
