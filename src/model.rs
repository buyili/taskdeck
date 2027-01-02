//! 数据模型：工程、模块、任务动作。

use std::path::{Path, PathBuf};

/// 识别出的工程类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectKind {
    Android,
    Flutter,
    DotNet,
    Rust,
    Unknown,
}

impl ProjectKind {
    pub fn label(self) -> &'static str {
        match self {
            ProjectKind::Android => "Android",
            ProjectKind::Flutter => "Flutter",
            ProjectKind::DotNet => "C#",
            ProjectKind::Rust => "Rust",
            ProjectKind::Unknown => "未知",
        }
    }

    pub fn is_known(self) -> bool {
        self != ProjectKind::Unknown
    }

    /// 下探子目录时多候选的取舍顺序：能出安装包的移动端工程优先，
    /// 同一档里出现多个就交给用户自己挑。
    pub fn rank(self) -> u8 {
        match self {
            ProjectKind::Android | ProjectKind::Flutter => 0,
            ProjectKind::DotNet | ProjectKind::Rust => 1,
            ProjectKind::Unknown => 9,
        }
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

/// Flutter 工程启用了哪些目标平台。
///
/// 只按根目录下的平台宿主目录判断（`android/`、`web/`、`windows/` …）：
/// `flutter create` 会给每个启用的平台生成一套宿主工程，没有那个目录就构建不出该目标。
/// 这是纯目录事实，不跑 `flutter config`，避免探测时弹控制台窗口。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlutterPlatforms {
    pub android: bool,
    pub web: bool,
    pub windows: bool,
    pub ios: bool,
    pub macos: bool,
    pub linux: bool,
}

impl FlutterPlatforms {
    pub fn any(self) -> bool {
        self.android || self.web || self.windows || self.ios || self.macos || self.linux
    }

    /// 本机（Windows）上真能构建或运行的目标。
    pub fn mobile_or_desktop_here(self) -> bool {
        self.android || self.web || self.windows
    }

    /// 界面标签，顺序按「移动端 → 桌面 → 其它」排。
    pub fn labels(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.android {
            out.push("Android");
        }
        if self.web {
            out.push("Web");
        }
        if self.windows {
            out.push("Windows");
        }
        if self.ios {
            out.push("iOS");
        }
        if self.macos {
            out.push("macOS");
        }
        if self.linux {
            out.push("Linux");
        }
        out
    }
}

/// 运行目标的类别：决定「运行」要不要 adb、占不占设备车道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunTargetKind {
    Windows,
    Web,
    Android,
    Other,
}

/// 「运行」时 `flutter run -d` 后面跟的那个目标。
///
/// 只有 `id` 会进命令；`kind` 用来判断要不要 adb、以及这个工程能不能跑它。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunTarget {
    pub id: String,
    pub name: String,
    pub kind: RunTargetKind,
}

impl RunTarget {
    pub fn new(id: impl Into<String>, name: impl Into<String>, kind: RunTargetKind) -> Self {
        RunTarget {
            id: id.into(),
            name: name.into(),
            kind,
        }
    }

    /// 按钮后缀用的短名：真机 serial 太长，掐到 12 个字符，完整值在 tooltip 里。
    pub fn label(&self) -> String {
        let short: String = self.id.chars().take(12).collect();
        if short.chars().count() < self.id.chars().count() {
            format!("{short}…")
        } else {
            short
        }
    }
}

/// 不跑 `flutter devices` 也能列出来的目标：本机桌面和浏览器。
///
/// 真机 / 模拟器的 id 随插拔变化，只能靠查询拿到，不在这里猜。
pub fn static_targets(platforms: FlutterPlatforms) -> Vec<RunTarget> {
    let mut out = Vec::new();
    if platforms.windows {
        out.push(RunTarget::new(
            "windows",
            "Windows 桌面",
            RunTargetKind::Windows,
        ));
    }
    if platforms.web {
        out.push(RunTarget::new("chrome", "Chrome", RunTargetKind::Web));
    }
    out
}

/// 默认运行目标：Windows 优先，其次 Chrome，Android 留空等用户选。
///
/// Windows 是唯一不用 adb、不用浏览器、不用模拟器就能跑的目标；
/// Android 的 serial 每次插拔都变，写死一个只会跑错设备。
pub fn default_run_target(platforms: FlutterPlatforms) -> Option<RunTarget> {
    static_targets(platforms).into_iter().next()
}

/// 这个平台集合能不能跑某类目标。
pub fn target_fits(platforms: FlutterPlatforms, kind: RunTargetKind) -> bool {
    match kind {
        RunTargetKind::Windows => platforms.windows,
        RunTargetKind::Web => platforms.web,
        RunTargetKind::Android => platforms.android,
        // 认不出类别的（iOS 之类）原样留着，跑不起来时由 flutter 自己报错
        RunTargetKind::Other => true,
    }
}

/// 把配置里存的目标 id 还原成目标；平台已经不支持的（`windows/` 被删）就作废。
pub fn resolve_target(project: &Project, id: &str) -> Option<RunTarget> {
    let id = id.trim();
    if id.is_empty() {
        return None;
    }
    if id == "windows" {
        return project
            .platforms
            .windows
            .then(|| RunTarget::new("windows", "Windows 桌面", RunTargetKind::Windows));
    }
    if matches!(id, "chrome" | "edge" | "web-server") {
        return project
            .platforms
            .web
            .then(|| RunTarget::new(id, id, RunTargetKind::Web));
    }
    // 剩下的当设备 id（真机 / 模拟器 serial）认，工程得带 android/ 宿主目录
    project
        .platforms
        .android
        .then(|| RunTarget::new(id, id, RunTargetKind::Android))
}

/// `flutter devices --machine` 的一条记录，只取用得上的字段。
#[derive(serde::Deserialize)]
struct ProbeDevice {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default, rename = "targetPlatform")]
    target_platform: String,
    #[serde(default, rename = "platformType")]
    platform_type: String,
    #[serde(default = "supported_by_default", rename = "isSupported")]
    supported: bool,
}

fn supported_by_default() -> bool {
    true
}

/// 解析 `flutter devices --machine` 的 stdout。
///
/// 前面可能混着 Flutter 自己的提示行，所以只取第一对方括号之间的 JSON；
/// 解析失败返回一句话原因，界面直接显示，不再猜。
pub fn parse_devices(text: &str) -> Result<Vec<RunTarget>, String> {
    let start = text.find('[').ok_or("flutter devices 没有输出 JSON 列表")?;
    let end = text.rfind(']').ok_or("flutter devices 的输出不完整")?;
    if end < start {
        return Err("flutter devices 的输出不完整".to_string());
    }
    let list: Vec<ProbeDevice> = serde_json::from_str(&text[start..=end])
        .map_err(|error| format!("无法解析 flutter devices 的输出：{error}"))?;
    let mut out: Vec<RunTarget> = Vec::new();
    for device in list {
        if !device.supported || device.id.trim().is_empty() {
            continue;
        }
        if out.iter().any(|known| known.id == device.id) {
            continue;
        }
        let name = if device.name.trim().is_empty() {
            device.id.clone()
        } else {
            device.name.clone()
        };
        out.push(RunTarget {
            kind: kind_of(&device.target_platform, &device.platform_type),
            id: device.id,
            name,
        });
    }
    Ok(out)
}

fn kind_of(target_platform: &str, platform_type: &str) -> RunTargetKind {
    let target = target_platform.to_ascii_lowercase();
    if target.starts_with("android") {
        return RunTargetKind::Android;
    }
    if target.starts_with("web") {
        return RunTargetKind::Web;
    }
    if target.starts_with("windows") {
        return RunTargetKind::Windows;
    }
    // targetPlatform 缺字段时退回 platformType
    match platform_type {
        "web" => RunTargetKind::Web,
        "mobile" => RunTargetKind::Android,
        "desktop" if cfg!(windows) => RunTargetKind::Windows,
        _ => RunTargetKind::Other,
    }
}

/// `adb devices -l` 里的一台设备。
///
/// 只留安装用得上的三样：序列号（`adb -s` 要它）、型号（给人看）、状态
/// （`unauthorized` / `offline` 的设备装不上，只列出来让用户知道为什么少了一台）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbDevice {
    pub serial: String,
    /// `model:` 字段，没有就是空串；下划线换成空格。
    pub model: String,
    /// adb 报的状态原文，例如 `device`、`unauthorized`、`offline`。
    pub state: String,
}

impl AdbDevice {
    /// 可安装：adb 报的是 `device`。未授权、离线、恢复模式都装不上。
    pub fn ready(&self) -> bool {
        self.state.eq_ignore_ascii_case("device")
    }

    /// 下拉与状态行里的名字：有型号就写型号，再带上序列号便于区分同型号的两台。
    pub fn label(&self) -> String {
        if self.model.trim().is_empty() {
            self.serial.clone()
        } else {
            format!("{}（{}）", self.model, self.serial)
        }
    }

    /// 状态的中文说法：`unauthorized` / `offline` 这类要解释一下，否则用户不知道去哪授权。
    pub fn state_label(&self) -> &'static str {
        match self.state.to_ascii_lowercase().as_str() {
            "device" => "已连接",
            "unauthorized" => "未授权",
            "offline" => "离线",
            "bootloader" => "fastboot 模式",
            "recovery" => "恢复模式",
            "authorizing" => "等待授权",
            _ => "不可用",
        }
    }
}

/// adb 会认的状态词。只认这些，是为了把 `adb server version …` 这类提示行挡在外面：
/// 它们的第二个词（`server`）不在表里，不会被当成设备。
const ADB_STATES: &[&str] = &[
    "device",
    "offline",
    "unauthorized",
    "bootloader",
    "recovery",
    "sideload",
    "authorizing",
    "connecting",
    "no",
    "unknown",
];

/// 解析 `adb devices -l` 的输出。
///
/// 表头 `List of devices attached`、`* daemon not running…` 这类噪声行直接跳过；
/// 一行一台设备，格式是 `序列号 状态 [product:… model:… device:… transport_id:…]`。
pub fn parse_adb_devices(text: &str) -> Vec<AdbDevice> {
    let mut out: Vec<AdbDevice> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with("List of devices") {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let Some(state) = parts.next() else { continue };
        if !ADB_STATES.iter().any(|known| state.eq_ignore_ascii_case(known)) {
            continue;
        }
        let model = parts
            .filter_map(|field| field.strip_prefix("model:"))
            .next()
            .map(|value| value.replace('_', " "))
            .unwrap_or_default();
        if out.iter().any(|known| known.serial == serial) {
            continue;
        }
        out.push(AdbDevice {
            serial: serial.to_string(),
            model,
            state: state.to_string(),
        });
    }
    out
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
    /// 构建入口文件名（仅 C#/.NET：`.csproj` 或 `.sln`，相对 `build_root`）。
    pub entry: Option<String>,
    /// 识别说明：失败原因或多模块提示。
    pub note: String,
    /// 父工程 id：由容器带出的子工程指向父；顶层为 `None`。
    pub parent: Option<String>,
    /// 由容器自动带出、不写进配置的项：删父即消失，不能单独移除。
    pub implicit: bool,
    /// 目录本身不是工程、工程全在子目录里（多候选）：这里是子工程数量，
    /// 界面把它显示成可折叠的分组行，没有按钮组、没有状态点。0 表示这行本身就是工程。
    pub child_count: usize,
    /// 目标平台（仅 Flutter 有意义，按平台宿主目录扫出来）。
    pub platforms: FlutterPlatforms,
    /// 「运行」用的目标（仅 Flutter 有意义）：`flutter run -d <id>` 里的 `<id>`。
    /// 没有就是还没定，界面让用户先选，命令也不带 `-d`。
    pub run_target: Option<RunTarget>,
    /// 识别出可以直接跑的入口。目前只有 C#/.NET 用到：`OutputType` 是 Exe / WinExe
    /// 或 Web 工程才有「运行」按钮，类库和 `.sln` 入口只构建不给运行。
    pub runnable: bool,
    /// 「安装」的目标设备序列号（`adb -s <serial>`）。只存序列号，
    /// 设备拔掉后照样留着，下次插上还是它；`None` 表示不指定，交给 Gradle 装到所有设备。
    pub install_device: Option<String>,
}

impl Project {
    /// 这行只是个分组（工程都在子目录里），没有可执行的按钮。
    pub fn is_container(&self) -> bool {
        self.child_count > 0
    }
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

    /// 这个动作在这个工程上是否真的要用 adb。
    ///
    /// `flutter run -d windows` / `-d chrome` 是本机进程，不碰 adb：
    /// 纯桌面或 Web 的 Flutter 工程不该因为没装 adb 就被锁住「运行」，
    /// 也不该去和设备车道抢位。
    pub fn action_needs_device(&self, action: TaskAction) -> bool {
        if !action.needs_device() {
            return false;
        }
        if action == TaskAction::FlutterRun && self.kind == ProjectKind::Flutter {
            return match &self.run_target {
                Some(target) => target.kind == RunTargetKind::Android,
                // 还没定目标时按保守处理：可能要去连真机
                None => true,
            };
        }
        true
    }
}

/// 预设动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskAction {
    Custom,
    GradleClean,
    GradleDebug,
    GradleRelease,
    GradleInstallDebug,
    GradleInstallRelease,
    GradleInstallDebugAndOpen,
    GradleInstallReleaseAndOpen,
    FlutterPubGet,
    FlutterClean,
    FlutterRun,
    FlutterApk,
    FlutterAab,
    FlutterWeb,
    FlutterWindows,
    DotnetClean,
    DotnetBuildDebug,
    DotnetBuildRelease,
    DotnetRun,
    DotnetRunRelease,
    DotnetPublish,
    CargoClean,
    CargoBuildDebug,
    CargoBuildRelease,
    CargoRun,
}

impl TaskAction {
    pub fn label(self) -> &'static str {
        match self {
            TaskAction::Custom => "自定义命令",
            TaskAction::GradleClean => "清理",
            TaskAction::GradleDebug => "编译 Debug",
            TaskAction::GradleRelease => "编译 Release",
            TaskAction::GradleInstallDebug => "安装 Debug",
            TaskAction::GradleInstallRelease => "安装 Release",
            TaskAction::GradleInstallDebugAndOpen => "安装 Debug 并打开",
            TaskAction::GradleInstallReleaseAndOpen => "安装 Release 并打开",
            TaskAction::FlutterPubGet => "获取依赖",
            TaskAction::FlutterClean => "清理",
            TaskAction::FlutterRun => "运行",
            TaskAction::FlutterApk => "编译 APK",
            TaskAction::FlutterAab => "编译 AAB",
            TaskAction::FlutterWeb => "编译 Web",
            TaskAction::FlutterWindows => "编译 Windows",
            TaskAction::DotnetClean => "清理",
            TaskAction::DotnetBuildDebug => "编译 Debug",
            TaskAction::DotnetBuildRelease => "编译 Release",
            TaskAction::DotnetRun => "运行 Debug",
            TaskAction::DotnetRunRelease => "运行 Release",
            TaskAction::DotnetPublish => "发布 Release",
            TaskAction::CargoClean => "清理",
            TaskAction::CargoBuildDebug => "编译 Debug",
            TaskAction::CargoBuildRelease => "编译 Release",
            TaskAction::CargoRun => "运行",
        }
    }

    pub fn group(self) -> &'static str {
        match self {
            TaskAction::Custom => "自定义命令",
            TaskAction::GradleClean
            | TaskAction::FlutterClean
            | TaskAction::FlutterPubGet
            | TaskAction::DotnetClean
            | TaskAction::CargoClean => "辅助",
            TaskAction::GradleDebug
            | TaskAction::GradleRelease
            | TaskAction::DotnetBuildDebug
            | TaskAction::DotnetBuildRelease
            | TaskAction::CargoBuildDebug
            | TaskAction::CargoBuildRelease
            | TaskAction::FlutterApk
            | TaskAction::FlutterAab
            | TaskAction::FlutterWeb
            | TaskAction::FlutterWindows => "构建",
            TaskAction::GradleInstallDebug
            | TaskAction::GradleInstallRelease
            | TaskAction::GradleInstallDebugAndOpen
            | TaskAction::GradleInstallReleaseAndOpen => "安装",
            TaskAction::FlutterRun | TaskAction::CargoRun => "运行",
            TaskAction::DotnetRun | TaskAction::DotnetRunRelease => "运行",
            TaskAction::DotnetPublish => "发布",
        }
    }

    /// 需要连接设备才能成功。
    pub fn needs_device(self) -> bool {
        matches!(
            self,
            TaskAction::GradleInstallDebug
                | TaskAction::GradleInstallRelease
                | TaskAction::GradleInstallDebugAndOpen
                | TaskAction::GradleInstallReleaseAndOpen
                | TaskAction::FlutterRun
        )
    }

    /// 安装类动作装的是哪一档产物：对应 `build/outputs/apk/<模式>` 那个目录。
    /// 「并打开」两枚与普通安装同一档，缺 APK 禁用、按设备安装的逻辑都按它走。
    pub fn install_mode(self) -> Option<&'static str> {
        match self {
            TaskAction::GradleInstallDebug | TaskAction::GradleInstallDebugAndOpen => Some("debug"),
            TaskAction::GradleInstallRelease | TaskAction::GradleInstallReleaseAndOpen => {
                Some("release")
            }
            _ => None,
        }
    }

    /// 安装成功后要不要接着把应用拉起来（「安装并打开」两枚按钮）。
    pub fn opens_after_install(self) -> bool {
        matches!(
            self,
            TaskAction::GradleInstallDebugAndOpen | TaskAction::GradleInstallReleaseAndOpen
        )
    }

    /// 会常驻、要按键交互的动作：放独立控制台窗口里跑（`flutter run` 按 r 热重载、q 退出）。
    ///
    /// 判据直接用分组：以后再加「运行」类动作自动跟着走，不用回来补一行。
    pub fn wants_terminal(self) -> bool {
        self.is_run()
    }

    /// 常驻的「运行」类动作：这类工程才给「重启」按钮——先停旧进程再起新的。
    ///
    /// 和 [`TaskAction::wants_terminal`] 同一个判据，抽成独立方法是为了界面与
    /// 重启调度共用一处定义，别在两边各写一遍 `group() == "运行"`。
    pub fn is_run(self) -> bool {
        self.group() == "运行"
    }

    /// 「重启」按钮的文案。C# 有 Debug / Release 两档运行，两枚按钮得带上配置才分得清。
    pub fn restart_label(self) -> &'static str {
        match self {
            TaskAction::DotnetRun => "重启 Debug",
            TaskAction::DotnetRunRelease => "重启 Release",
            _ => "重启",
        }
    }
}

/// 用户为单个工程配置的扩展命令。参数作为独立 argv 传递，不经过 shell。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CustomCommand {
    pub id: u64,
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
}

/// 把界面里的参数文本拆成 argv；引号仅用于包含空格的单个参数，不做 shell 展开。
pub fn parse_arguments(text: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                current.push('"');
                started = true;
            }
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            _ => {
                current.push(ch);
                started = true;
            }
        }
    }
    if quoted {
        return Err("参数里的双引号没有闭合".to_string());
    }
    if started {
        args.push(current);
    }
    Ok(args)
}

pub fn format_arguments(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.chars().any(char::is_whitespace) || arg.contains('"') {
                format!("\"{}\"", arg.replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const ANDROID_ACTIONS: &[TaskAction] = &[
    TaskAction::GradleClean,
    TaskAction::GradleDebug,
    TaskAction::GradleRelease,
    TaskAction::GradleInstallDebug,
    TaskAction::GradleInstallDebugAndOpen,
    TaskAction::GradleInstallRelease,
    TaskAction::GradleInstallReleaseAndOpen,
];

const FLUTTER_COMMON: &[TaskAction] = &[TaskAction::FlutterPubGet, TaskAction::FlutterClean];

/// Flutter 的动作按「启用了哪些平台」长出来：没 `android/` 就不该有 APK 按钮。
fn flutter_actions(platforms: FlutterPlatforms) -> Vec<TaskAction> {
    let mut out = FLUTTER_COMMON.to_vec();
    if platforms.mobile_or_desktop_here() {
        out.push(TaskAction::FlutterRun);
    }
    if platforms.android {
        out.push(TaskAction::FlutterApk);
        out.push(TaskAction::FlutterAab);
    }
    if platforms.web {
        out.push(TaskAction::FlutterWeb);
    }
    if platforms.windows {
        out.push(TaskAction::FlutterWindows);
    }
    out
}

const DOTNET_ACTIONS: &[TaskAction] = &[
    TaskAction::DotnetClean,
    TaskAction::DotnetBuildDebug,
    TaskAction::DotnetBuildRelease,
    TaskAction::DotnetRun,
    TaskAction::DotnetRunRelease,
    TaskAction::DotnetPublish,
];

/// Rust 动作。「运行」只在识别出可执行目标时出现：纯库、虚拟工作区跑 `cargo run`
/// 只会报 "could not determine which binary to run"。
const RUST_ACTIONS: &[TaskAction] = &[
    TaskAction::CargoClean,
    TaskAction::CargoBuildDebug,
    TaskAction::CargoBuildRelease,
    TaskAction::CargoRun,
];

/// 某工程可用的动作集合（按模块能力、平台支持裁剪）。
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
        ProjectKind::Flutter => flutter_actions(project.platforms),
        ProjectKind::DotNet => DOTNET_ACTIONS
            .iter()
            .copied()
            // 类库和 `.sln` 入口跑 `dotnet run` 只会报 "project is not runnable"，
            // 和 Rust 的纯库工程一样，不给运行按钮。
            .filter(|a| !a.is_run() || project.runnable)
            .collect(),
        ProjectKind::Rust => RUST_ACTIONS
            .iter()
            .copied()
            .filter(|a| *a != TaskAction::CargoRun || project.entry.is_some())
            .collect(),
        ProjectKind::Unknown => Vec::new(),
    }
}

/// 一处构建产物的所在目录，界面「产物」分组点一下就用资源管理器打开。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub label: &'static str,
    pub path: PathBuf,
    /// 目录里若只有一层框架子目录（.NET 的 `bin\Debug\net8.0-…`）就再下探一层。
    pub refine: bool,
}

/// `.NET` 的 `bin\Debug` 下面还有一层 TFM 目录，进去才是 exe；能下探就下探。
pub fn refine_artifact(artifact: &Artifact) -> PathBuf {
    if !artifact.refine {
        return artifact.path.clone();
    }
    let Ok(entries) = std::fs::read_dir(&artifact.path) else {
        return artifact.path.clone();
    };
    let dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .map(|entry| entry.path())
        .collect();
    match dirs.len() {
        1 => dirs
            .into_iter()
            .next()
            .unwrap_or_else(|| artifact.path.clone()),
        _ => artifact.path.clone(),
    }
}

/// Android 模块自己的目录：`:app` → `<根>/app`，`:feature:chat` → `<根>/feature/chat`，
/// 没有模块（单模块工程）就是构建根。
pub fn android_module_dir(project: &Project) -> PathBuf {
    match &project.module {
        Some(module) => {
            let mut path = project.build_root.clone();
            for part in module
                .trim_start_matches(':')
                .split(':')
                .filter(|part| !part.is_empty())
            {
                path.push(part);
            }
            path
        }
        None => project.build_root.clone(),
    }
}

/// 某个构建模式（`debug` / `release`）下已经生成的主 APK。
///
/// 按设备安装走 `adb install`，要的是现成的包，所以只找构建目录里已有的：
/// 目录里可能还混着 `androidTest` 的包与拆分包，优先 `<模块>-<模式>.apk` 这个通用包，
/// 没有就取排序第一个。一个都没生成时返回 `None`，由界面提示先编译。
pub fn install_apk(project: &Project, mode: &str) -> Option<PathBuf> {
    if project.kind != ProjectKind::Android {
        return None;
    }
    let module_dir = android_module_dir(project);
    let dir = module_dir
        .join("build")
        .join("outputs")
        .join("apk")
        .join(mode);
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_file()).unwrap_or(false))
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.to_ascii_lowercase().ends_with(".apk"))
        .filter(|name| !name.to_ascii_lowercase().contains("androidtest"))
        .collect();
    names.sort();
    // 先认 `<模块>-<模式>.apk` 这个通用包（`app-debug.apk`）：拆分包
    // （`app-arm64-v8a-debug.apk`）单独装进去是装不全的，只在没有通用包时才退而求其次。
    let module_name = module_dir
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let exact = format!("{module_name}-{}.apk", mode.to_ascii_lowercase());
    let preferred = format!("-{}.apk", mode.to_ascii_lowercase());
    let found = names
        .iter()
        .find(|name| name.to_ascii_lowercase() == exact)
        .or_else(|| {
            names
                .iter()
                .find(|name| name.to_ascii_lowercase().ends_with(&preferred))
        })
        .or_else(|| names.first())?;
    Some(dir.join(found))
}

/// 某工程构建后会写出的目录。目录可能还没生成（没构建过），由界面按需提示。
pub fn artifacts_for(project: &Project) -> Vec<Artifact> {
    let root = project.build_root.clone();
    match project.kind {
        ProjectKind::Android => {
            let outputs = android_module_dir(project)
                .join("build")
                .join("outputs")
                .join("apk");
            vec![
                Artifact {
                    label: "Debug 产物",
                    path: outputs.join("debug"),
                    refine: false,
                },
                Artifact {
                    label: "Release 产物",
                    path: outputs.join("release"),
                    refine: false,
                },
            ]
        }
        ProjectKind::Flutter => {
            let mut out = Vec::new();
            if project.platforms.android {
                // `flutter build apk [--debug]` 两种模式的包都写进 flutter-apk 一个目录
                // （`app-debug.apk` 与 `app-release.apk` 并排），拆成两枚按钮只会指向
                // 同一处，就在这里把模式写进文案，只留一枚。
                out.push(Artifact {
                    label: "APK 目录（含 debug 与 release）",
                    path: root
                        .join("build")
                        .join("app")
                        .join("outputs")
                        .join("flutter-apk"),
                    refine: false,
                });
                // AAB 按模式分目录，debug / release 各一枚。
                out.push(Artifact {
                    label: "AAB Debug 目录",
                    path: root
                        .join("build")
                        .join("app")
                        .join("outputs")
                        .join("bundle")
                        .join("debug"),
                    refine: false,
                });
                out.push(Artifact {
                    label: "AAB Release 目录",
                    path: root
                        .join("build")
                        .join("app")
                        .join("outputs")
                        .join("bundle")
                        .join("release"),
                    refine: false,
                });
            }
            if project.platforms.web {
                // web 的 debug / release 都写在 build\web，没有模式子目录。
                out.push(Artifact {
                    label: "Web 目录",
                    path: root.join("build").join("web"),
                    refine: false,
                });
            }
            if project.platforms.windows {
                // `flutter run -d windows` 落 Debug，`flutter build windows` 落 Release，
                // 两处只差模式的最后一层目录。
                out.push(Artifact {
                    label: "Windows Debug 目录",
                    path: flutter_windows_output(&root, "Debug"),
                    refine: false,
                });
                out.push(Artifact {
                    label: "Windows Release 目录",
                    path: flutter_windows_output(&root, "Release"),
                    refine: false,
                });
            }
            out
        }
        ProjectKind::DotNet => vec![
            Artifact {
                label: "Debug 产物",
                path: root.join("bin").join("Debug"),
                refine: true,
            },
            Artifact {
                label: "Release 产物",
                path: root.join("bin").join("Release"),
                refine: true,
            },
        ],
        ProjectKind::Rust => vec![
            Artifact {
                label: "Debug 产物",
                path: root.join("target").join("debug"),
                refine: false,
            },
            Artifact {
                label: "Release 产物",
                path: root.join("target").join("release"),
                refine: false,
            },
        ],
        ProjectKind::Unknown => Vec::new(),
    }
}

/// Flutter 桌面产物目录：新版多一层架构（`windows\x64\runner\Release`），
/// 旧版没有那层。两边都不存在时给新版路径，等用户构建后再看。
///
/// `mode` 是最后一层构建模式目录名：`flutter run -d windows` 落 `Debug`，
/// `flutter build windows` 落 `Release`，其余规则两种模式一致。
fn flutter_windows_output(root: &Path, mode: &str) -> PathBuf {
    let x64 = root
        .join("build")
        .join("windows")
        .join("x64")
        .join("runner")
        .join(mode);
    let flat = root.join("build").join("windows").join("runner").join(mode);
    if !x64.is_dir() && flat.is_dir() {
        flat
    } else {
        x64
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

    /// 在独立控制台窗口里执行的那一行。
    ///
    /// 窗口本身已经是 `cmd` 开的批处理，所以原来的 `cmd /c` 要剥掉，
    /// 否则会套成 `cmd /c cmd /c …`；其余参数照原样拼回去。
    pub fn console_command(&self) -> String {
        let tokens: Vec<String> = if self.program.eq_ignore_ascii_case("cmd")
            && self
                .args
                .first()
                .map(|first| first.eq_ignore_ascii_case("/c"))
                .unwrap_or(false)
        {
            self.args[1..].to_vec()
        } else {
            let mut all = vec![self.program.clone()];
            all.extend(self.args.iter().cloned());
            all
        };
        quote_join(&tokens)
    }
}

/// 按含空格加引号的规则拼一行命令。批处理入口里 `&`、`|` 这类字符不进参数，不用额外转义。
fn quote_join(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|token| {
            if token.contains(' ') {
                format!("\"{token}\"")
            } else {
                token.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// 把动作翻译成命令。Windows 上批处理入口统一走 `cmd /c`。
/// `dotnet` 为空时用 PATH 上的 `dotnet`（设置里手动挑的路径由调用方传入）。
pub fn invocation_with(project: &Project, action: TaskAction, dotnet: Option<&Path>) -> Invocation {
    let windows = cfg!(windows);
    match action {
        TaskAction::GradleClean
        | TaskAction::GradleDebug
        | TaskAction::GradleRelease
        | TaskAction::GradleInstallDebug
        | TaskAction::GradleInstallRelease
        | TaskAction::GradleInstallDebugAndOpen
        | TaskAction::GradleInstallReleaseAndOpen => {
            // 指定了安装设备就绕开 Gradle：AGP 的 install 任务会装到所有已连接设备，
            // 没有选设备的入口；`adb -s <serial> install` 才是精确落到某一台。
            if let (Some(mode), Some(serial)) = (action.install_mode(), project.install_device.as_deref()) {
                if let Some(apk) = install_apk(project, mode) {
                    return Invocation {
                        program: "adb".to_string(),
                        args: vec![
                            "-s".to_string(),
                            serial.to_string(),
                            "install".to_string(),
                            "-r".to_string(),
                            "-t".to_string(),
                            apk.display().to_string(),
                        ],
                    };
                }
            }
            let task = match action {
                TaskAction::GradleClean => "clean",
                TaskAction::GradleDebug => "assembleDebug",
                TaskAction::GradleRelease => "assembleRelease",
                TaskAction::GradleInstallDebug | TaskAction::GradleInstallDebugAndOpen => {
                    "installDebug"
                }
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
        TaskAction::DotnetRun | TaskAction::DotnetRunRelease => {
            // `dotnet run` 不认位置参数：工程要写成 `--project <入口>`，否则会被当成
            // 传给应用本身的参数。不写 `-c` 就是 Debug，Release 那枚显式带上。
            let mut args: Vec<String> = vec!["run".to_string()];
            if action == TaskAction::DotnetRunRelease {
                args.push("-c".to_string());
                args.push("Release".to_string());
            }
            if let Some(entry) = &project.entry {
                args.push("--project".to_string());
                args.push(entry.clone());
            }
            Invocation {
                program: dotnet
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "dotnet".to_string()),
                args,
            }
        }
        TaskAction::DotnetClean
        | TaskAction::DotnetBuildDebug
        | TaskAction::DotnetBuildRelease
        | TaskAction::DotnetPublish => {
            let mut args: Vec<String> = vec![match action {
                TaskAction::DotnetClean => "clean",
                TaskAction::DotnetPublish => "publish",
                _ => "build",
            }
            .to_string()];
            if let Some(entry) = &project.entry {
                args.push(entry.clone());
            }
            if action != TaskAction::DotnetClean {
                args.push("-c".to_string());
                args.push(
                    match action {
                        TaskAction::DotnetBuildDebug => "Debug",
                        _ => "Release",
                    }
                    .to_string(),
                );
            }
            // dotnet 是 exe，不用 cmd 包一层；进程创建时隐藏控制台窗口。
            Invocation {
                program: dotnet
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| "dotnet".to_string()),
                args,
            }
        }
        TaskAction::CargoClean
        | TaskAction::CargoBuildDebug
        | TaskAction::CargoBuildRelease
        | TaskAction::CargoRun => {
            let mut args: Vec<String> = Vec::new();
            match action {
                TaskAction::CargoClean => args.push("clean".to_string()),
                TaskAction::CargoBuildDebug => args.push("build".to_string()),
                TaskAction::CargoBuildRelease => {
                    args.push("build".to_string());
                    args.push("--release".to_string());
                }
                _ => {
                    args.push("run".to_string());
                    // 一个工程里可能有多个 bin，明确指定，别让 cargo 反问要跑哪个。
                    if let Some(entry) = &project.entry {
                        args.push("--bin".to_string());
                        args.push(entry.clone());
                    }
                }
            }
            // cargo 是 exe，不用 cmd 包一层；进程创建时隐藏控制台窗口。
            Invocation {
                program: "cargo".to_string(),
                args,
            }
        }
        _ => {
            let args: Vec<String> = match action {
                TaskAction::FlutterPubGet => vec!["pub".into(), "get".into()],
                TaskAction::FlutterClean => vec!["clean".into()],
                TaskAction::FlutterRun => {
                    // 带上目标：不带 `-d` 时设备多于一台，flutter 会问「选哪个」，
                    // 而 TaskDeck 的 stdin 是空的，那个提问会一直挂着。
                    let mut run = vec!["run".to_string()];
                    if let Some(target) = &project.run_target {
                        run.push("-d".to_string());
                        run.push(target.id.clone());
                    }
                    run
                }
                TaskAction::FlutterApk => vec!["build".into(), "apk".into()],
                TaskAction::FlutterWeb => vec!["build".into(), "web".into()],
                TaskAction::FlutterWindows => vec!["build".into(), "windows".into()],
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

#[cfg(test)]
mod tests {
    use super::*;

    fn project(kind: ProjectKind, entry: Option<&str>) -> Project {
        Project {
            id: "d:\\demo".to_string(),
            path: PathBuf::from("D:\\demo"),
            build_root: PathBuf::from("D:\\demo"),
            display_name: "demo".to_string(),
            kind,
            modules: Vec::new(),
            module: None,
            entry: entry.map(|value| value.to_string()),
            note: String::new(),
            parent: None,
            implicit: false,
            child_count: 0,
            platforms: FlutterPlatforms::default(),
            run_target: None,
            // 测试里按入口后缀近似：.csproj 当可运行，类库那种情况由单测手动改回 false
            runnable: kind == ProjectKind::DotNet
                && entry
                    .map(|value| value.to_lowercase().ends_with(".csproj"))
                    .unwrap_or(false),
            install_device: None,
        }
    }

    fn flutter_with(platforms: FlutterPlatforms) -> Project {
        let mut demo = project(ProjectKind::Flutter, None);
        demo.platforms = platforms;
        demo.run_target = default_run_target(platforms);
        demo
    }

    #[test]
    fn dotnet_build_carries_entry_and_configuration() {
        let demo = project(ProjectKind::DotNet, Some("App.csproj"));
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetBuildDebug, None).display(),
            "dotnet build App.csproj -c Debug"
        );
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetPublish, None).display(),
            "dotnet publish App.csproj -c Release"
        );
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetClean, None).display(),
            "dotnet clean App.csproj"
        );
    }

    #[test]
    fn dotnet_actions_have_no_device_requirement() {
        for action in DOTNET_ACTIONS {
            assert!(!action.needs_device(), "{} 不该要求设备", action.label());
        }
        // 可运行的工程给全套动作；类库少一枚「运行」
        assert_eq!(
            DOTNET_ACTIONS.len(),
            actions_for(&project(ProjectKind::DotNet, Some("App.csproj"))).len()
        );
        assert!(!actions_for(&project(ProjectKind::DotNet, None)).contains(&TaskAction::DotnetRun));
    }

    /// 两档运行各自一条命令：Debug 是默认配置，Release 显式带 `-c Release`。
    #[test]
    fn dotnet_run_release_uses_the_release_configuration() {
        let demo = project(ProjectKind::DotNet, Some("App.csproj"));
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetRunRelease, None).display(),
            "dotnet run -c Release --project App.csproj"
        );
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetRunRelease, Some(Path::new("D:\\SDK\\dotnet.exe")))
                .display(),
            "D:\\SDK\\dotnet.exe run -c Release --project App.csproj"
        );
    }

    /// 两档运行并排，按钮文案与重启文案都要分得清是谁。
    #[test]
    fn the_two_dotnet_run_buttons_are_told_apart() {
        assert_eq!(TaskAction::DotnetRun.label(), "运行 Debug");
        assert_eq!(TaskAction::DotnetRunRelease.label(), "运行 Release");
        assert_eq!(TaskAction::DotnetRun.restart_label(), "重启 Debug");
        assert_eq!(TaskAction::DotnetRunRelease.restart_label(), "重启 Release");
        // 只有 C# 有两档，别的照旧一枚「重启」
        assert_eq!(TaskAction::FlutterRun.restart_label(), "重启");
        assert_eq!(TaskAction::CargoRun.restart_label(), "重启");
    }

    /// 运行走 `--project`：`dotnet run` 不吃位置参数，写错会当成传给应用的参数。
    #[test]
    fn dotnet_run_points_at_the_project() {
        let demo = project(ProjectKind::DotNet, Some("App.csproj"));
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetRun, None).display(),
            "dotnet run --project App.csproj"
        );
        // 设置里挑了 dotnet.exe 时照样用它
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetRun, Some(Path::new("D:\\SDK\\dotnet.exe")))
                .display(),
            "D:\\SDK\\dotnet.exe run --project App.csproj"
        );
        // 没识别出入口时退回裸 run，由 dotnet 在当前目录里自己找
        assert_eq!(
            invocation_with(&project(ProjectKind::DotNet, None), TaskAction::DotnetRun, None)
                .display(),
            "dotnet run"
        );
    }

    /// Rust 的纯库、C# 的类库与 .sln 入口都不给运行：跑起来只会报错。
    #[test]
    fn library_and_solution_entries_have_no_run_button() {
        let mut library = project(ProjectKind::DotNet, Some("Lib.csproj"));
        library.runnable = false;
        let actions = actions_for(&library);
        assert!(!actions.contains(&TaskAction::DotnetRun));
        assert!(!actions.contains(&TaskAction::DotnetRunRelease));
        assert!(actions.contains(&TaskAction::DotnetBuildDebug), "类库仍要能编译");

        let solution = project(ProjectKind::DotNet, Some("App.sln"));
        let actions = actions_for(&solution);
        assert!(!actions.contains(&TaskAction::DotnetRun));
        assert!(!actions.contains(&TaskAction::DotnetRunRelease));
        assert!(!solution.runnable, ".sln 只能构建不能运行");
    }

    #[test]
    fn dotnet_without_entry_still_builds() {
        let demo = project(ProjectKind::DotNet, None);
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetBuildRelease, None).display(),
            "dotnet build -c Release"
        );
    }

    #[test]
    fn adb_devices_parse_skips_noise_and_marks_state() {
        // 真机输出的形状：表头 + 每行「序列号 状态 [model:…]」，前后可能混着 adb 自己的提示
        let text = "* daemon not running; starting now at tcp:5037\n\
                    * daemon started successfully\n\
                    List of devices attached\n\
                    R58M12ABCDE            device product:beyond1ltexx model:SM_G991B device:beyond1 transport_id:3\n\
                    emulator-5554          offline\n\
                    192.168.1.5:5555       unauthorized\n\
                    \n\
                    adb server version (41) doesn't match this client (40)\n";
        let devices = parse_adb_devices(text);
        let serials: Vec<&str> = devices.iter().map(|d| d.serial.as_str()).collect();
        assert_eq!(
            serials,
            vec!["R58M12ABCDE", "emulator-5554", "192.168.1.5:5555"]
        );
        assert_eq!(devices[0].model, "SM G991B");
        assert_eq!(devices[0].label(), "SM G991B（R58M12ABCDE）");
        assert!(devices[0].ready());
        // 没授权 / 离线的设备列出来但不算可用，界面拿它解释为什么少一台
        assert!(!devices[1].ready());
        assert_eq!(devices[1].state_label(), "离线");
        assert_eq!(devices[2].state_label(), "未授权");
        assert_eq!(devices[2].label(), "192.168.1.5:5555");
        // 空输出与纯噪声都不算设备
        assert!(parse_adb_devices("").is_empty());
        assert!(parse_adb_devices("List of devices attached\n\n").is_empty());
    }

    /// 选了设备就走 `adb -s <serial> install`：Gradle 的 install 任务没有选设备的口子。
    #[test]
    fn install_to_a_chosen_device_goes_through_adb() {
        let root = std::env::temp_dir().join(format!("td-install-apk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let apk_dir = root
            .join("app")
            .join("build")
            .join("outputs")
            .join("apk")
            .join("debug");
        std::fs::create_dir_all(&apk_dir).expect("建产物目录");
        std::fs::write(apk_dir.join("app-debug.apk"), b"x").expect("写 APK");
        // 测试包与拆分包都不该被选中
        std::fs::write(apk_dir.join("app-debug-androidTest.apk"), b"x").expect("写测试包");
        std::fs::write(apk_dir.join("app-arm64-v8a-debug.apk"), b"x").expect("写拆分包");

        let mut demo = project(ProjectKind::Android, None);
        demo.path = root.clone();
        demo.build_root = root.clone();
        demo.module = Some(":app".to_string());
        demo.install_device = Some("emulator-5554".to_string());
        assert_eq!(
            install_apk(&demo, "debug"),
            Some(apk_dir.join("app-debug.apk"))
        );
        assert_eq!(
            invocation_with(&demo, TaskAction::GradleInstallDebug, None).display(),
            format!(
                "adb -s emulator-5554 install -r -t {}",
                apk_dir.join("app-debug.apk").display()
            )
        );
        // 另一档的包还没编译：不被借去用，退回 Gradle 的原命令
        assert!(install_apk(&demo, "release").is_none());
        assert_eq!(
            invocation_with(&demo, TaskAction::GradleInstallRelease, None).display(),
            "cmd /c gradlew.bat :app:installRelease"
        );

        // 不指定设备时保持老行为：Gradle 自己装到所有已连接设备
        demo.install_device = None;
        assert_eq!(
            invocation_with(&demo, TaskAction::GradleInstallDebug, None).display(),
            "cmd /c gradlew.bat :app:installDebug"
        );
        // 非 Android 工程不去找 APK
        assert!(install_apk(&project(ProjectKind::Flutter, None), "debug").is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    /// 「安装 Debug 并打开 / 安装 Release 并打开」：安装命令与对应安装动作完全一致，
    /// 只有这两枚在安装成功后接着拉起应用；Library 模块照样没有这组按钮。
    #[test]
    fn install_and_open_reuses_install_command_and_marks_open_after_install() {
        let root = std::env::temp_dir().join(format!("td-install-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let apk_root = root.join("app").join("build").join("outputs").join("apk");
        std::fs::create_dir_all(apk_root.join("debug")).expect("建 debug 产物目录");
        std::fs::create_dir_all(apk_root.join("release")).expect("建 release 产物目录");
        let debug_apk = apk_root.join("debug").join("app-debug.apk");
        let release_apk = apk_root.join("release").join("app-release.apk");
        std::fs::write(&debug_apk, b"x").expect("写 debug APK");
        std::fs::write(&release_apk, b"x").expect("写 release APK");

        let mut demo = project(ProjectKind::Android, None);
        demo.path = root.clone();
        demo.build_root = root.clone();
        demo.module = Some(":app".to_string());
        demo.modules = vec![Module {
            name: ":app".to_string(),
            installable: true,
        }];

        // 自动模式：和普通安装一样交给 Gradle
        assert_eq!(
            invocation_with(&demo, TaskAction::GradleInstallDebugAndOpen, None).display(),
            "cmd /c gradlew.bat :app:installDebug"
        );
        assert_eq!(
            invocation_with(&demo, TaskAction::GradleInstallReleaseAndOpen, None).display(),
            "cmd /c gradlew.bat :app:installRelease"
        );

        // 选定设备：两档各装各的现成 APK
        demo.install_device = Some("emulator-5554".to_string());
        assert_eq!(
            invocation_with(&demo, TaskAction::GradleInstallDebugAndOpen, None).display(),
            format!(
                "adb -s emulator-5554 install -r -t {}",
                debug_apk.display()
            )
        );
        assert_eq!(
            invocation_with(&demo, TaskAction::GradleInstallReleaseAndOpen, None).display(),
            format!(
                "adb -s emulator-5554 install -r -t {}",
                release_apk.display()
            )
        );

        // 只有「并打开」两枚在安装成功后接着拉起应用，普通安装不拉；都不算常驻运行类
        assert!(TaskAction::GradleInstallDebugAndOpen.opens_after_install());
        assert!(TaskAction::GradleInstallReleaseAndOpen.opens_after_install());
        assert!(!TaskAction::GradleInstallDebug.opens_after_install());
        assert!(!TaskAction::GradleInstallRelease.opens_after_install());
        for action in [
            TaskAction::GradleInstallDebugAndOpen,
            TaskAction::GradleInstallReleaseAndOpen,
        ] {
            assert_eq!(action.group(), "安装");
            assert!(action.needs_device());
            assert!(!action.is_run(), "{} 不该有重启", action.label());
            assert!(!action.wants_terminal());
        }
        assert_eq!(
            TaskAction::GradleInstallDebugAndOpen.install_mode(),
            Some("debug")
        );
        assert_eq!(
            TaskAction::GradleInstallReleaseAndOpen.install_mode(),
            Some("release")
        );

        // 按钮顺序：每枚普通安装后面跟它的「并打开」
        assert_eq!(
            actions_for(&demo),
            vec![
                TaskAction::GradleClean,
                TaskAction::GradleDebug,
                TaskAction::GradleRelease,
                TaskAction::GradleInstallDebug,
                TaskAction::GradleInstallDebugAndOpen,
                TaskAction::GradleInstallRelease,
                TaskAction::GradleInstallReleaseAndOpen,
            ]
        );

        // Library 模块不可安装：「并打开」也一起隐藏
        let library = Project {
            modules: vec![Module {
                name: ":lib".to_string(),
                installable: false,
            }],
            module: Some(":lib".to_string()),
            ..demo.clone()
        };
        let actions = actions_for(&library);
        assert!(!actions.contains(&TaskAction::GradleInstallDebugAndOpen));
        assert!(!actions.contains(&TaskAction::GradleInstallReleaseAndOpen));
        assert!(!actions.contains(&TaskAction::GradleInstallDebug));
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn artifacts_point_at_build_output_dirs() {
        let mut android = project(ProjectKind::Android, None);
        assert_eq!(
            artifacts_for(&android)[0].path,
            PathBuf::from("D:\\demo\\build\\outputs\\apk\\debug")
        );
        android.module = Some(":app".to_string());
        assert_eq!(
            artifacts_for(&android)[1].path,
            PathBuf::from("D:\\demo\\app\\build\\outputs\\apk\\release")
        );
        android.module = Some(":feature:chat".to_string());
        assert_eq!(
            artifacts_for(&android)[0].path,
            PathBuf::from("D:\\demo\\feature\\chat\\build\\outputs\\apk\\debug")
        );

        let net = project(ProjectKind::DotNet, Some("App.csproj"));
        let dirs: Vec<PathBuf> = artifacts_for(&net).into_iter().map(|a| a.path).collect();
        assert_eq!(dirs[0], PathBuf::from("D:\\demo\\bin\\Debug"));
        assert_eq!(dirs[1], PathBuf::from("D:\\demo\\bin\\Release"));

        let flutter = flutter_with(FlutterPlatforms {
            android: true,
            ..Default::default()
        });
        assert!(artifacts_for(&flutter)
            .iter()
            .any(|a| a.path.ends_with("flutter-apk")));
        assert!(artifacts_for(&project(ProjectKind::Unknown, None)).is_empty());
    }

    #[test]
    fn flutter_actions_follow_enabled_platforms() {
        let android_only = flutter_with(FlutterPlatforms {
            android: true,
            ..Default::default()
        });
        let actions = actions_for(&android_only);
        assert!(actions.contains(&TaskAction::FlutterApk));
        assert!(actions.contains(&TaskAction::FlutterAab));
        assert!(actions.contains(&TaskAction::FlutterRun));
        assert!(
            !actions.contains(&TaskAction::FlutterWeb),
            "没有 web/ 不该有 Web 按钮"
        );
        assert!(
            !actions.contains(&TaskAction::FlutterWindows),
            "没有 windows/ 不该有 Windows 按钮"
        );

        let everything = flutter_with(FlutterPlatforms {
            android: true,
            web: true,
            windows: true,
            ..Default::default()
        });
        let actions = actions_for(&everything);
        assert!(actions.contains(&TaskAction::FlutterWeb));
        assert!(actions.contains(&TaskAction::FlutterWindows));

        // 只有 iOS/macOS/Linux：本机什么都构建不了，只剩依赖与清理
        let elsewhere = flutter_with(FlutterPlatforms {
            ios: true,
            macos: true,
            linux: true,
            ..Default::default()
        });
        let actions = actions_for(&elsewhere);
        assert_eq!(actions, FLUTTER_COMMON.to_vec());
        assert!(
            !actions.contains(&TaskAction::FlutterRun),
            "没设备可跑就不该给运行"
        );

        // 连宿主目录都没有：同样只剩依赖与清理
        assert_eq!(
            actions_for(&flutter_with(FlutterPlatforms::default())),
            FLUTTER_COMMON.to_vec()
        );
    }

    #[test]
    fn flutter_artifacts_follow_enabled_platforms() {
        let web = flutter_with(FlutterPlatforms {
            web: true,
            ..Default::default()
        });
        let dirs: Vec<PathBuf> = artifacts_for(&web).into_iter().map(|a| a.path).collect();
        assert_eq!(dirs, vec![PathBuf::from("D:\\demo\\build\\web")]);

        let windows = flutter_with(FlutterPlatforms {
            windows: true,
            ..Default::default()
        });
        let artifacts = artifacts_for(&windows);
        let dirs: Vec<PathBuf> = artifacts.iter().map(|a| a.path.clone()).collect();
        let labels: Vec<&str> = artifacts.iter().map(|a| a.label).collect();
        // Debug / Release 只差最后一层模式目录，两枚都带 x64 层
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("D:\\demo\\build\\windows\\x64\\runner\\Debug"),
                PathBuf::from("D:\\demo\\build\\windows\\x64\\runner\\Release"),
            ]
        );
        assert_eq!(labels, vec!["Windows Debug 目录", "Windows Release 目录"]);

        let all = flutter_with(FlutterPlatforms {
            android: true,
            web: true,
            windows: true,
            ..Default::default()
        });
        let labels: Vec<&str> = artifacts_for(&all).into_iter().map(|a| a.label).collect();
        assert_eq!(
            labels,
            vec![
                "APK 目录（含 debug 与 release）",
                "AAB Debug 目录",
                "AAB Release 目录",
                "Web 目录",
                "Windows Debug 目录",
                "Windows Release 目录",
            ]
        );
    }

    #[test]
    fn flutter_platform_commands_map_to_flutter_subcommands() {
        let demo = flutter_with(FlutterPlatforms {
            web: true,
            windows: true,
            android: true,
            ..Default::default()
        });
        let web = invocation_with(&demo, TaskAction::FlutterWeb, None).display();
        let windows = invocation_with(&demo, TaskAction::FlutterWindows, None).display();
        assert!(web.ends_with("build web"), "{web}");
        assert!(windows.ends_with("build windows"), "{windows}");
        // 其余 Flutter 动作还是 appbundle，不能被新分支带偏
        assert!(invocation_with(&demo, TaskAction::FlutterAab, None)
            .display()
            .ends_with("build appbundle"));
    }

    #[test]
    fn flutter_platform_labels_are_ordered_and_readable() {
        let all = FlutterPlatforms {
            android: true,
            web: true,
            windows: true,
            ios: true,
            macos: true,
            linux: true,
        };
        assert_eq!(
            all.labels(),
            vec!["Android", "Web", "Windows", "iOS", "macOS", "Linux"]
        );
        assert!(!FlutterPlatforms::default().any());
    }

    #[test]
    fn dotnet_artifact_refines_into_the_framework_folder() {
        let base = std::env::temp_dir().join("td-artifact-refine");
        let debug = base.join("bin").join("Debug");
        std::fs::create_dir_all(debug.join("net8.0-windows")).expect("建临时目录");
        let artifact = Artifact {
            label: "Debug 产物",
            path: debug.clone(),
            refine: true,
        };
        assert_eq!(refine_artifact(&artifact), debug.join("net8.0-windows"));

        // 出现第二个框架目录时不猜，留在 bin\Debug
        std::fs::create_dir_all(debug.join("net9.0")).expect("建临时目录");
        assert_eq!(refine_artifact(&artifact), debug);

        // 非 .NET 产物不折进去
        let plain = Artifact {
            label: "APK 目录",
            path: debug.clone(),
            refine: false,
        };
        assert_eq!(refine_artifact(&plain), debug);

        std::fs::remove_dir_all(&base).ok();
    }

    #[test]
    fn rust_commands_artifacts_and_run_target() {
        let demo = project(ProjectKind::Rust, Some("taskdeck"));
        assert_eq!(
            invocation_with(&demo, TaskAction::CargoBuildDebug, None).display(),
            "cargo build"
        );
        assert_eq!(
            invocation_with(&demo, TaskAction::CargoBuildRelease, None).display(),
            "cargo build --release"
        );
        assert_eq!(
            invocation_with(&demo, TaskAction::CargoClean, None).display(),
            "cargo clean"
        );
        // 多个 bin 时把目标钉死，免得 cargo 反问要跑哪一个
        assert_eq!(
            invocation_with(&demo, TaskAction::CargoRun, None).display(),
            "cargo run --bin taskdeck"
        );

        let dirs: Vec<PathBuf> = artifacts_for(&demo).into_iter().map(|a| a.path).collect();
        assert_eq!(
            dirs,
            vec![
                PathBuf::from("D:\\demo\\target\\debug"),
                PathBuf::from("D:\\demo\\target\\release"),
            ]
        );
    }

    #[test]
    fn rust_library_has_no_run_action() {
        let lib = project(ProjectKind::Rust, None);
        let actions = actions_for(&lib);
        assert!(actions.contains(&TaskAction::CargoBuildDebug));
        assert!(actions.contains(&TaskAction::CargoClean));
        assert!(!actions.contains(&TaskAction::CargoRun), "库工程不该给运行");
        // 运行是本地进程，不检查设备
        assert!(!TaskAction::CargoRun.needs_device());
    }

    #[test]
    fn custom_dotnet_path_is_used_verbatim() {
        let demo = project(ProjectKind::DotNet, Some("App.csproj"));
        let custom = Path::new("D:\\SDK\\dotnet.exe");
        assert_eq!(
            invocation_with(&demo, TaskAction::DotnetBuildDebug, Some(custom)).display(),
            "D:\\SDK\\dotnet.exe build App.csproj -c Debug"
        );
        // 其它类型不受影响，仍走各自的入口
        let android = project(ProjectKind::Android, None);
        assert!(
            !invocation_with(&android, TaskAction::GradleDebug, Some(custom))
                .program
                .contains("SDK")
        );
    }

    #[test]
    fn flutter_run_pins_the_target_with_dash_d() {
        let windows = flutter_with(FlutterPlatforms {
            windows: true,
            ..Default::default()
        });
        let command = invocation_with(&windows, TaskAction::FlutterRun, None).display();
        assert!(command.ends_with("run -d windows"), "{command}");

        let mut android = flutter_with(FlutterPlatforms {
            android: true,
            ..Default::default()
        });
        android.run_target = Some(RunTarget::new(
            "R58M12ABCDE",
            "SM-G991B",
            RunTargetKind::Android,
        ));
        let command = invocation_with(&android, TaskAction::FlutterRun, None).display();
        assert!(command.ends_with("run -d R58M12ABCDE"), "{command}");

        // 没定目标就保持裸跑，不瞎猜一个设备
        android.run_target = None;
        let command = invocation_with(&android, TaskAction::FlutterRun, None).display();
        assert!(command.ends_with(" run"), "{command}");
    }

    /// 会常驻的动作开独立终端窗口，构建类动作留在面板里。
    #[test]
    fn only_run_actions_want_a_terminal() {
        assert!(TaskAction::FlutterRun.wants_terminal());
        assert!(TaskAction::CargoRun.wants_terminal());
        assert!(TaskAction::DotnetRun.wants_terminal());
        assert!(TaskAction::DotnetRunRelease.wants_terminal());
        assert!(!TaskAction::GradleDebug.wants_terminal());
        assert!(!TaskAction::FlutterApk.wants_terminal());
        assert!(!TaskAction::CargoBuildRelease.wants_terminal());
        assert!(!TaskAction::DotnetPublish.wants_terminal());
    }

    /// 「重启」只挂在运行类动作上：编译 / 安装 / 清理没有常驻进程可重来。
    #[test]
    fn only_run_actions_are_restartable() {
        assert!(TaskAction::FlutterRun.is_run());
        assert!(TaskAction::CargoRun.is_run());
        assert!(TaskAction::DotnetRun.is_run());
        assert!(TaskAction::DotnetRunRelease.is_run());
        for action in [
            TaskAction::GradleClean,
            TaskAction::GradleDebug,
            TaskAction::GradleInstallDebug,
            TaskAction::FlutterClean,
            TaskAction::FlutterApk,
            TaskAction::DotnetBuildDebug,
            TaskAction::CargoBuildRelease,
            TaskAction::Custom,
        ] {
            assert!(!action.is_run(), "{} 不该有重启", action.label());
        }
        // 两处判据同源：没必要给一个不是运行类的动作开终端窗口
        for action in actions_for(&flutter_with(FlutterPlatforms {
            android: true,
            ..Default::default()
        })) {
            assert_eq!(action.is_run(), action.wants_terminal(), "{}", action.label());
        }
    }

    /// 控制台窗口里跑的那一行要剥掉 `cmd /c`，否则会套成 `cmd /c cmd /c …`。
    #[test]
    fn console_command_drops_the_outer_cmd_wrapper() {
        let windows = flutter_with(FlutterPlatforms {
            windows: true,
            ..Default::default()
        });
        let invocation = invocation_with(&windows, TaskAction::FlutterRun, None);
        assert_eq!(invocation.console_command(), "flutter.bat run -d windows");

        // 不是 cmd 包起来的（cargo / dotnet）原样拼回去，含空格的参数补引号
        let plain = Invocation {
            program: "cargo".to_string(),
            args: vec!["run".to_string(), "--bin".to_string(), "my app".to_string()],
        };
        assert_eq!(plain.console_command(), "cargo run --bin \"my app\"");
    }

    #[test]
    fn only_an_android_target_needs_adb() {
        let mut desktop = flutter_with(FlutterPlatforms {
            windows: true,
            web: true,
            android: true,
            ..Default::default()
        });
        assert_eq!(
            desktop.run_target.as_ref().map(|t| t.id.as_str()),
            Some("windows"),
            "桌面优先"
        );
        assert!(
            !desktop.action_needs_device(TaskAction::FlutterRun),
            "-d windows 是本机进程，不该卡在 adb 上"
        );
        assert!(desktop.action_needs_device(TaskAction::GradleInstallDebug));

        desktop.run_target = Some(RunTarget::new(
            "emulator-5554",
            "Pixel",
            RunTargetKind::Android,
        ));
        assert!(desktop.action_needs_device(TaskAction::FlutterRun));

        // 目标未定时保守地当成要设备
        desktop.run_target = None;
        assert!(desktop.action_needs_device(TaskAction::FlutterRun));
    }

    #[test]
    fn default_target_follows_windows_then_web() {
        let windows_only = FlutterPlatforms {
            windows: true,
            ..Default::default()
        };
        assert_eq!(
            default_run_target(windows_only).map(|t| t.id),
            Some("windows".into())
        );

        let web_only = FlutterPlatforms {
            web: true,
            ..Default::default()
        };
        assert_eq!(
            default_run_target(web_only).map(|t| t.id),
            Some("chrome".into())
        );

        // 只有 android/ 时没有能静态确定的目标，等查询或用户挑
        let android_only = FlutterPlatforms {
            android: true,
            ..Default::default()
        };
        assert!(default_run_target(android_only).is_none());
    }

    #[test]
    fn saved_target_is_dropped_when_its_platform_is_gone() {
        let android = flutter_with(FlutterPlatforms {
            android: true,
            ..Default::default()
        });
        assert!(
            resolve_target(&android, "windows").is_none(),
            "没有 windows/ 就别认它"
        );
        assert_eq!(
            resolve_target(&android, "R58M12ABCDE").map(|t| t.kind),
            Some(RunTargetKind::Android)
        );

        let web = flutter_with(FlutterPlatforms {
            web: true,
            ..Default::default()
        });
        assert!(resolve_target(&web, "chrome").is_some());
        assert!(resolve_target(&web, "").is_none());
    }

    #[test]
    fn devices_json_turns_into_targets() {
        // 真机输出的形状：platformType 是 mobile/desktop/web，targetPlatform 才带系统
        let text = r#"[
          {"name":"Windows (desktop)","id":"windows","isSupported":true,
           "targetPlatform":"windows-x64","emulator":false,"platformType":"desktop"},
          {"name":"Chrome","id":"chrome","isSupported":true,
           "targetPlatform":"web-javascript","emulator":false,"platformType":"web"},
          {"name":"sdk gphone64 x86 64","id":"emulator-5554","isSupported":true,
           "targetPlatform":"android-x64","emulator":true,"platformType":"mobile"},
          {"name":"RN old phone","id":"R58M12ABCDE","isSupported":false,
           "targetPlatform":"android-arm64","emulator":false,"platformType":"mobile"}
        ]"#;
        let targets = parse_devices(text).expect("要能解析");
        let ids: Vec<&str> = targets.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["windows", "chrome", "emulator-5554"]);
        assert_eq!(targets[0].kind, RunTargetKind::Windows);
        assert_eq!(targets[1].kind, RunTargetKind::Web);
        assert_eq!(targets[2].kind, RunTargetKind::Android);
        // isSupported:false 的设备（连接了但不支持）不列出来
        assert!(!ids.contains(&"R58M12ABCDE"));
    }

    #[test]
    fn device_parsing_survives_noise_and_reports_why_it_failed() {
        let noisy = "Waiting for another flutter command to release the startup lock...\n[]";
        assert!(parse_devices(noisy).expect("空列表也是结果").is_empty());
        assert!(parse_devices("flutter: command not found").is_err());
        assert!(parse_devices("[{\"id\":").is_err());
    }

    #[test]
    fn long_device_ids_are_shortened_for_the_button() {
        let long = RunTarget::new(
            "emulator-5554-device-with-long-name",
            "x",
            RunTargetKind::Android,
        );
        assert_eq!(long.label(), "emulator-555…");
        let short = RunTarget::new("windows", "Windows 桌面", RunTargetKind::Windows);
        assert_eq!(short.label(), "windows");
    }
}

#[cfg(test)]
mod custom_command_tests {
    use super::*;

    #[test]
    fn custom_arguments_keep_quoted_groups_and_windows_paths() {
        assert_eq!(
            parse_arguments(r#"--name "sample app" "C:\Program Files\SDK""#).expect("解析参数"),
            ["--name", "sample app", r"C:\Program Files\SDK"]
        );
        assert_eq!(
            parse_arguments(&format_arguments(&[
                "sample app".to_string(),
                r"C:\tools\sdk".to_string(),
            ]))
            .expect("格式化后应可还原"),
            ["sample app", r"C:\tools\sdk"]
        );
    }

    #[test]
    fn custom_argument_parser_rejects_unclosed_quotes() {
        assert!(parse_arguments(r#"--name "unfinished"#).is_err());
    }
}
