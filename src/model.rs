//! 数据模型：工程、模块、任务动作。

use std::path::PathBuf;

/// 识别出的工程类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectKind {
    Android,
    Flutter,
    Unknown,
}

impl ProjectKind {
    pub fn label(self) -> &'static str {
        match self {
            ProjectKind::Android => "Android",
            ProjectKind::Flutter => "Flutter",
            ProjectKind::Unknown => "未知",
        }
    }

    pub fn is_known(self) -> bool {
        self != ProjectKind::Unknown
    }
}

/// Android 的一个 Gradle 模块。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    /// 带冒号的模块路径，如 `:app`。
    pub name: String,
    /// 应用了 com.android.application，可安装。
    pub installable: bool,
}

/// 一个被管理的工程。
#[derive(Debug, Clone)]
pub struct Project {
    pub id: String,
    /// 用户添加的目录，界面显示与去重都用它。
    pub path: PathBuf,
    /// 实际执行构建的目录。仓库根自己不像工程、特征都在子目录里时（如
    /// `NotifyBridge\AndroidApp`），这里会指向子目录；平常与 `path` 相同。
    pub build_root: PathBuf,
    pub display_name: String,
    pub kind: ProjectKind,
    pub modules: Vec<Module>,
    /// 当前选中的模块（仅 Android 多模块有意义）。
    pub module: Option<String>,
    /// 识别说明：失败原因或多模块提示。
    pub note: String,
}

impl Project {
    /// 构建根与添加路径不一致时，返回子目录名（用于界面提示）。
    pub fn nested_hint(&self) -> Option<String> {
        if self.build_root == self.path {
            return None;
        }
        self.build_root
            .strip_prefix(&self.path)
            .ok()
            .map(|rest| rest.display().to_string())
            .or_else(|| Some(self.build_root.display().to_string()))
    }
    /// 当前模块是否可安装；非 Android 工程返回 false。
    pub fn module_installable(&self) -> bool {
        match &self.module {
            Some(name) => self
                .modules
                .iter()
                .find(|m| &m.name == name)
                .map(|m| m.installable)
                .unwrap_or(false),
            None => self.kind == ProjectKind::Android,
        }
    }
}

/// 预设动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskAction {
    GradleClean,
    GradleDebug,
    GradleRelease,
    GradleInstallDebug,
    GradleInstallRelease,
    FlutterPubGet,
    FlutterClean,
    FlutterRun,
    FlutterApk,
    FlutterAab,
}

impl TaskAction {
    pub fn label(self) -> &'static str {
        match self {
            TaskAction::GradleClean => "清理",
            TaskAction::GradleDebug => "编译 Debug",
            TaskAction::GradleRelease => "编译 Release",
            TaskAction::GradleInstallDebug => "安装 Debug",
            TaskAction::GradleInstallRelease => "安装 Release",
            TaskAction::FlutterPubGet => "获取依赖",
            TaskAction::FlutterClean => "清理",
            TaskAction::FlutterRun => "运行",
            TaskAction::FlutterApk => "编译 APK",
            TaskAction::FlutterAab => "编译 AAB",
        }
    }

    pub fn group(self) -> &'static str {
        match self {
            TaskAction::GradleClean | TaskAction::FlutterClean | TaskAction::FlutterPubGet => "辅助",
            TaskAction::GradleDebug
            | TaskAction::GradleRelease
            | TaskAction::FlutterApk
            | TaskAction::FlutterAab => "构建",
            TaskAction::GradleInstallDebug | TaskAction::GradleInstallRelease => "安装",
            TaskAction::FlutterRun => "运行",
        }
    }

    /// 需要连接设备才能成功。
    pub fn needs_device(self) -> bool {
        matches!(
            self,
            TaskAction::GradleInstallDebug
                | TaskAction::GradleInstallRelease
                | TaskAction::FlutterRun
        )
    }
}

const ANDROID_ACTIONS: &[TaskAction] = &[
    TaskAction::GradleClean,
    TaskAction::GradleDebug,
    TaskAction::GradleRelease,
    TaskAction::GradleInstallDebug,
    TaskAction::GradleInstallRelease,
];

const FLUTTER_ACTIONS: &[TaskAction] = &[
    TaskAction::FlutterPubGet,
    TaskAction::FlutterClean,
    TaskAction::FlutterRun,
    TaskAction::FlutterApk,
    TaskAction::FlutterAab,
];

/// 某工程可用的动作集合（按模块能力裁剪）。
pub fn actions_for(project: &Project) -> Vec<TaskAction> {
    match project.kind {
        ProjectKind::Android => {
            let installable = project.module_installable();
            ANDROID_ACTIONS
                .iter()
                .copied()
                .filter(|a| installable || !a.needs_device())
                .collect()
        }
        ProjectKind::Flutter => FLUTTER_ACTIONS.to_vec(),
        ProjectKind::Unknown => Vec::new(),
    }
}

/// 一条待执行的命令。
#[derive(Debug, Clone)]
pub struct Invocation {
    pub program: String,
    pub args: Vec<String>,
}

impl Invocation {
    /// 供界面展示与日志首行的命令行。
    pub fn display(&self) -> String {
        let mut out = self.program.clone();
        for arg in &self.args {
            out.push(' ');
            if arg.contains(' ') {
                out.push('"');
                out.push_str(arg);
                out.push('"');
            } else {
                out.push_str(arg);
            }
        }
        out
    }
}

/// 把动作翻译成命令。Windows 上批处理入口统一走 `cmd /c`。
pub fn invocation(project: &Project, action: TaskAction) -> Invocation {
    let windows = cfg!(windows);
    match action {
        TaskAction::GradleClean
        | TaskAction::GradleDebug
        | TaskAction::GradleRelease
        | TaskAction::GradleInstallDebug
        | TaskAction::GradleInstallRelease => {
            let task = match action {
                TaskAction::GradleClean => "clean",
                TaskAction::GradleDebug => "assembleDebug",
                TaskAction::GradleRelease => "assembleRelease",
                TaskAction::GradleInstallDebug => "installDebug",
                _ => "installRelease",
            };
            let full = match &project.module {
                Some(module) if task != "clean" => format!("{module}:{task}"),
                Some(module) => format!("{module}:clean"),
                None => task.to_string(),
            };
            if windows {
                Invocation {
                    program: "cmd".to_string(),
                    args: vec!["/c".to_string(), "gradlew.bat".to_string(), full],
                }
            } else {
                Invocation {
                    program: "./gradlew".to_string(),
                    args: vec![full],
                }
            }
        }
        _ => {
            let args: Vec<String> = match action {
                TaskAction::FlutterPubGet => vec!["pub".into(), "get".into()],
                TaskAction::FlutterClean => vec!["clean".into()],
                TaskAction::FlutterRun => vec!["run".into()],
                TaskAction::FlutterApk => vec!["build".into(), "apk".into()],
                _ => vec!["build".into(), "appbundle".into()],
            };
            if windows {
                let mut all = vec!["/c".to_string(), "flutter.bat".to_string()];
                all.extend(args);
                Invocation {
                    program: "cmd".to_string(),
                    args: all,
                }
            } else {
                Invocation {
                    program: "flutter".to_string(),
                    args,
                }
            }
        }
    }
}
