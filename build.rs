//! 把 ico 嵌进 exe 的资源段，资源管理器 / 任务栏 / 安装包快捷方式才认得这个图标。
//! 窗口左上角的图标走 `Options::icon`（`assets/icon.png` / `assets/icon-debug.png`），
//! 两者出自同一份 `assets/icon-source.png`，见 `scripts/make-icon.ps1`。
//!
//! Debug 与 Release 用两套图标：Debug 那张整体换成橙色底，
//! 任务栏上新旧两个构建同时开着时一眼分得出谁是谁。
//! Cargo 会给 build script 传 `PROFILE=debug|release`，按它选就行。

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/app-debug.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");
    println!("cargo:rerun-if-changed=assets/icon-debug.png");
    println!("cargo:rerun-if-changed=build.rs");
    // PROFILE 变了要重跑一遍，否则先 debug 后 release 会沿用上一次选中的图标
    println!("cargo:rerun-if-env-changed=PROFILE");

    #[cfg(windows)]
    {
        let debug = std::env::var("PROFILE").map(|p| p == "debug").unwrap_or(false);

        let mut res = winresource::WindowsResource::new();
        res.set_icon(if debug {
            "assets/app-debug.ico"
        } else {
            "assets/app.ico"
        });
        res.set("ProductName", "TaskDeck");
        // 任务管理器的「说明」列、任务栏悬停提示读的是这个字段
        res.set(
            "FileDescription",
            if debug {
                "TaskDeck 任务台 (Debug)"
            } else {
                "TaskDeck 任务台"
            },
        );
        res.set("LegalCopyright", "Copyright (C) buyili");
        if let Err(err) = res.compile() {
            // 缺 rc.exe / windres 时不要让整个构建失败，退化成无图标。
            println!("cargo:warning=图标资源未嵌入：{err}");
        }
    }
}
