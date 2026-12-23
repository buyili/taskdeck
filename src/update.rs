//! 在线更新：查 GitHub 上的最新 Release，下载 setup.exe，交给 NSIS 安装向导。
//!
//! 不引 HTTP 库：Windows 10 1803 起系统自带 `curl.exe`，查接口和下载都走它，
//! 依赖表里仍然只有 cpui + serde + serde_json，不用为一个 GET 塞进整套 TLS。
//! 子进程一律带 `CREATE_NO_WINDOW`，不会闪黑框。
//!
//! 接口地址可以用环境变量 `TASKDECK_UPDATE_API` 覆盖，便于拿别的仓库做联调。

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
use std::time::Duration;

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
    /// 单文件安装包 `*-setup.exe`。没有它就只能去网页手动下载。
    pub setup: Option<Asset>,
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
    if let Some(assets) = json.get("assets").and_then(|value| value.as_array()) {
        for item in assets {
            let (Some(name), Some(url)) = (
                item.get("name").and_then(|value| value.as_str()),
                item.get("browser_download_url").and_then(|value| value.as_str()),
            ) else {
                continue;
            };
            if !name.to_ascii_lowercase().ends_with("-setup.exe") {
                continue;
            }
            setup = Some(Asset {
                name: name.to_string(),
                url: url.to_string(),
                size: item.get("size").and_then(|value| value.as_u64()).unwrap_or(0),
            });
            break;
        }
    }

    Ok(Release {
        version: version_text,
        page,
        published,
        notes,
        setup,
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
pub fn run_installer(path: &std::path::Path) -> Result<(), String> {
    Command::new(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法启动安装程序：{error}"))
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
        let asset = release.setup.expect("应挑出 setup.exe");
        assert_eq!(asset.name, "TaskDeck-0.3.0-x64-setup.exe");
        assert_eq!(asset.size, 2048);
        assert!(is_newer(version::VERSION, &release.version) || version::VERSION == "0.3.0");
    }

    #[test]
    fn parse_release_without_assets() {
        let body = r#"{"tag_name": "0.2.0"}"#;
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        let release = release_of(&json).unwrap();
        assert_eq!(release.version, "0.2.0");
        assert!(release.setup.is_none());
        assert!(!is_newer(version::VERSION, &release.version) || version::VERSION == "0.2.0");
    }

    #[test]
    fn reject_release_without_tag() {
        let json: serde_json::Value = serde_json::from_str(r#"{"html_url": "x"}"#).unwrap();
        assert!(release_of(&json).is_err());
    }
}
