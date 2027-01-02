//! 安装成功后「打开应用」：包名解析、找启动入口、`am start`。
//!
//! 「安装 Debug 并打开 / 安装 Release 并打开」装完以后接着走这里：
//! 1. 包名：优先读 AGP 写的 `output-metadata.json`（`applicationId`，已含 debug 后缀与
//!    flavor 后缀）；缺了再让 SDK build-tools 的 `aapt2` / `aapt` 直接读 APK。
//! 2. 设备：指定了安装设备就那一台；自动模式现场查 `adb devices -l`，对全部在线设备打开。
//! 3. 启动：`cmd package resolve-activity` 取 `包名/.Activity`，再 `am start -W -n`。
//!
//! 全部在后台线程串行跑（同一时刻只占一条 adb shell），事件经通道回给界面；
//! 子进程一律 `CREATE_NO_WINDOW`，不会闪黑框。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

use crate::install;
use crate::model::{self, Project};

/// 回给界面的事件。
pub enum Event {
    /// 一行过程日志；`ok == false` 时界面标成错误行。
    Line { ok: bool, text: String },
    /// 所有设备都跑完了：`opened` 台成功，共尝试 `total` 台。
    Done { opened: usize, total: usize },
}

/// 一次「打开应用」的请求。
pub struct Request {
    pub adb: PathBuf,
    pub cwd: PathBuf,
    pub package: String,
    /// 指定要打开的设备；`None` 表示自动——现场查在线设备，全部打开。
    pub serials: Option<Vec<String>>,
}

/// 读这次安装对应的包名。
///
/// 先看 `<模块>/build/outputs/apk/<模式>/output-metadata.json`（AGP 4.1+ 每次构建都会写，
/// `applicationId` 已经带上 `applicationIdSuffix`、flavor 后缀）；文件缺失或没有该字段时，
/// 退回 SDK build-tools 里版本号最高的 `aapt2` / `aapt` 直接读已生成的 APK。
pub fn application_id(project: &Project, mode: &str, sdk: Option<&Path>) -> Result<String, String> {
    let metadata = model::android_module_dir(project)
        .join("build")
        .join("outputs")
        .join("apk")
        .join(mode)
        .join("output-metadata.json");
    if let Ok(text) = std::fs::read_to_string(&metadata) {
        if let Some(id) = parse_output_metadata(&text) {
            return Ok(id);
        }
    }
    let Some(apk) = model::install_apk(project, mode) else {
        return Err(format!(
            "没找到 {} 或 {mode} 的 APK，读不到包名",
            metadata.display()
        ));
    };
    let apk_arg = apk.display().to_string();
    if let Some(tool) = build_tools_tool(sdk, "aapt2") {
        let args = vec!["dump".to_string(), "packagename".to_string(), apk_arg.clone()];
        if let Some(text) = run_tool(&tool, &args) {
            if let Some(id) = parse_aapt2_packagename(&text) {
                return Ok(id);
            }
        }
    }
    if let Some(tool) = build_tools_tool(sdk, "aapt") {
        let args = vec!["dump".to_string(), "badging".to_string(), apk_arg];
        if let Some(text) = run_tool(&tool, &args) {
            if let Some(id) = parse_aapt_badging(&text) {
                return Ok(id);
            }
        }
    }
    Err(format!(
        "{} 里没有 applicationId，Android SDK build-tools 里也没有可用的 aapt2 / aapt",
        metadata.display()
    ))
}

/// 从 AGP 的 `output-metadata.json` 里取 `applicationId`。
pub fn parse_output_metadata(text: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let id = value.get("applicationId")?.as_str()?.trim();
    if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

/// `aapt2 dump packagename <APK>` 只打一行包名。
pub fn parse_aapt2_packagename(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    if line.contains("name='") {
        return parse_aapt_badging(line);
    }
    if line.split_whitespace().count() != 1 || !line.contains('.') {
        return None;
    }
    Some(line.to_string())
}

/// `aapt dump badging <APK>` 的包头行：`package: name='com.example' versionCode='1' …`。
pub fn parse_aapt_badging(text: &str) -> Option<String> {
    let line = text
        .lines()
        .find(|line| line.trim_start().starts_with("package:"))?;
    let rest = line.split("name='").nth(1)?;
    let name = rest.split('\'').next()?;
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

/// 从 `cmd package resolve-activity --brief …` 的输出里取 `包名/.Activity`。
///
/// 命中时输出两行：先一行 `priority=…` 的匹配信息（带空格），最后一行才是组件；
/// 找不到时只有 `No activity found` 之类的话。
pub fn parse_resolve_activity(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| line.contains('/') && !line.chars().any(char::is_whitespace))
        .next_back()
        .map(str::to_string)
}

/// `am start -W` 的输出是否表示应用真的起来了。
///
/// 明确成功只有 `Status: ok`；应用已经在前台时 am 会打一行
/// “delivered to currently running top-most instance” 且退出码 0，同样算成功。
/// `Status: timeout`、`Error: …`、`Exception …` 一律不算。
pub fn am_start_ok(output: &str, code: Option<i32>) -> bool {
    if code != Some(0) {
        return false;
    }
    let lower = output.to_ascii_lowercase();
    if lower.contains("error") || lower.contains("exception") {
        return false;
    }
    output.contains("Status: ok")
        || lower.contains("delivered to currently running top-most instance")
}

fn tool_file_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// Android SDK 里 `build-tools/<版本>/` 的某个工具（aapt2 / aapt），取版本号最高的。
fn build_tools_tool(sdk: Option<&Path>, name: &str) -> Option<PathBuf> {
    let dir = sdk?.join("build-tools");
    let mut versions: Vec<(Vec<u64>, PathBuf)> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .map(|entry| {
            let key = entry
                .file_name()
                .to_string_lossy()
                .split(['.', '-', '_'])
                .map(|part| part.parse::<u64>().unwrap_or(0))
                .collect();
            (key, entry.path())
        })
        .collect();
    versions.sort_by(|a, b| b.0.cmp(&a.0));
    let file = tool_file_name(name);
    versions
        .into_iter()
        .map(|(_, dir)| dir.join(&file))
        .find(|candidate| candidate.is_file())
}

fn run_tool(program: &Path, args: &[String]) -> Option<String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    install::no_window(&mut command);
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// 起后台线程逐台打开应用；返回事件通道，由界面 `poll` 消费。
pub fn spawn(request: Request) -> Receiver<Event> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let adb_text = request.adb.display().to_string();
        let serials = match request.serials {
            Some(serials) => serials,
            None => match online_devices(&adb_text, &request.cwd) {
                Ok(serials) => serials,
                Err(error) => {
                    let _ = sender.send(Event::Line { ok: false, text: error });
                    let _ = sender.send(Event::Done { opened: 0, total: 0 });
                    return;
                }
            },
        };
        if serials.is_empty() {
            let _ = sender.send(Event::Line {
                ok: false,
                text: "没有在线设备，没法打开应用（adb devices 里没有 state=device 的设备）".to_string(),
            });
            let _ = sender.send(Event::Done { opened: 0, total: 0 });
            return;
        }
        let total = serials.len();
        let mut opened = 0;
        for serial in &serials {
            if launch_one(&adb_text, &request.cwd, serial, &request.package, &sender) {
                opened += 1;
            }
        }
        let _ = sender.send(Event::Done { opened, total });
    });
    receiver
}

fn online_devices(adb: &str, cwd: &Path) -> Result<Vec<String>, String> {
    let args = vec!["devices".to_string(), "-l".to_string()];
    let (_, text) = adb_run(adb, cwd, &args)?;
    Ok(model::parse_adb_devices(&text)
        .into_iter()
        .filter(|device| device.ready())
        .map(|device| device.serial)
        .collect())
}

/// 跑一条 adb 命令，返回（退出码，stdout + stderr 合并文本）。
fn adb_run(adb: &str, cwd: &Path, args: &[String]) -> Result<(Option<i32>, String), String> {
    let mut command = Command::new(adb);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    install::no_window(&mut command);
    let output = command
        .output()
        .map_err(|error| format!("无法运行 adb：{error}"))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&stderr);
    }
    Ok((output.status.code(), text))
}

/// 在一台设备上打开应用：解析启动入口 → `am start -W`。
fn launch_one(adb: &str, cwd: &Path, serial: &str, package: &str, sender: &Sender<Event>) -> bool {
    let device = format!("设备 {serial}");
    let resolve_args = vec![
        "-s".to_string(),
        serial.to_string(),
        "shell".to_string(),
        "cmd".to_string(),
        "package".to_string(),
        "resolve-activity".to_string(),
        "--brief".to_string(),
        "-a".to_string(),
        "android.intent.action.MAIN".to_string(),
        "-c".to_string(),
        "android.intent.category.LAUNCHER".to_string(),
        package.to_string(),
    ];
    let (_, output) = match adb_run(adb, cwd, &resolve_args) {
        Ok(result) => result,
        Err(error) => {
            let _ = sender.send(Event::Line {
                ok: false,
                text: format!("{device}：{error}"),
            });
            return false;
        }
    };
    let Some(component) = parse_resolve_activity(&output) else {
        let _ = sender.send(Event::Line {
            ok: false,
            text: format!(
                "{device}：没找到启动入口（包名 {package} 不对，或应用没有 LAUNCHER Activity）"
            ),
        });
        push_output(&output, sender);
        return false;
    };
    let start_args = vec![
        "-s".to_string(),
        serial.to_string(),
        "shell".to_string(),
        "am".to_string(),
        "start".to_string(),
        "-W".to_string(),
        "-n".to_string(),
        component.clone(),
    ];
    let (code, output) = match adb_run(adb, cwd, &start_args) {
        Ok(result) => result,
        Err(error) => {
            let _ = sender.send(Event::Line {
                ok: false,
                text: format!("{device}：{error}"),
            });
            return false;
        }
    };
    if am_start_ok(&output, code) {
        let _ = sender.send(Event::Line {
            ok: true,
            text: format!("已打开 {component}（{device}）"),
        });
        true
    } else {
        let _ = sender.send(Event::Line {
            ok: false,
            text: format!(
                "{device}：启动 {component} 失败（退出码 {}）",
                code.map(|code| code.to_string())
                    .unwrap_or_else(|| "-".to_string())
            ),
        });
        push_output(&output, sender);
        false
    }
}

/// 把 am / pm 的原始输出附在错误后面，最多 12 行，别把控制台刷满。
fn push_output(output: &str, sender: &Sender<Event>) {
    for line in output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(12)
    {
        let _ = sender.send(Event::Line {
            ok: false,
            text: format!("  {line}"),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_metadata_yields_the_application_id() {
        let text = r#"{
            "version": 3,
            "artifactType": { "type": "APK", "kind": "Directory" },
            "applicationId": "com.buyi.autostart.debug",
            "variantName": "debug",
            "elements": [{ "type": "SINGLE", "outputFile": "app-debug.apk" }]
        }"#;
        assert_eq!(
            parse_output_metadata(text),
            Some("com.buyi.autostart.debug".to_string())
        );
        // 老版本 AGP 没有 applicationId 字段、空串、坏 JSON 都当没有
        assert_eq!(parse_output_metadata(r#"{ "variantName": "debug" }"#), None);
        assert_eq!(parse_output_metadata(r#"{ "applicationId": "  " }"#), None);
        assert_eq!(parse_output_metadata("{broken"), None);
    }

    #[test]
    fn aapt_tools_output_is_parsed_into_a_package_name() {
        assert_eq!(
            parse_aapt2_packagename("com.buyi.autostart\n"),
            Some("com.buyi.autostart".to_string())
        );
        assert_eq!(parse_aapt2_packagename(""), None);
        assert_eq!(parse_aapt2_packagename("error: failed to open APK"), None);

        let badging = "package: name='com.buyi.autostart.debug' versionCode='7' versionName='1.0'\n\
                       sdkVersion:'26'\n\
                       application-label:'AutoStart'\n";
        assert_eq!(
            parse_aapt_badging(badging),
            Some("com.buyi.autostart.debug".to_string())
        );
        assert_eq!(parse_aapt_badging("ERROR: dump failed"), None);
        assert_eq!(parse_aapt_badging("package: versionCode='1'"), None);
    }

    #[test]
    fn resolve_activity_output_yields_the_component() {
        let hit = "priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true\n\
                   com.buyi.autostart/.MainActivity\n";
        assert_eq!(
            parse_resolve_activity(hit),
            Some("com.buyi.autostart/.MainActivity".to_string())
        );
        let miss = "priority=0 preferredOrder=0 match=0x108000 specificIndex=-1 isDefault=true\n\
                    No activity found\n";
        assert_eq!(parse_resolve_activity(miss), None);
        assert_eq!(parse_resolve_activity(""), None);
    }

    #[test]
    fn am_start_only_counts_explicit_success() {
        let ok = "Starting: Intent { cmp=com.buyi.autostart/.MainActivity }\n\
                  Status: ok\n\
                  LaunchState: COLD\n\
                  Complete\n";
        assert!(am_start_ok(ok, Some(0)));

        let already_top = "Starting: Intent { cmp=com.buyi.autostart/.MainActivity }\n\
                           Warning: Activity not started, intent has been delivered to currently running top-most instance.\n";
        assert!(am_start_ok(already_top, Some(0)));

        let timeout = "Starting: Intent { cmp=com.buyi.autostart/.MainActivity }\nStatus: timeout\n";
        assert!(!am_start_ok(timeout, Some(0)));

        let error = "Error: Activity not started, unable to resolve Intent { act=android.intent.action.MAIN }\n";
        assert!(!am_start_ok(error, Some(0)));

        let exception = "Exception occurred while executing 'start':\njava.lang.SecurityException: Permission Denial\n";
        assert!(!am_start_ok(exception, Some(0)));

        // 退出码不对就不算成功，哪怕输出里碰巧带了 Status: ok
        assert!(!am_start_ok(ok, Some(1)));
        assert!(!am_start_ok(ok, None));
    }

    #[test]
    fn build_tools_tool_picks_the_highest_version_with_that_binary() {
        let root = std::env::temp_dir().join(format!("td-launch-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tools = root.join("build-tools");
        std::fs::create_dir_all(tools.join("9.0.0")).expect("建旧版本目录");
        std::fs::create_dir_all(tools.join("34.0.0")).expect("建新版本目录");
        std::fs::create_dir_all(tools.join("34.0.1-rc1")).expect("建更高版本目录");

        // 只有 34.0.0 有 aapt2：应当退到它，而不是因为 34.0.1-rc1 没有就放弃
        std::fs::write(
            tools.join("34.0.0").join(tool_file_name("aapt2")),
            b"x",
        )
        .expect("写 aapt2");
        assert_eq!(
            build_tools_tool(Some(&root), "aapt2"),
            Some(tools.join("34.0.0").join(tool_file_name("aapt2")))
        );

        // 34.0.1-rc1 也有时取版本更高的它
        std::fs::write(
            tools.join("34.0.1-rc1").join(tool_file_name("aapt2")),
            b"x",
        )
        .expect("写 rc 版 aapt2");
        assert_eq!(
            build_tools_tool(Some(&root), "aapt2"),
            Some(tools.join("34.0.1-rc1").join(tool_file_name("aapt2")))
        );

        // 没有 SDK、没有 build-tools 目录、没有这个工具都是 None
        assert_eq!(build_tools_tool(None, "aapt2"), None);
        assert_eq!(build_tools_tool(Some(&root.join("nope")), "aapt2"), None);
        assert_eq!(build_tools_tool(Some(&root), "aapt"), None);
        std::fs::remove_dir_all(&root).ok();
    }

    fn android_project(root: &Path) -> Project {
        Project {
            id: "d:\\demo".to_string(),
            path: root.to_path_buf(),
            build_root: root.to_path_buf(),
            display_name: "demo".to_string(),
            kind: model::ProjectKind::Android,
            modules: Vec::new(),
            module: Some(":app".to_string()),
            entry: None,
            note: String::new(),
            parent: None,
            implicit: false,
            child_count: 0,
            platforms: model::FlutterPlatforms::default(),
            run_target: None,
            runnable: false,
            install_device: None,
        }
    }

    #[test]
    fn application_id_reads_output_metadata_before_touching_any_tool() {
        let root = std::env::temp_dir().join(format!("td-launch-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let debug_dir = root
            .join("app")
            .join("build")
            .join("outputs")
            .join("apk")
            .join("debug");
        std::fs::create_dir_all(&debug_dir).expect("建产物目录");
        std::fs::write(
            debug_dir.join("output-metadata.json"),
            r#"{ "applicationId": "com.buyi.autostart.debug" }"#,
        )
        .expect("写 metadata");

        let demo = android_project(&root);
        assert_eq!(
            application_id(&demo, "debug", None),
            Ok("com.buyi.autostart.debug".to_string())
        );

        // release 既没 metadata 也没有 APK：报清楚缺什么，不去碰工具
        let error = application_id(&demo, "release", None).expect_err("release 读不到包名");
        assert!(error.contains("output-metadata.json"), "{error}");
        std::fs::remove_dir_all(&root).ok();
    }
}
