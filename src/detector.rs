//! 工程识别：只读特征文件，不执行任何构建命令。

use std::fs;
use std::path::{Path, PathBuf};

use crate::model::{Module, ProjectKind};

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

pub struct Detect {
    pub kind: ProjectKind,
    /// 真正命中的目录。仓库根下没有特征、由子目录提供时，这里会是子目录。
    pub root: PathBuf,
    pub modules: Vec<Module>,
    /// C#/.NET 工程的构建入口（`.csproj` 或 `.sln` 文件名）。
    pub entry: Option<String>,
    pub note: String,
}

pub fn detect(root: &Path) -> Detect {
    if let Some(hit) = probe(root) {
        return hit;
    }

    // 下探一层。像 NotifyBridge 这种「AndroidApp / WindowsReceiver 并排」的仓库，
    // 特征文件都在子目录里，根目录自己什么都不像。
    let mut hits: Vec<Detect> = Vec::new();
    for child in subdirs(root) {
        if let Some(hit) = probe(&child) {
            hits.push(hit);
        }
    }
    if hits.is_empty() {
        return unknown(root);
    }

    // 多候选时按 rank 挑一档：移动端工程优先，同档里出现多个才让用户自己选。
    let best_rank = hits.iter().map(|hit| hit.kind.rank()).min().unwrap_or(0);
    let mut best: Vec<Detect> = hits
        .into_iter()
        .filter(|hit| hit.kind.rank() == best_rank)
        .collect();
    if best.len() > 1 {
        let names: Vec<String> = best
            .iter()
            .filter_map(|hit| hit.root.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .collect();
        return Detect {
            kind: ProjectKind::Unknown,
            root: root.to_path_buf(),
            modules: Vec::new(),
            entry: None,
            note: format!(
                "子目录里有多个可识别工程（{}），请直接添加其中一个",
                names.join(" / ")
            ),
        };
    }

    let mut hit = best.pop().expect("len == 1");
    let child = hit
        .root
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    // 被 rank 挤掉的其它子工程，列出来让用户知道可以单独添加。
    let others: Vec<String> = subdirs(root)
        .into_iter()
        .filter(|dir| dir != &hit.root)
        .filter_map(|dir| probe(&dir).map(|other| (dir, other.kind)))
        .map(|(dir, kind)| {
            format!(
                "{}（{}）",
                dir.file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default(),
                kind.label()
            )
        })
        .collect();
    let mut note = if hit.note.is_empty() {
        format!("特征文件在子目录 {child} 里，已按它识别")
    } else {
        format!("特征文件在子目录 {child} 里，已按它识别；{}", hit.note)
    };
    if !others.is_empty() {
        note.push_str(&format!("；另有 {} 可单独添加", others.join("、")));
    }
    hit.note = note;
    hit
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
            return Some(Detect {
                kind: ProjectKind::Flutter,
                root: root.to_path_buf(),
                modules: Vec::new(),
                entry: None,
                note: String::new(),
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
        });
    }

    // 3. C#/.NET：目录里有 .csproj 或 .sln。
    if let Some((entry, note)) = dotnet_entry(root) {
        return Some(Detect {
            kind: ProjectKind::DotNet,
            root: root.to_path_buf(),
            modules: Vec::new(),
            entry: Some(entry),
            note,
        });
    }

    None
}

/// 找 C# 工程的构建入口：优先唯一的 `.csproj`，没有就退回 `.sln`。
fn dotnet_entry(root: &Path) -> Option<(String, String)> {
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
        return Some((projects.pop().expect("len == 1"), String::new()));
    }
    if projects.len() > 1 {
        let first = projects[0].clone();
        return Some((
            first,
            format!("{} 个 .csproj，默认用第一个", projects.len()),
        ));
    }
    solutions.pop().map(|name| (name, String::new()))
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
    reason.push_str("也没有 .csproj/.sln");
    Detect {
        kind: ProjectKind::Unknown,
        root: root.to_path_buf(),
        modules: Vec::new(),
        entry: None,
        note: reason,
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
        scratch.write("WindowsReceiver/App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n");
        scratch.write("README.md", "# 说明\n");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Android);
        assert_eq!(hit.root, scratch.root.join("AndroidApp"));
        assert_eq!(hit.modules, vec![Module { name: ":app".to_string(), installable: true }]);
        assert!(hit.note.contains("AndroidApp"), "note 应注明来源子目录：{}", hit.note);
    }

    #[test]
    fn repo_root_with_several_candidates_asks_user_to_pick_one() {
        let scratch = Scratch::new("multi");
        android_files(&scratch, "Android");
        android_files(&scratch, "AndroidAlt");

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Unknown);
        assert_eq!(hit.root, scratch.root);
        assert!(hit.note.contains("多个"), "note 应提示多候选：{}", hit.note);
    }

    #[test]
    fn empty_dir_stays_unknown() {
        let scratch = Scratch::new("empty");
        scratch.write("README.md", "# 空\n");
        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Unknown);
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
    }

    #[test]
    fn repo_root_prefers_mobile_and_mentions_dotnet_alternative() {
        let scratch = Scratch::new("mixed");
        android_files(&scratch, "AndroidApp");
        scratch.write(
            "WindowsReceiver/NotifyBridge.WindowsReceiver.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n",
        );

        let hit = detect(&scratch.root);
        assert_eq!(hit.kind, ProjectKind::Android);
        assert_eq!(hit.root, scratch.root.join("AndroidApp"));
        assert!(
            hit.note.contains("WindowsReceiver（C#）"),
            "note 应提示可单独添加 C# 子工程：{}",
            hit.note
        );
    }
}
