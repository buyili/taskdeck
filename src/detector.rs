//! 工程识别：只读特征文件，不执行任何构建命令。

use std::fs;
use std::path::Path;

use crate::model::{Module, ProjectKind};

pub struct Detect {
    pub kind: ProjectKind,
    pub modules: Vec<Module>,
    pub note: String,
}

pub fn detect(root: &Path) -> Detect {
    let pubspec = root.join("pubspec.yaml");
    let gradle_files = ["build.gradle", "build.gradle.kts"];
    let settings_files = ["settings.gradle", "settings.gradle.kts"];

    let has_gradle = gradle_files.iter().any(|f| root.join(f).is_file());
    let has_settings = settings_files.iter().any(|f| root.join(f).is_file());
    let has_manifest = root.join("src").join("main").join("AndroidManifest.xml").is_file();

    // 1. Flutter 优先：pubspec.yaml 内含顶层 flutter 节点。
    if let Ok(text) = fs::read_to_string(&pubspec) {
        if text.lines().any(|line| line.trim_start().starts_with("flutter:")) {
            return Detect {
                kind: ProjectKind::Flutter,
                modules: Vec::new(),
                note: String::new(),
            };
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
        return Detect {
            kind: ProjectKind::Android,
            modules,
            note,
        };
    }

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
        reason.push_str("缺少 pubspec.yaml");
    }
    Detect {
        kind: ProjectKind::Unknown,
        modules: Vec::new(),
        note: reason,
    }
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
