//! 环境检测：只看工具是否可用，不解析版本细节。

use std::path::PathBuf;
use std::process::Command;

use crate::model::{Project, ProjectKind};

#[derive(Debug, Clone, Default)]
pub struct EnvReport {
    pub wrapper: Option<PathBuf>,
    pub java: Option<PathBuf>,
    pub flutter: Option<PathBuf>,
    pub adb: Option<PathBuf>,
    pub android_sdk: Option<PathBuf>,
    /// 检测耗时较长的项（flutter --version）失败原因。
    pub note: String,
}

impl EnvReport {
    pub fn check(project: &Project) -> Self {
        let mut report = EnvReport {
            wrapper: wrapper_path(&project.path),
            java: which("java"),
            flutter: which("flutter"),
            adb: which("adb"),
            android_sdk: android_sdk(&project.path),
            note: String::new(),
        };
        if project.kind == ProjectKind::Flutter && report.flutter.is_none() {
            report.note = "未找到 flutter，可在系统 PATH 中配置 Flutter SDK".to_string();
        }
        report
    }

    /// 返回与某工程相关的缺失项说明。
    pub fn warnings(&self, project: &Project) -> Vec<String> {
        let mut out = Vec::new();
        if project.kind == ProjectKind::Android && self.wrapper.is_none() {
            out.push("缺少 Gradle Wrapper（gradlew.bat），先在工程根目录执行 gradle wrapper".to_string());
        }
        if self.java.is_none() {
            out.push("未找到 JDK（java），Android 构建会失败".to_string());
        }
        if project.kind == ProjectKind::Android && self.android_sdk.is_none() {
            out.push("未配置 Android SDK（ANDROID_HOME / local.properties）".to_string());
        }
        if project.kind == ProjectKind::Flutter && self.flutter.is_none() {
            out.push("未找到 Flutter SDK（flutter）".to_string());
        }
        if self.adb.is_none() {
            out.push("未找到 adb，安装与运行动作不可用".to_string());
        }
        out
    }

    /// 某动作需要的依赖是否齐备。
    pub fn ready(&self, project: &Project, action: crate::model::TaskAction) -> bool {
        let base = match project.kind {
            ProjectKind::Android => self.wrapper.is_some() && self.java.is_some(),
            ProjectKind::Flutter => self.flutter.is_some(),
            ProjectKind::Unknown => false,
        };
        base && (!action.needs_device() || self.adb.is_some())
    }
}

fn wrapper_path(root: &std::path::Path) -> Option<PathBuf> {
    for name in ["gradlew.bat", "gradlew"] {
        let path = root.join(name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

fn android_sdk(root: &std::path::Path) -> Option<PathBuf> {
    for key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(value) = std::env::var_os(key) {
            let path = PathBuf::from(value);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    let local = root.join("local.properties");
    let text = std::fs::read_to_string(local).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("sdk.dir=") {
            let path = PathBuf::from(rest.trim().replace("\\\\", "\\"));
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    None
}

fn which(name: &str) -> Option<PathBuf> {
    let (program, flag) = if cfg!(windows) {
        ("where", name)
    } else {
        ("which", name)
    };
    let output = Command::new(program).arg(flag).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(PathBuf::from)
}
