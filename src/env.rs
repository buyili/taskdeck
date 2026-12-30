//! 环境检测：只看工具是否可用，不解析版本细节。
//!
//! 找可执行文件走 `PATH` + `PATHEXT` 扫目录，不起子进程。以前用 `where.exe`，
//! TaskDeck 是 GUI 进程，每查一个工具 Windows 就给子进程新建一个控制台，
//! 启动时 `java` / `flutter` / `adb` 连闪三下。查找结果按 `PATH|PATHEXT` 指纹
//! 缓存在进程内，切换工程、重复刷新都只扫一次磁盘。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::model::{Project, ProjectKind};

#[derive(Debug, Clone, Default)]
pub struct EnvReport {
    pub wrapper: Option<PathBuf>,
    pub java: Option<PathBuf>,
    pub flutter: Option<PathBuf>,
    pub adb: Option<PathBuf>,
    pub android_sdk: Option<PathBuf>,
    pub dotnet: Option<PathBuf>,
    /// `dotnet` 根目录下的 `sdk\`（有版本子目录）。只有运行时没有 SDK 时为空，
    /// 此时 `dotnet build` 跑不起来。
    pub dotnet_sdk: Option<PathBuf>,
    /// Rust 工具链的 `cargo`，装 rustup 后一般在 `%USERPROFILE%\.cargo\bin`。
    pub cargo: Option<PathBuf>,
    /// 检测耗时较长的项（flutter --version）失败原因。
    pub note: String,
}

impl EnvReport {
    /// `dotnet_override` 是用户在设置里手动挑的 `dotnet.exe`；为空时按 PATH 找。
    pub fn check(project: &Project, dotnet_override: Option<&Path>) -> Self {
        let (dotnet, dotnet_sdk) = probe_dotnet(dotnet_override);
        let mut report = EnvReport {
            wrapper: wrapper_path(&project.build_root),
            java: which("java"),
            flutter: which("flutter"),
            adb: which("adb"),
            android_sdk: android_sdk(&project.build_root),
            dotnet_sdk,
            dotnet,
            cargo: which("cargo").or_else(cargo_fallback),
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
        // Flutter 工程只有真的带 android/ 宿主目录时才需要 JDK / Android SDK / adb，
        // 纯 Web 或桌面的工程不该被这些提示刷屏。
        let mobile = match project.kind {
            ProjectKind::Android => true,
            ProjectKind::Flutter => project.platforms.android,
            _ => false,
        };
        if project.kind == ProjectKind::Android && self.wrapper.is_none() {
            out.push("缺少 Gradle Wrapper（gradlew.bat），先在工程根目录执行 gradle wrapper".to_string());
        }
        if mobile && self.java.is_none() {
            out.push("未找到 JDK（java），Android 构建会失败".to_string());
        }
        if mobile && self.android_sdk.is_none() {
            out.push("未配置 Android SDK（ANDROID_HOME / local.properties）".to_string());
        }
        if project.kind == ProjectKind::Flutter && self.flutter.is_none() {
            out.push("未找到 Flutter SDK（flutter）".to_string());
        }
        if mobile && self.adb.is_none() && project.action_needs_device(crate::model::TaskAction::FlutterRun) {
            out.push("未找到 adb，安装与真机运行动作不可用".to_string());
        }
        if project.kind == ProjectKind::DotNet && self.dotnet.is_none() {
            out.push("未找到 .NET SDK（dotnet），C# 工程无法编译".to_string());
        } else if project.kind == ProjectKind::DotNet && self.dotnet_sdk.is_none() {
            out.push(
                "只找到 .NET 运行时、没有 SDK（dotnet 根目录下缺 sdk），dotnet build 无法执行；装好 .NET SDK 后重启 TaskDeck"
                    .to_string(),
            );
        }
        if project.kind == ProjectKind::Rust && self.cargo.is_none() {
            out.push("未找到 cargo（Rust 工具链），Rust 工程无法编译".to_string());
        }
        out
    }

    /// 某动作需要的依赖是否齐备。
    pub fn ready(&self, project: &Project, action: crate::model::TaskAction) -> bool {
        let base = match project.kind {
            ProjectKind::Android => self.wrapper.is_some() && self.java.is_some(),
            ProjectKind::Flutter => self.flutter.is_some(),
            ProjectKind::DotNet => self.dotnet.is_some() && self.dotnet_sdk.is_some(),
            ProjectKind::Rust => self.cargo.is_some(),
            ProjectKind::Unknown => false,
        };
        base && (!project.action_needs_device(action) || self.adb.is_some())
    }
}

/// 不绑定某个工程的工具查找：设置页的工具链表用。
/// 只走 PATH（和 `cargo` 的那条兜底），不碰 `local.properties` 这类工程内的配置。
pub fn tool(name: &str) -> Option<PathBuf> {
    if name == "cargo" {
        which("cargo").or_else(cargo_fallback)
    } else {
        which(name)
    }
}

/// rustup 默认把 cargo 装在 `%USERPROFILE%\.cargo\bin`（或 `CARGO_HOME\bin`）。
/// PATH 没刷新时，从资源管理器启动的 GUI 进程找不到它，这里补一条兜底。
fn cargo_fallback() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = std::env::var_os("CARGO_HOME") {
        dirs.push(PathBuf::from(home));
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        dirs.push(PathBuf::from(profile).join(".cargo"));
    }
    dirs.into_iter()
        .map(|dir| dir.join("bin").join("cargo.exe"))
        .find(|exe| exe.is_file())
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

/// `dotnet` 根目录下的 `sdk\` 有版本子目录，才算装了 SDK。
/// 只看文件系统，不起进程（`dotnet --list-sdks` 会闪控制台）。
fn dotnet_sdk(dotnet: Option<&std::path::Path>) -> Option<PathBuf> {    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(dir) = dotnet.and_then(|exe| exe.parent()) {
        roots.push(dir.to_path_buf());
    }
    if let Some(root) = std::env::var_os("DOTNET_ROOT") {
        roots.push(PathBuf::from(root));
    }
    if let Some(program_files) = std::env::var_os("ProgramFiles") {
        roots.push(PathBuf::from(program_files).join("dotnet"));
    }
    roots.iter().find_map(|root| sdk_dir_in(root))
}

/// 机器上找到的一个 `dotnet.exe`：路径、它在哪被发现的、旁边有没有 SDK。
#[derive(Debug, Clone)]
pub struct DotnetCandidate {
    pub exe: PathBuf,
    pub source: &'static str,
    pub sdk: Option<PathBuf>,
    /// `sdk\` 下的版本目录名，升序。
    pub versions: Vec<String>,
}

impl DotnetCandidate {
    pub fn has_sdk(&self) -> bool {
        self.sdk.is_some()
    }

    pub fn sdk_label(&self) -> String {
        if self.sdk.is_none() {
            return "只有运行时".to_string();
        }
        if self.versions.is_empty() {
            return "SDK".to_string();
        }
        format!("SDK {}", self.versions.join(" / "))
    }
}

/// 把机器上的 dotnet 都找出来：PATH 里每个目录 + 几个常见安装位置。
/// 纯文件系统，不起子进程。装了 SDK 的排前面。
pub fn dotnet_candidates() -> Vec<DotnetCandidate> {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<DotnetCandidate> = Vec::new();
    let mut consider = |exe: PathBuf, source: &'static str| {
        if !exe.is_file() {
            return;
        }
        let key = exe.to_string_lossy().to_lowercase();
        if seen.iter().any(|item| item == &key) {
            return;
        }
        seen.push(key);
        out.push(candidate_at(exe, source));
    };

    for dir in search_dirs() {
        consider(dir.join("dotnet.exe"), "PATH");
    }
    // 官方安装器写环境变量；用户级安装落在 LOCALAPPDATA。
    let known: [(&str, &str, &str); 5] = [
        ("ProgramFiles", "dotnet", "Program Files"),
        ("ProgramFiles(x86)", "dotnet", "Program Files (x86)"),
        ("LOCALAPPDATA", "Microsoft\\dotnet", "用户目录"),
        ("DOTNET_ROOT", "", "DOTNET_ROOT"),
        ("DOTNET_ROOT(x86)", "", "DOTNET_ROOT (x86)"),
    ];
    for (var, sub, label) in known {
        let Some(base) = std::env::var_os(var) else {
            continue;
        };
        let mut dir = PathBuf::from(base);
        if !sub.is_empty() {
            dir = dir.join(sub);
        }
        consider(dir.join("dotnet.exe"), label);
    }

    out.sort_by_key(|item| !item.has_sdk());
    out
}

/// 单个候选的探测结果（单独拎出来方便单测）。
fn candidate_at(exe: PathBuf, source: &'static str) -> DotnetCandidate {
    let sdk = sdk_dir_in(exe.parent().unwrap_or_else(|| Path::new(".")));
    let versions = sdk
        .as_ref()
        .map(|dir| {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
                        .map(|entry| entry.file_name().to_string_lossy().to_string())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        })
        .unwrap_or_default();
    DotnetCandidate {
        exe,
        source,
        sdk,
        versions,
    }
}

/// 解析要用的 `dotnet.exe` 和它旁边的 SDK：用户指定优先，否则扫 PATH。
pub fn probe_dotnet(dotnet_override: Option<&Path>) -> (Option<PathBuf>, Option<PathBuf>) {
    let dotnet = match dotnet_override {
        Some(path) if path.is_file() => Some(path.to_path_buf()),
        _ => which("dotnet"),
    };
    let sdk = dotnet_sdk(dotnet.as_deref());
    (dotnet, sdk)
}

/// 单一根目录的判定：`<root>\sdk\<版本>` 至少有一个目录。
fn sdk_dir_in(root: &std::path::Path) -> Option<PathBuf> {
    let sdk = root.join("sdk");
    let has_version = std::fs::read_dir(&sdk)
        .map(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_type().map(|t| t.is_dir()).unwrap_or(false))
        })
        .unwrap_or(false);
    has_version.then_some(sdk)
}

/// 工具查找结果缓存。同一进程里 `PATH` 不会变，所以 `key` 相同时直接复用。
struct ToolCache {
    key: String,
    found: HashMap<String, Option<PathBuf>>,
}

fn cache() -> &'static Mutex<ToolCache> {
    static CACHE: OnceLock<Mutex<ToolCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(ToolCache {
            key: String::new(),
            found: HashMap::new(),
        })
    })
}

/// 指纹：`PATH` 或 `PATHEXT` 一变，缓存整体作废。
fn env_key() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let exts = std::env::var_os("PATHEXT").unwrap_or_default();
    format!("{}|{}", path.to_string_lossy(), exts.to_string_lossy())
}

fn search_dirs() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .collect()
}

fn extensions() -> Vec<String> {
    match std::env::var("PATHEXT") {
        Ok(value) => value
            .split(';')
            .map(|item| item.trim().to_string())
            .filter(|item| !item.is_empty())
            .collect(),
        // PATHEXT 被人删了也要能用
        Err(_) => [".COM", ".EXE", ".BAT", ".CMD"].iter().map(|s| s.to_string()).collect(),
    }
}

/// 纯文件系统查找，不碰环境变量，方便单测。
fn find_in(name: &str, dirs: &[PathBuf], exts: &[String]) -> Option<PathBuf> {
    if name.contains('\\') || name.contains('/') {
        let direct = PathBuf::from(name);
        return direct.is_file().then_some(direct);
    }
    let mut candidates: Vec<String> = Vec::new();
    if Path::new(name).extension().is_some() {
        // 调用方自己带了扩展名，就别再拼 PATHEXT
        candidates.push(name.to_string());
    } else {
        for ext in exts {
            candidates.push(format!("{name}{ext}"));
        }
        // 兜底：PATHEXT 里没有、但目录里就有同名文件（比如无扩展名的脚本）
        candidates.push(name.to_string());
    }
    for dir in dirs {
        for candidate in &candidates {
            let full = dir.join(candidate);
            if full.is_file() {
                return Some(real_name(full));
            }
        }
    }
    None
}

/// 用磁盘上的真实文件名替换候选名：PATHEXT 里是 `.EXE`，磁盘上多半写 `dotnet.exe`，
/// 直接拼出来的路径虽然能用，但显示给用户看很别扭。
fn real_name(full: PathBuf) -> PathBuf {
    let Some(parent) = full.parent() else {
        return full;
    };
    let wanted = full
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().to_lowercase() == wanted {
                return parent.join(entry.file_name());
            }
        }
    }
    full
}

fn which(name: &str) -> Option<PathBuf> {
    let key = env_key();
    if let Ok(guard) = cache().lock() {
        if guard.key == key {
            if let Some(hit) = guard.found.get(name) {
                return hit.clone();
            }
        }
    }
    let found = find_in(name, &search_dirs(), &extensions());
    if let Ok(mut guard) = cache().lock() {
        if guard.key != key {
            guard.key = key;
            guard.found.clear();
        }
        guard.found.insert(name.to_string(), found.clone());
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("taskdeck-env-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn pathext() -> Vec<String> {
        [".COM", ".EXE", ".BAT", ".CMD"].iter().map(|s| s.to_string()).collect()
    }

    /// 拼出来的候选名用的是 PATHEXT 里的原样大小写（`.EXE`），
    /// 但 Windows 文件名不区分大小写，比较时统一折成小写。
    fn same(actual: Option<PathBuf>, expected: &Path) -> bool {
        match actual {
            Some(path) => path.to_string_lossy().to_lowercase() == expected.to_string_lossy().to_lowercase(),
            None => false,
        }
    }

    #[test]
    fn find_in_walks_pathex() {
        let dir = scratch("pathext");
        std::fs::write(dir.join("adb.exe"), b"x").unwrap();
        std::fs::write(dir.join("flutter.bat"), b"x").unwrap();
        let dirs = vec![dir.clone()];
        assert!(same(find_in("adb", &dirs, &pathext()), &dir.join("adb.exe")));
        assert!(same(
            find_in("flutter", &dirs, &pathext()),
            &dir.join("flutter.bat")
        ));
        // 返回的名字用磁盘上的真实大小写，不是 PATHEXT 里的 `.EXE`
        assert_eq!(
            find_in("adb", &dirs, &pathext())
                .and_then(|path| path.file_name().map(|name| name.to_string_lossy().to_string()))
                .as_deref(),
            Some("adb.exe")
        );
        assert_eq!(find_in("java", &dirs, &pathext()), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn find_in_prefers_first_dir_and_honours_explicit_extension() {
        let first = scratch("first");
        let second = scratch("second");
        std::fs::write(second.join("taskdeck.exe"), b"x").unwrap();
        std::fs::write(second.join("gradlew.bat"), b"x").unwrap();
        let dirs = vec![first.clone(), second.clone()];

        // 第一个目录里没有，落到第二个
        assert!(same(
            find_in("taskdeck", &dirs, &pathext()),
            &second.join("taskdeck.exe")
        ));
        // 自带扩展名时不再拼 PATHEXT，取到的仍是同一个文件
        assert!(same(
            find_in("taskdeck.exe", &dirs, &pathext()),
            &second.join("taskdeck.exe")
        ));
        // 现在补到第一个目录，优先级立刻前移
        std::fs::write(first.join("taskdeck.exe"), b"x").unwrap();
        assert!(same(
            find_in("taskdeck", &dirs, &pathext()),
            &first.join("taskdeck.exe")
        ));
        // 显式路径直接判定
        assert!(same(
            find_in(&second.join("gradlew.bat").to_string_lossy(), &dirs, &pathext()),
            &second.join("gradlew.bat")
        ));
        assert_eq!(find_in("nope", &dirs, &pathext()), None);
        let _ = std::fs::remove_dir_all(&first);
        let _ = std::fs::remove_dir_all(&second);
    }

    #[test]
    fn which_is_memoized_per_env() {
        // 真实 PATH 上的 where.exe 一定存在；连查两次应当一致（第二次走缓存）
        let first = which("where");
        let second = which("where");
        assert_eq!(first, second);
        assert!(first.as_ref().map(|p| p.is_file()).unwrap_or(true));
    }

    #[test]
    fn candidate_reports_sdk_and_versions() {
        let root = scratch("candidate");
        let exe = root.join("dotnet.exe");
        std::fs::write(&exe, b"x").unwrap();

        let bare = candidate_at(exe.clone(), "PATH");
        assert!(!bare.has_sdk());
        assert_eq!(bare.sdk_label(), "只有运行时");

        std::fs::create_dir_all(root.join("sdk").join("9.0.200")).unwrap();
        std::fs::create_dir_all(root.join("sdk").join("8.0.100")).unwrap();
        let full = candidate_at(exe, "PATH");
        assert!(full.has_sdk());
        assert_eq!(
            full.versions,
            vec!["8.0.100".to_string(), "9.0.200".to_string()]
        );
        assert_eq!(full.sdk_label(), "SDK 8.0.100 / 9.0.200");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn probe_dotnet_prefers_the_chosen_exe() {
        let root = scratch("dotnet-probe");
        std::fs::create_dir_all(root.join("sdk").join("8.0.100")).unwrap();
        let exe = root.join("dotnet.exe");
        std::fs::write(&exe, b"x").unwrap();

        let (dotnet, sdk) = probe_dotnet(Some(&exe));
        assert!(same(dotnet, &exe));
        assert!(same(sdk, &root.join("sdk")));

        // 指定的文件不存在时退回 PATH，不会把无效路径带进命令
        let missing = root.join("nope.exe");
        let (fallback, _) = probe_dotnet(Some(&missing));
        assert!(
            fallback.as_deref() != Some(missing.as_path()),
            "无效路径不该被采用"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sdk_dir_needs_a_version_dir() {
        let root = scratch("dotnet-sdk");
        std::fs::write(root.join("dotnet.exe"), b"x").unwrap();
        // 只有 dotnet.exe、没有 sdk\：运行时而已
        assert_eq!(sdk_dir_in(&root), None);
        // sdk\ 存在但空目录：仍不算
        std::fs::create_dir_all(root.join("sdk")).unwrap();
        assert_eq!(sdk_dir_in(&root), None);
        // 有版本目录才算装了 SDK
        std::fs::create_dir_all(root.join("sdk").join("8.0.100")).unwrap();
        assert!(same(sdk_dir_in(&root), &root.join("sdk")));
        let _ = std::fs::remove_dir_all(&root);
    }

    fn rust_project() -> Project {
        Project {
            id: "d:\\demo".to_string(),
            path: PathBuf::from("D:\\demo"),
            build_root: PathBuf::from("D:\\demo"),
            display_name: "demo".to_string(),
            kind: ProjectKind::Rust,
            modules: Vec::new(),
            module: None,
            entry: Some("demo".to_string()),
            note: String::new(),
            parent: None,
            implicit: false,
            child_count: 0,
            platforms: crate::model::FlutterPlatforms::default(),
            run_target: None,
            runnable: false,
            install_device: None,
        }
    }

    #[test]
    fn rust_projects_need_cargo() {
        let project = rust_project();
        let empty = EnvReport::default();
        assert!(empty
            .warnings(&project)
            .iter()
            .any(|warning| warning.contains("cargo")));
        assert!(!empty.ready(&project, crate::model::TaskAction::CargoBuildDebug));

        let report = EnvReport {
            cargo: Some(PathBuf::from("C:\\Users\\me\\.cargo\\bin\\cargo.exe")),
            ..Default::default()
        };
        assert!(report.warnings(&project).is_empty());
        assert!(report.ready(&project, crate::model::TaskAction::CargoBuildDebug));
        // 运行是本地进程，不需要 adb
        assert!(report.ready(&project, crate::model::TaskAction::CargoRun));
    }

    #[test]
    fn desktop_flutter_run_does_not_wait_for_adb() {
        let mut project = rust_project();
        project.kind = ProjectKind::Flutter;
        project.entry = None;
        project.platforms = crate::model::FlutterPlatforms {
            android: true,
            windows: true,
            ..Default::default()
        };
        project.run_target = crate::model::default_run_target(project.platforms);
        let report = EnvReport {
            flutter: Some(PathBuf::from("C:\\flutter\\bin\\flutter.bat")),
            ..Default::default()
        };
        // 没装 adb，但目标是 -d windows：运行照样能点，也不再提示 adb
        assert!(report.ready(&project, crate::model::TaskAction::FlutterRun));
        assert!(
            !report.warnings(&project).iter().any(|warning| warning.contains("adb")),
            "桌面目标不该报 adb：{:?}",
            report.warnings(&project)
        );

        // 换成真机目标就回到「要 adb」
        project.run_target = Some(crate::model::RunTarget::new(
            "emulator-5554",
            "Pixel",
            crate::model::RunTargetKind::Android,
        ));
        assert!(!report.ready(&project, crate::model::TaskAction::FlutterRun));
        assert!(report
            .warnings(&project)
            .iter()
            .any(|warning| warning.contains("adb")));
    }
}
