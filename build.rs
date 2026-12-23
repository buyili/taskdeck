//! 把 `assets/app.ico` 嵌进 exe 的资源段，资源管理器 / 任务栏 / 安装包快捷方式才认得这个图标。
//! 窗口左上角的图标走 `Options::icon`（`assets/icon.png`），两者出自同一份
//! `assets/icon-source.png`，见 `scripts/make-icon.ps1`。

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=assets/icon.png");
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "TaskDeck");
        res.set("FileDescription", "TaskDeck 任务台");
        res.set("LegalCopyright", "Copyright (C) buyili");
        if let Err(err) = res.compile() {
            // 缺 rc.exe / windres 时不要让整个构建失败，退化成无图标。
            println!("cargo:warning=图标资源未嵌入：{err}");
        }
    }
}
