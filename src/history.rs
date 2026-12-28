//! 持久化构建任务历史与逐任务日志。

use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::store;

const HISTORY_LIMIT: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Success,
    Failed,
    Aborted,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Success => "成功",
            Outcome::Failed => "失败",
            Outcome::Aborted => "已中止",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub project_id: String,
    pub project_name: String,
    pub action: String,
    pub command: String,
    pub started_at: u64,
    pub duration_secs: u64,
    pub outcome: Outcome,
    pub exit_code: Option<i32>,
    pub log_file: String,
}

pub fn dir() -> PathBuf {
    store::dir().join("logs")
}

pub fn log_file(id: u64) -> String {
    format!("task-{id}.log")
}

pub fn unique_id_at(dir: &Path) -> u64 {
    let mut id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    while dir.join(log_file(id)).exists() {
        id = id.saturating_add(1);
    }
    id
}

pub fn create_unique_log(dir: &Path, lines: &[String]) -> io::Result<(u64, PathBuf)> {
    loop {
        let id = unique_id_at(dir);
        match create_log_at(dir, id, lines) {
            Ok(path) => return Ok((id, path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

pub fn create_log_at(dir: &Path, id: u64, lines: &[String]) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(log_file(id));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    for line in lines {
        writeln!(file, "{line}")?;
    }
    Ok(path)
}

pub fn append_lines(path: &Path, lines: &[String]) -> io::Result<()> {
    let mut file = OpenOptions::new().append(true).open(path)?;
    for line in lines {
        writeln!(file, "{line}")?;
    }
    Ok(())
}

pub fn load_at(dir: &Path) -> Result<Vec<Entry>, String> {
    let path = dir.join("history.json");
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| format!("无法解析任务历史 {}：{error}", path.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("无法读取任务历史 {}：{error}", path.display())),
    }
}

pub fn record_at(dir: &Path, entry: Entry) -> Result<(Vec<Entry>, Vec<String>), String> {
    fs::create_dir_all(dir)
        .map_err(|error| format!("无法创建日志目录 {}：{error}", dir.display()))?;
    let mut entries = load_at(dir)?;
    entries.retain(|known| known.id != entry.id);
    entries.insert(0, entry);
    let expired: Vec<Entry> = entries.drain(HISTORY_LIMIT.min(entries.len())..).collect();
    let text = serde_json::to_string_pretty(&entries)
        .map_err(|error| format!("无法序列化任务历史：{error}"))?;
    fs::write(dir.join("history.json"), text)
        .map_err(|error| format!("无法保存任务历史：{error}"))?;

    let mut cleanup_errors = Vec::new();
    for old in expired {
        match safe_log_path(dir, &old) {
            Some(path) => {
                if let Err(error) = fs::remove_file(&path) {
                    if error.kind() != io::ErrorKind::NotFound {
                        cleanup_errors.push(format!("无法清理旧日志 {}：{error}", path.display()));
                    }
                }
            }
            None => cleanup_errors.push(format!("拒绝清理不安全的日志路径：{}", old.log_file)),
        }
    }
    Ok((entries, cleanup_errors))
}

pub fn read_log_at(dir: &Path, entry: &Entry) -> Result<Vec<String>, String> {
    let path =
        safe_log_path(dir, entry).ok_or_else(|| format!("无效的日志路径：{}", entry.log_file))?;
    let metadata = fs::symlink_metadata(&path)
        .map_err(|error| format!("无法打开任务日志 {}：{error}", path.display()))?;
    if !metadata.file_type().is_file() {
        return Err(format!("任务日志不是普通文件：{}", path.display()));
    }
    let file = fs::File::open(&path)
        .map_err(|error| format!("无法打开任务日志 {}：{error}", path.display()))?;
    BufReader::new(file)
        .lines()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("无法读取任务日志 {}：{error}", path.display()))
}

fn safe_log_path(dir: &Path, entry: &Entry) -> Option<PathBuf> {
    let expected = log_file(entry.id);
    let path = Path::new(&entry.log_file);
    if entry.log_file == expected && path.components().count() == 1 {
        Some(dir.join(path))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("taskdeck-history-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建立临时目录");
        dir
    }

    fn entry(id: u64) -> Entry {
        Entry {
            id,
            project_id: "demo".to_string(),
            project_name: "demo".to_string(),
            action: "编译".to_string(),
            command: "cargo build".to_string(),
            started_at: id,
            duration_secs: 1,
            outcome: Outcome::Success,
            exit_code: Some(0),
            log_file: log_file(id),
        }
    }

    #[test]
    fn task_logs_round_trip_and_are_bounded() {
        let dir = temp_dir("round-trip");
        let log = create_log_at(&dir, 1, &["开始".to_string()]).expect("创建日志");
        append_lines(&log, &["完成".to_string()]).expect("追加日志");
        assert_eq!(
            read_log_at(&dir, &entry(1)).expect("读取日志"),
            ["开始", "完成"]
        );

        let (items, errors) = record_at(&dir, entry(1)).expect("保存历史");
        assert!(errors.is_empty());
        assert_eq!(items, [entry(1)]);
        assert_eq!(load_at(&dir).expect("读取历史"), [entry(1)]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn history_retention_removes_expired_log_files() {
        let dir = temp_dir("retention");
        for id in 0..=HISTORY_LIMIT as u64 {
            create_log_at(&dir, id, &[]).expect("创建日志");
            record_at(&dir, entry(id)).expect("保存历史");
        }
        let items = load_at(&dir).expect("读取历史");
        assert_eq!(items.len(), HISTORY_LIMIT);
        assert!(!dir.join(log_file(0)).exists());
        assert!(dir.join(log_file(HISTORY_LIMIT as u64)).exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn history_never_reads_a_path_outside_its_log_directory() {
        let dir = temp_dir("unsafe-path");
        let mut item = entry(1);
        item.log_file = "history.json".to_string();
        assert!(read_log_at(&dir, &item).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_history_is_reported_without_being_overwritten() {
        let dir = temp_dir("corrupt-index");
        let path = dir.join("history.json");
        fs::write(&path, "{broken").expect("写入损坏索引");
        assert!(record_at(&dir, entry(1)).is_err());
        assert_eq!(fs::read_to_string(&path).expect("读取索引"), "{broken");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn concurrent_tasks_get_distinct_log_ids() {
        let dir = temp_dir("unique-ids");
        let (_, first) = create_unique_log(&dir, &[]).expect("创建第一份日志");
        let (_, second) = create_unique_log(&dir, &[]).expect("创建第二份日志");
        assert_ne!(first, second);
        let _ = fs::remove_dir_all(dir);
    }
}
