//! 「选择工程目录」弹窗的浏览状态：当前目录、搜索词，以及据此算出来的目录列表。
//!
//! 搜索词为空时列当前目录的子目录；有搜索词时在「当前目录 + 常用工作区」里递归找
//! 目录名或路径命中的项。层数和扫描数量都封顶，在大盘上每敲一个键也不至于卡住。

use std::path::{Path, PathBuf};

/// 递归搜索最多下探几层。
const SEARCH_DEPTH: usize = 3;
/// 一次搜索最多扫多少个目录。
const SEARCH_LIMIT: usize = 800;
/// 一次搜索最多收多少条结果。
const SEARCH_HITS: usize = 200;
/// 这些目录名基本不可能是工程本体，搜索时整棵跳过。
/// 只用来剪搜索，不影响浏览——浏览时藏掉 `Windows`、`ProgramData` 反而让人以为盘里没这些目录。
const SKIP: &[&str] = &[
    "node_modules",
    "target",
    "build",
    "dist",
    "bin",
    "obj",
    ".git",
    ".gradle",
    ".dart_tool",
    ".idea",
    ".vs",
    "windows",
    "windowsapps",
    "appdata",
    "programdata",
];

/// 连浏览都不该出现的系统垃圾目录（名字统一小写比较）。
const SYSTEM_NOISE: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "recovery",
    "config.msi",
    "perflogs",
    "$winreagent",
    "documents and settings",
];

/// 记住 `rows` 是按什么条件算出来的，条件没变就直接复用。
struct Cache {
    dir: PathBuf,
    query: String,
    roots: Vec<PathBuf>,
    at_computer: bool,
}

pub struct Picker {
    dir: PathBuf,
    /// 停在「此电脑」这一层：`dir` 记着来处，界面上列的是所有盘符。
    at_computer: bool,
    query: String,
    selected: Option<PathBuf>,
    rows: Vec<PathBuf>,
    cache: Option<Cache>,
}

impl Picker {
    /// `start` 不存在时向上退到最近的已存在目录。
    pub fn new(start: PathBuf) -> Self {
        Picker {
            dir: nearest_dir(&start),
            at_computer: false,
            query: String::new(),
            selected: None,
            rows: Vec::new(),
            cache: None,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn at_computer(&self) -> bool {
        self.at_computer
    }

    pub fn query_mut(&mut self) -> &mut String {
        &mut self.query
    }

    pub fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    pub fn selected(&self) -> Option<&Path> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, path: &Path) {
        self.selected = Some(path.to_path_buf());
    }

    /// 进入某个目录，顺手清掉搜索词。传空路径表示去「此电脑」挑盘符。
    pub fn go(&mut self, dir: PathBuf) {
        if dir.as_os_str().is_empty() {
            self.at_computer = true;
        } else {
            self.dir = nearest_dir(&dir);
            self.at_computer = false;
        }
        self.query.clear();
        self.selected = None;
        self.cache = None;
    }

    /// 上一级；盘符根的上一级是「此电脑」，传回空路径。
    pub fn up(&mut self) -> Option<PathBuf> {
        if self.at_computer {
            return None;
        }
        Some(match self.dir.parent() {
            Some(parent) => parent.to_path_buf(),
            None => PathBuf::new(),
        })
    }

    /// 当前该显示的目录列表；`roots` 是常用工作区，搜索时一起扫。
    pub fn rows(&mut self, roots: &[PathBuf]) -> &[PathBuf] {
        let query = self.query.trim().to_lowercase();
        let stale = match &self.cache {
            Some(cache) => {
                cache.dir != self.dir
                    || cache.query != query
                    || cache.roots != roots
                    || cache.at_computer != self.at_computer
            }
            None => true,
        };
        if stale {
            self.rows = if query.is_empty() {
                if self.at_computer {
                    drives()
                } else {
                    read_dirs(&self.dir)
                }
            } else {
                self.search(&query, roots)
            };
            self.cache = Some(Cache {
                dir: self.dir.clone(),
                query,
                roots: roots.to_vec(),
                at_computer: self.at_computer,
            });
        }
        &self.rows
    }

    /// 在当前目录和常用工作区里递归找命中的目录，靠前的先收。
    ///
    /// 默认只比目录名；只有搜索词里带路径分隔符（`MyRepository\TaskDeck` 这种）时
    /// 才连整条路径一起比——否则搜一个 `repo` 会把 `D:\MyRepository` 底下几百个
    /// 目录全捞出来，反而找不到想要的。
    fn search(&self, needle: &str, roots: &[PathBuf]) -> Vec<PathBuf> {
        let path_mode = needle.contains('\\') || needle.contains('/');
        let mut seeds: Vec<PathBuf> = Vec::new();
        // 停在「此电脑」时只有常用工作区能搜，dir 是来处
        if !self.at_computer {
            seeds.push(self.dir.clone());
        }
        for root in roots {
            if !seeds.iter().any(|seed| seed == root) {
                seeds.push(root.clone());
            }
        }
        let mut out: Vec<PathBuf> = Vec::new();
        let mut budget = SEARCH_LIMIT;
        for seed in seeds {
            walk(&seed, 0, needle, path_mode, &mut out, &mut budget);
            if budget == 0 || out.len() >= SEARCH_HITS {
                break;
            }
        }
        // 名字命中的排前面；只是路径里带这个词的往后放
        out.sort_by_cached_key(|path| {
            let name = label_of(path).to_lowercase();
            let name_hit = name.contains(needle);
            (!name_hit, name, path.display().to_string().to_lowercase())
        });
        out
    }
}

/// 这条路径在列表里显示的名字：盘符根显示成 `D:\`，其余取最后一段。
pub fn label_of(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().to_string(),
        None => path.display().to_string(),
    }
}

/// 面包屑：`此电脑` → 盘符 → … → 当前目录，最后一段是当前页。
///
/// 空路径代表「此电脑」这一层（列所有盘符），所以第一段永远是它。
pub fn crumbs(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut parts: Vec<(String, PathBuf)> = vec![(COMPUTER.to_string(), PathBuf::new())];
    if dir.as_os_str().is_empty() {
        return parts;
    }
    let mut chain: Vec<(String, PathBuf)> = Vec::new();
    let mut cursor = dir.to_path_buf();
    loop {
        chain.push((label_of(&cursor), cursor.clone()));
        match cursor.parent() {
            Some(parent) => cursor = parent.to_path_buf(),
            None => break,
        }
    }
    chain.reverse();
    parts.extend(chain);
    parts
}

/// 「此电脑」这一层的名字。
pub const COMPUTER: &str = "此电脑";

/// 这台机器上有卷的盘符，顺序按 A→Z。
pub fn drives() -> Vec<PathBuf> {
    (b'A'..=b'Z')
        .map(|letter| PathBuf::from(format!("{}:\\", letter as char)))
        .filter(|path| path.is_dir())
        .collect()
}

fn walk(
    dir: &Path,
    depth: usize,
    needle: &str,
    path_mode: bool,
    out: &mut Vec<PathBuf>,
    budget: &mut usize,
) {
    if *budget == 0 || out.len() >= SEARCH_HITS {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !skipped(path))
        .collect();
    children.sort_by_key(|path| label_of(path).to_lowercase());
    for child in children {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        // 名字命中；带路径分隔符的搜索词再额外按整条路径命中
        let hit = label_of(&child).to_lowercase().contains(needle)
            || (path_mode && child.display().to_string().to_lowercase().contains(needle));
        if hit {
            out.push(child.clone());
            if out.len() >= SEARCH_HITS {
                return;
            }
        }
        if depth + 1 < SEARCH_DEPTH {
            walk(&child, depth + 1, needle, path_mode, out, budget);
        }
    }
}

fn read_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    // 盘符根下只藏系统垃圾目录，`Windows`、`ProgramData` 这些照常显示
    let at_root = dir.parent().is_none();
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !system_noise(&label_of(path)))
        .filter(|path| at_root || !skipped(path))
        .collect();
    dirs.sort_by_key(|path| label_of(path).to_lowercase());
    dirs
}

/// 隐藏目录、系统垃圾目录，以及搜索时明显无意义的目录名。
fn skipped(path: &Path) -> bool {
    let name = label_of(path);
    system_noise(&name) || SKIP.contains(&name.to_lowercase().as_str())
}

/// 不管在哪一层都不该出现的：点开头、`$Recycle.Bin`、`System Volume Information` 之类。
fn system_noise(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.starts_with('.') || lower.starts_with("~$") || SYSTEM_NOISE.contains(&lower.as_str())
}

fn nearest_dir(path: &Path) -> PathBuf {
    let mut cursor = path.to_path_buf();
    loop {
        if cursor.is_dir() {
            return cursor;
        }
        match cursor.parent() {
            Some(parent) => cursor = parent.to_path_buf(),
            None => {
                return std::env::current_dir().unwrap_or_else(|_| PathBuf::from("C:\\"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_of_drive_root_keeps_the_slash() {
        assert_eq!(label_of(Path::new("D:\\")), "D:\\");
    }

    #[test]
    fn crumbs_walk_up_to_the_root() {
        let crumbs = crumbs(Path::new("D:\\MyRepository\\TaskDeck"));
        let labels: Vec<&str> = crumbs.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, vec![COMPUTER, "D:\\", "MyRepository", "TaskDeck"]);
    }

    #[test]
    fn system_noise_hides_recycle_bin_and_dot_dirs() {
        assert!(system_noise("$Recycle.Bin"));
        assert!(system_noise("System Volume Information"));
        assert!(system_noise(".git"));
        assert!(system_noise("~$temp"));
        // Windows / ProgramData 是真实目录，浏览时要看得到
        assert!(!system_noise("Windows"));
        assert!(!system_noise("ProgramData"));
        // 但它们不该进搜索结果
        assert!(skipped(Path::new("C:\\Windows")));
        assert!(skipped(Path::new("D:\\repo\\node_modules")));
        assert!(!skipped(Path::new("D:\\repo\\src")));
    }


    #[test]
    fn crumbs_at_computer_has_only_the_root() {
        let crumbs = crumbs(Path::new(""));
        let labels: Vec<&str> = crumbs.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(labels, vec![COMPUTER]);
    }

    #[test]
    fn up_from_a_drive_root_lands_on_computer() {
        let mut picker = Picker::new(PathBuf::from("D:\\"));
        let step = picker.up().unwrap();
        // 空路径 = 此电脑
        assert!(step.as_os_str().is_empty());
        picker.go(step);
        assert!(picker.at_computer());
        assert!(picker.up().is_none());
    }

    #[test]
    fn computer_layer_lists_drives_and_switches_into_one() {
        let mut picker = Picker::new(PathBuf::from("D:\\"));
        picker.go(PathBuf::new());
        let rows = picker.rows(&[]).to_vec();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|path| path.parent().is_none()));

        let target = rows[0].clone();
        picker.go(target.clone());
        assert!(!picker.at_computer());
        assert_eq!(picker.dir(), target.as_path());
        // 盘符根下没有搜索词时列的是它的子目录，不是盘符
        assert!(!picker.rows(&[]).iter().any(|path| path.parent().is_none()));
    }

    /// 造一棵临时目录树，返回根目录。
    fn sandbox(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "taskdeck-picker-{}-{}",
            tag,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        for dir in [
            "alpha",
            "alpha/inner-alpha",
            "beta",
            "work/alpha-proj",
            "node_modules/alpha-noise",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        root
    }

    #[test]
    fn search_matches_name_and_reports_only_name_hits_by_default() {
        let root = sandbox("hits");
        let mut picker = Picker::new(root.clone());
        *picker.query_mut() = "alpha".to_string();
        let rows = picker.rows(&[]).to_vec();
        let labels: Vec<String> = rows.iter().map(|path| label_of(path)).collect();

        assert_eq!(labels.first().map(String::as_str), Some("alpha"));
        assert!(labels.contains(&"inner-alpha".to_string()));
        assert!(labels.contains(&"alpha-proj".to_string()));
        // 名字里没有 alpha，只是路径里带 alpha 的不收
        assert!(!labels.contains(&"beta".to_string()));
        // node_modules 整棵跳过，里面的东西不该出现
        assert!(!labels.contains(&"alpha-noise".to_string()));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_with_separator_matches_upper_directory_in_the_path() {
        let root = sandbox("path");
        let mut picker = Picker::new(root.clone());
        // 带路径分隔符才启用整条路径匹配
        *picker.query_mut() = "work\\alpha".to_string();
        let labels: Vec<String> = picker
            .rows(&[])
            .iter()
            .map(|path| label_of(path))
            .collect();

        assert_eq!(labels, vec!["alpha-proj".to_string()]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn search_without_separator_ignores_path_only_hits() {
        let root = sandbox("name-only");
        let mut picker = Picker::new(root.clone());
        *picker.query_mut() = "work".to_string();
        let labels: Vec<String> = picker
            .rows(&[])
            .iter()
            .map(|path| label_of(path))
            .collect();

        // 只命中目录名 work 自己，work\alpha-proj 只靠路径才会命中
        assert_eq!(labels, vec!["work".to_string()]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn empty_query_lists_subdirectories_of_current_dir() {
        let root = sandbox("plain");
        let picker_dir = root.join("beta");
        let mut picker = Picker::new(picker_dir);
        assert!(picker.rows(&[]).is_empty());
        assert!(!picker.searching());

        let _ = std::fs::remove_dir_all(&root);
    }
}
