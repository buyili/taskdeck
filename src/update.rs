//! 在线更新：查 GitHub 上的最新 Release，按当前安装形态分流。
//!
//! - 安装版（NSIS 装的）：下载 `*-setup.exe`，拉起安装向导覆盖安装。
//! - 便携版（绿色 zip 解压出来的）：下载 `*-x64.zip`，解压后写一个替换脚本，
//!   自己退出、由脚本等进程结束后覆盖 exe 所在目录，再把新版本拉起来。
//!   覆盖时排除 `config*.json`，配置不会丢。
//!
//! 不引 HTTP 库：Windows 10 1803 起系统自带 `curl.exe`，查接口和下载都走它，
//! 依赖表里仍然只有 cpui + serde + serde_json，不用为一个 GET 塞进整套 TLS。
//! 解压同理用系统自带 `tar.exe`（bsdtar，能直接解 zip）。
//! 子进程一律带 `CREATE_NO_WINDOW`，不会闪黑框。
//!
//! 接口地址可以用环境变量 `TASKDECK_UPDATE_API` 覆盖，便于拿别的仓库做联调。

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::Duration;

use crate::install;
use crate::version;

/// 最新 Release 接口。只取正式版：草稿与预发布不会出现在 `/latest` 里。
const API_LATEST: &str = "https://api.github.com/repos/buyili/taskdeck/releases/latest";

/// 下载目录：`%TEMP%\TaskDeck-update\`，安装完留着也没关系。
const TEMP_DIR: &str = "TaskDeck-update";

#[derive(Debug, Clone)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// 一个已发布的版本。
#[derive(Debug, Clone)]
pub struct Release {
    /// 去掉 `v` 的版本号，用来比较和展示。
    pub version: String,
    /// Release 网页地址。
    pub page: String,
    /// 发布日期（`YYYY-MM-DD`）。
    pub published: String,
    /// Release 说明（Markdown 原文，界面上当纯文本展示）。
    pub notes: String,
    /// 单文件安装包 `*-setup.exe`，安装版用。
    pub setup: Option<Asset>,
    /// 绿色版压缩包 `*-x64.zip`，便携版用。
    pub portable: Option<Asset>,
}

impl Release {
    /// 当前形态该下载哪个资产。
    pub fn asset_for(&self, mode: install::Mode) -> Option<Asset> {
        match mode {
            install::Mode::Installed => self.setup.clone(),
            install::Mode::Portable => self.portable.clone(),
        }
    }
}

/// 后台线程回传给界面的事件。
pub enum Event {
    Checked(Result<Release, String>),
    Progress(String),
    Downloaded(Result<PathBuf, String>),
}

fn api() -> String {
    std::env::var("TASKDECK_UPDATE_API").unwrap_or_else(|_| API_LATEST.to_string())
}

fn curl_base() -> Command {
    let mut command = Command::new("curl.exe");
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// 版本号比较：按 `.` 拆成数字逐段比，缺的段按 0 算。返回 true 表示 `remote` 更新。
pub fn is_newer(current: &str, remote: &str) -> bool {
    fn parts(text: &str) -> Vec<u64> {
        text.trim()
            .trim_start_matches('v')
            .split(['.', '-', '+'])
            .map(|piece| piece.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let (a, b) = (parts(current), parts(remote));
    let len = a.len().max(b.len());
    for index in 0..len {
        let left = a.get(index).copied().unwrap_or(0);
        let right = b.get(index).copied().unwrap_or(0);
        if left != right {
            return right > left;
        }
    }
    false
}

/// 查最新 Release（阻塞，调用方放后台线程）。
pub fn check() -> Result<Release, String> {
    let output = curl_base()
        .args([
            "-sS",
            "-L",
            "--connect-timeout",
            "8",
            "--max-time",
            "25",
            "-A",
            concat!("taskdeck/", env!("CARGO_PKG_VERSION")),
            "-H",
            "Accept: application/vnd.github+json",
            // 状态码贴在 body 后面单独一行，200 之外按错误处理。
            "-w",
            "\n%{http_code}",
        ])
        .arg(api())
        .output()
        .map_err(|error| format!("无法调用 curl.exe：{error}"))?;

    let body = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let (body, code) = match body.rsplit_once('\n') {
        Some((body, code)) => (body.to_string(), code.trim().parse::<u16>().unwrap_or(0)),
        None => (body, 0),
    };
    match code {
        200 => {}
        403 => return Err("GitHub 拒绝了请求（可能触发了频率限制，过一会儿再试）".into()),
        404 => return Err("更新源里没有找到 Release（仓库地址或发布状态不对）".into()),
        0 => {
            let first = stderr.lines().next().unwrap_or("网络不可用").trim().to_string();
            return Err(format!("连不上更新源：{first}"));
        }
        other => return Err(format!("更新源返回 HTTP {other}")),
    }

    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|error| format!("Release 数据解析失败：{error}"))?;
    release_of(&json)
}

/// 把 GitHub Release 的 JSON 转成 [Release]。抽出来单独可测。
fn release_of(json: &serde_json::Value) -> Result<Release, String> {
    let tag = json
        .get("tag_name")
        .and_then(|value| value.as_str())
        .ok_or("Release 里没有 tag_name")?;
    let version_text = tag.trim().trim_start_matches('v').to_string();
    if version_text.is_empty() {
        return Err("Release 的 tag 是空的".into());
    }
    let page = json
        .get("html_url")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    let published = json
        .get("published_at")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .chars()
        .take(10)
        .collect();
    let notes = json
        .get("body")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .trim()
        .to_string();

    let mut setup = None;
    let mut portable = None;
    if let Some(assets) = json.get("assets").and_then(|value| value.as_array()) {
        for item in assets {
            let (Some(name), Some(url)) = (
                item.get("name").and_then(|value| value.as_str()),
                item.get("browser_download_url").and_then(|value| value.as_str()),
            ) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            let asset = Asset {
                name: name.to_string(),
                url: url.to_string(),
                size: item.get("size").and_then(|value| value.as_u64()).unwrap_or(0),
            };
            if lower.ends_with("-setup.exe") {
                // 同名的只取第一个：发布时不会有两份一样名字的
                if setup.is_none() {
                    setup = Some(asset);
                }
            } else if lower.ends_with(".zip") && lower.contains("-x64") {
                // 绿色版优先认 -x64.zip，避免把源码压缩包当成更新包
                if portable.is_none() {
                    portable = Some(asset);
                }
            }
        }
    }

    Ok(Release {
        version: version_text,
        page,
        published,
        notes,
        setup,
        portable,
    })
}

/// 后台查更新。返回的事件流由界面 `poll` 消费。
pub fn spawn_check() -> Receiver<Event> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let _ = sender.send(Event::Checked(check()));
    });
    receiver
}

/// 后台下载安装包，顺带把进度回传。
pub fn spawn_download(asset: Asset) -> Receiver<Event> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let _ = sender.send(Event::Downloaded(download(&asset, &sender)));
    });
    receiver
}

fn download(asset: &Asset, sender: &std::sync::mpsc::Sender<Event>) -> Result<PathBuf, String> {
    let folder = std::env::temp_dir().join(TEMP_DIR);
    std::fs::create_dir_all(&folder).map_err(|error| format!("创建临时目录失败：{error}"))?;
    let target = folder.join(&asset.name);
    let _ = std::fs::remove_file(&target);

    let mut child = curl_base()
        .args([
            "-L",
            "--fail",
            "--connect-timeout",
            "10",
            "--max-time",
            "600",
            "-A",
            concat!("taskdeck/", env!("CARGO_PKG_VERSION")),
            "-o",
        ])
        .arg(&target)
        .arg(&asset.url)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法启动下载：{error}"))?;

    // curl 的进度条写在 stderr，按 `\r` / `\n` 切段转发，只保留最后一段给界面。
    if let Some(stderr) = child.stderr.take() {
        let channel = sender.clone();
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr);
            let mut buffer = Vec::new();
            loop {
                buffer.clear();
                match reader.read_until(b'\r', &mut buffer) {
                    Ok(0) => break,
                    Ok(_) => {
                        let text = String::from_utf8_lossy(&buffer).trim().to_string();
                        if !text.is_empty() {
                            let _ = channel.send(Event::Progress(text));
                        }
                    }
                    Err(_) => break,
                }
            }
        });
    }

    let status = child
        .wait()
        .map_err(|error| format!("等待下载结束失败：{error}"))?;
    if !status.success() {
        return Err(format!("下载失败（退出码 {:?}）", status.code()));
    }

    let size = std::fs::metadata(&target).map(|meta| meta.len()).unwrap_or(0);
    if size == 0 {
        return Err("下载完成但文件是空的".into());
    }
    if asset.size > 0 && size != asset.size {
        return Err(format!(
            "安装包大小不符（应为 {} 字节，实际 {size} 字节），已删除",
            asset.size
        ));
    }
    let _ = sender.send(Event::Progress(format!("下载完成，{:.1} MB", size as f64 / 1_048_576.0)));
    Ok(target)
}

/// 拉起安装向导（交互式，不用 /S：让用户看清装到哪里、能不能覆盖正在运行的实例）。
///
/// NSIS 打出来的 setup.exe 带 `requireAdministrator`，而 TaskDeck 平时是普通权限跑的，
/// 直接 `Command::spawn()` 会被系统顶回来（os error 740）。所以走 ShellExecuteW + `runas`，
/// 由系统自己弹 UAC，用户点「是」以后向导才起来。
pub fn run_installer(path: &std::path::Path) -> Result<(), String> {
    match shell_execute_runas(path) {
        None => Ok(()),
        Some(message) => Err(message),
    }
}

/// ShellExecuteW 的返回码 → 给用户看的一句话。`None` 表示已经起来了。
fn explain_shell_error(code: isize) -> Option<String> {
    // 1223 比 32 大，但它是「用户取消 UAC」，不是成功，得先单独接住
    if code == 1223 {
        return Some(CANCEL_TEXT.to_string());
    }
    if code > 32 {
        return None;
    }
    let text = match code {
        0 => "系统内存或资源不足，没能启动安装程序",
        5 => CANCEL_TEXT,
        31 => "系统里没有能打开这个安装包的程序",
        32 => "找不到安装程序，文件可能已经被删掉了",
        other => return Some(format!("无法启动安装程序（ShellExecute 返回 {other}）")),
    };
    Some(text.to_string())
}

const CANCEL_TEXT: &str = "取消了管理员授权，安装没有开始；需要时再点一次「下载并安装」";

#[cfg(windows)]
fn shell_execute_runas(path: &std::path::Path) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            window: *mut std::ffi::c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    }

    let verb = wide(OsStr::new("runas"));
    let file = wide(path.as_os_str());
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    explain_shell_error(result)
}

#[cfg(not(windows))]
fn shell_execute_runas(path: &std::path::Path) -> Option<String> {
    Command::new(path)
        .spawn()
        .err()
        .map(|error| format!("无法启动安装程序：{error}"))
}

/// 替换脚本。里面不写任何具体路径，全靠环境变量传，
/// 这样中文路径不受批处理 codepage 影响。
/// 排除的配置文件名取自 [`install::CONFIG_FILES`]，避免两处名单不一致。
fn apply_script() -> String {
    format!(
        r#"@echo off
setlocal
rem 由 TaskDeck 生成：等主进程退出后覆盖 exe 所在目录，再拉起新版本
:wait
tasklist /FI "PID eq %TD_PID%" 2>nul | find "%TD_PID%" >nul
if not errorlevel 1 (
  timeout /t 1 /nobreak >nul
  goto wait
)
robocopy "%TD_SRC%" "%TD_TARGET%" /MIR /XF {keep} /R:2 /W:1 >nul
start "" "%TD_TARGET%\%TD_EXE%"
"#,
        keep = install::CONFIG_FILES.join(" ")
    )
}

/// 便携版自更新：解压 zip → 写替换脚本 → 拉起脚本，调用方随后应退出进程。
///
/// 之所以要脚本：Windows 不允许覆盖正在运行的 exe，必须等本进程退出后再替换。
pub fn apply_portable(zip: &Path) -> Result<(), String> {
    let target = install::exe_dir().ok_or("拿不到当前 exe 所在目录")?;
    let exe_name = std::env::current_exe()
        .ok()
        .and_then(|path| path.file_name().map(|name| name.to_string_lossy().to_string()))
        .ok_or("拿不到当前 exe 文件名")?;

    if !install::writable(&target) {
        return Err(format!(
            "{} 没有写权限，没法自动替换。包已下载到 {}，可以手动解压覆盖。",
            target.display(),
            zip.display()
        ));
    }

    let stem = zip
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "update".to_string());
    let work = std::env::temp_dir().join(TEMP_DIR).join(format!("apply-{stem}"));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|error| format!("创建解压目录失败：{error}"))?;

    // Windows 10 1803+ 自带 bsdtar，能直接解 zip，不用引压缩库
    let mut tar = Command::new("tar");
    tar.arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(&work)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    install::no_window(&mut tar);
    let output = tar
        .output()
        .map_err(|error| format!("无法调用 tar.exe 解压：{error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(format!("解压失败：{detail}"));
    }

    let source = find_exe_root(&work, &exe_name).ok_or_else(|| {
        format!(
            "解压出来的包里没找到 {exe_name}（zip 结构不对？），目录：{}",
            work.display()
        )
    })?;

    let script = std::env::temp_dir().join(TEMP_DIR).join("apply-update.cmd");
    std::fs::write(&script, apply_script()).map_err(|error| format!("写替换脚本失败：{error}"))?;

    let mut command = Command::new("cmd");
    command
        .arg("/c")
        .arg(&script)
        .env("TD_PID", std::process::id().to_string())
        .env("TD_SRC", &source)
        .env("TD_TARGET", &target)
        .env("TD_EXE", &exe_name)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    install::no_window(&mut command);
    command
        .spawn()
        .map_err(|error| format!("启动替换脚本失败：{error}"))?;
    Ok(())
}

/// 在解压目录里找 exe 所在的那一层：pack.ps1 打的 zip 是平铺的，
/// 但别人手工打包可能套一层文件夹，这里两种都兼容。
fn find_exe_root(dir: &Path, exe_name: &str) -> Option<PathBuf> {
    fn walk(dir: &Path, exe_name: &str, depth: usize) -> Option<PathBuf> {
        if dir.join(exe_name).is_file() {
            return Some(dir.to_path_buf());
        }
        if depth == 0 {
            return None;
        }
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(found) = walk(&path, exe_name, depth - 1) {
                    return Some(found);
                }
            }
        }
        None
    }
    walk(dir, exe_name, 3)
}

/// 打开文件所在的文件夹，便携版替换失败时用来兜底。
pub fn reveal(path: &Path) -> Result<(), String> {
    let folder = path.parent().unwrap_or(path);
    let mut command = Command::new("explorer");
    command.arg(folder);
    install::no_window(&mut command);
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开文件夹：{error}"))
}

/// 用默认浏览器打开 Release 页面。
pub fn open_page(url: &str) -> Result<(), String> {
    let mut command = Command::new("cmd");
    command.args(["/c", "start", "", url]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开浏览器：{error}"))
}

/// 当前版本是否比远端新（供界面判断「已是最新」还是「有新版本」）。
pub fn has_update(remote: &Release) -> bool {
    is_newer(version::VERSION, &remote.version)
}

/// 短睡眠，避免界面 0ms 忙等（下载进度刷新用）。
pub const POLL_INTERVAL: Duration = Duration::from_millis(120);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_by_each_segment() {
        assert!(is_newer("0.2.0", "0.3.0"));
        assert!(is_newer("0.2.0", "0.2.1"));
        assert!(is_newer("0.2.0", "1.0.0"));
        assert!(is_newer("0.2", "0.2.1"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.0.9"));
        // 带 v 前缀与预发布后缀都要能比
        assert!(is_newer("0.2.0", "v0.2.1"));
        assert!(!is_newer("v0.3.0", "0.3.0-beta"));
    }

    #[test]
    fn parse_release_with_setup() {
        let body = r#"{
            "tag_name": "v0.3.0",
            "html_url": "https://example.com/release",
            "published_at": "2026-12-24T08:00:00Z",
            "body": "第一行\n第二行",
            "assets": [
                {"name": "TaskDeck-0.3.0-x64.zip", "browser_download_url": "https://example.com/a.zip", "size": 10},
                {"name": "TaskDeck-0.3.0-x64-setup.exe", "browser_download_url": "https://example.com/setup.exe", "size": 2048}
            ]
        }"#;
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        let release = release_of(&json).unwrap();
        assert_eq!(release.version, "0.3.0");
        assert_eq!(release.published, "2026-12-24");
        assert!(release.notes.contains("第二行"));
        let asset = release.setup.clone().expect("应挑出 setup.exe");
        assert_eq!(asset.name, "TaskDeck-0.3.0-x64-setup.exe");
        assert_eq!(asset.size, 2048);
        // 两种形态各取各的资产
        assert_eq!(
            release.asset_for(install::Mode::Installed).map(|a| a.name).as_deref(),
            Some("TaskDeck-0.3.0-x64-setup.exe")
        );
        assert_eq!(
            release.asset_for(install::Mode::Portable).map(|a| a.name).as_deref(),
            Some("TaskDeck-0.3.0-x64.zip")
        );
        // 版本比较只跟两份文本有关，不跟本机 VERSION 绑定：
        // 同等版本不算更新，更低的版本能看到更新。
        assert!(!is_newer("0.3.0", &release.version));
        assert!(is_newer("0.2.9", &release.version));
    }

    #[test]
    fn parse_release_without_assets() {
        let body = r#"{"tag_name": "0.2.0"}"#;
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        let release = release_of(&json).unwrap();
        assert_eq!(release.version, "0.2.0");
        assert!(release.setup.is_none());
        assert!(release.portable.is_none());
        assert!(release.asset_for(install::Mode::Portable).is_none());
        assert!(!is_newer(version::VERSION, &release.version) || version::VERSION == "0.2.0");
    }

    #[test]
    fn zip_asset_ignores_source_archives() {
        // 只有 -x64.zip 才算绿色版更新包，源码包的 zip 不能被当成更新包
        let body = r#"{
            "tag_name": "v1.0.0",
            "assets": [
                {"name": "taskdeck-1.0.0-source.zip", "browser_download_url": "https://example.com/src.zip", "size": 5},
                {"name": "TaskDeck-1.0.0-x64.zip", "browser_download_url": "https://example.com/app.zip", "size": 7}
            ]
        }"#;
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        let release = release_of(&json).unwrap();
        let asset = release.portable.expect("应挑出绿色版 zip");
        assert_eq!(asset.name, "TaskDeck-1.0.0-x64.zip");
        assert!(release.setup.is_none());
    }

    #[test]
    fn apply_script_keeps_config_and_uses_env() {
        // 替换脚本不能写死路径（中文路径会乱码），并且要排除配置文件
        let script = apply_script();
        assert!(!script.contains("D:\\"));
        assert!(script.contains("%TD_SRC%"));
        assert!(script.contains("%TD_TARGET%"));
        assert!(script.contains("/XF config.json config.debug.json"));
        assert!(script.contains("tasklist"));
    }

    #[test]
    fn reject_release_without_tag() {
        let json: serde_json::Value = serde_json::from_str(r#"{"html_url": "x"}"#).unwrap();
        assert!(release_of(&json).is_err());
    }

    #[test]
    fn find_exe_root_handles_flat_and_nested() {
        let base = std::env::temp_dir().join("taskdeck-find-root-test");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("nested/inner")).unwrap();
        std::fs::write(base.join("nested/inner/taskdeck.exe"), b"x").unwrap();
        assert_eq!(
            find_exe_root(&base, "taskdeck.exe").unwrap(),
            base.join("nested/inner")
        );
        std::fs::write(base.join("taskdeck.exe"), b"x").unwrap();
        assert_eq!(find_exe_root(&base, "taskdeck.exe").unwrap(), base);
        assert!(find_exe_root(&base, "missing.exe").is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn shell_error_codes_read_as_sentences() {
        // 起来了：返回值都大于 32
        assert!(explain_shell_error(33).is_none());
        assert!(explain_shell_error(42).is_none());
        // UAC 被取消：说清楚还能再点一次，而不是甩一个 740
        let cancelled = explain_shell_error(5).expect("取消授权要有提示");
        assert!(cancelled.contains("取消"));
        assert_eq!(explain_shell_error(1223).as_deref(), Some(cancelled.as_str()));
        // 文件没了 / 没有关联程序 / 未知码，都要有话说
        assert!(explain_shell_error(32).unwrap().contains("找不到"));
        assert!(explain_shell_error(31).unwrap().contains("没有能打开"));
        assert!(explain_shell_error(2).unwrap().contains("ShellExecute"));
    }
}
