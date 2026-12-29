//! 工程识别：只读特征文件，不执行任何构建命令。

use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{FlutterPlatforms, Module, ProjectKind};

/// 下探一层时跳过的目录：版本库、构建缓存、依赖目录，进不进都没意义。
const SKIP_DIRS: [&str; 9] = [
    ".git",
    ".gradle",
    ".idea",
    ".vscode",
    "build",
    "node_modules",
    "target",
    "obj",
    "bin",
];

#[derive(Clone)]
pub struct Detect {
    pub kind: ProjectKind,
    /// 真正命中的目录。仓库根下没有特征、由子目录提供时，这里会是子目录。
    pub root: PathBuf,
    pub modules: Vec<Module>,
    /// C#/.NET 工程的构建入口（`.csproj` 或 `.sln` 文件名）。
    pub entry: Option<String>,
    pub note: String,
    /// 子目录里有多个候选时的全部候选（已按类型档位、名字排好）。
    /// 非空即表示这是个「容器」：父目录只是个壳，工程都在下面，
    /// `kind` 为 `Unknown`，界面把它显示成可折叠的分组行。
    pub children: Vec<Detect>,
    /// 目标平台（仅 Flutter：按平台宿主目录扫出来）。
    pub platforms: FlutterPlatforms,
    /// 有没有可以直接跑的入口（`.NET`：`OutputType` 是 Exe / WinExe 或 Web 工程）。
    pub runnable: bool,
}

pub fn detect(root: &Path) -> Detect {
    detect_pinned(root, None)
}

/// `pin` 是配置里记住的构建根：之前已经按某个子目录当过代理，就沿用它，
/// 不再跟着候选数量重新判，升级后老条目的按钮不会突然消失。
pub fn detect_pinned(root: &Path, pin: Option<&Path>) -> Detect {
    if let Some(hit) = probe(root) {
        return hit;
    }

    // 下探一层。像 NotifyBridge 这种「AndroidApp / WindowsReceiver 并排」的仓库，
    // 特征文件都在子目录里，根目录自己什么都不像。
    let hits: Vec<Detect> = scan(root);
    if hits.is_empty() {
        return unknown(root);
    }

    if let Some(target) = pin {
        if let Some(hit) = hits.iter().find(|hit| same_path(&hit.root, target)) {
            let mut hit = hit.clone();
            hit.note = proxy_note(&hit.root, &hit.note);
            return hit;
        }
    }

    if hits.len() == 1 {
        let mut hit = hits.into_iter().next().expect("len == 1");
        hit.note = proxy_note(&hit.root, &hit.note);
        return hit;
    }

    // 多个候选：不替用户挑，整个目录当容器，子工程全列出来自己点。
    let mut children = hits;
    children.sort_by(|a, b| {
        a.kind
            .rank()
            .cmp(&b.kind.rank())
            .then_with(|| name_of(&a.root).cmp(&name_of(&b.root)))
    });
    Detect {
        kind: ProjectKind::Unknown,
        root: root.to_path_buf(),
        modules: Vec::new(),
        entry: None,
        note: String::new(),
        children,
        platforms: FlutterPlatforms::default(),
        runnable: false,
    }
}

/// 下探一层子目录，收集所有能识别出的工程。
fn scan(root: &Path) -> Vec<Detect> {
    let mut hits: Vec<Detect> = Vec::new();
    for child in subdirs(root) {
        if let Some(hit) = probe(&child) {
            hits.push(hit);
        }
    }
    hits
}

/// 代理行的说明：告诉用户真正构建的是哪个子目录。
fn proxy_note(hit_root: &Path, inherited: &str) -> String {
    let child = name_of(hit_root);
    if inherited.is_empty() {
        format!("特征文件在子目录 {child} 里，已按它识别")
    } else {
        format!("特征文件在子目录 {child} 里，已按它识别；{inherited}")
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default()
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// 只判一个目录，不下探。命中返回 `kind != Unknown` 的结果。
fn probe(root: &Path) -> Option<Detect> {
    let pubspec = root.join("pubspec.yaml");
    let gradle_files = ["build.gradle", "build.gradle.kts"];
    let settings_files = ["settings.gradle", "settings.gradle.kts"];

    let has_gradle = gradle_files.iter().any(|f| root.join(f).is_file());
    let has_settings = settings_files.iter().any(|f| root.join(f).is_file());
    let has_manifest = root.join("src").join("main").join("AndroidManifest.xml").is_file();

    // 1. Flutter 优先：pubspec.yaml 内含顶层 flutter 节点。
    if let Ok(text) = fs::read_to_string(&pubspec) {
        if text.lines().any(|line| line.trim_start().starts_with("flutter:")) {
            let platforms = scan_platforms(root);
            let note = if platforms.any() {
                String::new()
            } else {
                "没找到平台宿主目录（android/、web/、windows/ 等），先在这个目录跑一次 flutter create ."
                    .to_string()
            };
            return Some(Detect {
                kind: ProjectKind::Flutter,
                root: root.to_path_buf(),
                modules: Vec::new(),
                entry: None,
                note,
                children: Vec::new(),
                platforms,
                runnable: false,
            });
        }
    }

    // 2. Android：有构建脚本，且有 settings 或 src/main/AndroidManifest.xml。
    if has_gradle && (has_settings || has_manifest) {
        let modules = scan_modules(root);
        let note = match modules.iter().filter(|m| m.installable).count() {
            0 => "未找到可安装模块，仅提供编译动作".to_string(),
            1 => String::new(),
            n => format!("{n} 个可安装模块，请选择目标模块"),
        };
        return Some(Detect {
            kind: ProjectKind::Android,
            root: root.to_path_buf(),
            modules,
            entry: None,
            note,
            children: Vec::new(),
            platforms: FlutterPlatforms::default(),
            runnable: false,
        });
    }

    // 3. C#/.NET：目录里有 .csproj 或 .sln。
    if let Some((entry, note, runnable)) = dotnet_entry(root) {
        return Some(Detect {
            kind: ProjectKind::DotNet,
            root: root.to_path_buf(),
            modules: Vec::new(),
            entry: Some(entry),
            note,
            children: Vec::new(),
            platforms: FlutterPlatforms::default(),
            runnable,
        });
    }

    // 4. Rust：根目录有 Cargo.toml。排在 C# 之后：同时带 .csproj 的混合仓库
    // （C# 壳 + Rust 原生库）仍按 C# 处理，保持老条目行为不变。
    if root.join("Cargo.toml").is_file() {
        let (entry, note) = rust_entry(root);
        return Some(Detect {
            kind: ProjectKind::Rust,
            root: root.to_path_buf(),
            modules: Vec::new(),
            entry,
            note,
            children: Vec::new(),
            platforms: FlutterPlatforms::default(),
            runnable: false,
        });
    }

    None
}

/// 找 C# 工程的构建入口：优先唯一的 `.csproj`，没有就退回 `.sln`。
///
/// 返回（入口文件名、说明、能不能直接跑）。`.sln` 只能构建不能运行，
/// `dotnet run` 必须落到具体工程上，所以那一档 `runnable` 恒为 false。
fn dotnet_entry(root: &Path) -> Option<(String, String, bool)> {
    let Ok(entries) = fs::read_dir(root) else {
        return None;
    };
    let mut projects: Vec<String> = Vec::new();
    let mut solutions: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();
        if lower.ends_with(".csproj") {
            projects.push(name);
        } else if lower.ends_with(".sln") {
            solutions.push(name);
        }
    }
    projects.sort();
    solutions.sort();

    if projects.len() == 1 {
        let name = projects.pop().expect("len == 1");
        let runnable = csproj_is_runnable(&root.join(&name));
        return Some((name, String::new(), runnable));
    }
    if projects.len() > 1 {
        let first = projects[0].clone();
        let runnable = csproj_is_runnable(&root.join(&first));
        return Some((
            first,
            format!("{} 个 .csproj，默认用第一个", projects.len()),
            runnable,
        ));
    }
    solutions.pop().map(|name| (name, String::new(), false))
}

/// 这个 `.csproj` 跑得起来吗：`OutputType` 是 `Exe` / `WinExe`，或者 Web 工程。
///
/// 类库（不写 `OutputType` 时 `Microsoft.NET.Sdk` 默认就是 Library）跑
/// `dotnet run` 只会报 "project is not runnable"，按钮就别给。
/// 只读文件头部的属性，不跑 MSBuild——探测阶段不能起子进程。
fn csproj_is_runnable(path: &Path) -> bool {
    let Ok(text) = fs::read_to_string(path) else {
        return false;
    };
    let lower = text.to_lowercase();
    if lower.contains("microsoft.net.sdk.web") {
        return true;
    }
    matches!(
        tag_content(&lower, "outputtype"),
        Some("exe") | Some("winexe")
    )
}

/// 取 `<tag>值</tag>` 里的值（已转小写、去掉空白）；带条件的标签也能认。
fn tag_content<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}");
    let start = text.find(&open)?;
    let rest = &text[start + open.len()..];
    let after_open = &rest[rest.find('>')? + 1..];
    let value = &after_open[..after_open.find('<')?];
    Some(value.trim())
}

/// Rust 工程的可执行目标，返回（默认可执行名，说明）。
///
/// 目标来自三处：显式 `[[bin]]`、`src/bin/*.rs`（或 `src/bin/<名字>/main.rs`）、
/// 以及默认的 `src/main.rs`（目标名取 `[package] name`）。都没有时是纯库或虚拟
/// 工作区，`entry` 为 `None`，界面据此隐藏「运行」——`cargo run` 在这种工程上
/// 只会报 "could not determine which binary to run"。
fn rust_entry(root: &Path) -> (Option<String>, String) {
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap_or_default();
    let package = toml_string(&manifest, "package", "name");
    let workspace_only = package.is_none() && has_section(&manifest, "workspace");

    let mut bins = explicit_bins(&manifest);
    for name in src_bins(root) {
        if !bins.iter().any(|bin| bin == &name) {
            bins.push(name);
        }
    }
    if root.join("src").join("main.rs").is_file() {
        let name = package.clone().unwrap_or_else(|| name_of(root));
        if !bins.iter().any(|bin| bin == &name) {
            bins.push(name);
        }
    }
    bins.sort();

    match bins.len() {
        0 if workspace_only => (
            None,
            "Cargo 工作区：根目录没有 [package]，按钮对整个工作区生效".to_string(),
        ),
        0 => (None, "库工程（没有 src/main.rs），只提供编译动作".to_string()),
        1 => (bins.pop(), String::new()),
        n => {
            let first = bins[0].clone();
            (Some(first.clone()), format!("{n} 个可执行目标，默认运行 {first}"))
        }
    }
}

fn has_section(text: &str, section: &str) -> bool {
    text.lines()
        .map(|line| line.trim())
        .any(|line| line == format!("[{section}]"))
}

/// 取 TOML 某个段下的字符串值，只认 `key = "value"` 这一种写法：
/// 够用来读 `[package] name`，不必为它引入 TOML 依赖。
fn toml_string(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = String::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            current = trimmed.trim_matches(&['[', ']'][..]).trim().to_string();
            continue;
        }
        if current != section {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix(key) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        if let Some(value) = quoted_value(rest.trim()) {
            return Some(value);
        }
    }
    None
}

/// `"名字"` → `名字`；不是双引号开头的值（数组、内联表、裸值）一律不取。
fn quoted_value(text: &str) -> Option<String> {
    let rest = text.strip_prefix('"')?;
    let value = rest.split('"').next()?;
    (!value.is_empty()).then(|| value.to_string())
}

/// `[[bin]]` 段里显式声明的目标名。
fn explicit_bins(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_bin = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_bin = trimmed == "[[bin]]";
            continue;
        }
        if !in_bin {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("name") {
            if let Some(rest) = rest.trim_start().strip_prefix('=') {
                if let Some(value) = quoted_value(rest.trim()) {
                    out.push(value);
                }
            }
        }
    }
    out
}

/// `src/bin/` 下每个 rs 文件（或含 main.rs 的子目录）都是一个可执行目标。
fn src_bins(root: &Path) -> Vec<String> {
    let dir = root.join("src").join("bin");
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_string();
        if kind.is_file() {
            if let Some(stem) = name.strip_suffix(".rs") {
                out.push(stem.to_string());
            }
        } else if kind.is_dir() && entry.path().join("main.rs").is_file() {
            out.push(name);
        }
    }
    out.sort();
    out
}

/// 根目录本身什么都不是时的说明，把缺什么列清楚。
fn unknown(root: &Path) -> Detect {
    let pubspec = root.join("pubspec.yaml");
    let has_gradle = ["build.gradle", "build.gradle.kts"]
        .iter()
        .any(|f| root.join(f).is_file());
    let has_settings = ["settings.gradle", "settings.gradle.kts"]
        .iter()
        .any(|f| root.join(f).is_file());
    let has_manifest = root.join("src").join("main").join("AndroidManifest.xml").is_file();

    let mut reason = String::from("未命中特征文件：");
    if !has_gradle {
        reason.push_str("缺少 build.gradle；");
    }
    if !has_settings {
        reason.push_str("缺少 settings.gradle；");
    }
    if !has_manifest {
        reason.push_str("缺少 src/main/AndroidManifest.xml；");
    }
    if !pubspec.is_file() {
        reason.push_str("缺少 pubspec.yaml；");
    }
    reason.push_str("也没有 .csproj/.sln 或 Cargo.toml");
    Detect {
        kind: ProjectKind::Unknown,
        root: root.to_path_buf(),
        modules: Vec::new(),
        entry: None,
        note: reason,
        children: Vec::new(),
        platforms: FlutterPlatforms::default(),
        runnable: false,
    }
}

/// Flutter 的平台宿主目录：`flutter create` 给每个启用的平台生成一套，
/// 目录不在就构建不出那个目标。纯目录判断，不起子进程。
fn scan_platforms(root: &Path) -> FlutterPlatforms {
    FlutterPlatforms {
        android: root.join("android").is_dir(),
        web: root.join("web").is_dir(),
        windows: root.join("windows").is_dir(),
        ios: root.join("ios").is_dir(),
        macos: root.join("macos").is_dir(),
        linux: root.join("linux").is_dir(),
    }
}

fn subdirs(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || SKIP_DIRS.iter().any(|skip| skip.eq_ignore_ascii_case(&name)) {
            continue;
        }
        out.push(entry.path());
    }
    out.sort();
    out
}

/// 取出字符串中的所有引号内文本。
fn quoted(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut buffer = String::new();
    let mut open: Option<char> = None;
    for ch in text.chars() {
        match open {
            Some(quote) if ch == quote => {
                out.push(buffer.trim().to_string());
                buffer.clear();
                open = None;
            }
            Some(_) => buffer.push(ch),
            None if ch == '"' || ch == '\'' => open = Some(ch),
            None => {}
        }
    }
    out
}

/// 解析 settings.gradle 的 include 声明，判断各模块是否可安装。
fn scan_modules(root: &Path) -> Vec<Module> {
    let mut names: Vec<String> = Vec::new();
    for file in ["settings.gradle", "settings.gradle.kts"] {
        let Ok(text) = fs::read_to_string(root.join(file)) else {
            continue;
        };
        for line in text.lines() {
            let trimmed = line.trim();
            if !trimmed.starts_with("include") {
                continue;
            }
            for name in quoted(trimmed) {
                if name.starts_with(':') && !names.iter().any(|n| n == &name) {
                    names.push(name);
                }
            }
        }
        if !names.is_empty() {
            break;
        }
    }

    if names.is_empty() {
        // 单模块工程：根工程本身即模块。
        let installable = ["build.gradle", "build.gradle.kts"]
            .iter()
            .any(|file| is_application(&root.join(file)));
        return vec![Module {
            name: ":".to_string(),
            installable,
        }];
    }

    names
        .into_iter()
        .map(|name| {
            let dir = root.join(name.trim_start_matches(':').replace(':', "/"));
            let installable = ["build.gradle", "build.gradle.kts"]
                .iter()
                .any(|file| is_application(&dir.join(file)));
            Module { name, installable }
        })
        .collect()
}

/// 判断模块是否应用了 application 插件。
/// 兼容三种写法：`com.android.application`、版本目录别名 `alias(libs.plugins.android.application)`、以及 `applicationId`。
fn is_application(build_file: &Path) -> bool {
    let Ok(text) = fs::read_to_string(build_file) else {
        return false;
    };
    ["com.android.application", "android.application", "applicationId"]
        .iter()
        .any(|marker| text.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一个临时目录树：`dirs` 是文件相对路径列表，内容按需写入。
    struct Scratch {
        root: PathBuf,
    }

    impl Scratch {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!("taskdeck-detect-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).expect("create scratch");
            Scratch { root }
        }

        fn write(&self, rel: &str, text: &str) {
            let path = self.root.join(rel.replace('/', "\\"));
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(path, text).expect("write file");
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn android_files(scratch: &Scratch, prefix: &str) {
        scratch.write(&format!("{prefix}/build.gradle.kts"), "plugins { id(\"com.android.application\") }\n");
        scratch.write(&format!("{prefix}/settings.gradle.kts"), "include(\":app\")\n");
        scratch.write(
            &format!("{prefix}/app/build.gradle.kts"),
            "plugins { id(\"com.android.application\") }\nandroid { defaultConfig { applicationId = \"a.b\" } }\n",
        );
    }

    #[test]
    fn plain_android_project_is_found_in_place() {
        let scratch = Scratch::new("plain");
        android_files(&scratch, ".");
        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Android);
        assert_eq!(hit.root, scratch.root);
        assert_eq!(hit.modules, vec![Module { name: ":app".to_string(), installable: true }]);
    }

    #[test]
    fn repo_root_with_one_android_subdir_is_recognized() {
        let scratch = Scratch::new("nested");
        android_files(&scratch, "AndroidApp");
        scratch.write("README.md", "# 说明\n");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Android);
        assert_eq!(hit.root, scratch.root.join("AndroidApp"));
        assert_eq!(hit.modules, vec![Module { name: ":app".to_string(), installable: true }]);
        assert!(hit.note.contains("AndroidApp"), "note 应注明来源子目录：{}", hit.note);
        assert!(hit.children.is_empty());
    }

    #[test]
    fn repo_root_with_several_candidates_becomes_a_container() {
        let scratch = Scratch::new("multi");
        android_files(&scratch, "Android");
        android_files(&scratch, "AndroidAlt");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Unknown);
        assert_eq!(hit.root, scratch.root);
        assert_eq!(hit.children.len(), 2, "两个候选都该列出来");
        assert!(hit.note.is_empty(), "容器不该再写「请直接添加其中一个」：{}", hit.note);
        let names: Vec<String> = hit.children.iter().map(|c| name_of(&c.root)).collect();
        assert_eq!(names, vec!["Android".to_string(), "AndroidAlt".to_string()]);
    }

    #[test]
    fn empty_dir_stays_unknown() {
        let scratch = Scratch::new("empty");
        scratch.write("README.md", "# 空\n");
        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Unknown);
        assert!(hit.children.is_empty());
        assert!(hit.note.contains("未命中特征文件"));
    }

    #[test]
    fn csproj_is_recognized_as_dotnet() {
        let scratch = Scratch::new("csproj");
        scratch.write("NotifyBridge.WindowsReceiver.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n");
        scratch.write("Program.cs", "class P {}\n");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::DotNet);
        assert_eq!(hit.root, scratch.root);
        assert_eq!(hit.entry.as_deref(), Some("NotifyBridge.WindowsReceiver.csproj"));
        assert!(hit.note.is_empty());
    }

    #[test]
    fn sln_is_used_when_no_csproj() {
        let scratch = Scratch::new("sln");
        scratch.write("Solution.sln", "Microsoft Visual Studio Solution File\n");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::DotNet);
        assert_eq!(hit.entry.as_deref(), Some("Solution.sln"));
        assert!(!hit.runnable, ".sln 只能构建，跑不了 dotnet run");
    }

    /// `OutputType` 决定给不给「运行」：Exe / WinExe 与 Web 工程算可运行，
    /// 类库（不写 OutputType 时默认就是 Library）不给，免得点了必然报错。
    #[test]
    fn dotnet_runnable_follows_output_type() {
        let win = Scratch::new("dotnet-winexe");
        win.write(
            "Receiver.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\">\n  <PropertyGroup>\n    <OutputType>WinExe</OutputType>\n  </PropertyGroup>\n</Project>\n",
        );
        assert!(detect(&win.root).runnable);

        let console = Scratch::new("dotnet-exe");
        console.write(
            "Tool.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><OutputType Condition=\"'$(Configuration)' == 'Debug'\">Exe</OutputType></PropertyGroup></Project>\n",
        );
        assert!(
            detect(&console.root).runnable,
            "带条件的 OutputType 也要认出来"
        );

        let web = Scratch::new("dotnet-web");
        web.write(
            "Api.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk.Web\"></Project>\n",
        );
        assert!(detect(&web.root).runnable, "Web 工程不写 OutputType 也能跑");

        let library = Scratch::new("dotnet-lib");
        library.write(
            "Core.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\"><PropertyGroup><TargetFramework>net8.0</TargetFramework></PropertyGroup></Project>\n",
        );
        assert!(
            !detect(&library.root).runnable,
            "没写 OutputType 的类库不该给运行"
        );
    }

    #[test]
    fn cargo_toml_is_recognized_as_rust() {
        let scratch = Scratch::new("rust");
        scratch.write(
            "Cargo.toml",
            "[package]\nname = \"taskdeck\"\nversion = \"0.1.0\"\n",
        );
        scratch.write("src/main.rs", "fn main() {}\n");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Rust);
        assert_eq!(hit.root, scratch.root);
        assert_eq!(hit.entry.as_deref(), Some("taskdeck"));
        assert!(hit.note.is_empty(), "{}", hit.note);
    }

    #[test]
    fn rust_library_and_virtual_workspace_have_no_entry() {
        let lib = Scratch::new("rustlib");
        lib.write("Cargo.toml", "[package]\nname = \"demo-lib\"\n");
        lib.write("src/lib.rs", "");
        let hit = detect(&lib.root);
        assert_eq!(hit.kind, ProjectKind::Rust);
        assert_eq!(hit.entry, None);
        assert!(hit.note.contains("库工程"), "{}", hit.note);

        let workspace = Scratch::new("rustws");
        workspace.write("Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\"]\n");
        let hit = detect(&workspace.root);
        assert_eq!(hit.kind, ProjectKind::Rust);
        assert_eq!(hit.entry, None);
        assert!(hit.note.contains("工作区"), "{}", hit.note);
    }

    #[test]
    fn rust_bins_come_from_manifest_and_src_bin() {
        let scratch = Scratch::new("rustbins");
        scratch.write("Cargo.toml", "[package]\nname = \"tool\"\n");
        scratch.write("src/main.rs", "fn main() {}\n");
        scratch.write("src/bin/cli.rs", "fn main() {}\n");
        scratch.write("src/bin/server/main.rs", "fn main() {}\n");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Rust);
        assert_eq!(hit.entry.as_deref(), Some("cli"), "按名字排序取第一个");
        assert!(hit.note.contains("3 个可执行目标"), "{}", hit.note);

        let explicit = Scratch::new("rustexplicit");
        explicit.write(
            "Cargo.toml",
            "[package]\nname = \"svc\"\n\n[[bin]]\nname = \"worker\"\npath = \"src/worker.rs\"\n",
        );
        explicit.write("src/worker.rs", "fn main() {}\n");
        let hit = detect(&explicit.root);
        assert_eq!(hit.entry.as_deref(), Some("worker"));
        assert!(hit.note.is_empty(), "{}", hit.note);
    }

    #[test]
    fn this_repo_recognizes_itself_as_rust() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let hit = detect(&root);
        assert_eq!(hit.kind, ProjectKind::Rust);
        assert_eq!(hit.root, root);
        // 本仓库用 [[bin]] 显式声明了 taskdeck，和 src/main.rs 推导出的名字重合，不该重复
        assert_eq!(hit.entry.as_deref(), Some("taskdeck"));
        assert!(hit.note.is_empty(), "{}", hit.note);
    }

    #[test]
    fn container_lists_mobile_projects_first() {
        let scratch = Scratch::new("mixed");
        android_files(&scratch, "WindowsShell");
        scratch.write(
            "WindowsReceiver/NotifyBridge.WindowsReceiver.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n",
        );
        android_files(&scratch, "AndroidApp");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Unknown);
        assert_eq!(hit.children.len(), 3);
        assert_eq!(hit.children[0].kind, ProjectKind::Android, "移动端排前面");
        assert_eq!(hit.children[1].kind, ProjectKind::Android);
        assert_eq!(hit.children[2].kind, ProjectKind::DotNet, "C# 排后面");
        // 同档按名字排
        assert_eq!(name_of(&hit.children[0].root), "AndroidApp");
        assert_eq!(name_of(&hit.children[1].root), "WindowsShell");
    }

    #[test]
    fn pin_keeps_the_old_proxy_after_rules_change() {
        let scratch = Scratch::new("pinned");
        android_files(&scratch, "AndroidApp");
        scratch.write(
            "WindowsReceiver/NotifyBridge.WindowsReceiver.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n",
        );

        // 不固定时是容器。
        assert_eq!(detect(&scratch.root).kind, ProjectKind::Unknown);
        // 固定到 WindowsReceiver 后沿用代理，不再因为「多候选」变成容器。
        let pin = scratch.root.join("WindowsReceiver");
        let hit = detect_pinned(&scratch.root, Some(&pin));
        assert_eq!(hit.kind, ProjectKind::DotNet);
        assert_eq!(hit.root, pin);
        assert!(hit.children.is_empty());
        assert!(hit.note.contains("WindowsReceiver"), "{}", hit.note);
    }

    #[test]
    fn stale_pin_falls_back_to_the_normal_rule() {
        let scratch = Scratch::new("stalepin");
        android_files(&scratch, "AndroidApp");
        scratch.write(
            "WindowsReceiver/NotifyBridge.WindowsReceiver.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n",
        );

        // 指向一个已经不在的目录：忽略 pin，走多候选 → 容器。
        let pin = scratch.root.join("Gone");
        let hit = detect_pinned(&scratch.root, Some(&pin));
        assert_eq!(hit.kind, ProjectKind::Unknown);
        assert_eq!(hit.children.len(), 2);
    }

    fn flutter_files(scratch: &Scratch, prefix: &str) {
        scratch.write(
            &format!("{prefix}/pubspec.yaml"),
            "name: demo\ndependencies:\n  flutter:\n    sdk: flutter\n",
        );
    }

    #[test]
    fn flutter_platforms_come_from_the_host_dirs() {
        let scratch = Scratch::new("flutterplat");
        flutter_files(&scratch, ".");
        scratch.write("android/app/build.gradle", "");
        scratch.write("web/index.html", "");
        scratch.write("windows/runner/main.cpp", "");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Flutter);
        assert_eq!(
            hit.platforms,
            FlutterPlatforms {
                android: true,
                web: true,
                windows: true,
                ..Default::default()
            }
        );
        assert!(hit.note.is_empty(), "{}", hit.note);
    }

    #[test]
    fn flutter_without_host_dirs_asks_for_flutter_create() {
        let scratch = Scratch::new("flutterbare");
        flutter_files(&scratch, ".");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Flutter);
        assert!(!hit.platforms.any());
        assert!(hit.note.contains("flutter create"), "{}", hit.note);
    }
}
