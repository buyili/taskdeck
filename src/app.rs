//! 主界面：三栏布局、工程状态与任务控制。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use cpui::{Align, App, Appearance, FileDialog, FileDialogOutcome, IconName, Shortcut, Style, Ui};

use crate::detector;
use crate::env::EnvReport;
use crate::history::{self, Entry as HistoryEntry, Outcome as HistoryOutcome};
use crate::icons::KindIcons;
use crate::install;
use crate::instance;
use crate::launch;
use crate::model::{self, CustomCommand, Invocation, Project, ProjectKind, TaskAction};
use crate::picker::{self, Picker};
use crate::runner::{self, RunEvent};
use crate::schedule::{self, Candidate};
use crate::settings::{self, clamp_parallel, DEFAULT_PARALLEL};
use crate::shell_menu;
use crate::store::{self, Saved, SavedProject};
use crate::update::{self, Release};
use crate::version;
use crate::winc;

const LOG_LIMIT: usize = 5000;
/// 控制台「已复制 N 行日志」就地提示停留时长。
const COPY_NOTICE_DURATION: Duration = Duration::from_secs(2);
/// 单个任务至少保留的行数：总量按活跃任务数均分时的下限，
/// 防止同时跑 4 个任务时每个只剩一千多行看不见上下文。
const MIN_JOB_LOG: usize = 600;
/// 中止后等待退出事件的兜底时长。
const ABORT_TIMEOUT: Duration = Duration::from_secs(4);
/// `flutter devices --machine` 最多等多久：它可能被 Flutter 的启动锁挡住，
/// 等下去只会一直转圈，超时就杀掉进程、退回静态目标。
const DEVICE_PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// 更新检查的界面状态。
enum UpdateUi {
    Idle,
    Checking,
    /// 查到新版本。
    Available(Release),
    /// 已是最新，附带远端版本号便于核对。
    UpToDate(String),
    /// 正在下载安装包，附带进度文字。
    Downloading(String),
    /// 安装包已就位，等用户点「退出并安装」。
    Ready {
        path: PathBuf,
        version: String,
        /// 上次点「退出并安装」没走通的原因（如取消 UAC），就地显示在弹窗里。
        error: Option<String>,
    },
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Ok,
    Failed,
    Aborted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Normal,
    Cmd,
    Warn,
    Err,
}

struct LogLine {
    tone: Tone,
    text: String,
    /// 这行属于哪个工程；`None` 是界面自己说的话（版本、错误提示等）。
    ///
    /// 记工程而不是任务：控制台按工程分栏看，同一个工程连跑三次也该落在同一格里。
    project: Option<String>,
}

/// 一次任务执行：一个子进程 + 一条输出通道。
///
/// 全局只有一份 `jobs`，同一个工程同时最多一条（互斥由调度层保证）。
/// `stopping` 记在中止请求的时刻，兜底计时按它算，不再用全局标量。
struct Job {
    /// 递增序号：日志分流、「中止这一个」都按它认。
    id: u64,
    project: String,
    project_name: String,
    action: TaskAction,
    custom_id: Option<u64>,
    action_label: String,
    command: String,
    /// 这个任务是不是真的占着设备（`flutter run -d windows` 就不占）。
    device: bool,
    pid: u32,
    started: Instant,
    started_at: u64,
    history_id: u64,
    history_path: PathBuf,
    history_failed: bool,
    rx: Receiver<RunEvent>,
    /// 已发出中止请求的时刻；`None` 表示还在正常跑。
    stopping: Option<Instant>,
    /// 这次中止是为了重启：退出收口后用同一条运行动作自动重跑一次。
    ///
    /// 手动「中止任务 / 全部中止」会把它清掉——用户要停就停，不能偷偷又起一个。
    restart_after_exit: bool,
}

#[derive(Default)]
struct CustomDialog {
    project: Option<String>,
    editing: Option<u64>,
    label: String,
    program: String,
    arguments: String,
}

/// 一次设备查询（`flutter devices --machine` / `adb devices -l`）：和任务一样是
/// 子进程 + 输出通道，但不进队列、不占车道、不显示「运行中」，只更新设备缓存。
struct DeviceProbe {
    pid: u32,
    started: Instant,
    rx: Receiver<RunEvent>,
    lines: Vec<String>,
}

/// 「安装并打开」里安装成功后接着跑的那一步：后台线程跑 adb，这里收事件写日志。
struct LaunchStep {
    /// 这条启动属于哪个工程（日志归属与状态回写都按它认）。
    project: String,
    /// 触发它的动作文案（「安装 Debug 并打开」），收口时拼状态用。
    action_label: String,
    rx: Receiver<launch::Event>,
    /// 该任务的历史日志文件；启动过程的输出也抄进去，回看历史才完整。
    history_path: Option<PathBuf>,
}

pub struct TaskDeck {
    projects: Vec<Project>,
    selected: Option<usize>,
    env: HashMap<String, EnvReport>,
    logs: Vec<LogLine>,
    /// 正在跑的任务。并行上限由调度层卡（P1 阶段仍为 1），这里只负责装。
    jobs: Vec<Job>,
    /// 等着上车的任务，先进先出。点按钮时如果满了就排在这里，空出位置自动补位。
    queue: VecDeque<Candidate>,
    /// 同时允许跑几个（调度层的容量）。
    parallel_limit: usize,
    /// 工程的短名（显示名截断），工程移除后仍留着给控制台的 tab 和行前缀用。
    project_labels: HashMap<String, String>,
    /// 控制台正在看哪个工程的输出；`None` 是「全部」。
    /// 点左栏工程、点动作按钮都会跟过去，切到哪个工程就看哪个的输出。
    log_filter: Option<String>,
    /// 下一个任务的序号。
    next_job_id: u64,
    outcome: HashMap<String, Outcome>,
    left_width: f32,
    console_height: f32,
    dark: Option<bool>,
    search: String,
    add_open: bool,
    add_path: String,
    add_name: String,
    /// 自绘的目录选择器：「浏览…」打开它，确认后把路径填回 `add_path`。
    picker: Option<Picker>,
    picker_open: bool,
    /// 常用工作区：最近选用过的目录，配置里带着走。
    recent_dirs: Vec<PathBuf>,
    status_line: String,
    /// 控制台复制后的就地提示（文字，出现时间）。画在复制按钮旁边，
    /// 不依赖工程详情那一栏，也不怕同一帧里状态行已经画完。
    copy_notice: Option<(String, Instant)>,
    update: UpdateUi,
    update_rx: Option<Receiver<update::Event>>,
    update_open: bool,
    /// 安装版还是便携版，启动时算一次（要查注册表，不能每帧查）。
    install_mode: install::Mode,
    /// 已交接给它人：便携版替换脚本已拉起，或安装版向导已启动，
    /// 下一帧保存配置并退出进程。
    quitting: bool,
    /// 手动指定的 `dotnet.exe`；None 表示按 PATH 查找。
    dotnet_path: Option<PathBuf>,
    settings_open: bool,
    /// 设置弹窗：分类、只读快照与就地提示。
    settings: settings::State,
    /// 工程类型图标，只在启动时解码一次。
    icons: KindIcons,
    /// 左栏里折叠起来的目录 id（容器行）。
    collapsed: HashSet<String>,
    /// 单实例收件箱：资源管理器右键菜单再开一个目录时，路径从这里进来。
    incoming: Receiver<PathBuf>,
    /// 界面唤醒器已经交给 `instance`，之后来路径会主动跑一帧。
    waker_attached: bool,
    /// 「修改显示名」对话框。
    rename_open: bool,
    rename_name: String,
    rename_index: Option<usize>,
    /// 正在跑的 `flutter devices` 查询；同一时刻只允许一个。
    device_probe: Option<DeviceProbe>,
    /// 上次查询到的设备目标（windows / chrome / 真机 serial …）。
    devices: Vec<model::RunTarget>,
    /// 查询结果的一句话说明：查到几个，或者为什么没查到。
    devices_note: String,
    /// 选中 Flutter 工程时是否自动查一次设备；默认关，设置页可开。
    query_devices: bool,
    /// 「运行」类动作用独立控制台窗口跑（能按 r 热重载、q 退出）；默认开。
    run_in_terminal: bool,
    /// 已经自动查过的工程 id：切来切去不重复起 Flutter 进程。
    auto_queried: Option<String>,
    /// 正在跑的 `adb devices -l` 查询（「安装」的设备列表）。
    install_probe: Option<DeviceProbe>,
    /// 上次查到的 Android 设备，只用于「安装」的选设备下拉。
    install_devices: Vec<model::AdbDevice>,
    /// 安装设备查询的一句话说明：查到几台、几台不可用，或者为什么没查到。
    install_note: String,
    /// 正在进行的「安装成功后打开应用」步骤；不同工程可以同时各跑一个。
    launches: Vec<LaunchStep>,
    custom_commands: HashMap<String, Vec<CustomCommand>>,
    custom_dialog: CustomDialog,
    custom_open: bool,
    history: Vec<HistoryEntry>,
    history_open: bool,
    history_dir: PathBuf,
}

/// 左栏树展开后的一行。
#[derive(Clone, Copy)]
struct TreeRow {
    index: usize,
    /// 0 顶层，1 子工程。
    depth: u8,
    /// 有子项时：`Some(是否已折叠)`；普通工程行为 `None`。
    toggle: Option<bool>,
}

/// 左栏工程行右键菜单里的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowAction {
    OpenDir,
    OpenInWinc,
    CopyPath,
    Rename,
    Redetect,
    Toggle,
    Remove,
}

/// 菜单里的一项；`action` 为 `None` 表示分隔线。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowMenuEntry {
    label: &'static str,
    action: Option<RowAction>,
    danger: bool,
    disabled: bool,
}

/// 某一行该出哪些菜单项。抽成纯函数，菜单内容（顺序、禁用、红字）才能单测。
///
/// `winc` 是这台机器上有没有 Winc：没有就把那一项置灰，不点进去才报错。
fn row_menu(container: bool, implicit: bool, collapsed: bool, winc: bool) -> Vec<RowMenuEntry> {
    let mut entries = vec![
        RowMenuEntry {
            label: "打开目录",
            action: Some(RowAction::OpenDir),
            danger: false,
            disabled: false,
        },
        // 跟「打开目录」配对：一个在资源管理器里看，一个直接开工程。
        // 子工程也能用——交给 Winc 的是它自己的构建根，不是父目录。
        RowMenuEntry {
            label: "在 Winc 中打开",
            action: Some(RowAction::OpenInWinc),
            danger: false,
            disabled: !winc,
        },
        RowMenuEntry {
            label: "复制路径",
            action: Some(RowAction::CopyPath),
            danger: false,
            disabled: false,
        },
        RowMenuEntry {
            label: "",
            action: None,
            danger: false,
            disabled: false,
        },
        // 分组带出来的子工程不写配置，改名和单独移除都无从下手
        RowMenuEntry {
            label: "修改显示名…",
            action: Some(RowAction::Rename),
            danger: false,
            disabled: implicit,
        },
        RowMenuEntry {
            label: "重新识别",
            action: Some(RowAction::Redetect),
            danger: false,
            disabled: false,
        },
    ];
    if container {
        entries.push(RowMenuEntry {
            label: if collapsed {
                "展开分组"
            } else {
                "折叠分组"
            },
            action: Some(RowAction::Toggle),
            danger: false,
            disabled: false,
        });
    }
    entries.push(RowMenuEntry {
        label: "",
        action: None,
        danger: false,
        disabled: false,
    });
    entries.push(RowMenuEntry {
        label: if implicit {
            "移除（随父目录一起）"
        } else {
            "移除工程"
        },
        action: Some(RowAction::Remove),
        danger: true,
        disabled: implicit,
    });
    entries
}

impl TaskDeck {
    pub fn new(saved: Saved, initial: Vec<PathBuf>, incoming: Receiver<PathBuf>) -> Self {
        let mut app = TaskDeck {
            projects: Vec::new(),
            selected: None,
            env: HashMap::new(),
            logs: Vec::new(),
            jobs: Vec::new(),
            queue: VecDeque::new(),
            parallel_limit: match saved.max_parallel {
                0 => DEFAULT_PARALLEL,
                value => clamp_parallel(value as usize),
            },
            project_labels: HashMap::new(),
            log_filter: None,
            next_job_id: 1,
            outcome: HashMap::new(),
            left_width: saved.left_width,
            console_height: saved.console_height,
            dark: saved.dark,
            search: String::new(),
            add_open: false,
            add_path: String::new(),
            add_name: String::new(),
            picker: None,
            picker_open: false,
            recent_dirs: saved.recent_dirs.iter().map(PathBuf::from).collect(),
            status_line: String::new(),
            copy_notice: None,
            update: UpdateUi::Idle,
            update_rx: None,
            update_open: false,
            install_mode: install::mode(),
            quitting: false,
            dotnet_path: saved.dotnet_path.as_deref().map(PathBuf::from),
            settings_open: false,
            settings: settings::State::new(),
            icons: KindIcons::load(),
            collapsed: HashSet::new(),
            incoming,
            waker_attached: false,
            rename_open: false,
            rename_name: String::new(),
            rename_index: None,
            device_probe: None,
            devices: Vec::new(),
            devices_note: String::new(),
            query_devices: saved.query_flutter_devices,
            run_in_terminal: saved.run_in_terminal,
            auto_queried: None,
            install_probe: None,
            install_devices: Vec::new(),
            install_note: String::new(),
            launches: Vec::new(),
            custom_commands: saved.custom_commands,
            custom_dialog: CustomDialog::default(),
            custom_open: false,
            history: Vec::new(),
            history_open: false,
            history_dir: history::dir(),
        };
        // 上一轮的控制台窗口已经随程序退出关掉了，抄写留下的脚本和日志可以清掉
        runner::clean_work(&run_work_dir());
        for record in saved.projects {
            let path = PathBuf::from(&record.path);
            let pin = record.pin_root.as_deref().map(PathBuf::from);
            let mut built = build_tree(path, record.name, record.module, pin);
            // 配置里记着的目标要按当前平台重新认一遍：windows/ 被删了就不能再带 -d windows
            if let Some(id) = record.run_target.as_deref() {
                built.parent.run_target = model::resolve_target(&built.parent, id);
            }
            // 安装设备只存序列号，原样带回来：拔掉的设备下次插上还是它
            built.parent.install_device = record
                .install_device
                .map(|serial| serial.trim().to_string())
                .filter(|serial| !serial.is_empty());
            app.insert_built(built);
        }
        let project_ids: HashSet<String> = app.projects.iter().map(|p| p.id.clone()).collect();
        app.custom_commands
            .retain(|project, _| project_ids.contains(project));
        match history::load_at(&app.history_dir) {
            Ok(entries) => app.history = entries,
            Err(error) => app.status_line = error,
        }
        app.selected = saved
            .selected
            .as_deref()
            .and_then(|id| app.projects.iter().position(|p| p.id == id));
        // 从资源管理器右键菜单点进来的目录，开局就排进列表
        for path in initial {
            app.add_project(path, String::new());
        }
        app
    }

    // ---------- 数据操作 ----------

    fn refresh(&mut self, index: usize) {
        let Some(project) = self.projects.get(index).cloned() else {
            return;
        };
        // 子工程由父目录带出来，刷新父就行；锚点统一挪到顶层行。
        let anchor = match &project.parent {
            Some(parent) => self
                .projects
                .iter()
                .position(|p| &p.id == parent)
                .unwrap_or(index),
            None => index,
        };
        let Some(top) = self.projects.get(anchor).cloned() else {
            return;
        };
        // 之前已经定了构建根就沿用它，别因为候选变多被改判成容器。
        let pin = if top.build_root != top.path && top.kind.is_known() {
            Some(top.build_root.clone())
        } else {
            None
        };
        let built = build_tree(
            top.path.clone(),
            top.display_name.clone(),
            top.module.clone(),
            pin,
        );
        self.replace_tree(anchor, built);
    }

    /// 把一棵（父 + 子）接在列表末尾；返回父所在的下标。
    fn insert_built(&mut self, built: Built) -> usize {
        let at = self.projects.len();
        self.insert_built_at(at, built)
    }

    fn insert_built_at(&mut self, at: usize, built: Built) -> usize {
        let Built { parent, children } = built;
        if let Some(found) = self.projects.iter().position(|p| p.path == parent.path) {
            return found;
        }
        let parent_at = at.min(self.projects.len());
        let parent_id = parent.id.clone();
        if parent.kind.is_known() {
            let report = EnvReport::check(&parent, self.dotnet_path.as_deref());
            self.env.insert(parent.id.clone(), report);
        }
        self.projects.insert(parent_at, parent);
        let mut cursor = parent_at + 1;
        for mut child in children {
            // 已经单独添加过的子工程不重复摆进来
            if self.projects.iter().any(|p| p.path == child.path) {
                continue;
            }
            child.parent = Some(parent_id.clone());
            child.implicit = true;
            let report = EnvReport::check(&child, self.dotnet_path.as_deref());
            self.env.insert(child.id.clone(), report);
            self.projects.insert(cursor, child);
            cursor += 1;
        }
        parent_at
    }

    /// 用新识别结果替换 `anchor` 这棵子树，其余顺序不动。
    fn replace_tree(&mut self, anchor: usize, built: Built) {
        let Some(old) = self.projects.get(anchor).cloned() else {
            return;
        };
        // 重新识别会把目标重置成默认值：用户选过的（真机 serial 尤其）要接着用
        let keep_target = old.run_target.as_ref().map(|target| target.id.clone());
        let keep_install = old.install_device.clone();
        let mut drop: Vec<usize> = vec![anchor];
        for (i, p) in self.projects.iter().enumerate() {
            if p.parent.as_deref() == Some(old.id.as_str()) && p.implicit {
                drop.push(i);
            }
        }
        drop.sort_unstable();
        for i in drop.into_iter().rev() {
            let removed = self.projects.remove(i);
            self.forget(&removed.id);
            if let Some(job) = self.job_for(&removed.id) {
                let id = job.id;
                self.stop_job(id);
            }
        }
        let kept = old.id.clone();
        self.insert_built_at(anchor, built);
        if let (Some(id), Some(project)) = (keep_target, self.projects.get_mut(anchor)) {
            project.run_target = model::resolve_target(project, &id);
        }
        if let (Some(serial), Some(project)) = (keep_install, self.projects.get_mut(anchor)) {
            // 安装设备只认序列号，和识别结果无关：设备拔着也留着，插上还是它
            project.install_device = Some(serial);
        }
        self.selected = self
            .projects
            .iter()
            .position(|p| p.id == kept)
            .or(Some(anchor));
        self.prune_custom_commands();
    }

    fn add_project(&mut self, path: PathBuf, name: String) {
        if !path.is_dir() {
            self.status_line = format!("目录不存在：{}", path.display());
            return;
        }
        // 已经在列表里：选中它就好，右键菜单再点一次同一个目录时不会加出第二份
        if let Some(index) = self
            .projects
            .iter()
            .position(|p| p.path == path && !p.implicit)
        {
            self.selected = Some(index);
            self.status_line = format!("{} 已在列表中", name_of_path(&path));
            return;
        }
        let built = build_tree(path, name, None, None);
        let label = built.parent.display_name.clone();
        let kind = built.parent.kind;
        let children = built.parent.child_count;
        let index = self.insert_built(built);
        self.selected = Some(index);
        self.status_line = if children > 0 {
            format!("已添加 {label}：目录本身不是工程，下面有 {children} 个工程")
        } else if kind.is_known() {
            format!("已添加 {label}（{}）", kind.label())
        } else {
            format!("已添加 {label}，但未识别出工程类型")
        };
        self.persist();
    }

    fn remove_project(&mut self, index: usize) {
        let Some(project) = self.projects.get(index).cloned() else {
            return;
        };
        if project.implicit {
            let parent = project
                .parent
                .as_deref()
                .and_then(|id| self.projects.iter().find(|p| p.id == id))
                .map(|p| p.display_name.clone())
                .unwrap_or_else(|| "父目录".to_string());
            self.status_line = format!(
                "{} 是 {parent} 带出来的子工程，右键删 {parent} 即可",
                project.display_name
            );
            return;
        }
        let mut drop: Vec<usize> = vec![index];
        for (i, p) in self.projects.iter().enumerate() {
            if p.parent.as_deref() == Some(project.id.as_str()) && p.implicit {
                drop.push(i);
            }
        }
        drop.sort_unstable();
        for i in drop.into_iter().rev() {
            let removed = self.projects.remove(i);
            self.forget(&removed.id);
            if let Some(job) = self.job_for(&removed.id) {
                let id = job.id;
                self.stop_job(id);
            }
        }
        // 显式添加过的子项提升为顶层，不跟着父一起消失
        for p in self.projects.iter_mut() {
            if p.parent.as_deref() == Some(project.id.as_str()) {
                p.parent = None;
                p.implicit = false;
            }
        }
        self.prune_custom_commands();
        self.collapsed.remove(&project.id);
        self.selected = if self.projects.is_empty() {
            None
        } else {
            Some(index.min(self.projects.len() - 1))
        };
        self.persist();
    }

    fn persist(&mut self) {
        let saved = Saved {
            version: 1,
            projects: self
                .projects
                .iter()
                .filter(|p| !p.implicit)
                .map(|p| SavedProject {
                    path: p.path.display().to_string(),
                    name: p.display_name.clone(),
                    module: p.module.clone(),
                    pin_root: if p.build_root != p.path && p.kind.is_known() {
                        Some(p.build_root.display().to_string())
                    } else {
                        None
                    },
                    run_target: p.run_target.as_ref().map(|target| target.id.clone()),
                    install_device: p.install_device.clone(),
                })
                .collect(),
            left_width: self.left_width,
            console_height: self.console_height,
            selected: self
                .selected
                .and_then(|i| self.projects.get(i))
                .map(|p| p.id.clone()),
            dark: self.dark,
            dotnet_path: self
                .dotnet_path
                .as_ref()
                .map(|path| path.display().to_string()),
            recent_dirs: self
                .recent_dirs
                .iter()
                .map(|dir| dir.display().to_string())
                .collect(),
            max_parallel: self.parallel_limit as u32,
            query_flutter_devices: self.query_devices,
            run_in_terminal: self.run_in_terminal,
            custom_commands: self
                .custom_commands
                .iter()
                .filter(|(project, _)| self.projects.iter().any(|item| &item.id == *project))
                .map(|(project, commands)| (project.clone(), commands.clone()))
                .collect(),
        };
        if let Err(error) = store::save(&saved) {
            self.status_line = error.clone();
            self.push_log(Tone::Err, error);
        }
    }

    fn prune_custom_commands(&mut self) {
        let active: HashSet<String> = self
            .projects
            .iter()
            .map(|project| project.id.clone())
            .collect();
        self.custom_commands
            .retain(|project, _| active.contains(project));
    }

    /// 顶栏「刷新」：把每个顶层目录重新识别一遍。
    fn refresh_all(&mut self) {
        let mut index = 0;
        while index < self.projects.len() {
            if self.projects[index].implicit {
                index += 1;
                continue;
            }
            let before = self.projects.len();
            self.refresh(index);
            let after = self.projects.len();
            index += after.saturating_sub(before).max(1);
        }
    }

    /// 换了 dotnet 之后，把所有已知工程的环境重新检测一遍。
    fn refresh_all_env(&mut self) {
        for index in 0..self.projects.len() {
            let project = &self.projects[index];
            if !project.kind.is_known() {
                continue;
            }
            let report = EnvReport::check(project, self.dotnet_path.as_deref());
            self.env.insert(project.id.clone(), report);
        }
    }

    /// 界面自己说的话（不属于任何任务）。
    fn push_log(&mut self, tone: Tone, text: impl Into<String>) {
        self.push_lines(None, [(tone, text.into())]);
    }

    /// 记一条属于某个工程的输出。
    fn push_job_log(&mut self, project: &str, tone: Tone, text: impl Into<String>) {
        self.push_lines(Some(project), [(tone, text.into())]);
    }

    /// 一批行一次入账，然后统一裁剪：逐行调用裁剪的话，5000 行的扫描会跟着行数跑。
    fn push_lines(
        &mut self,
        project: Option<&str>,
        lines: impl IntoIterator<Item = (Tone, String)>,
    ) {
        for (tone, text) in lines {
            self.logs.push(LogLine {
                tone,
                text,
                project: project.map(str::to_string),
            });
        }
        self.trim_logs(project);
    }

    /// 每个工程能留多少行：总量按活跃任务数均分。
    /// 只有一个任务时预算正好是 `LOG_LIMIT`，和单任务时代保留的行数一模一样。
    fn log_budget(&self) -> usize {
        let active = self.jobs.len().max(1);
        (LOG_LIMIT / active).max(MIN_JOB_LOG)
    }

    /// 总量封顶 + 单个工程封顶。并行后两者都要有：总量防内存，单工程防挤出。
    fn trim_logs(&mut self, project: Option<&str>) {
        while self.logs.len() > LOG_LIMIT {
            self.logs.remove(0);
        }
        let Some(project) = project else { return };
        let budget = self.log_budget();
        let mine = |line: &LogLine| line.project.as_deref() == Some(project);
        let mut count = self.logs.iter().filter(|line| mine(line)).count();
        while count > budget {
            let Some(at) = self.logs.iter().position(mine) else {
                break;
            };
            self.logs.remove(at);
            count -= 1;
        }
    }

    // ---------- 任务 ----------

    /// 这个工程正在跑的任务。
    fn job_for(&self, project: &str) -> Option<&Job> {
        self.jobs.iter().find(|job| job.project == project)
    }

    /// 工程被移除时清掉它留下的界面状态：环境报告、上次结果、排队中的任务。
    fn forget(&mut self, project: &str) {
        self.env.remove(project);
        self.outcome.remove(project);
        self.queue.retain(|item| item.project != project);
    }

    /// 正在跑的任务，交给调度层判断用。
    fn active_candidates(&self) -> Vec<Candidate> {
        self.jobs
            .iter()
            .map(|job| {
                let mut candidate =
                    Candidate::new(job.project.clone(), job.action).needs_device(job.device);
                candidate.custom_id = job.custom_id;
                candidate
            })
            .collect()
    }

    fn queued_candidates(&self) -> Vec<Candidate> {
        self.queue.iter().cloned().collect()
    }

    /// 某个工程在队列里的位置（前面还有几个）。
    fn queue_position(&self, project: &str) -> Option<usize> {
        self.queue.iter().position(|item| item.project == project)
    }

    /// 点按钮：校验 → 入队 → 派发。能不能立刻跑由 `schedule` 判定，
    /// 跑不上就留在队列里，等前面的任务收口时自动补位。
    fn request(&mut self, action: TaskAction) {
        let Some(index) = self.selected else { return };
        let Some(project) = self.projects.get(index) else {
            return;
        };
        if let Some(report) = self.env.get(&project.id) {
            if !report.ready(project, action) {
                self.status_line = format!("环境不满足：{}", report.warnings(project).join("；"));
                return;
            }
        }
        // 没有目标就不知道往哪跑，先让用户在「运行目标」里挑一个
        if action == TaskAction::FlutterRun && project.run_target.is_none() {
            self.status_line =
                "先选运行目标：点「刷新设备」列出设备，或在上面的下拉里挑一个".to_string();
            return;
        }
        // 指定设备安装装的是现成产物：包还没编译就先说清楚，别起了进程再失败
        if let Some(mode) = action.install_mode() {
            if project.install_device.is_some() && model::install_apk(project, mode).is_none() {
                let tier = if mode == "debug" { "Debug" } else { "Release" };
                self.status_line = format!(
                    "还没生成 {tier} 包：按设备安装只装现有产物，先点「编译 {tier}」，或把安装设备改回「自动（全部已连接设备）」"
                );
                return;
            }
        }
        let candidate = Candidate::new(project.id.clone(), action)
            .needs_device(project.action_needs_device(action));
        if !schedule::accepts(
            &self.active_candidates(),
            &self.queued_candidates(),
            &candidate,
        ) {
            self.status_line = format!("{} 已在运行或排队中", action.label());
            return;
        }
        self.queue.push_back(candidate.clone());
        // 点了哪个工程的动作，控制台就跟到哪个工程：不用再手动去 tab 里找
        self.log_filter = Some(candidate.project.clone());
        self.dispatch();
        // 派发没轮到它（容量满 / 工程在忙 / 设备占着），说明在排队
        if let Some(ahead) = self.queue_position(&candidate.project) {
            self.status_line = if ahead == 0 {
                format!("{} 已排队，下一个就轮到", action.label())
            } else {
                format!("{} 已排队，前面还有 {} 个任务", action.label(), ahead)
            };
        }
    }

    /// 这个工程跑着的正是 `action` 的那个任务。「重启」按钮与重启调度都按它认：
    /// C# 有 Debug / Release 两档运行，重启只能盯自己那一档，别串台。
    fn run_job_for(&self, project: &str, action: TaskAction) -> Option<&Job> {
        self.jobs
            .iter()
            .find(|job| job.project == project && job.action == action)
    }

    /// 点「重启」：停掉这个工程的运行实例，退出收口后用同一条命令自动重跑一遍。
    ///
    /// 没有实例在跑时等同于再跑一次；正跑着编译 / 安装（同一个 `build\`、`target\`）
    /// 或已经请求中止时不硬来，免得两条进程互相踩。
    fn restart_run(&mut self, action: TaskAction) {
        let Some(index) = self.selected else { return };
        let Some(project) = self.projects.get(index) else {
            return;
        };
        if let Some(report) = self.env.get(&project.id) {
            if !report.ready(project, action) {
                self.status_line = format!("环境不满足：{}", report.warnings(project).join("；"));
                return;
            }
        }
        if action == TaskAction::FlutterRun && project.run_target.is_none() {
            self.status_line =
                "先选运行目标：点「刷新设备」列出设备，或在上面的下拉里挑一个".to_string();
            return;
        }
        if let Some(job) = self.run_job_for(&project.id, action) {
            if job.restart_after_exit {
                self.status_line = format!("{} 正在重启，等新进程起来", action.label());
                return;
            }
            if job.stopping.is_some() {
                self.status_line = format!("{} 正在中止，等它退出后再重启", action.label());
                return;
            }
            let id = job.id;
            self.begin_restart(id);
            return;
        }
        // 跑着的是别的任务（另一档运行 / 编译 / 安装）：等它收口，别去抢目录
        if let Some(job) = self.job_for(&project.id) {
            self.status_line = format!("{} 正在跑，等它结束再重启", job.action_label);
            return;
        }
        // 已经排在队列里就让它按原顺序上车，别再塞一份
        if self
            .queue
            .iter()
            .any(|item| item.project == project.id && item.action == action)
        {
            self.status_line = format!("{} 已排队，等它起来", action.label());
            return;
        }
        self.request(action);
    }

    /// 重启的第一步：给正在跑的任务打上标记并中止它，退出收口后由
    /// `requeue_restart` 接着压回队列。
    fn begin_restart(&mut self, id: u64) {
        let Some((pid, label, project)) = self
            .jobs
            .iter()
            .find(|job| job.id == id)
            .map(|job| (job.pid, job.action_label.clone(), job.project.clone()))
        else {
            return;
        };
        if let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) {
            job.restart_after_exit = true;
            job.stopping = Some(Instant::now());
        }
        runner::stop(pid);
        self.push_job_log(
            &project,
            Tone::Warn,
            format!("正在重启 {label}：先停掉当前进程，退出后自动重跑"),
        );
        self.status_line = format!("{label} 正在重启");
    }

    /// 重启的第二步：旧进程收口后把同一条运行动作重新压进队列。
    ///
    /// 车位 / 设备车道仍交给调度层判定，重启不插队；工程没了或同动作已经在
    /// 队列里时只提示，不再压第二份。
    fn requeue_restart(&mut self, job: &Job) {
        if !self
            .projects
            .iter()
            .any(|project| project.id == job.project)
        {
            self.status_line = format!("工程已移除，取消重启 {}", job.action_label);
            return;
        }
        let candidate = Candidate {
            project: job.project.clone(),
            action: job.action,
            custom_id: job.custom_id,
            // 目标没变，设备占用沿用旧任务算好的结论，别在这重新判一次
            device: job.device,
        };
        if !schedule::accepts(
            &self.active_candidates(),
            &self.queued_candidates(),
            &candidate,
        ) {
            self.status_line = format!("{} 已在运行或排队中，取消重启", job.action_label);
            return;
        }
        self.push_job_log(
            &job.project,
            Tone::Normal,
            format!("重启：重新启动 {}", job.action_label),
        );
        self.status_line = format!("{} 已重启", job.action_label);
        self.log_filter = Some(job.project.clone());
        self.queue.push_back(candidate);
    }

    fn request_custom(&mut self, command_id: u64) {
        let Some(index) = self.selected else { return };
        let Some(project) = self.projects.get(index) else {
            return;
        };
        let Some(command) = self
            .custom_commands
            .get(&project.id)
            .and_then(|commands| commands.iter().find(|command| command.id == command_id))
            .cloned()
        else {
            self.status_line = "自定义命令已不存在，请重新打开工程详情".to_string();
            return;
        };
        if command.program.trim().is_empty() {
            self.status_line = format!("{} 没有设置可执行程序", command.label);
            return;
        }
        let candidate = Candidate::custom(project.id.clone(), command_id);
        if !schedule::accepts(
            &self.active_candidates(),
            &self.queued_candidates(),
            &candidate,
        ) {
            self.status_line = format!("{} 已在运行或排队中", command.label);
            return;
        }
        self.queue.push_back(candidate.clone());
        self.log_filter = Some(candidate.project.clone());
        self.dispatch();
        if let Some(ahead) = self.queue_position(&candidate.project) {
            self.status_line = if ahead == 0 {
                format!("{} 已排队，下一个就轮到", command.label)
            } else {
                format!("{} 已排队，前面还有 {} 个任务", command.label, ahead)
            };
        }
    }

    fn candidate_label(&self, candidate: &Candidate) -> String {
        candidate
            .custom_id
            .and_then(|id| {
                self.custom_commands
                    .get(&candidate.project)?
                    .iter()
                    .find(|command| command.id == id)
                    .map(|command| command.label.clone())
            })
            .unwrap_or_else(|| candidate.action.label().to_string())
    }

    fn next_custom_id(&self, project: &str) -> u64 {
        self.custom_commands
            .get(project)
            .into_iter()
            .flatten()
            .map(|command| command.id)
            .chain(
                self.jobs
                    .iter()
                    .filter(|job| job.project == project)
                    .filter_map(|job| job.custom_id),
            )
            .chain(
                self.queue
                    .iter()
                    .filter(|candidate| candidate.project == project)
                    .filter_map(|candidate| candidate.custom_id),
            )
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// 从队列里尽量多地上车，直到容量或车道不允许。
    fn dispatch(&mut self) {
        loop {
            let active = self.active_candidates();
            let queued = self.queued_candidates();
            let Some(at) = schedule::pick(&active, &queued, self.parallel_limit) else {
                break;
            };
            let Some(candidate) = self.queue.remove(at) else {
                break;
            };
            if let Err(error) = self.spawn_job(&candidate) {
                let label = self.candidate_label(&candidate);
                self.push_log(Tone::Err, format!("无法启动 {label}：{error}"));
                self.status_line = format!("{label} 启动失败");
            }
        }
    }

    /// 真正起进程。失败只报错不回队：环境问题重试也是同样的结果。
    fn spawn_job(&mut self, candidate: &Candidate) -> Result<(), String> {
        let Some(project) = self
            .projects
            .iter()
            .find(|project| project.id == candidate.project)
            .cloned()
        else {
            return Err("工程已不在列表中".to_string());
        };
        let custom = candidate.custom_id.and_then(|id| {
            self.custom_commands
                .get(&candidate.project)?
                .iter()
                .find(|command| command.id == id)
                .cloned()
        });
        if candidate.action == TaskAction::Custom && custom.is_none() {
            return Err("自定义命令已不存在".to_string());
        }
        let invocation = custom
            .as_ref()
            .map(|command| Invocation {
                program: command.program.clone(),
                args: command.args.clone(),
            })
            .unwrap_or_else(|| {
                model::invocation_with(&project, candidate.action, self.dotnet_path.as_deref())
            });
        let command = invocation.display();
        let action_label = custom
            .as_ref()
            .map(|command| command.label.clone())
            .unwrap_or_else(|| candidate.action.label().to_string());
        let cwd = project.build_root.clone();
        let job = self.next_job_id;
        let started_at = unix_time_secs();
        let header = vec![
            format!("> {command}"),
            format!("工作目录 {}", cwd.display()),
        ];
        let (history_id, history_path) = history::create_unique_log(&self.history_dir, &header)
            .map_err(|error| format!("无法创建任务日志：{error}"))?;
        // 会常驻、要按键的动作放独立控制台窗口里跑：窗口里按 r 能热重载、q 退出，
        // 输出经 --tee 抄一份进日志，再由后台线程喂回下面这块面板。
        let terminal = self.run_in_terminal && candidate.action.wants_terminal();
        let outcome = if terminal {
            let work = run_work_dir().join(format!("job-{job}"));
            runner::start_console(&invocation.console_command(), &cwd, &work)
        } else {
            runner::start(&invocation.program, &invocation.args, &cwd)
        };
        let (pid, rx) = match outcome {
            Ok(started) => started,
            Err(error) => {
                let _ = std::fs::remove_file(&history_path);
                return Err(error.to_string());
            }
        };

        self.next_job_id += 1;
        // 面板被拖得很矮就抬起来一点：日志进来了总得看得见
        if self.console_height < 200.0 {
            self.console_height = 260.0;
        }
        self.project_labels
            .insert(project.id.clone(), short_name(&project.display_name));
        self.push_job_log(&project.id, Tone::Cmd, header[0].clone());
        if terminal {
            self.push_job_log(
                &project.id,
                Tone::Normal,
                "已在新终端窗口里跑：那边可以按 r 热重载、q 退出，输出同时抄到这里",
            );
        }
        self.push_job_log(&project.id, Tone::Normal, header[1].clone());
        self.jobs.push(Job {
            id: job,
            project: candidate.project.clone(),
            project_name: project.display_name.clone(),
            action: candidate.action,
            custom_id: candidate.custom_id,
            action_label: action_label.clone(),
            command: command.clone(),
            device: candidate.device,
            pid,
            started: Instant::now(),
            started_at,
            history_id,
            history_path,
            history_failed: false,
            rx,
            stopping: None,
            restart_after_exit: false,
        });
        self.status_line = format!("{action_label} 已启动");
        Ok(())
    }

    /// 在资源管理器里打开某处产物目录；目录还没生成时退到最近的已存在上级。
    fn open_artifact(&mut self, artifact: &model::Artifact) {
        let target = model::refine_artifact(artifact);
        match reveal_dir(&target) {
            Ok(opened) if opened == target => {
                self.status_line = format!("已打开 {}", target.display());
            }
            Ok(opened) => {
                self.status_line = format!(
                    "{} 还没生成，已打开上级 {}",
                    target.display(),
                    opened.display()
                );
            }
            Err(error) => {
                self.push_log(Tone::Err, error.clone());
                self.status_line = error;
            }
        }
    }

    /// 中止某一个任务；别的任务不受影响。
    fn stop_job(&mut self, id: u64) {
        let Some((pid, label, project)) = self
            .jobs
            .iter()
            .find(|job| job.id == id)
            .map(|job| (job.pid, job.action_label.clone(), job.project.clone()))
        else {
            return;
        };
        // 手动中止优先：正在重启路上的任务就此停下，不再自动重跑
        if let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) {
            job.restart_after_exit = false;
        }
        runner::stop(pid);
        if let Some(job) = self.jobs.iter_mut().find(|job| job.id == id) {
            job.stopping = Some(Instant::now());
        }
        self.push_job_log(&project, Tone::Warn, format!("已请求中止 {label}"));
        self.status_line = format!("{label} 正在中止");
        self.outcome.insert(project, Outcome::Aborted);
    }

    /// 中止后迟迟收不到退出事件时的兜底：清掉这条运行态，避免界面停在“正在中止”。
    fn settle_stopping(&mut self) {
        let expired: Vec<u64> = self
            .jobs
            .iter()
            .filter(|job| {
                job.stopping
                    .map(|at| at.elapsed() >= ABORT_TIMEOUT)
                    .unwrap_or(false)
            })
            .map(|job| job.id)
            .collect();
        let settled = !expired.is_empty();
        for id in expired {
            let Some(at) = self.jobs.iter().position(|job| job.id == id) else {
                continue;
            };
            let job = self.jobs.remove(at);
            let elapsed = job.started.elapsed().as_secs();
            // 停不下来就别接着起新的：旧进程可能还占着 target\ / .dart_tool，硬起只会互相踩
            let text = if job.restart_after_exit {
                format!("{} 中止超时，已取消重启，请手动再点运行", job.action_label)
            } else {
                format!("{} 已中止", job.action_label)
            };
            self.push_job_log(&job.project, Tone::Warn, text.clone());
            self.status_line = text.clone();
            self.outcome.insert(job.project.clone(), Outcome::Aborted);
            self.record_history(&job, HistoryOutcome::Aborted, None, elapsed, &text);
        }
        if settled {
            self.dispatch();
        }
    }

    // ---------- 更新 ----------

    fn begin_check(&mut self) {
        if matches!(self.update, UpdateUi::Checking | UpdateUi::Downloading(_)) {
            return;
        }
        self.update = UpdateUi::Checking;
        self.update_rx = Some(update::spawn_check());
        self.update_open = true;
        self.status_line = "正在检查更新…".to_string();
    }

    fn begin_download(&mut self, asset: update::Asset) {
        // 自更新会覆盖 exe 并退出进程，跑任务时绝对不能动手（并行后要等所有任务）
        if !self.jobs.is_empty() || !self.queue.is_empty() {
            self.status_line = "有任务正在执行，等它结束再更新".to_string();
            return;
        }
        self.update = UpdateUi::Downloading("正在连接下载源…".to_string());
        self.update_rx = Some(update::spawn_download(asset));
        self.update_open = true;
        self.status_line = "正在下载安装包…".to_string();
    }

    fn poll_update(&mut self) {
        let mut events = Vec::new();
        if let Some(rx) = self.update_rx.as_ref() {
            while let Ok(event) = rx.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            match event {
                update::Event::Checked(Ok(release)) => {
                    self.update_rx = None;
                    if update::has_update(&release) {
                        self.status_line = format!("发现新版本 {}", release.version);
                        self.update = UpdateUi::Available(release);
                    } else {
                        self.status_line = format!("已是最新版本（{}）", release.version);
                        self.update = UpdateUi::UpToDate(release.version);
                    }
                }
                update::Event::Checked(Err(error)) => {
                    self.update_rx = None;
                    self.status_line = format!("检查更新失败：{error}");
                    self.update = UpdateUi::Failed(error);
                }
                update::Event::Progress(text) => {
                    if let UpdateUi::Downloading(_) = self.update {
                        self.update = UpdateUi::Downloading(text);
                    }
                }
                update::Event::Downloaded(Ok(path)) => {
                    self.update_rx = None;
                    let is_zip = path
                        .extension()
                        .map(|ext| ext.eq_ignore_ascii_case("zip"))
                        .unwrap_or(false);
                    if is_zip {
                        // 便携版：解压 + 写替换脚本，交接后本进程退出
                        self.status_line = "包已下载，正在准备替换文件…".to_string();
                        match update::apply_portable(&path) {
                            Ok(()) => {
                                self.status_line = "文件将被替换，TaskDeck 会自己重启".to_string();
                                self.quitting = true;
                            }
                            Err(error) => {
                                let _ = update::reveal(&path);
                                self.status_line = error.clone();
                                self.update = UpdateUi::Failed(error);
                            }
                        }
                        continue;
                    }
                    // 安装版：只把包准备好，不自动拉起安装程序；
                    // 等用户在就绪态点「退出并安装」再走 UAC 并退出本进程
                    let version_text = path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().to_string())
                        .unwrap_or_default();
                    self.status_line = format!("{version_text} 已下载，点「退出并安装」完成更新");
                    self.update = UpdateUi::Ready {
                        path,
                        version: version_text,
                        error: None,
                    };
                }
                update::Event::Downloaded(Err(error)) => {
                    self.update_rx = None;
                    self.status_line = format!("下载失败：{error}");
                    self.update = UpdateUi::Failed(error);
                }
            }
        }
    }

    /// 收右键菜单转发进来的目录：加进列表并选中。
    fn poll_incoming(&mut self) {
        let dirs: Vec<PathBuf> = self.incoming.try_iter().collect();
        for dir in dirs {
            self.add_project(dir, String::new());
        }
    }

    fn poll(&mut self) {
        self.poll_incoming();
        self.poll_devices();
        self.poll_install_devices();
        self.poll_launch();

        // 先把所有任务的管道收干、收进临时表，再统一入账：
        // 边遍历 `jobs` 边改 `logs` 会和借用检查打架，并行之后更绕不开。
        let owners: HashMap<u64, String> = self
            .jobs
            .iter()
            .map(|job| (job.id, job.project.clone()))
            .collect();
        let mut lines: Vec<(u64, String)> = Vec::new();
        let mut exits: Vec<(u64, Option<i32>)> = Vec::new();
        for job in &self.jobs {
            if let Some(code) = drain_job(job, &mut lines) {
                exits.push((job.id, code));
            }
        }
        let log_paths: HashMap<u64, PathBuf> = self
            .jobs
            .iter()
            .filter(|job| !job.history_failed)
            .map(|job| (job.id, job.history_path.clone()))
            .collect();
        let mut disk_lines: HashMap<u64, Vec<String>> = HashMap::new();
        for (job, text) in lines {
            let tone = classify(&text);
            // 行里只存原始文本，来源靠 `project` 字段；前缀在渲染时按视图决定加不加
            let Some(project) = owners.get(&job) else {
                continue;
            };
            let project = project.clone();
            disk_lines.entry(job).or_default().push(text.clone());
            self.push_job_log(&project, tone, text);
        }
        let mut write_failures = Vec::new();
        for (job_id, lines) in disk_lines {
            let Some(path) = log_paths.get(&job_id) else {
                continue;
            };
            if let Err(error) = history::append_lines(path, &lines) {
                write_failures.push((job_id, error.to_string()));
            }
        }
        for (job_id, error) in write_failures {
            let Some(job) = self.jobs.iter_mut().find(|job| job.id == job_id) else {
                continue;
            };
            if !job.history_failed {
                job.history_failed = true;
                let project = job.project.clone();
                self.push_job_log(
                    &project,
                    Tone::Err,
                    format!("任务日志写入失败，后续输出不会保留：{error}"),
                );
            }
        }
        for (job, code) in exits {
            self.finish_job(job, code);
        }
        self.settle_stopping();
    }

    // ---------- Flutter 运行目标 ----------

    /// 目标下拉里能选的东西：静态目标（windows / chrome）加上次查到的设备。
    fn target_options(&self, project: &Project) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = Vec::new();
        // 还没选目标时先给一个占位项，否则下拉会显示成空白
        if project.run_target.is_none() {
            out.push((String::new(), "请选择目标".to_string()));
        }
        out.extend(
            model::static_targets(project.platforms)
                .into_iter()
                .map(|target| (target.id.clone(), target.name.clone())),
        );
        for device in &self.devices {
            // 只列这个工程真的跑得起来的：没有 web/ 就别给 Chrome
            if !model::target_fits(project.platforms, device.kind) {
                continue;
            }
            if out.iter().any(|(id, _)| id == &device.id) {
                continue;
            }
            out.push((device.id.clone(), device.name.clone()));
        }
        // 记住过、这次没查到的（拔了线的真机）也要留在列表里，否则下拉会显示成别的值
        if let Some(current) = &project.run_target {
            if !out.iter().any(|(id, _)| id == &current.id) {
                out.push((current.id.clone(), format!("{}（未检测到）", current.name)));
            }
        }
        if out.is_empty() {
            out.push((String::new(), "未检测到目标".to_string()));
        }
        out
    }

    /// 换运行目标：解析成目标对象再写配置；平台已经不支持的当没选。
    fn set_run_target(&mut self, index: usize, id: &str) {
        let Some(project) = self.projects.get(index) else {
            return;
        };
        let target = model::resolve_target(project, id)
            .or_else(|| self.devices.iter().find(|device| device.id == id).cloned());
        let label = match &target {
            Some(target) => target.name.clone(),
            None => "未选择".to_string(),
        };
        self.projects[index].run_target = target;
        self.status_line = format!("运行目标改为 {label}");
        self.persist();
    }

    /// 起一次 `flutter devices --machine`。它不进队列、不占车道：不构建，只问一句有什么设备。
    fn begin_device_probe(&mut self, index: usize) {
        if self.device_probe.is_some() {
            return;
        }
        let Some(project) = self.projects.get(index).cloned() else {
            return;
        };
        if project.kind != ProjectKind::Flutter {
            self.devices_note = "只有 Flutter 工程需要查运行设备".to_string();
            return;
        }
        let Some(flutter) = self
            .env
            .get(&project.id)
            .and_then(|report| report.flutter.clone())
        else {
            self.devices_note =
                "未找到 flutter，查不了设备；在 PATH 里配好 Flutter SDK 后重启".to_string();
            return;
        };
        let (program, args) = if cfg!(windows) {
            (
                "cmd".to_string(),
                vec![
                    "/c".to_string(),
                    flutter.display().to_string(),
                    "devices".to_string(),
                    "--machine".to_string(),
                ],
            )
        } else {
            (
                flutter.display().to_string(),
                vec!["devices".to_string(), "--machine".to_string()],
            )
        };
        match runner::start(&program, &args, &project.build_root) {
            Ok((pid, rx)) => {
                self.device_probe = Some(DeviceProbe {
                    pid,
                    started: Instant::now(),
                    rx,
                    lines: Vec::new(),
                });
                self.devices_note = "正在查询 flutter devices…".to_string();
            }
            Err(error) => self.devices_note = format!("无法启动 flutter devices：{error}"),
        }
    }

    /// 收查询结果。超时或失败都只留一句话说明，绝不影响手动选目标。
    fn poll_devices(&mut self) {
        let Some(mut probe) = self.device_probe.take() else {
            return;
        };
        let mut exit = None;
        for event in probe.rx.try_iter() {
            match event {
                RunEvent::Line(line) => probe.lines.push(line),
                RunEvent::Exit(code) => exit = Some(code),
            }
        }
        // 被别的 flutter 命令占着启动锁时它会一直等，等到这里就杀进程、退回静态目标
        if exit.is_none() && probe.started.elapsed() > DEVICE_PROBE_TIMEOUT {
            runner::stop(probe.pid);
            self.devices_note = format!(
                "查询超过 {}s 没结果，先放弃（可能被另一个 flutter 命令占着锁），稍后再点刷新",
                DEVICE_PROBE_TIMEOUT.as_secs()
            );
            return;
        }
        match exit {
            None => self.device_probe = Some(probe),
            Some(code) => {
                let text = probe.lines.join("\n");
                match model::parse_devices(&text) {
                    Ok(devices) => {
                        let count = devices.len();
                        self.devices = devices;
                        self.devices_note = if count == 0 {
                            "flutter devices 没有列出设备".to_string()
                        } else {
                            // 报设备数而不是可用目标数：能不能跑还得看这个工程启用了哪些平台
                            format!("查到 {count} 个设备，下拉里只列这个工程跑得起来的")
                        };
                    }
                    Err(error) => {
                        self.devices_note = if code == Some(0) {
                            error
                        } else {
                            format!(
                                "flutter devices 退出码 {}：{error}",
                                code.map(|code| code.to_string())
                                    .unwrap_or_else(|| "-".to_string())
                            )
                        };
                    }
                }
            }
        }
    }

    /// 设置里开了自动查询时，选中一个 Flutter 工程就查一次；同一工程只自动查一次。
    fn maybe_auto_query(&mut self, index: usize) {
        if !self.query_devices || self.device_probe.is_some() {
            return;
        }
        let Some(project) = self.projects.get(index) else {
            return;
        };
        if project.kind != ProjectKind::Flutter || !project.platforms.mobile_or_desktop_here() {
            return;
        }
        if self.auto_queried.as_deref() == Some(project.id.as_str()) {
            return;
        }
        self.auto_queried = Some(project.id.clone());
        self.begin_device_probe(index);
    }

    // ---------- Android 安装设备 ----------

    /// 安装设备下拉：第一项是「自动（全部设备）」，其余是按 adb 查到的设备。
    ///
    /// 记住过、这次没查到的（拔了线的手机）也留在列表里并标「未连接」，
    /// 否则下拉会显示成别的值，用户会以为自己选错了。
    fn install_device_options(&self, project: &Project) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = vec![(
            String::new(),
            "自动（全部已连接设备）".to_string(),
        )];
        for device in &self.install_devices {
            out.push((
                device.serial.clone(),
                format!("{} · {}", device.label(), device.state_label()),
            ));
        }
        if let Some(serial) = &project.install_device {
            if !out.iter().any(|(id, _)| id == serial) {
                out.push((serial.clone(), format!("{serial}（未连接）")));
            }
        }
        out
    }

    /// 换安装设备：只存序列号，命令在生成时按它拼 `adb -s <serial> install`。
    fn set_install_device(&mut self, index: usize, serial: &str) {
        let serial = serial.trim();
        let project = &mut self.projects[index];
        project.install_device = if serial.is_empty() {
            None
        } else {
            Some(serial.to_string())
        };
        let label = match self
            .install_devices
            .iter()
            .find(|device| device.serial == serial)
        {
            Some(device) => device.label(),
            None if serial.is_empty() => "自动（全部已连接设备）".to_string(),
            None => serial.to_string(),
        };
        self.status_line = if serial.is_empty() {
            "安装设备改为自动：由 Gradle 装到所有已连接设备".to_string()
        } else {
            format!("安装设备改为 {label}")
        };
        self.persist();
    }

    /// 起一次 `adb devices -l`。和 Flutter 的设备查询一样不进队列、不占车道：
    /// 不构建，只问一句连了哪些设备。
    fn begin_install_probe(&mut self, index: usize) {
        if self.install_probe.is_some() {
            return;
        }
        let Some(project) = self.projects.get(index).cloned() else {
            return;
        };
        if project.kind != ProjectKind::Android {
            self.install_note = "只有 Android 工程需要查安装设备".to_string();
            return;
        }
        match self
            .env
            .get(&project.id)
            .and_then(|report| report.adb.clone())
        {
            Some(adb) => match runner::start(
                &adb.display().to_string(),
                &["devices".to_string(), "-l".to_string()],
                &project.build_root,
            ) {
                Ok((pid, rx)) => {
                    self.install_probe = Some(DeviceProbe {
                        pid,
                        started: Instant::now(),
                        rx,
                        lines: Vec::new(),
                    });
                    self.install_note = "正在查询 adb devices…".to_string();
                }
                Err(error) => self.install_note = format!("无法启动 adb：{error}"),
            },
            None => {
                self.install_note =
                    "未找到 adb，查不了设备；装好 Android SDK Platform-Tools 并配进 PATH".to_string()
            }
        }
    }

    /// 收 `adb devices -l` 的结果。超时或失败都只留一句话，不影响已选中的设备。
    fn poll_install_devices(&mut self) {
        let Some(mut probe) = self.install_probe.take() else {
            return;
        };
        let mut exit = None;
        for event in probe.rx.try_iter() {
            match event {
                RunEvent::Line(line) => probe.lines.push(line),
                RunEvent::Exit(code) => exit = Some(code),
            }
        }
        if exit.is_none() && probe.started.elapsed() > DEVICE_PROBE_TIMEOUT {
            runner::stop(probe.pid);
            self.install_note = format!(
                "adb devices 超过 {}s 没结果，先放弃（adb 服务可能没起来），稍后再点刷新",
                DEVICE_PROBE_TIMEOUT.as_secs()
            );
            return;
        }
        match exit {
            None => self.install_probe = Some(probe),
            Some(code) => {
                let devices = model::parse_adb_devices(&probe.lines.join("\n"));
                let ready = devices.iter().filter(|device| device.ready()).count();
                let blocked = devices.len() - ready;
                self.install_devices = devices;
                if code != Some(0) {
                    self.install_note = format!(
                        "adb devices 退出码 {}：查不到设备时先看 USB 调试是否打开",
                        code.map(|code| code.to_string())
                            .unwrap_or_else(|| "-".to_string())
                    );
                } else if ready == 0 && blocked == 0 {
                    self.install_note =
                        "没有已连接的设备：插上手机、打开 USB 调试后再点「刷新设备」".to_string();
                } else if blocked == 0 {
                    self.install_note = format!("{ready} 台设备可用，选中哪台就装到哪台");
                } else {
                    self.install_note = format!(
                        "{ready} 台可用，另有 {blocked} 台未授权或离线（手机上点「允许 USB 调试」后刷新）"
                    );
                }
            }
        }
    }

    /// 工程短名：优先用启动时记下的，其次现查工程列表，最后退回路径末段。
    fn project_label(&self, project: &str) -> String {
        if let Some(label) = self.project_labels.get(project) {
            return label.clone();
        }
        if let Some(found) = self.projects.iter().find(|item| item.id == project) {
            return short_name(&found.display_name);
        }
        short_name(project.rsplit('\\').next().unwrap_or(project))
    }

    /// 控制台的 tab：出现在日志里的工程，按左栏顺序排（认不出的排在后面）。
    ///
    /// 按工程而不是按任务：同一个工程跑五次还是一个 tab，跑的次数不会再堆 tab。
    fn console_tabs(&self) -> Vec<(String, String)> {
        let mut owners: Vec<String> = self
            .logs
            .iter()
            .filter_map(|line| line.project.clone())
            .collect();
        owners.sort();
        owners.dedup();
        let mut ids: Vec<String> = Vec::new();
        for project in &self.projects {
            if owners.contains(&project.id) && !ids.contains(&project.id) {
                ids.push(project.id.clone());
            }
        }
        for owner in owners {
            if !ids.contains(&owner) {
                ids.push(owner);
            }
        }
        ids.into_iter()
            .map(|id| {
                let label = self.project_label(&id);
                (id, label)
            })
            .collect()
    }

    /// tab 上的执行状态：跑着报已运行秒数、排队的报位次、跑完报结果。
    ///
    /// 光靠 tab 名字看不出这个工程现在在干嘛，尤其并行时几路同时跑，
    /// 想知道哪一路结束了、哪一路挂了，得扫一眼 tab 行就知道。
    fn tab_status(&self, project: &str, theme: cpui::Theme) -> Option<(String, cpui::Color)> {
        if let Some(job) = self.job_for(project) {
            // 正在换进程：秒数没意义，直接说在重启
            if job.restart_after_exit {
                return Some(("重启".to_string(), theme.accent));
            }
            let elapsed = job.started.elapsed().as_secs();
            return Some((format!("{elapsed}s"), theme.accent));
        }
        if let Some(ahead) = self.queue_position(project) {
            let text = if ahead == 0 {
                "排队".to_string()
            } else {
                format!("排队 +{ahead}")
            };
            return Some((text, theme.muted_foreground));
        }
        match self.outcome.get(project) {
            Some(Outcome::Ok) => Some(("成功".to_string(), theme.success)),
            Some(Outcome::Failed) => Some(("失败".to_string(), theme.danger)),
            Some(Outcome::Aborted) => Some(("已中止".to_string(), theme.warning)),
            None => None,
        }
    }

    /// 清空控制台：看着某个工程时只清它、并且留在它上面；看「全部」时全清。
    fn clear_logs(&mut self) {
        match &self.log_filter {
            Some(project) => {
                self.logs
                    .retain(|line| line.project.as_deref() != Some(project.as_str()));
            }
            None => self.logs.clear(),
        }
    }

    /// 全部中止：正在跑的逐条停，排队的直接清掉。
    fn stop_all(&mut self) {
        let ids: Vec<u64> = self.jobs.iter().map(|job| job.id).collect();
        let count = ids.len();
        for id in ids {
            self.stop_job(id);
        }
        let queued = self.queue.len();
        self.queue.clear();
        let text = if count == 0 && queued == 0 {
            "没有在跑的任务".to_string()
        } else if count == 0 {
            format!("已清掉 {queued} 个排队任务")
        } else if queued == 0 {
            format!("已请求中止 {count} 个任务")
        } else {
            format!("已请求中止 {count} 个任务，清掉 {queued} 个排队")
        };
        self.status_line = text.clone();
    }

    /// 收口一条任务：定结果、写摘要、记工程状态。
    fn finish_job(&mut self, id: u64, code: Option<i32>) {
        let Some(at) = self.jobs.iter().position(|job| job.id == id) else {
            return;
        };
        let job = self.jobs.remove(at);
        let outcome = if job.stopping.is_some() {
            Outcome::Aborted
        } else if code == Some(0) {
            Outcome::Ok
        } else {
            Outcome::Failed
        };
        let elapsed = job.started.elapsed().as_secs();
        let text = match outcome {
            Outcome::Ok => format!("{} 完成，用时 {elapsed}s", job.action_label),
            Outcome::Failed => format!(
                "{} 失败，退出码 {}，用时 {elapsed}s",
                job.action_label,
                code.map(|c| c.to_string()).unwrap_or_else(|| "-".into())
            ),
            Outcome::Aborted if job.restart_after_exit => {
                format!("{} 已中止（重启），用时 {elapsed}s", job.action_label)
            }
            Outcome::Aborted => format!("{} 已中止，用时 {elapsed}s", job.action_label),
        };
        let tone = match outcome {
            Outcome::Ok => Tone::Normal,
            // 重启引起的中止是预期动作，别标成错误行
            Outcome::Aborted if job.restart_after_exit => Tone::Warn,
            _ => Tone::Err,
        };
        self.push_job_log(&job.project, tone, text.clone());
        self.status_line = text.clone();
        self.outcome.insert(job.project.clone(), outcome);
        let history_outcome = match outcome {
            Outcome::Ok => HistoryOutcome::Success,
            Outcome::Failed => HistoryOutcome::Failed,
            Outcome::Aborted => HistoryOutcome::Aborted,
        };
        self.record_history(&job, history_outcome, code, elapsed, &text);
        // 「安装并打开」：只有安装真的成功了才接着拉起应用，失败/中止不打开
        if outcome == Outcome::Ok && job.action.opens_after_install() {
            self.begin_launch(&job);
        }
        // 重启：旧进程已经收口，现在才把同一条运行动作重新压回队列
        if job.restart_after_exit {
            self.requeue_restart(&job);
        }
        // 空出一个位置，从队列里补下一个
        self.dispatch();
    }

    /// 「安装并打开」的第二步：安装任务收口且成功后，备好包名与目标设备，起后台线程打开应用。
    ///
    /// 任何一步拿不到东西都只在控制台说明原因，不回滚安装结果——安装本身已经成功了。
    fn begin_launch(&mut self, job: &Job) {
        let Some(project) = self
            .projects
            .iter()
            .find(|project| project.id == job.project)
            .cloned()
        else {
            self.push_job_log(
                &job.project,
                Tone::Warn,
                "工程已移除，跳过打开应用".to_string(),
            );
            return;
        };
        let Some(report) = self.env.get(&project.id) else {
            self.push_job_log(
                &job.project,
                Tone::Err,
                "已安装，但没有环境信息，没法打开应用".to_string(),
            );
            return;
        };
        let Some(adb) = report.adb.clone() else {
            self.push_job_log(
                &job.project,
                Tone::Err,
                "已安装，但未找到 adb，没法打开应用".to_string(),
            );
            return;
        };
        let mode = job.action.install_mode().unwrap_or("debug");
        let package = match launch::application_id(&project, mode, report.android_sdk.as_deref()) {
            Ok(package) => package,
            Err(error) => {
                let text = format!("已安装，但没法打开应用：{error}");
                self.push_job_log(&job.project, Tone::Err, text.clone());
                self.status_line = format!("{}：{error}", job.action_label);
                return;
            }
        };
        // 选了安装设备就只开那一台；自动模式交给后台线程查 `adb devices -l` 全部打开
        let serials = project.install_device.clone().map(|serial| vec![serial]);
        let rx = launch::spawn(launch::Request {
            adb,
            cwd: project.build_root.clone(),
            package: package.clone(),
            serials,
        });
        self.push_job_log(
            &job.project,
            Tone::Normal,
            format!("安装成功，正在打开 {package}…"),
        );
        self.status_line = format!("{}：正在打开 {package}", job.action_label);
        self.launches.push(LaunchStep {
            project: job.project.clone(),
            action_label: job.action_label.clone(),
            rx,
            history_path: if job.history_failed {
                None
            } else {
                Some(job.history_path.clone())
            },
        });
    }

    /// 收「安装成功后打开应用」的后台事件：逐行写控制台与任务日志，收口时更新状态。
    fn poll_launch(&mut self) {
        let steps = std::mem::take(&mut self.launches);
        for step in steps {
            let mut lines: Vec<(Tone, String)> = Vec::new();
            let mut done: Option<(usize, usize)> = None;
            let mut finished = false;
            loop {
                match step.rx.try_recv() {
                    Ok(launch::Event::Line { ok, text }) => {
                        let tone = if ok { Tone::Normal } else { Tone::Err };
                        lines.push((tone, text));
                    }
                    Ok(launch::Event::Done { opened, total }) => {
                        done = Some((opened, total));
                        finished = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
            let (summary, outcome) = if finished {
                let (text, tone, outcome) = match done {
                    Some((opened, total)) if opened > 0 => (
                        format!("{}：已打开（{opened}/{total} 台设备）", step.action_label),
                        Tone::Normal,
                        Outcome::Ok,
                    ),
                    Some((_, total)) => (
                        format!(
                            "{}：安装成功，但应用没能打开（0/{total} 台设备）",
                            step.action_label
                        ),
                        Tone::Err,
                        Outcome::Failed,
                    ),
                    None => (
                        format!("{}：打开应用没有返回结果", step.action_label),
                        Tone::Err,
                        Outcome::Failed,
                    ),
                };
                lines.push((tone, text.clone()));
                (Some(text), Some(outcome))
            } else {
                (None, None)
            };
            for (tone, text) in &lines {
                self.push_job_log(&step.project, *tone, text.clone());
            }
            if let Some(path) = &step.history_path {
                let raw: Vec<String> = lines.iter().map(|(_, text)| text.clone()).collect();
                if !raw.is_empty() {
                    if let Err(error) = history::append_lines(path, &raw) {
                        self.push_job_log(
                            &step.project,
                            Tone::Err,
                            format!("任务日志写入失败，打开应用的过程不会保留：{error}"),
                        );
                    }
                }
            }
            if let Some(text) = summary {
                self.status_line = text;
            }
            if let Some(outcome) = outcome {
                self.outcome.insert(step.project.clone(), outcome);
            }
            if !finished {
                self.launches.push(step);
            }
        }
    }

    fn record_history(
        &mut self,
        job: &Job,
        outcome: HistoryOutcome,
        exit_code: Option<i32>,
        duration_secs: u64,
        summary: &str,
    ) {
        if job.history_id == 0 {
            return;
        }
        if !job.history_failed {
            if let Err(error) = history::append_lines(&job.history_path, &[summary.to_string()]) {
                self.push_log(
                    Tone::Err,
                    format!("无法写入任务日志 {}：{error}", job.history_path.display()),
                );
            }
        }
        let entry = HistoryEntry {
            id: job.history_id,
            project_id: job.project.clone(),
            project_name: job.project_name.clone(),
            action: job.action_label.clone(),
            command: job.command.clone(),
            started_at: job.started_at,
            duration_secs,
            outcome,
            exit_code,
            log_file: history::log_file(job.history_id),
        };
        match history::record_at(&self.history_dir, entry) {
            Ok((entries, cleanup_errors)) => {
                self.history = entries;
                for error in cleanup_errors {
                    self.push_log(Tone::Warn, error);
                }
            }
            Err(error) => self.push_log(Tone::Err, error),
        }
    }

    fn open_custom_dialog(&mut self, project: &str) {
        self.custom_dialog = CustomDialog {
            project: Some(project.to_string()),
            ..CustomDialog::default()
        };
        self.custom_open = true;
    }

    fn show_history_log(&mut self, entry: &HistoryEntry) -> Result<(), String> {
        let lines = history::read_log_at(&self.history_dir, entry)?;
        self.project_labels
            .insert(entry.project_id.clone(), short_name(&entry.project_name));
        self.logs
            .retain(|line| line.project.as_deref() != Some(entry.project_id.as_str()));
        let rows = lines
            .into_iter()
            .map(|text| (classify(&text), text))
            .collect::<Vec<_>>();
        self.push_lines(Some(&entry.project_id), rows);
        self.log_filter = Some(entry.project_id.clone());
        self.status_line = format!(
            "已载入 {} 的历史日志（{} · {}）",
            entry.project_name,
            entry.action,
            entry.outcome.label()
        );
        Ok(())
    }

    fn custom_dialog(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("custom") {
            return;
        }
        let Some(project_id) = self.custom_dialog.project.clone() else {
            ui.close_dialog("custom");
            return;
        };
        let project_name = self
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .map(|project| project.display_name.clone())
            .unwrap_or_else(|| project_id.clone());
        let muted = ui.theme().muted_foreground;
        let commands = self
            .custom_commands
            .get(&project_id)
            .cloned()
            .unwrap_or_default();
        let mut edit = None;
        let mut remove = None;
        let mut save = false;
        let mut add = false;
        let mut close = false;

        let _ = ui
            .dialog("custom")
            .title(format!("{project_name} · 自定义命令"))
            .children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    if commands.is_empty() {
                        ui.text("还没有自定义命令").text_sm();
                    }
                    for command in &commands {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(command.label.clone()).text_sm();
                            ui.text(command.program.clone())
                                .text_sm()
                                .truncate()
                                .text_color(muted);
                            ui.spacer();
                            if ui.button("编辑").small().clicked() {
                                edit = Some(command.clone());
                            }
                            if ui.button("删除").small().danger().clicked() {
                                remove = Some(command.id);
                            }
                        });
                    }
                    ui.separator();
                    ui.text(if self.custom_dialog.editing.is_some() {
                        "编辑命令"
                    } else {
                        "新建命令"
                    })
                    .text_sm()
                    .text_color(muted);
                    ui.text_input(&mut self.custom_dialog.label)
                        .placeholder("按钮名称，例如 运行测试");
                    ui.text_input(&mut self.custom_dialog.program)
                        .placeholder("可执行程序，例如 cargo 或 C:\\tools\\build.exe");
                    ui.text_input(&mut self.custom_dialog.arguments)
                        .placeholder("参数，例如 test --package \"my app\"");
                    ui.text("参数按空格拆分；双引号可把含空格的内容作为一个参数。不会经过 shell。")
                        .text_sm()
                        .text_color(muted);
                    ui.row().w_fill().gap(8).children(|ui| {
                        if ui.button("新建").small().clicked() {
                            add = true;
                        }
                        if ui
                            .button(if self.custom_dialog.editing.is_some() {
                                "保存修改"
                            } else {
                                "添加命令"
                            })
                            .primary()
                            .clicked()
                        {
                            save = true;
                        }
                        ui.spacer();
                        if ui.button("关闭").clicked() {
                            close = true;
                        }
                    });
                });
            });

        if let Some(command) = edit {
            self.custom_dialog.editing = Some(command.id);
            self.custom_dialog.label = command.label;
            self.custom_dialog.program = command.program;
            self.custom_dialog.arguments = model::format_arguments(&command.args);
        }
        if let Some(id) = remove {
            let queued_before = self.queue.len();
            self.queue.retain(|candidate| {
                candidate.project != project_id || candidate.custom_id != Some(id)
            });
            let cancelled = queued_before != self.queue.len();
            let empty = if let Some(commands) = self.custom_commands.get_mut(&project_id) {
                commands.retain(|command| command.id != id);
                commands.is_empty()
            } else {
                false
            };
            if empty {
                self.custom_commands.remove(&project_id);
            }
            if self.custom_dialog.editing == Some(id) {
                self.custom_dialog = CustomDialog {
                    project: Some(project_id.clone()),
                    ..CustomDialog::default()
                };
            }
            self.persist();
            self.status_line = if cancelled {
                "已删除自定义命令，并取消其排队任务".to_string()
            } else {
                "已删除自定义命令".to_string()
            };
        }
        if add {
            self.custom_dialog.editing = None;
            self.custom_dialog.label.clear();
            self.custom_dialog.program.clear();
            self.custom_dialog.arguments.clear();
        }
        if save {
            let label = self.custom_dialog.label.trim().to_string();
            let program = self.custom_dialog.program.trim().to_string();
            match model::parse_arguments(&self.custom_dialog.arguments) {
                Err(error) => self.status_line = error,
                Ok(_) if label.is_empty() || program.is_empty() => {
                    self.status_line = "请填写命令名称和可执行程序".to_string();
                }
                Ok(args) => {
                    let id = self
                        .custom_dialog
                        .editing
                        .unwrap_or_else(|| self.next_custom_id(&project_id));
                    let commands = self.custom_commands.entry(project_id.clone()).or_default();
                    let command = CustomCommand {
                        id,
                        label,
                        program,
                        args,
                    };
                    if let Some(existing) = commands.iter_mut().find(|item| item.id == id) {
                        *existing = command;
                    } else {
                        commands.push(command);
                    }
                    self.custom_dialog.editing = None;
                    self.custom_dialog.label.clear();
                    self.custom_dialog.program.clear();
                    self.custom_dialog.arguments.clear();
                    self.persist();
                    self.status_line = "自定义命令已保存".to_string();
                }
            }
        }
        if close {
            ui.close_dialog("custom");
        }
    }

    fn history_dialog(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("history") {
            return;
        }
        let mut close = false;
        let mut open_dir = false;
        let mut show = None;
        let muted = ui.theme().muted_foreground;
        let _ = ui.dialog("history").title("任务历史").children(|ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                if self.history.is_empty() {
                    ui.empty("还没有已完成的任务")
                        .description("任务完成后会自动记录日志和结果");
                } else {
                    ui.scroll().w_fill().h(360.0).children(|ui| {
                        for entry in &self.history {
                            ui.column().w_fill().gap(2).children(|ui| {
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    let summary = format!(
                                        "{} · {} · {} · {}s",
                                        entry.project_name,
                                        entry.action,
                                        entry.outcome.label(),
                                        entry.duration_secs
                                    );
                                    ui.text(summary).text_sm().truncate();
                                    ui.spacer();
                                    if ui.button("查看日志").small().clicked() {
                                        show = Some(entry.clone());
                                    }
                                });
                                ui.text(entry.command.clone())
                                    .text_sm()
                                    .truncate()
                                    .text_color(muted);
                            });
                        }
                    });
                }
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.text("最多保留最近 100 次任务")
                        .text_sm()
                        .text_color(muted);
                    ui.spacer();
                    if ui.button("打开日志目录").small().clicked() {
                        open_dir = true;
                    }
                    if ui.button("关闭").clicked() {
                        close = true;
                    }
                });
            });
        });
        if let Some(entry) = show {
            match self.show_history_log(&entry) {
                Ok(()) => ui.close_dialog("history"),
                Err(error) => self.status_line = error,
            }
        }
        if open_dir {
            match reveal_dir(&self.history_dir) {
                Ok(path) => self.status_line = format!("已打开 {}", path.display()),
                Err(error) => self.status_line = error,
            }
        }
        if close {
            ui.close_dialog("history");
        }
    }

    // ---------- UI ----------

    fn top_bar(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.row()
            .w_fill()
            .px(12)
            .py(8)
            .gap(8)
            .items_center()
            .bg(theme.surface)
            .children(|ui| {
                ui.text("TaskDeck").text_color(theme.foreground);
                ui.text("任务台")
                    .text_sm()
                    .text_color(theme.muted_foreground);
                // 版本 + 构建类型：Debug 用警示色，避免和正式版看混
                let version_color = if version::IS_DEBUG {
                    theme.warning
                } else {
                    theme.muted_foreground
                };
                ui.text(version::label())
                    .text_sm()
                    .text_color(version_color);
                ui.spacer();
                // 并行容量胶囊：到上限变强调色，「全部中止」跟着出现
                if !self.jobs.is_empty() || !self.queue.is_empty() {
                    let full = self.jobs.len() >= self.parallel_limit;
                    let color = if full {
                        theme.accent
                    } else {
                        theme.muted_foreground
                    };
                    ui.container(
                        Style::row()
                            .px(8)
                            .py(3)
                            .gap(4)
                            .items_center()
                            .rounded(999)
                            .bg(theme
                                .background
                                .mix(theme.accent, if full { 0.16 } else { 0.06 })),
                    )
                    .children(|ui| {
                        let mut text = format!("运行 {}/{}", self.jobs.len(), self.parallel_limit);
                        if !self.queue.is_empty() {
                            text.push_str(&format!(" · 排队 {}", self.queue.len()));
                        }
                        ui.text(text).text_sm().text_color(color);
                    });
                }
                if !self.jobs.is_empty() {
                    if ui.button("全部中止").small().danger().clicked() {
                        self.stop_all();
                    }
                }
                if ui.button("检查更新").small().clicked() {
                    self.begin_check();
                }
                if ui.button("历史").small().clicked() {
                    self.history_open = true;
                }
                let label = match self.dark {
                    Some(true) => "深色",
                    Some(false) => "浅色",
                    None => "跟随系统",
                };
                if ui.button(label).small().clicked() {
                    self.dark = match self.dark {
                        None => Some(true),
                        Some(true) => Some(false),
                        Some(false) => None,
                    };
                    self.persist();
                }
                if ui.button("设置").small().clicked() {
                    self.settings_open = true;
                }
                if ui.button("添加工程").small().primary().clicked() {
                    self.add_open = true;
                }
            });
    }

    fn left_panel(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column()
            .w_fill()
            .h_fill()
            .p(10)
            .gap(8)
            .bg(theme.background)
            .children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text("工程").text_sm().text_color(theme.muted_foreground);
                    ui.spacer();
                    // 并行容量就写在标题行：几个在跑、几个在等，一眼看到
                    if !self.jobs.is_empty() || !self.queue.is_empty() {
                        let tone = if self.jobs.len() >= self.parallel_limit {
                            theme.accent
                        } else {
                            theme.muted_foreground
                        };
                        ui.text(format!(
                            "运行 {}/{} · 排队 {}",
                            self.jobs.len(),
                            self.parallel_limit,
                            self.queue.len()
                        ))
                        .text_sm()
                        .text_color(tone);
                    }
                    if ui.button("刷新").small().clicked() {
                        self.refresh_all();
                        self.status_line = "已重新识别全部工程".to_string();
                    }
                });
                ui.text_input(&mut self.search)
                    .placeholder("过滤名称或路径");

                let rows = self.tree_rows();

                if rows.is_empty() {
                    ui.empty("还没有工程")
                        .description("点右上角“添加工程”选择目录");
                    return;
                }

                ui.list(rows.len()).row_height(58.0).fill().show(|ui, row| {
                    let row = rows[row];
                    self.project_row(ui, row);
                });
            });
    }

    /// 左栏的树：顶层目录在前，容器展开时紧跟它的子工程。
    fn tree_rows(&self) -> Vec<TreeRow> {
        let keyword = self.search.trim().to_lowercase();
        let n = self.projects.len();
        let hit: Vec<bool> = (0..n)
            .map(|i| {
                let p = &self.projects[i];
                keyword.is_empty()
                    || p.display_name.to_lowercase().contains(&keyword)
                    || p.path
                        .display()
                        .to_string()
                        .to_lowercase()
                        .contains(&keyword)
            })
            .collect();

        let mut rows = Vec::new();
        for i in 0..n {
            if self.projects[i].parent.is_some() {
                continue;
            }
            let project = &self.projects[i];
            let kids: Vec<usize> = (0..n)
                .filter(|&j| {
                    self.projects[j].parent.as_deref() == Some(project.id.as_str()) && hit[j]
                })
                .collect();
            // 搜到子工程时，父行作为上下文一起留下
            if !keyword.is_empty() && !hit[i] && kids.is_empty() {
                continue;
            }
            let collapsed = self.collapsed.contains(&project.id);
            rows.push(TreeRow {
                index: i,
                depth: 0,
                toggle: if project.child_count > 0 {
                    Some(collapsed)
                } else {
                    None
                },
            });
            if project.child_count == 0 {
                continue;
            }
            // 搜索时强制展开，否则命中的子项躲在折叠里看不见
            if !keyword.is_empty() || !collapsed {
                for kid in kids {
                    rows.push(TreeRow {
                        index: kid,
                        depth: 1,
                        toggle: None,
                    });
                }
            }
        }
        rows
    }

    fn toggle_collapsed(&mut self, id: &str) {
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_string());
        }
    }

    fn project_row(&mut self, ui: &mut Ui<'_>, row: TreeRow) {
        let index = row.index;
        let theme = ui.theme();
        let selected = self.selected == Some(index);
        let Some(project) = self.projects.get(index) else {
            return;
        };
        let name = project.display_name.clone();
        let path = project.path.display().to_string();
        let kind_label = project.kind.label();
        let id = project.id.clone();
        let container = project.is_container();
        let implicit = project.implicit;
        let child_count = project.child_count;
        let icon = if container {
            // 开合状态由文件夹图标本身表达：合上 / 盖子翘起
            self.icons.folder(!row.toggle.unwrap_or(false)).cloned()
        } else {
            self.icons.get(project.kind).cloned()
        };
        let dot = self.dot_color(index, theme);
        // 行内状态文字：运行中/排队时把话说清楚，不靠点颜色猜
        let state_hint: Option<(String, cpui::Color)> = if let Some(job) = self.job_for(&id) {
            Some((
                format!("{} {}", job.action_label, job.started.elapsed().as_secs()),
                theme.accent,
            ))
        } else {
            self.queue_position(&id)
                .map(|_| ("排队".to_string(), theme.muted_foreground))
        };
        let background = if selected {
            theme.background.mix(theme.accent, 0.16)
        } else {
            theme.background
        };
        let indent = if row.depth == 0 { 8.0 } else { 26.0 };

        let (_, response) = ui
            .container(
                Style::column()
                    .w_fill()
                    .h(56.0)
                    .p(8)
                    .pl(indent)
                    .gap(4)
                    .rounded(6)
                    .bg(background),
            )
            .hover(|style| style.bg(theme.muted))
            .children_with_response(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    // 折叠不再画箭头，用文件夹图标本身表示开合；行内再嵌一个可点区域
                    // 会被整行响应吃掉，所以折叠改成「点容器行本身」来切换。
                    match &icon {
                        Some(bitmap) => {
                            ui.image(bitmap).size(18.0, 18.0).alt(kind_label);
                        }
                        None => {
                            ui.text(kind_label)
                                .text_sm()
                                .text_color(theme.muted_foreground);
                        }
                    }
                    ui.text(name.clone()).text_color(theme.foreground);
                    if container {
                        ui.text(format!("{child_count} 个工程"))
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    }
                    ui.spacer();
                    if let Some((text, color)) = &state_hint {
                        ui.text(text.clone()).text_sm().text_color(*color);
                    }
                    // 容器行没有环境可测，状态点留空，免得看着像环境缺失
                    if !container {
                        ui.text("●").text_color(dot);
                    }
                });
                ui.text(path.clone())
                    .text_sm()
                    .text_color(theme.muted_foreground);
            });

        if response.clicked() {
            self.selected = Some(index);
            if container {
                self.toggle_collapsed(&id);
            } else {
                // 点到哪个工程，控制台就只看哪个工程的输出（「全部」还在 tab 里）
                self.log_filter = Some(id.clone());
            }
            if !container && self.env.get(&self.projects[index].id).is_none() {
                let report = EnvReport::check(&self.projects[index], self.dotnet_path.as_deref());
                let id = self.projects[index].id.clone();
                self.env.insert(id, report);
            }
            self.persist();
        }

        // 右键先选中，再出菜单。以前右键是「点一下就没」，手滑就丢工程，
        // 现在删除放进菜单的最后一项。
        if response.secondary_clicked() {
            self.selected = Some(index);
        }
        let chosen = ui.context_menu(&response).children(|ui| {
            for entry in row_menu(
                container,
                implicit,
                row.toggle.unwrap_or(false),
                winc::available(),
            ) {
                let Some(action) = entry.action else {
                    ui.menu_separator();
                    continue;
                };
                let mut item = ui.menu_item(entry.label).disabled(entry.disabled);
                if entry.danger {
                    item = item.danger();
                }
                if item.clicked() {
                    return Some(action);
                }
            }
            None
        });
        if let Some(Some(action)) = chosen {
            self.row_action(ui, index, action);
        }
    }

    /// 左栏右键菜单里的动作。
    fn row_action(&mut self, ui: &mut Ui<'_>, index: usize, action: RowAction) {
        let Some(project) = self.projects.get(index).cloned() else {
            return;
        };
        match action {
            RowAction::OpenDir => match reveal_dir(&project.path) {
                Ok(opened) => self.status_line = format!("已打开 {}", opened.display()),
                Err(error) => {
                    self.push_log(Tone::Err, error.clone());
                    self.status_line = error;
                }
            },
            RowAction::OpenInWinc => {
                // 目录被删过一层时退回最近的已存在目录，和「打开目录」一致
                let dir =
                    nearest_existing_dir(&project.path).unwrap_or_else(|| project.path.clone());
                match winc::open(&dir) {
                    Ok(opened) => {
                        self.status_line = format!("已在 Winc 中打开 {}", opened.display());
                    }
                    Err(error) => {
                        self.push_log(Tone::Err, error.clone());
                        self.status_line = error;
                    }
                }
            }
            RowAction::CopyPath => {
                let path = project.path.display().to_string();
                ui.copy_text(path.clone());
                self.status_line = format!("已复制路径 {path}");
            }
            RowAction::Rename => {
                self.rename_index = Some(index);
                self.rename_name = project.display_name.clone();
                self.rename_open = true;
            }
            RowAction::Redetect => {
                self.refresh(index);
                self.status_line = format!("已重新识别 {}", project.display_name);
            }
            RowAction::Toggle => self.toggle_collapsed(&project.id),
            RowAction::Remove => self.remove_project(index),
        }
    }

    fn dot_color(&self, index: usize, theme: cpui::Theme) -> cpui::Color {
        let Some(project) = self.projects.get(index) else {
            return theme.muted_foreground;
        };
        if self.job_for(&project.id).is_some() {
            return theme.accent;
        }
        // 排队中用淡一档的强调色：和「已中止」的警示色、上次结果的绿红都分得开
        if self.queue_position(&project.id).is_some() {
            return theme.accent.mix(theme.background, 0.45);
        }
        match self.outcome.get(&project.id) {
            Some(Outcome::Ok) => theme.success,
            Some(Outcome::Failed) => theme.danger,
            Some(Outcome::Aborted) => theme.warning,
            None => theme.muted_foreground,
        }
    }

    fn middle_panel(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let Some(index) = self.selected else {
            ui.column().w_fill().h_fill().p(16).children(|ui| {
                ui.text("从左侧选择一个工程")
                    .text_color(theme.muted_foreground);
            });
            return;
        };
        self.maybe_auto_query(index);
        let Some(mut project) = self.projects.get(index).cloned() else {
            return;
        };
        let container = project.is_container();
        let kind_icon = if container {
            // 详情区本身就代表「进到这个分组里」，用翘起盖子的那张
            self.icons.folder(true).cloned()
        } else {
            self.icons.get(project.kind).cloned()
        };
        let kind_label = if container {
            "分组"
        } else {
            project.kind.label()
        };
        let kids: Vec<(usize, String, ProjectKind)> = self
            .projects
            .iter()
            .enumerate()
            .filter(|(_, p)| p.parent.as_deref() == Some(project.id.as_str()))
            .map(|(i, p)| (i, p.display_name.clone(), p.kind))
            .collect();

        // 分组与无法识别的工程不跑任务，底部状态行对它们没有意义，沿用原来不出的做法。
        let normal = !container && project.kind != ProjectKind::Unknown;
        // 按钮置灰与底部状态行都要看这两个：在滚动区外算一次，两边共用
        let here = self.job_for(&project.id).map(|job| (job.id, job.started));
        let running_here = here.is_some();
        let waiting = self.queue_position(&project.id);
        ui.column()
            .w_fill()
            .h_fill()
            .p(12)
            .gap(10)
            .bg(theme.background)
            .children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    if let Some(bitmap) = &kind_icon {
                        ui.image(bitmap).size(20.0, 20.0).alt(kind_label);
                    }
                    ui.text(kind_label).text_sm().text_color(theme.muted_foreground);
                    ui.text(project.display_name.clone()).text_color(theme.foreground);
                });
                ui.text(project.path.display().to_string())
                    .text_sm()
                    .text_color(theme.muted_foreground);

                // 按钮区自己上下滚：控制台拉高或窗口变矮时，底下的自定义命令与产物还能滚到，
                // 不再被裁掉；工程信息留在滚动区外，一眼看得出在操作哪个工程。
                ui.scroll()
                    .w_fill()
                    .h_fill()
                    .gap(10)
                    .children(|ui| {
                    if container {
                        ui.text(format!(
                            "这个目录本身不是工程，里面并排放着 {} 个可构建的工程：",
                            project.child_count
                        ))
                        .text_sm()
                        .text_color(theme.muted_foreground);
                        ui.flow().w_fill().gap(6).children(|ui| {
                            for (kid_index, kid_name, kid_kind) in &kids {
                                let label = format!("{}（{}）", kid_name, kid_kind.label());
                                if ui.button(label).small().clicked() {
                                    self.selected = Some(*kid_index);
                                }
                            }
                        });
                        return;
                    }

                    if let Some(nested) = project.nested_hint() {
                        ui.text(format!("构建根 {}", nested))
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    }

                    if let Some(entry) = &project.entry {
                        // C# 的入口是 .csproj/.sln 文件名，Rust 的是可执行目标名
                        let label = if project.kind == ProjectKind::Rust {
                            format!("可执行目标 {entry}")
                        } else {
                            format!("入口 {entry}")
                        };
                        ui.text(label)
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    }

                    // Flutter 的按钮组是跟着平台长的，把扫到的平台亮出来，
                    // 按钮变少时用户一眼知道是因为这个工程没启用那个目标。
                    if project.kind == ProjectKind::Flutter {
                        let labels = project.platforms.labels();
                        if !labels.is_empty() {
                            let unsupported = [
                                project.platforms.ios.then_some("iOS"),
                                project.platforms.macos.then_some("macOS"),
                                project.platforms.linux.then_some("Linux"),
                            ]
                            .into_iter()
                            .flatten()
                            .collect::<Vec<_>>();
                            let mut line = format!("平台 {}", labels.join(" / "));
                            if !unsupported.is_empty() {
                                line.push_str(&format!(
                                    "（{} 需要在对应系统上构建）",
                                    unsupported.join("、")
                                ));
                            }
                            ui.text(line).text_sm().text_color(theme.muted_foreground);
                        }
                    }

                    if project.modules.len() > 1 {
                        ui.text("目标模块").text_sm().text_color(theme.muted_foreground);
                        ui.flow().w_fill().gap(6).children(|ui| {
                            for module in &project.modules {
                                let active = project.module.as_deref() == Some(module.name.as_str());
                                let label = format!(
                                    "{} {}",
                                    module.name,
                                    if module.installable { "App" } else { "Lib" }
                                );
                                let button = ui.button(label).small();
                                let button = if active { button.primary() } else { button.outline() };
                                if button.clicked() {
                                    self.projects[index].module = Some(module.name.clone());
                                    self.persist();
                                }
                            }
                        });
                    }

                    // 「运行」的目标：按钮上写「运行 · windows」，命令里带 -d windows。
                    // 只有一个静态目标时也留着这一行，用户能看到命令到底跑在哪。
                    if project.kind == ProjectKind::Flutter
                        && project.platforms.mobile_or_desktop_here()
                    {
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text("运行目标").text_sm().text_color(theme.muted_foreground);
                            let options = self.target_options(&project);
                            let mut value = project
                                .run_target
                                .as_ref()
                                .map(|target| target.id.clone())
                                .unwrap_or_default();
                            if ui.select(&mut value, &options).small().changed() {
                                self.set_run_target(index, &value);
                                project.run_target = self.projects[index].run_target.clone();
                            }
                            if self.device_probe.is_some() {
                                ui.text("查询中…").text_sm().text_color(theme.muted_foreground);
                            } else if ui.button("刷新设备").small().outline().clicked() {
                                self.begin_device_probe(index);
                            }
                        });
                        if !self.devices_note.is_empty() {
                            ui.text(self.devices_note.clone())
                                .text_sm()
                                .text_color(theme.muted_foreground);
                        }
                    }

                    if !project.note.is_empty() {
                        ui.text(project.note.clone()).text_sm().text_color(theme.warning);
                    }
                    let custom_commands = self
                        .custom_commands
                        .get(&project.id)
                        .cloned()
                        .unwrap_or_default();
                    if project.kind == ProjectKind::Unknown {
                        ui.text("无法识别该工程").text_color(theme.danger);
                        ui.text("自定义命令").text_sm().text_color(theme.muted_foreground);
                        ui.flow().w_fill().gap(6).children(|ui| {
                            for command in &custom_commands {
                                let invocation = Invocation {
                                    program: command.program.clone(),
                                    args: command.args.clone(),
                                };
                                let button = ui
                                    .button(command.label.clone())
                                    .tooltip(invocation.display())
                                    .disabled(self.job_for(&project.id).is_some());
                                if button.clicked() {
                                    self.request_custom(command.id);
                                }
                            }
                            if ui.button("管理…").small().outline().clicked() {
                                self.open_custom_dialog(&project.id);
                            }
                        });
                        if ui.button("重新识别").small().clicked() {
                            self.refresh(index);
                        }
                        return;
                    }

                    let warnings = self
                        .env
                        .get(&project.id)
                        .map(|report| report.warnings(&project))
                        .unwrap_or_default();
                    for warning in &warnings {
                        ui.text(format!("⚠ {warning}"))
                            .text_sm()
                            .text_color(theme.warning);
                    }

                    ui.separator();

                    // 只禁用「这个工程自己在跑」的任务：别的工程在跑不再连带拉灰，
                    // 满了也只是排队，由调度层决定什么时候上车。
                    let report = self.env.get(&project.id).cloned();

                    let actions = model::actions_for(&project);
                    let mut groups: Vec<&'static str> = Vec::new();
                    for action in &actions {
                        if !groups.contains(&action.group()) {
                            groups.push(action.group());
                        }
                    }

                    for group in groups {
                        ui.text(group).text_sm().text_color(theme.muted_foreground);
                        ui.flow().w_fill().gap(6).children(|ui| {
                            for action in actions.iter().filter(|a| a.group() == group) {
                                // 没定目标就不知道该往哪跑，按钮先置灰，理由写在 tooltip 里
                                let missing_target = *action == model::TaskAction::FlutterRun
                                    && project.run_target.is_none();
                                // 指定了设备就只装现成产物：包还没编译时先置灰，理由写进 tooltip
                                let missing_apk = action
                                    .install_mode()
                                    .map(|mode| {
                                        project.kind == ProjectKind::Android
                                            && project.install_device.is_some()
                                            && model::install_apk(&project, mode).is_none()
                                    })
                                    .unwrap_or(false);
                                let ready = !missing_target
                                    && !missing_apk
                                    && report
                                        .as_ref()
                                        .map(|report| report.ready(&project, *action))
                                        .unwrap_or(false);
                                let disabled = !ready || running_here;
                                let invocation =
                                    model::invocation_with(&project, *action, self.dotnet_path.as_deref());
                                // 桌面目标还要 VS 的 C++ 工具链，环境检测里没查这一项，
                                // 就在按钮上先说清楚，免得点了才发现构建不了。
                                let desktop = *action == model::TaskAction::FlutterWindows
                                    || (*action == model::TaskAction::FlutterRun
                                        && project
                                            .run_target
                                            .as_ref()
                                            .map(|target| target.kind == model::RunTargetKind::Windows)
                                            .unwrap_or(false));
                                let mut tooltip = if desktop {
                                    format!("{}（需要 Visual Studio 的 C++ 桌面开发工作负载）", invocation.display())
                                } else {
                                    invocation.display()
                                };
                                if missing_target {
                                    tooltip = "先选运行目标：这个工程在本机只能跑在设备上，点「刷新设备」列出设备，或手动挑一个"
                                        .to_string();
                                }
                                // 「并打开」：安装命令与普通安装一样，只是装完自动拉起应用
                                if action.opens_after_install() {
                                    tooltip.push_str("；安装成功后自动启动应用");
                                }
                                if missing_apk {
                                    let tier = if action.install_mode() == Some("debug") {
                                        "Debug"
                                    } else {
                                        "Release"
                                    };
                                    tooltip = format!(
                                        "还没生成 {tier} 包：按设备安装只装现有产物，先点「编译 {tier}」，或把安装设备改回「自动（全部已连接设备）」"
                                    );
                                }
                                // 位置满了不是不能点，是点了排队——在按钮提示里说清楚
                                if running_here {
                                    tooltip.push_str("（该工程的任务正在运行）");
                                } else if self.jobs.len() >= self.parallel_limit {
                                    tooltip.push_str(&format!(
                                        "（同时运行已满 {} 个，点击会排队）",
                                        self.parallel_limit
                                    ));
                                }
                                // 按钮上直接写目标：`运行 · windows` / `运行 · R58M12A…`
                                let label = match (&project.run_target, *action) {
                                    (Some(target), model::TaskAction::FlutterRun) => {
                                        format!("运行 · {}", target.label())
                                    }
                                    _ => action.label().to_string(),
                                };
                                if ui
                                    .button(label)
                                    .disabled(disabled)
                                    .tooltip(tooltip)
                                    .clicked()
                                {
                                    self.request(*action);
                                }
                                // 运行类动作右侧多一枚「重启」：停掉当前进程，退出后自动重跑。
                                // 该工程的运行任务在跑时其它按钮都按互斥置灰，只有这一枚反过来要能点。
                                if action.is_run() {
                                    let live = self.run_job_for(&project.id, *action);
                                    let pending = live
                                        .map(|job| job.restart_after_exit || job.stopping.is_some())
                                        .unwrap_or(false);
                                    let busy_other = running_here && live.is_none();
                                    let restart_tooltip = if missing_target {
                                        "先选运行目标：这个工程在本机只能跑在设备上，点「刷新设备」列出设备，或手动挑一个"
                                            .to_string()
                                    } else if pending {
                                        format!("正在重启 {}，等新进程起来", invocation.display())
                                    } else if busy_other {
                                        "这个工程正跑着别的任务，等它结束再重启".to_string()
                                    } else if live.is_some() {
                                        format!(
                                            "先停掉正在跑的实例，退出后立刻重跑：{}",
                                            invocation.display()
                                        )
                                    } else {
                                        format!(
                                            "没有正在跑的实例，点击等于再跑一次：{}",
                                            invocation.display()
                                        )
                                    };
                                    if ui
                                        .button(if pending {
                                            "重启中…"
                                        } else {
                                            action.restart_label()
                                        })
                                        .disabled(!ready || busy_other || pending)
                                        .tooltip(restart_tooltip)
                                        .clicked()
                                    {
                                        self.restart_run(*action);
                                    }
                                }
                            }
                        });

                        // 「安装」这一组下面挂设备选择：选了哪台就 `adb -s` 装到哪台，
                        // 留在「自动」时仍是 Gradle 自己的 install 任务（装到所有设备）。
                        if group == "安装" && project.kind == ProjectKind::Android {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text("安装设备")
                                    .text_sm()
                                    .text_color(theme.muted_foreground);
                                let options = self.install_device_options(&project);
                                let mut value = project.install_device.clone().unwrap_or_default();
                                if ui.select(&mut value, &options).small().changed() {
                                    self.set_install_device(index, &value);
                                    project.install_device =
                                        self.projects[index].install_device.clone();
                                }
                                if self.install_probe.is_some() {
                                    ui.text("查询中…")
                                        .text_sm()
                                        .text_color(theme.muted_foreground);
                                } else if ui.button("刷新设备").small().outline().clicked() {
                                    self.begin_install_probe(index);
                                }
                            });
                            // 没有查询结果时也给一句：下拉里只有一个「自动」时，
                            // 用户得知道点哪才能列出设备
                            let note = if self.install_note.is_empty() {
                                "「自动」由 Gradle 装到所有已连接设备；点「刷新设备」可指定一台"
                                    .to_string()
                            } else {
                                self.install_note.clone()
                            };
                            ui.text(note).text_sm().text_color(theme.muted_foreground);
                        }
                    }

                    ui.text("自定义命令").text_sm().text_color(theme.muted_foreground);
                    ui.flow().w_fill().gap(6).children(|ui| {
                        for command in &custom_commands {
                            let invocation = Invocation {
                                program: command.program.clone(),
                                args: command.args.clone(),
                            };
                            let button = ui
                                .button(command.label.clone())
                                .tooltip(invocation.display())
                                .disabled(running_here);
                            if button.clicked() {
                                self.request_custom(command.id);
                            }
                        }
                        if ui.button("管理…").small().outline().clicked() {
                            self.open_custom_dialog(&project.id);
                        }
                    });

                    let artifacts = model::artifacts_for(&project);
                    if !artifacts.is_empty() {
                        ui.text("产物").text_sm().text_color(theme.muted_foreground);
                        ui.flow().w_fill().gap(6).children(|ui| {
                            for artifact in &artifacts {
                                let exists = artifact.path.is_dir();
                                let tooltip = if exists {
                                    format!("在资源管理器里打开 {}", artifact.path.display())
                                } else {
                                    format!("{} 还没生成", artifact.path.display())
                                };
                                if ui
                                    .button(artifact.label)
                                    .tooltip(tooltip)
                                    .clicked()
                                {
                                    self.open_artifact(artifact);
                                }
                            }
                        });
                    }

                });

                if normal {
                    ui.separator();
                    if let Some((job_id, started)) = here {
                        let elapsed = started.elapsed().as_secs();
                        // 重启途中旧进程还没退干净：秒数没意义，先说清在换进程
                        let restarting = self
                            .jobs
                            .iter()
                            .any(|job| job.id == job_id && job.restart_after_exit);
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            if restarting {
                                ui.text("重启中 · 已请求停掉当前进程，退出后自动重跑")
                                    .text_color(theme.warning);
                            } else {
                                ui.text(format!("运行中 · {elapsed}s"))
                                    .text_color(theme.accent);
                            }
                            ui.spacer();
                            if ui.button("中止任务").danger().clicked() {
                                self.stop_job(job_id);
                            }
                        });
                    } else if let Some(ahead) = waiting {
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.text(if ahead == 0 {
                                "排队中 · 下一个就轮到".to_string()
                            } else {
                                format!("排队中 · 前面还有 {ahead} 个任务")
                            })
                            .text_sm()
                            .text_color(theme.muted_foreground);
                            ui.spacer();
                            if ui.button("取消排队").small().clicked() {
                                self.queue.retain(|item| item.project != project.id);
                                self.status_line = "已取消排队".to_string();
                            }
                        });
                    } else {
                        ui.text(self.status_line.clone())
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    }
                }
            });
    }

    fn console_panel(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        if self
            .copy_notice
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() >= COPY_NOTICE_DURATION)
        {
            self.copy_notice = None;
        }
        // 看着的工程被移除（不在列表里）才回到「全部」。只是暂时没输出就留着——
        // 刚点完编译、进程还没吐第一行时视角被拽走，比空着更难受。
        if let Some(project) = &self.log_filter {
            if !self.projects.iter().any(|item| &item.id == project) {
                self.log_filter = None;
            }
        }
        let mut tabs = self.console_tabs();
        let filter = self.log_filter.clone();
        // 看着的工程日志被清空后 tab 会消失，但视角还停在它上面：
        // 补一个 tab 出来，否则界面上看不出自己正在看谁
        if let Some(project) = &filter {
            if !tabs.iter().any(|(id, _)| id == project) {
                tabs.push((project.clone(), self.project_label(project)));
            }
        }
        let filtered_label = filter.as_deref().map(|project| self.project_label(project));
        // 界面自己说的话（启动失败、更新提示这种）不属于任何工程，哪个视图里都得看得见，
        // 否则盯在某个工程上时，操作失败的原因会被过滤掉。
        let visible: Vec<&LogLine> = self
            .logs
            .iter()
            .filter(|line| match &filter {
                Some(project) => {
                    line.project.is_none() || line.project.as_deref() == Some(project.as_str())
                }
                None => true,
            })
            .collect();
        let has_own = match &filter {
            Some(project) => self
                .logs
                .iter()
                .any(|line| line.project.as_deref() == Some(project.as_str())),
            None => !visible.is_empty(),
        };
        // 「全部」里混着多个工程的输出才加行前缀；只看一个工程时再标一遍纯属噪音
        let mut owners: Vec<&str> = visible
            .iter()
            .filter_map(|line| line.project.as_deref())
            .collect();
        owners.sort_unstable();
        owners.dedup();
        let spanning = owners.len() > 1;
        let labels: HashMap<String, String> = owners
            .iter()
            .map(|project| ((*project).to_string(), self.project_label(project)))
            .collect();
        // 屏幕上是带前缀的样子，复制出去的也得是同一份
        let rows: Vec<(Tone, String)> = visible
            .iter()
            .map(|line| (line.tone, log_line_text(line, &labels, spanning)))
            .collect();
        let empty_text = match &filtered_label {
            Some(label) => format!("{label} 还没有输出"),
            None => "尚无输出".to_string(),
        };
        // 这个工程（或全部视图）还没有任何输出时给一句提示；界面消息照常往下显示
        let show_empty = !has_own;
        ui.column()
            .w_fill()
            .h_fill()
            .bg(theme.surface)
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .px(10)
                    .py(6)
                    .gap(6)
                    .items_center()
                    .children(|ui| {
                        ui.text("输出").text_sm().text_color(theme.muted_foreground);
                        // 每个出过输出的工程一个 tab：并行时按工程看，跑几次都是一个 tab
                        let all_active = filter.is_none();
                        let button = ui.button("全部").small();
                        let button = if all_active {
                            button.primary()
                        } else {
                            button.outline()
                        };
                        if button.clicked() {
                            self.log_filter = None;
                        }
                        for (project, label) in &tabs {
                            let active = filter.as_deref() == Some(project.as_str());
                            // tab 上带执行状态：跑着是秒数、排队是位次、跑完是结果
                            let status = self.tab_status(project, theme);
                            let text = match &status {
                                Some((status, _)) => format!("{label} · {status}"),
                                None => label.clone(),
                            };
                            let failed = matches!(self.outcome.get(project), Some(Outcome::Failed));
                            let button = ui.button(text).small();
                            let button = if active {
                                button.primary()
                            } else if failed {
                                button.danger()
                            } else {
                                button.outline()
                            };
                            if button.clicked() {
                                self.log_filter = Some(project.clone());
                            }
                        }
                        ui.spacer();
                        // 复制提示放在清空按钮左侧，跟着工具栏走，不依赖工程详情那一栏
                        if let Some((notice, _)) = &self.copy_notice {
                            ui.text(notice.clone()).text_sm().text_color(theme.accent);
                        }
                        if ui.button("清空").small().clicked() {
                            self.clear_logs();
                        }
                        if ui.button("复制全部").small().clicked() {
                            let text = if rows.is_empty() {
                                "没有可复制的日志".to_string()
                            } else {
                                ui.copy_text(join_log_rows(&rows));
                                format!("已复制 {} 行日志", rows.len())
                            };
                            self.status_line = text.clone();
                            self.copy_notice = Some((text, Instant::now()));
                            // 提示在按钮左边，这一帧已经画过，催一帧让它出现
                            ui.request_repaint_after(Duration::from_millis(16));
                        }
                    });
                ui.separator();
                ui.scroll()
                    .w_fill()
                    .h_fill()
                    .p(10)
                    .stick_to_end()
                    .children(|ui| {
                        if show_empty {
                            ui.text(empty_text.clone())
                                .text_sm()
                                .text_color(theme.muted_foreground);
                        }
                        // 整段日志做成一个可选中的富文本：拖选可跨行，双击选词、
                        // 三击全选，Ctrl+C 由 cpui 按选区复制；每行颜色靠 run 区分。
                        // cpui 的富文本不会挂自带文本右键菜单，这里补一个「复制全部日志」。
                        if !rows.is_empty() {
                            let response = ui
                                .rich_text::<()>(|t| {
                                    for (index, (tone, text)) in rows.iter().enumerate() {
                                        if index > 0 {
                                            t.text("\n");
                                        }
                                        let color = match tone {
                                            Tone::Normal => theme.foreground,
                                            Tone::Cmd => theme.accent,
                                            Tone::Warn => theme.warning,
                                            Tone::Err => theme.danger,
                                        };
                                        t.text(text.clone()).text_color(color);
                                    }
                                })
                                .text_sm()
                                .selectable()
                                .response();
                            let copied = ui.context_menu(&response).children(|ui| {
                                if ui.menu_item("复制全部日志").clicked() {
                                    Some(())
                                } else {
                                    None
                                }
                            });
                            if copied.flatten().is_some() {
                                ui.copy_text(join_log_rows(&rows));
                                let text = format!("已复制 {} 行日志", rows.len());
                                self.status_line = text.clone();
                                self.copy_notice = Some((text, Instant::now()));
                                // 工具栏的提示已经画过了，催一帧让它出现
                                ui.request_repaint_after(Duration::from_millis(16));
                            }
                        }
                    });
            });
        if let Some((_, at)) = &self.copy_notice {
            let remaining = COPY_NOTICE_DURATION.saturating_sub(at.elapsed());
            if !remaining.is_zero() {
                ui.request_repaint_after(remaining);
            }
        }
    }

    fn update_dialog(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("update") {
            return;
        }
        let theme = ui.theme();
        let mut close = false;
        let mut retry = false;
        let mut download: Option<update::Asset> = None;
        let mut open_page: Option<String> = None;
        let mut reveal: Option<PathBuf> = None;
        let mut install: Option<(PathBuf, String)> = None;
        let running = self.jobs.len();
        let queued = self.queue.len();
        let busy_notice = update_busy_notice(running, queued);
        let busy = busy_notice.is_some();

        let _ = ui.dialog("update").title("检查更新").children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text("当前版本")
                        .text_sm()
                        .text_color(theme.muted_foreground);
                    ui.text(version::label()).text_sm();
                });
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text("安装方式")
                        .text_sm()
                        .text_color(theme.muted_foreground);
                    let text = match self.install_mode {
                        install::Mode::Installed => format!(
                            "{}（下载 setup.exe 覆盖安装）",
                            install::Mode::Installed.label()
                        ),
                        install::Mode::Portable => format!(
                            "{}（替换 exe 所在目录后自动重启）",
                            install::Mode::Portable.label()
                        ),
                    };
                    ui.text(text).text_sm();
                });
                if version::IS_DEBUG {
                    let hint = format!(
                        "这是调试构建：更新会装成正式版，工程列表与正式版共用（{}）",
                        store::dir().join(version::config_file()).display()
                    );
                    ui.text(hint).text_sm().text_color(theme.warning);
                }

                match &self.update {
                    UpdateUi::Idle | UpdateUi::Checking => {
                        ui.text("正在查询更新源…");
                    }
                    UpdateUi::UpToDate(remote) => {
                        ui.text(format!("已是最新版本（远端最新 {remote}）"));
                    }
                    UpdateUi::Failed(error) => {
                        ui.text("更新没走通").text_color(theme.danger);
                        ui.text(error.clone())
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    }
                    UpdateUi::Downloading(progress) => {
                        ui.text("正在下载安装包…");
                        ui.text(progress.clone())
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    }
                    UpdateUi::Ready { path, version, error } => {
                        ui.text(format!("{version} 安装包已就绪"));
                        ui.text(path.display().to_string())
                            .text_sm()
                            .text_color(theme.muted_foreground);
                        ui.text("点「退出并安装」后本程序会保存配置并退出，由安装向导覆盖安装。")
                            .text_sm()
                            .text_color(theme.muted_foreground);
                        if let Some(error) = error {
                            ui.text(error.clone()).text_sm().text_color(theme.danger);
                        }
                    }
                    UpdateUi::Available(release) => {
                        let date = if release.published.is_empty() {
                            "发布日期未知".to_string()
                        } else {
                            release.published.clone()
                        };
                        ui.text(format!("发现新版本 {}（{date}）", release.version));
                        // 说明当纯文本展示：每行截断到 60 字，避免长行把弹窗撑坏
                        let notes: String = release
                            .notes
                            .lines()
                            .take(8)
                            .map(|line| {
                                let line = line.trim();
                                if line.chars().count() > 60 {
                                    let short: String = line.chars().take(60).collect();
                                    format!("{short}…")
                                } else {
                                    line.to_string()
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !notes.trim().is_empty() {
                            ui.text(notes).text_sm().text_color(theme.muted_foreground);
                        }
                        if release.asset_for(self.install_mode).is_none() {
                            let text = match self.install_mode {
                                install::Mode::Installed => {
                                    "这一版没有提供单文件安装包，请在网页上下载。"
                                }
                                install::Mode::Portable => {
                                    "这一版没有提供绿色 zip，请在网页上下载。"
                                }
                            };
                            ui.text(text).text_sm().text_color(theme.warning);
                        } else if matches!(self.install_mode, install::Mode::Portable) {
                            let note = if install::config_beside_exe().is_some() {
                                "替换时会关闭并重启 TaskDeck；exe 同目录的配置会被保留。"
                            } else {
                                "替换时会关闭并重启 TaskDeck；%APPDATA% 里的配置不受影响。"
                            };
                            ui.text(note).text_sm().text_color(theme.muted_foreground);
                        }
                        if let Some(notice) = &busy_notice {
                            ui.text(notice).text_sm().text_color(theme.warning);
                        }
                    }
                }

                // 行宽跟着内容列走，按钮左对齐，别再写死超过弹窗内宽的宽度
                ui.row().w_fill().gap(8).children(|ui| {
                    match &self.update {
                        UpdateUi::Available(release) => {
                            if ui.button("稍后").clicked() {
                                close = true;
                            }
                            if !release.page.is_empty() && ui.button("打开下载页").clicked() {
                                open_page = Some(release.page.clone());
                            }
                            if let Some(asset) = release.asset_for(self.install_mode) {
                                let label = match self.install_mode {
                                    install::Mode::Installed => "下载并安装",
                                    install::Mode::Portable => "下载并自动替换",
                                };
                                if ui.button(label).primary().disabled(busy).clicked() {
                                    download = Some(asset);
                                }
                            }
                        }
                        UpdateUi::Ready { path, version, .. } => {
                            if ui.button("关闭").clicked() {
                                close = true;
                            }
                            if ui.button("打开所在文件夹").clicked() {
                                reveal = Some(path.clone());
                            }
                            if ui.button("退出并安装").primary().clicked() {
                                install = Some((path.clone(), version.clone()));
                            }
                        }
                        UpdateUi::Failed(_) => {
                            if ui.button("关闭").clicked() {
                                close = true;
                            }
                            if ui.button("重试").primary().clicked() {
                                retry = true;
                            }
                        }
                        UpdateUi::Downloading(_) => {
                            if ui.button("关闭").clicked() {
                                close = true;
                            }
                        }
                        _ => {
                            if ui.button("关闭").primary().clicked() {
                                close = true;
                            }
                        }
                    };
                });
            });
        });

        if close {
            ui.close_dialog("update");
        }
        if retry {
            self.begin_check();
        }
        if let Some(url) = open_page {
            if let Err(error) = update::open_page(&url) {
                self.status_line = error;
            }
        }
        if let Some(asset) = download {
            self.begin_download(asset);
        }
        if let Some(path) = reveal {
            if let Err(error) = update::reveal(&path) {
                self.status_line = error;
            }
        }
        if let Some((path, version)) = install {
            // 走 runas 弹 UAC：同意后向导进程已起来，本进程随即保存配置并退出，
            // 让安装程序能覆盖 exe；取消授权则留在就绪态，原因就地显示，可以再点一次。
            match update::run_installer(&path) {
                Ok(()) => {
                    self.status_line = "安装程序已启动，TaskDeck 即将退出".to_string();
                    self.quitting = true;
                }
                Err(error) => {
                    self.status_line = error.clone();
                    self.update = UpdateUi::Ready {
                        path,
                        version,
                        error: Some(error),
                    };
                }
            }
        }
    }

    /// 设置弹窗：界面在 `settings.rs`，这里只负责取快照、执行动作。
    fn settings_dialog(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("settings") {
            return;
        }
        // 运行中的任务数每帧同步一次：并行上限那句提示要跟着任务走
        self.settings.snapshot.running = self.jobs.len();
        let actions = settings::view(ui, &mut self.settings);
        self.apply_settings(ui, actions);
    }

    /// 设置页只读快照：磁盘与注册表查询都发生在这唯一一次 capture 里，
    /// 弹窗打开期间不再逐帧 `probe_dotnet`。
    fn settings_snapshot(&self) -> settings::Snapshot {
        settings::Snapshot::capture(
            self.dotnet_path.as_deref(),
            self.dark,
            self.parallel_limit,
            self.query_devices,
            self.run_in_terminal,
            self.jobs.len(),
        )
    }

    /// 手动指定 / 改回自动：写配置 → 重算所有工程的环境 → 刷新设置页快照。
    fn set_dotnet(&mut self, path: Option<PathBuf>) {
        let text = match &path {
            Some(path) => format!("dotnet 已设为 {}", path.display()),
            None => "dotnet 改回按 PATH 查找".to_string(),
        };
        self.dotnet_path = path;
        self.persist();
        self.refresh_all_env();
        self.settings
            .snapshot
            .refresh_dotnet(self.dotnet_path.as_deref());
        self.settings.notify(settings::Level::Info, text);
    }

    /// 装 / 更新 / 移除资源管理器右键菜单：全写在 HKCU，不需要管理员。
    fn apply_shell_menu(&mut self, install: bool) {
        let result = if install {
            shell_menu::install()
        } else {
            shell_menu::uninstall()
        };
        match result {
            Ok(()) => {
                self.settings.snapshot.refresh_menu();
                if !install {
                    self.settings.notify(settings::Level::Ok, "已移除右键菜单");
                } else if self.settings.snapshot.menu_state.installed() {
                    self.settings.notify(
                        settings::Level::Ok,
                        "右键菜单已注册：右键文件、文件夹或文件夹空白处即可",
                    );
                } else {
                    self.settings.notify(
                        settings::Level::Warn,
                        "注册表写完了，但没读回菜单项，可能被安全软件拦了",
                    );
                }
            }
            Err(error) => {
                let text = if install {
                    format!("注册右键菜单失败：{error}")
                } else {
                    format!("移除右键菜单失败：{error}")
                };
                self.settings.notify(settings::Level::Err, text);
            }
        }
    }

    /// 设置页的动作在这里落地：写配置、刷环境、动注册表。
    fn apply_settings(&mut self, ui: &mut Ui<'_>, actions: Vec<settings::Action>) {
        use settings::{Action, Level};
        for action in actions {
            match action {
                Action::Rescan => {
                    self.settings.rescan(self.settings_snapshot());
                    let count = self.settings.snapshot.candidates.len();
                    self.settings
                        .notify(Level::Info, format!("已扫描到 {count} 个 dotnet"));
                }
                Action::PickDotnet => {
                    ui.show_file_dialog(
                        "dotnet",
                        FileDialog::open_file()
                            .filter("dotnet", &["exe"])
                            .title("选择 dotnet.exe"),
                    );
                }
                Action::UseDotnet(path) => self.set_dotnet(Some(path)),
                Action::ClearDotnet => self.set_dotnet(None),
                Action::SetParallel(n) => {
                    self.parallel_limit = clamp_parallel(n);
                    self.persist();
                    // 上限调高时，排队的任务立刻有机会上车
                    self.dispatch();
                    self.settings.snapshot.parallel = self.parallel_limit;
                    self.settings.snapshot.running = self.jobs.len();
                    self.settings.notify(
                        Level::Info,
                        format!("同时运行上限改为 {}", self.parallel_limit),
                    );
                }
                Action::SetTheme(value) => {
                    self.dark = value;
                    self.persist();
                    self.settings.snapshot.theme = value;
                    let label = match value {
                        Some(true) => "深色",
                        Some(false) => "浅色",
                        None => "跟随系统",
                    };
                    self.settings
                        .notify(Level::Info, format!("主题改为 {label}"));
                }
                Action::SetQueryDevices(value) => {
                    self.query_devices = value;
                    // 关掉时清掉「已自动查过」，下次打开开关还能再查一轮
                    self.auto_queried = None;
                    self.persist();
                    self.settings.snapshot.query_devices = value;
                    let text = if value {
                        "选中 Flutter 工程时自动查询设备"
                    } else {
                        "不再自动查询设备，「刷新设备」仍可手动查"
                    };
                    self.settings.notify(Level::Info, text);
                }
                Action::SetRunInTerminal(value) => {
                    self.run_in_terminal = value;
                    self.persist();
                    self.settings.snapshot.run_in_terminal = value;
                    let text = if value {
                        "「运行」会开独立终端窗口，输出同时抄到面板"
                    } else {
                        "「运行」改回面板里直接跑（不能按 r 热重载）"
                    };
                    self.settings.notify(Level::Info, text);
                }
                Action::InstallMenu => self.apply_shell_menu(true),
                Action::RemoveMenu => self.apply_shell_menu(false),
                Action::CopyRegistryPath => {
                    let paths = shell_menu::current()
                        .scopes()
                        .into_iter()
                        .map(|(path, _)| path)
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.copy_text(paths);
                    self.settings.notify(Level::Ok, "三处注册表路径已复制");
                }
                Action::OpenConfigDir => match reveal_dir(&store::dir()) {
                    Ok(path) => self
                        .settings
                        .notify(Level::Ok, format!("已打开 {}", path.display())),
                    Err(error) => self.settings.notify(Level::Err, error),
                },
                Action::CheckUpdate => {
                    // 两个弹窗不叠着开：先关设置，下一帧由 `dialogs` 打开更新窗口
                    ui.close_dialog("settings");
                    self.update_open = true;
                    self.begin_check();
                }
                Action::ResetDefaults => {
                    // 「恢复默认」按当前分类展开成具体动作，再走一遍同一套落地逻辑
                    let nested = settings::reset_actions(self.settings.tab());
                    if !nested.is_empty() {
                        self.settings.notify(Level::Info, "已恢复默认");
                        self.apply_settings(ui, nested);
                    }
                }
                Action::Close => {
                    // 关窗后把最后一条结果留在主窗口状态栏，别让刚才发生了什么彻底消失
                    if let Some(text) = self.settings.take_summary() {
                        self.status_line = text;
                    }
                    ui.close_dialog("settings");
                }
            }
        }

        // 文件选择器的回执：点过「选择…」之后才会来，每帧查一次是安全的
        if let Some(FileDialogOutcome::Chosen(paths)) = ui.file_dialog_outcome("dotnet") {
            if let Some(path) = paths.first() {
                if path.is_file() {
                    self.set_dotnet(Some(path.clone()));
                } else {
                    self.settings
                        .notify(Level::Err, format!("不是有效文件：{}", path.display()));
                }
            }
        }
    }

    /// 修改显示名：只改列表里显示的 name，目录名不动，配置里存下来。
    fn rename_dialog(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("rename") {
            self.rename_index = None;
            return;
        }
        let mut confirm = false;
        let mut cancel = false;
        let submitted = ui
            .dialog("rename")
            .title("修改显示名")
            .children(|ui| {
                ui.column().w(460.0).gap(10).children(|ui| {
                    ui.text("显示名（留空则取目录名）").text_sm();
                    let submitted = ui
                        .text_input(&mut self.rename_name)
                        .placeholder("例如 我的 App")
                        .submitted();
                    ui.row().w_fill().gap(8).justify_end().children(|ui| {
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                        if ui.button("保存").primary().clicked() {
                            confirm = true;
                        }
                    });
                    submitted
                })
            })
            .unwrap_or(false);

        if confirm || submitted {
            let typed = self.rename_name.trim().to_string();
            if let Some(index) = self.rename_index {
                if let Some(project) = self.projects.get(index) {
                    let fallback = name_of_path(&project.path);
                    let display = if typed.is_empty() { fallback } else { typed };
                    self.status_line = format!("显示名改为 {display}");
                    if let Some(project) = self.projects.get_mut(index) {
                        project.display_name = display;
                    }
                    self.persist();
                }
            }
            ui.close_dialog("rename");
            self.rename_index = None;
        } else if cancel {
            ui.close_dialog("rename");
            self.rename_index = None;
        }
    }

    fn dialogs(&mut self, ui: &mut Ui<'_>) {
        if self.add_open {
            self.add_open = false;
            ui.open_dialog("add");
        }
        if self.update_open {
            self.update_open = false;
            ui.open_dialog("update");
        }
        if self.settings_open {
            self.settings_open = false;
            // 打开时取一次快照：dotnet、工具链、注册表状态都在这一次查完
            let snapshot = self.settings_snapshot();
            self.settings.open(snapshot);
            ui.open_dialog("settings");
        }
        if self.rename_open {
            self.rename_open = false;
            ui.open_dialog("rename");
        }
        if self.custom_open {
            self.custom_open = false;
            ui.open_dialog("custom");
        }
        if self.history_open {
            self.history_open = false;
            ui.open_dialog("history");
        }

        self.update_dialog(ui);
        self.settings_dialog(ui);
        self.rename_dialog(ui);
        self.custom_dialog(ui);
        self.history_dialog(ui);

        if ui.is_dialog_open("add") {
            let mut confirm = false;
            let mut cancel = false;
            let _ = ui.dialog("add").title("添加工程").children(|ui| {
                ui.column().w(460.0).gap(10).children(|ui| {
                    ui.text("工程目录").text_sm();
                    ui.row().w_fill().gap(6).children(|ui| {
                        ui.text_input(&mut self.add_path)
                            .placeholder("D:\\path\\to\\project");
                        if ui.button("浏览…").small().clicked() {
                            self.open_picker();
                        }
                    });
                    ui.text("显示名（留空则取目录名）").text_sm();
                    ui.text_input(&mut self.add_name)
                        .placeholder("例如 我的 App");
                    ui.row().w_fill().gap(8).justify_end().children(|ui| {
                        if ui.button("取消").clicked() {
                            cancel = true;
                        }
                        if ui.button("添加").primary().clicked() {
                            confirm = true;
                        }
                    });
                });
            });

            if confirm {
                let path = PathBuf::from(self.add_path.trim());
                let name = self.add_name.trim().to_string();
                self.add_path.clear();
                self.add_name.clear();
                ui.close_dialog("add");
                self.close_picker(ui);
                self.add_project(path, name);
            } else if cancel {
                ui.close_dialog("add");
                self.close_picker(ui);
            }
        }

        // 目录选择器压在「添加工程」上面，自己一层 dialog
        if self.picker_open {
            self.picker_open = false;
            ui.open_dialog("picker");
        }
        self.picker_dialog(ui);
    }

    /// 打开自绘目录选择器：起点优先用输入框里已填的目录，其次最近用过的。
    fn open_picker(&mut self) {
        self.picker = Some(Picker::new(self.picker_start_dir()));
        self.picker_open = true;
    }

    fn close_picker(&mut self, ui: &mut Ui<'_>) {
        self.picker = None;
        self.picker_open = false;
        if ui.is_dialog_open("picker") {
            ui.close_dialog("picker");
        }
    }

    fn picker_start_dir(&self) -> PathBuf {
        let typed = self.add_path.trim();
        if !typed.is_empty() {
            if let Some(dir) = nearest_existing_dir(Path::new(typed)) {
                return dir;
            }
        }
        if let Some(dir) = self.recent_dirs.iter().find(|dir| dir.is_dir()) {
            return dir.clone();
        }
        if let Some(parent) = self
            .projects
            .iter()
            .filter(|project| !project.implicit)
            .find_map(|project| project.path.parent())
            .filter(|parent| parent.is_dir())
        {
            return parent.to_path_buf();
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("C:\\"))
    }

    /// 常用工作区：最近选用过的目录在前，其次现有工程所在的父目录，最多 6 个。
    fn workspaces(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        let mut push = |dir: &Path| {
            if out.len() < 6 && dir.is_dir() && !out.iter().any(|kept| kept == dir) {
                out.push(dir.to_path_buf());
            }
        };
        for dir in &self.recent_dirs {
            push(dir);
        }
        for project in self.projects.iter().filter(|project| !project.implicit) {
            if let Some(parent) = project.path.parent() {
                push(parent);
            }
        }
        out
    }

    fn remember_dir(&mut self, dir: &Path) {
        self.recent_dirs.retain(|kept| kept != dir);
        self.recent_dirs.insert(0, dir.to_path_buf());
        self.recent_dirs.truncate(8);
        self.persist();
    }

    /// 目录选择器：顶部搜索 + 常用工作区，下面是当前目录的子目录。
    fn picker_dialog(&mut self, ui: &mut Ui<'_>) {
        if !ui.is_dialog_open("picker") {
            self.picker = None;
            return;
        }
        let Some(mut picker) = self.picker.take() else {
            ui.close_dialog("picker");
            return;
        };

        let theme = ui.theme();
        let icon = self.icons.folder(true).cloned();
        let roots = self.workspaces();
        let mut open: Option<PathBuf> = None;
        let mut select: Option<PathBuf> = None;
        let mut confirm = false;
        let mut cancel = false;
        let mut pin: Option<PathBuf> = None;
        let mut unpin: Option<PathBuf> = None;

        let _ = ui.dialog("picker").title("选择工程目录").children(|ui| {
            // 弹窗内容宽度固定 512（cpui 的 DIALOG_WIDTH）减内边距，所以这里按 460 排
            ui.column().w(460.0).gap(8).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let submit = ui
                        .text_input(picker.query_mut())
                        .placeholder("搜目录名，可带上级目录")
                        .icon(IconName::Search)
                        .clearable()
                        .w(340.0)
                        .submitted();
                    if !picker.at_computer() && ui.button("上一级").small().clicked() {
                        open = picker.up();
                    }
                    if submit {
                        let entries = picker.rows(&roots).to_vec();
                        if entries.len() == 1 {
                            open = entries.first().cloned();
                        }
                    }
                });

                ui.row().w_fill().gap(6).items_start().children(|ui| {
                    ui.text("常用工作区")
                        .text_sm()
                        .text_color(theme.muted_foreground);
                    ui.flow().w_fill().gap(6).children(|ui| {
                        for root in &roots {
                            let response = ui.button(picker::label_of(root)).small().response();
                            if response.secondary_clicked() {
                                unpin = Some(root.clone());
                            } else if response.clicked() {
                                open = Some(root.clone());
                            }
                        }
                        if !picker.at_computer() && ui.button("固定当前").small().clicked() {
                            pin = Some(picker.dir().to_path_buf());
                        }
                        ui.text("右键可移除")
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    });
                });

                ui.breadcrumb().children(|path| {
                    // 停在「此电脑」时面包屑只有根这一级
                    let crumb_dir = if picker.at_computer() {
                        PathBuf::new()
                    } else {
                        picker.dir().to_path_buf()
                    };
                    let parts = picker::crumbs(&crumb_dir);
                    let last = parts.len().saturating_sub(1);
                    for (index, (label, target)) in parts.iter().enumerate() {
                        if index == last {
                            path.current(label.clone());
                        } else if path.item(label.clone()).clicked() {
                            open = Some(target.clone());
                        }
                    }
                });

                let searching = picker.searching();
                let at_computer = picker.at_computer();
                let entries = picker.rows(&roots).to_vec();
                let selected = picker.selected().map(|path| path.to_path_buf());
                if entries.is_empty() {
                    if at_computer {
                        ui.empty("没有找到盘符")
                            .description("直接在上面的搜索框里填路径也可以");
                    } else if searching {
                        ui.empty("没有匹配的目录")
                            .description("换个关键词，或点上面的常用工作区");
                    } else {
                        ui.empty("这个目录下没有子目录")
                            .description("可以就选它，或点「上一级」");
                    }
                } else {
                    let count = entries.len();
                    ui.list(count)
                        .row_height(28.0)
                        .h(280.0)
                        .bordered()
                        .rounded_md()
                        .show(|ui, row| {
                            let path = &entries[row];
                            let name = picker::label_of(path);
                            let hint = if searching {
                                path.parent().map(|parent| parent.display().to_string())
                            } else {
                                None
                            };
                            let chosen = selected.as_deref() == Some(path.as_path());
                            let background = if chosen {
                                theme.background.mix(theme.accent, 0.16)
                            } else {
                                theme.background
                            };
                            let (_, response) = ui
                                .container(
                                    Style::row()
                                        .w_fill()
                                        .h(26.0)
                                        .px(8)
                                        .gap(6)
                                        .items_center()
                                        .rounded(4)
                                        .bg(background),
                                )
                                .hover(|style| style.bg(theme.muted))
                                .children_with_response(|ui| {
                                    match &icon {
                                        Some(bitmap) => {
                                            ui.image(bitmap).size(16.0, 16.0).alt("目录");
                                        }
                                        None => {
                                            ui.text("目录")
                                                .text_sm()
                                                .text_color(theme.muted_foreground);
                                        }
                                    }
                                    ui.text(name).text_sm().text_color(theme.foreground);
                                    if let Some(hint) = hint {
                                        ui.spacer();
                                        ui.text(hint).text_sm().text_color(theme.muted_foreground);
                                    }
                                });
                            if response.double_clicked() {
                                open = Some(path.clone());
                            } else if response.clicked() {
                                select = Some(path.clone());
                            }
                        });
                }

                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    if at_computer {
                        ui.text("双击一个盘符进去，或点上面的常用工作区")
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    } else if searching {
                        ui.text(format!("{} 个结果", entries.len()))
                            .text_sm()
                            .text_color(theme.muted_foreground);
                    }
                    ui.spacer();
                    if ui.button("取消").clicked() {
                        cancel = true;
                    }
                    if !at_computer && ui.button("选择此目录").primary().clicked() {
                        confirm = true;
                    }
                });
            });
        });

        if let Some(path) = select {
            picker.select(&path);
        }
        if let Some(dir) = open {
            picker.go(dir);
        }

        let picked = picker.dir().to_path_buf();
        self.picker = Some(picker);

        // 固定 / 取消固定常用工作区，下一帧就能看到新的胶囊
        if let Some(dir) = pin {
            self.remember_dir(&dir);
        }
        if let Some(dir) = unpin {
            self.recent_dirs.retain(|kept| kept != &dir);
            self.persist();
        }

        if confirm {
            self.add_path = picked.display().to_string();
            if self.add_name.trim().is_empty() {
                self.add_name = picked
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
            }
            self.remember_dir(&picked);
            self.close_picker(ui);
            self.status_line = format!("已选择 {}", picked.display());
        } else if cancel {
            self.close_picker(ui);
        }
    }

    fn shortcuts(&mut self, ui: &mut Ui<'_>) {
        if let Some(shortcut) = Shortcut::parse("ctrl-o") {
            if ui.shortcut_pressed(shortcut) && !ui.is_dialog_open("add") {
                self.add_open = true;
            }
        }
        if let Some(shortcut) = Shortcut::parse("f5") {
            if ui.shortcut_pressed(shortcut) {
                if let Some(index) = self.selected {
                    self.refresh(index);
                }
            }
        }
        if let Some(shortcut) = Shortcut::parse("ctrl-l") {
            if ui.shortcut_pressed(shortcut) {
                self.clear_logs();
            }
        }
    }
}

impl App for TaskDeck {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        // 右键菜单转来的目录不靠定时轮询：把唤醒器交给单实例线程，来路径就跑一帧
        if !self.waker_attached {
            instance::set_waker(ui.waker());
            self.waker_attached = true;
        }
        ui.set_appearance(match self.dark {
            Some(true) => Appearance::Dark,
            Some(false) => Appearance::Light,
            None => Appearance::System,
        });

        self.poll();
        self.shortcuts(ui);
        self.poll_update();

        let mut left = self.left_width;
        let mut console = self.console_height;

        ui.column().w_fill().h_fill().children(|ui| {
            self.top_bar(ui);
            ui.separator();
            ui.resizable(&mut left)
                .min(180.0)
                .max(360.0)
                .first(|ui| self.left_panel(ui))
                .second(|ui| {
                    ui.resizable(&mut console)
                        .vertical()
                        .size_second()
                        .min(120.0)
                        .max(620.0)
                        .first(|ui| self.middle_panel(ui))
                        .second(|ui| self.console_panel(ui));
                });
        });

        self.left_width = left;
        self.console_height = console;

        self.dialogs(ui);

        // 便携版已把手交给替换脚本，或安装版安装程序已启动：先把配置落盘，
        // 再让窗口退出，好让脚本 / 安装程序接手覆盖文件。
        if self.quitting {
            self.persist();
            ui.quit();
        }

        if !self.jobs.is_empty() || !self.queue.is_empty() {
            ui.request_repaint_after(Duration::from_millis(120));
        }
        if self.update_rx.is_some() {
            ui.request_repaint_after(update::POLL_INTERVAL);
        }
        // 设备查询在后台跑：隔一小会儿看一次有没有结果
        if self.device_probe.is_some() {
            ui.request_repaint_after(Duration::from_millis(200));
        }
    }
}

/// 控制台窗口抄写用的工作目录：批处理脚本和日志都放这儿，启动时整目录清一次。
fn unix_time_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn run_work_dir() -> PathBuf {
    std::env::temp_dir().join("TaskDeck").join("runs")
}

/// 从 `path` 往上找第一个真实存在的目录。
fn nearest_existing_dir(path: &Path) -> Option<PathBuf> {
    let mut target = path;
    loop {
        if target.is_dir() {
            return Some(target.to_path_buf());
        }
        target = target.parent()?;
    }
}

/// 用资源管理器打开目录；目录不存在时向上退到最近的已存在目录，返回实际打开的那一层。
fn reveal_dir(path: &Path) -> Result<PathBuf, String> {
    let Some(dir) = nearest_existing_dir(path) else {
        return Err(format!("目录不存在：{}", path.display()));
    };
    let mut command = Command::new("explorer");
    command.arg(&dir);
    install::no_window(&mut command);
    command
        .spawn()
        .map_err(|error| format!("无法打开文件夹：{error}"))?;
    Ok(dir)
}

/// 一次识别出来的整棵树：父行 + 容器带出的子工程。
struct Built {
    parent: Project,
    children: Vec<Project>,
}

fn build_tree(path: PathBuf, name: String, module: Option<String>, pin: Option<PathBuf>) -> Built {
    let detect = detector::detect_pinned(&path, pin.as_deref());
    let display_name = if name.trim().is_empty() {
        path.file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "未命名".to_string())
    } else {
        name
    };
    let module = match module {
        Some(module) if detect.modules.iter().any(|m| m.name == module) => Some(module),
        _ => detect.modules.first().map(|m| m.name.clone()),
    };
    let parent_id = path.display().to_string().to_lowercase();
    let child_count = detect.children.len();
    let platforms = detect.platforms;
    // 默认目标跟着平台走：有 windows/ 就是 -d windows，其次 chrome；
    // 只有 android/ 时留空，等用户从设备列表里挑。
    let run_target = if detect.kind == ProjectKind::Flutter {
        model::default_run_target(platforms)
    } else {
        None
    };
    let parent = Project {
        id: parent_id.clone(),
        path,
        build_root: detect.root,
        display_name,
        kind: detect.kind,
        modules: detect.modules,
        module,
        entry: detect.entry,
        note: detect.note,
        parent: None,
        implicit: false,
        child_count,
        platforms,
        run_target,
        runnable: detect.runnable,
        // 安装设备由配置回填（见 `TaskDeck::new` / `replace_tree`），识别本身不管它
        install_device: None,
    };
    let children = detect
        .children
        .into_iter()
        .map(|child| {
            let run_target = if child.kind == ProjectKind::Flutter {
                model::default_run_target(child.platforms)
            } else {
                None
            };
            Project {
                id: child.root.display().to_string().to_lowercase(),
                path: child.root.clone(),
                build_root: child.root.clone(),
                display_name: name_of_path(&child.root),
                kind: child.kind,
                module: child.modules.first().map(|m| m.name.clone()),
                modules: child.modules,
                entry: child.entry,
                note: child.note,
                parent: Some(parent_id.clone()),
                implicit: true,
                child_count: 0,
                platforms: child.platforms,
                run_target,
                runnable: child.runnable,
                install_device: None,
            }
        })
        .collect();
    Built { parent, children }
}

fn name_of_path(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string())
}

/// 控制台 tab 和并行前缀用的短名：超过 8 个字就截断，免得挤掉整行。
fn short_name(name: &str) -> String {
    let short: String = name.chars().take(8).collect();
    if short.chars().count() < name.chars().count() {
        format!("{short}…")
    } else {
        short
    }
}

/// 一行日志在屏幕上长什么样。
///
/// 只有「全部」里混着多个工程的输出时才加 `[短名] ` 前缀：只看一个工程时，
/// 每行都顶着同一个名字纯属浪费横向空间。
fn log_line_text(line: &LogLine, labels: &HashMap<String, String>, spanning: bool) -> String {
    match &line.project {
        Some(project) if spanning => match labels.get(project) {
            Some(label) => format!("[{label}] {}", line.text),
            None => line.text.clone(),
        },
        _ => line.text.clone(),
    }
}

/// 屏幕上的日志行原样拼成一段纯文本：行间一个换行，末尾不补。
/// 「复制全部」按钮与单测共用这一份，保证复制出去的和屏幕上是同一个样子。
fn join_log_rows(rows: &[(Tone, String)]) -> String {
    rows.iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 有任务在跑或排队时，更新弹窗里说明为什么下载按钮暂不可用。
fn update_busy_notice(running: usize, queued: usize) -> Option<String> {
    if running == 0 && queued == 0 {
        return None;
    }
    let mut parts = Vec::new();
    if running > 0 {
        parts.push(format!("运行 {running}"));
    }
    if queued > 0 {
        parts.push(format!("排队 {queued}"));
    }
    Some(format!(
        "有任务正在执行（{}），等任务结束或中止后才能更新。",
        parts.join(" · ")
    ))
}

/// 把一个任务的管道收干：行进 `lines`，返回退出码（还没退出就是 `None`）。
///
/// 读到 `Exit` 不能立刻 break：Exit 是 `child.wait()` 那个线程发的，可能先于最后几行到达，
/// 现在 break 就会把尾巴吃掉。所以见到 Exit 后继续收到管道空为止，再报退出码。
fn drain_job(job: &Job, lines: &mut Vec<(u64, String)>) -> Option<Option<i32>> {
    let mut exit = None;
    loop {
        match job.rx.try_recv() {
            Ok(RunEvent::Line(text)) => lines.push((job.id, text)),
            Ok(RunEvent::Exit(code)) => exit = Some(code),
            Err(_) => break,
        }
    }
    exit
}

fn classify(line: &str) -> Tone {
    let lower = line.to_lowercase();
    if lower.contains("error")
        || lower.contains("failed")
        || lower.contains("exception")
        || lower.starts_with("e: ")
    {
        Tone::Err
    } else if lower.contains("warning") || lower.starts_with("w: ") {
        Tone::Warn
    } else {
        Tone::Normal
    }
}

/// 未使用但保留：判断路径是否仍是工程目录。
#[allow(dead_code)]
fn is_project(path: &Path) -> bool {
    detector::detect(path).kind.is_known()
}

#[allow(dead_code)]
fn unused_align() -> Align {
    Align::Start
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FlutterPlatforms;

    #[test]
    fn row_menu_puts_remove_last_and_in_red() {
        let entries = row_menu(false, false, false, true);
        let actions: Vec<_> = entries.iter().filter_map(|entry| entry.action).collect();
        assert_eq!(
            actions,
            vec![
                RowAction::OpenDir,
                RowAction::OpenInWinc,
                RowAction::CopyPath,
                RowAction::Rename,
                RowAction::Redetect,
                RowAction::Remove,
            ]
        );
        // 普通工程行没有折叠项；移除是最后一项、红字、可点
        let last = entries.last().expect("至少一项");
        assert_eq!(last.label, "移除工程");
        assert!(last.danger);
        assert!(!last.disabled);
        // 移除前面有一条分隔线
        assert_eq!(entries[entries.len() - 2].action, None);
    }

    #[test]
    fn winc_item_follows_open_dir_and_goes_gray_without_winc() {
        let entries = row_menu(false, false, false, true);
        let index = entries
            .iter()
            .position(|entry| entry.action == Some(RowAction::OpenInWinc))
            .expect("有 Winc 项");
        assert_eq!(entries[index].label, "在 Winc 中打开");
        assert!(!entries[index].disabled);
        // 紧跟在「打开目录」后面，两个「打开」挨着好找
        assert_eq!(entries[index - 1].action, Some(RowAction::OpenDir));
        // 装了才亮：没装就置灰，别让人点进去才看到报错
        let without = row_menu(false, false, false, false);
        let item = without
            .iter()
            .find(|entry| entry.action == Some(RowAction::OpenInWinc))
            .expect("有 Winc 项");
        assert!(item.disabled);
    }

    #[test]
    fn row_menu_disables_rename_and_remove_for_implicit_children() {
        let entries = row_menu(false, true, false, true);
        let rename = entries
            .iter()
            .find(|entry| entry.action == Some(RowAction::Rename))
            .expect("有改名项");
        assert!(rename.disabled);
        let remove = entries.last().expect("至少一项");
        assert_eq!(remove.label, "移除（随父目录一起）");
        assert!(remove.disabled);
    }

    #[test]
    fn only_container_rows_get_a_toggle_item() {
        assert!(row_menu(false, false, false, true)
            .iter()
            .all(|entry| entry.action != Some(RowAction::Toggle)));
        let collapsed = row_menu(true, false, true, true);
        let toggle = collapsed
            .iter()
            .find(|entry| entry.action == Some(RowAction::Toggle))
            .expect("容器行有折叠项");
        assert_eq!(toggle.label, "展开分组");
        let expanded = row_menu(true, false, false, true);
        let toggle = expanded
            .iter()
            .find(|entry| entry.action == Some(RowAction::Toggle))
            .expect("容器行有折叠项");
        assert_eq!(toggle.label, "折叠分组");
    }

    #[test]
    fn nearest_existing_dir_walks_up_to_an_existing_folder() {
        let base = std::env::temp_dir().join("td-artifacts-walk");
        std::fs::create_dir_all(&base).expect("创建临时目录");
        let deep = base.join("build").join("outputs").join("apk").join("debug");
        assert_eq!(nearest_existing_dir(&deep), Some(base.clone()));
        assert_eq!(nearest_existing_dir(&base), Some(base.clone()));
        std::fs::remove_dir_all(&base).ok();
    }

    fn demo_project(
        id: &str,
        kind: ProjectKind,
        parent: Option<&str>,
        child_count: usize,
    ) -> Project {
        Project {
            id: id.to_string(),
            path: PathBuf::from(id),
            build_root: PathBuf::from(id),
            display_name: id.rsplit('\\').next().unwrap_or(id).to_string(),
            kind,
            modules: Vec::new(),
            module: None,
            entry: None,
            note: String::new(),
            parent: parent.map(|p| p.to_string()),
            implicit: parent.is_some(),
            child_count,
            platforms: FlutterPlatforms::default(),
            run_target: None,
            runnable: false,
            install_device: None,
        }
    }

    /// 下拉项：先「自动」，再 adb 查到的设备（带状态），最后是记住但没插上的那台。
    #[test]
    fn install_device_options_list_auto_then_devices_then_the_missing_one() {
        let mut deck = demo_deck();
        deck.install_devices = vec![
            crate::model::AdbDevice {
                serial: "emulator-5554".to_string(),
                model: "Pixel 6".to_string(),
                state: "device".to_string(),
            },
            crate::model::AdbDevice {
                serial: "R58M12ABCDE".to_string(),
                model: String::new(),
                state: "unauthorized".to_string(),
            },
        ];
        let mut project = demo_project("d:\\demo", ProjectKind::Android, None, 0);
        project.install_device = Some("R58M12ABCDE".to_string());
        let options = deck.install_device_options(&project);
        let ids: Vec<&str> = options.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, vec!["", "emulator-5554", "R58M12ABCDE"]);
        assert!(options[0].1.contains("自动"));
        assert!(options[1].1.contains("已连接"));
        assert!(options[2].1.contains("未授权"));

        // 记住的设备这次没查到：补一项「未连接」，下拉不会显示成别的值
        project.install_device = Some("192.168.1.5:5555".to_string());
        let options = deck.install_device_options(&project);
        let last = options.last().expect("至少有一项");
        assert_eq!(last.0, "192.168.1.5:5555");
        assert!(last.1.contains("未连接"));
    }

    /// 一个容器（两个子工程）+ 一个普通工程，按插入顺序摆好。
    fn demo_deck() -> TaskDeck {
        let mut deck = TaskDeck::new(Saved::default(), Vec::new(), crate::instance::idle());
        deck.history_dir = std::env::temp_dir().join(format!(
            "taskdeck-app-history-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        deck.projects.push(demo_project(
            "d:\\repo\\bridge",
            ProjectKind::Unknown,
            None,
            2,
        ));
        deck.projects.push(demo_project(
            "d:\\repo\\bridge\\androidapp",
            ProjectKind::Android,
            Some("d:\\repo\\bridge"),
            0,
        ));
        deck.projects.push(demo_project(
            "d:\\repo\\bridge\\windowsreceiver",
            ProjectKind::DotNet,
            Some("d:\\repo\\bridge"),
            0,
        ));
        deck.projects.push(demo_project(
            "d:\\repo\\easyhome",
            ProjectKind::Android,
            None,
            0,
        ));
        deck
    }

    #[cfg(unix)]
    #[test]
    fn custom_command_runs_and_records_its_output_in_history() {
        let mut deck = demo_deck();
        let history_dir = std::env::temp_dir().join(format!(
            "taskdeck-custom-history-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&history_dir);
        let project_root = history_dir.join("project");
        std::fs::create_dir_all(&project_root).expect("建立临时工程目录");
        deck.history_dir = history_dir.clone();
        let project = project_root.display().to_string();
        deck.projects[3].id = project.clone();
        deck.projects[3].path = project_root.clone();
        deck.projects[3].build_root = project_root;
        deck.custom_commands.insert(
            project.clone(),
            vec![CustomCommand {
                id: 1,
                label: "测试输出".to_string(),
                program: "sh".to_string(),
                args: vec!["-c".to_string(), "printf 'custom-output\\n'".to_string()],
            }],
        );
        deck.selected = Some(3);
        deck.request_custom(1);

        let deadline = Instant::now() + Duration::from_secs(5);
        while !deck.jobs.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
            deck.poll();
        }

        assert!(deck.jobs.is_empty(), "自定义命令应正常结束");
        assert_eq!(deck.history.len(), 1);
        assert_eq!(deck.history[0].action, "测试输出");
        assert_eq!(deck.history[0].outcome, HistoryOutcome::Success);
        let lines = history::read_log_at(&history_dir, &deck.history[0]).expect("读取历史日志");
        assert!(lines.iter().any(|line| line == "custom-output"));
        let _ = std::fs::remove_dir_all(history_dir);
    }

    fn row_indices(rows: &[TreeRow]) -> Vec<usize> {
        rows.iter().map(|row| row.index).collect()
    }

    #[test]
    fn children_hang_under_the_container_row() {
        let deck = demo_deck();
        let rows = deck.tree_rows();
        assert_eq!(row_indices(&rows), vec![0, 1, 2, 3]);
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[1].depth, 1);
        assert_eq!(rows[1].toggle, None, "子行没有折叠箭头");
        assert_eq!(rows[0].toggle, Some(false), "默认展开");
    }

    #[test]
    fn collapsing_hides_only_the_children() {
        let mut deck = demo_deck();
        deck.toggle_collapsed("d:\\repo\\bridge");
        assert_eq!(row_indices(&deck.tree_rows()), vec![0, 3]);
        deck.toggle_collapsed("d:\\repo\\bridge");
        assert_eq!(row_indices(&deck.tree_rows()), vec![0, 1, 2, 3]);
    }

    #[test]
    fn searching_a_child_keeps_the_parent_and_expands_it() {
        let mut deck = demo_deck();
        deck.toggle_collapsed("d:\\repo\\bridge");
        deck.search = "windows".to_string();
        let rows = deck.tree_rows();
        // 父行作为上下文留下，命中的子项强制展开
        assert_eq!(row_indices(&rows), vec![0, 2]);
        assert_eq!(rows[1].depth, 1);
    }

    #[test]
    fn searching_nothing_matches_returns_no_rows() {
        let mut deck = demo_deck();
        deck.search = "nothing-here".to_string();
        assert!(deck.tree_rows().is_empty());
    }

    #[test]
    fn container_row_has_no_dot_and_no_env() {
        let deck = demo_deck();
        let container = &deck.projects[0];
        assert!(container.is_container());
        assert!(
            !deck.env.contains_key(&container.id),
            "容器不该有环境检测结果"
        );
    }

    // ---------- 任务（P1：Job 化之后的不变式） ----------

    fn job_on(project: &str, action: TaskAction, rx: Receiver<RunEvent>) -> Job {
        Job {
            id: 1,
            project: project.to_string(),
            project_name: project.to_string(),
            action,
            custom_id: None,
            action_label: action.label().to_string(),
            command: String::new(),
            device: action.needs_device(),
            pid: 0,
            started: Instant::now(),
            started_at: 0,
            history_id: 0,
            history_path: PathBuf::new(),
            history_failed: false,
            rx,
            stopping: None,
            restart_after_exit: false,
        }
    }

    #[test]
    fn a_single_job_still_gets_the_whole_log_budget() {
        let mut deck = demo_deck();
        let (_tx, rx) = std::sync::mpsc::channel();
        deck.jobs.push(job_on(
            "d:\\repo\\easyhome",
            TaskAction::CargoBuildDebug,
            rx,
        ));
        for i in 0..(LOG_LIMIT - 100) {
            deck.push_job_log("d:\\repo\\easyhome", Tone::Normal, format!("line {i}"));
        }

        // 只有一个任务时预算就是 LOG_LIMIT：和单任务时代保留的行数一致
        assert_eq!(deck.log_budget(), LOG_LIMIT);
        assert_eq!(deck.logs.len(), LOG_LIMIT - 100, "一行都不该丢");
    }

    #[test]
    fn two_jobs_split_the_log_budget_evenly() {
        let mut deck = demo_deck();
        let (_tx1, rx1) = std::sync::mpsc::channel();
        let (_tx2, rx2) = std::sync::mpsc::channel();
        deck.jobs
            .push(job_on("d:\\repo\\easyhome", TaskAction::GradleDebug, rx1));
        let mut second = job_on("d:\\repo\\bridge\\androidapp", TaskAction::GradleDebug, rx2);
        second.id = 2;
        deck.jobs.push(second);

        for i in 0..(LOG_LIMIT / 2 + 200) {
            deck.push_job_log("d:\\repo\\easyhome", Tone::Normal, format!("line {i}"));
        }
        deck.push_job_log(
            "d:\\repo\\bridge\\androidapp",
            Tone::Normal,
            "另一个任务的输出",
        );

        let mine: Vec<&LogLine> = deck
            .logs
            .iter()
            .filter(|line| line.project.as_deref() == Some("d:\\repo\\easyhome"))
            .collect();
        assert_eq!(mine.len(), LOG_LIMIT / 2, "两个任务各分一半");
        assert!(
            mine[0].text.starts_with("line 200"),
            "超预算时丢最旧的：{}",
            mine[0].text
        );
        assert!(
            deck.logs
                .iter()
                .any(|line| line.project.as_deref() == Some("d:\\repo\\bridge\\androidapp")),
            "吵闹的任务不能把另一个的输出挤没"
        );
    }

    /// 同一个工程跑多轮：日志落在同一个 tab、共用一份预算，不会越攒越多。
    #[test]
    fn repeated_runs_of_one_project_share_a_single_tab() {
        let mut deck = demo_deck();
        let first = "d:\\repo\\easyhome";
        let second = "d:\\repo\\bridge\\androidapp";
        deck.push_job_log(first, Tone::Normal, "第一轮");
        deck.push_job_log(second, Tone::Normal, "bridge 的输出");
        deck.push_job_log(first, Tone::Normal, "第二轮");

        let tabs: Vec<String> = deck.console_tabs().into_iter().map(|(id, _)| id).collect();
        assert_eq!(
            tabs,
            vec![second.to_string(), first.to_string()],
            "按左栏顺序、每个工程一个 tab"
        );
    }

    #[test]
    fn finishing_a_job_records_the_outcome_and_frees_the_slot() {
        let mut deck = demo_deck();
        let (tx, rx) = std::sync::mpsc::channel();
        deck.jobs.push(job_on(
            "d:\\repo\\easyhome",
            TaskAction::CargoBuildDebug,
            rx,
        ));
        tx.send(RunEvent::Line("Compiling".to_string())).ok();
        tx.send(RunEvent::Exit(Some(0))).ok();

        deck.poll();

        assert!(deck.jobs.is_empty(), "跑完就该把运行位空出来");
        assert_eq!(deck.outcome.get("d:\\repo\\easyhome"), Some(&Outcome::Ok));
        assert!(deck.logs.iter().any(|line| line.text.contains("Compiling")));
        assert!(deck.logs.iter().any(|line| line.text.contains("完成")));
    }

    /// 「安装 Debug 并打开」只有安装成功后才接启动步骤；普通安装成功不接。
    #[test]
    fn only_install_and_open_actions_continue_into_launch() {
        let mut deck = demo_deck();
        let project = "d:\\repo\\easyhome";

        // 普通「安装 Debug」成功：不进入启动步骤
        let (tx, rx) = std::sync::mpsc::channel();
        deck.jobs
            .push(job_on(project, TaskAction::GradleInstallDebug, rx));
        tx.send(RunEvent::Exit(Some(0))).ok();
        deck.poll();
        assert!(deck.launches.is_empty(), "普通安装不拉起应用");
        assert!(deck.logs.iter().all(|line| !line.text.contains("打开")));

        // 「安装 Debug 并打开」成功：接启动步骤；这个假工程没有环境信息，
        // 如实说明打不开的原因，安装结果仍是成功、也不起任何进程
        let (tx, rx) = std::sync::mpsc::channel();
        deck.jobs
            .push(job_on(project, TaskAction::GradleInstallDebugAndOpen, rx));
        tx.send(RunEvent::Exit(Some(0))).ok();
        deck.poll();
        assert!(deck.launches.is_empty(), "没有 adb 环境就不该起后台线程");
        assert!(
            deck.logs.iter().any(|line| line.text.contains("没法打开应用")),
            "打不开的原因要写进控制台"
        );
        assert_eq!(
            deck.outcome.get(project),
            Some(&Outcome::Ok),
            "打开失败不能把安装结果改掉"
        );

        // 安装失败：不进入启动步骤
        let (tx, rx) = std::sync::mpsc::channel();
        deck.jobs
            .push(job_on(project, TaskAction::GradleInstallDebugAndOpen, rx));
        tx.send(RunEvent::Exit(Some(1))).ok();
        deck.poll();
        assert!(deck.launches.is_empty(), "安装失败不打开应用");
        assert_eq!(deck.outcome.get(project), Some(&Outcome::Failed));
    }

    /// 打开应用的异步事件：逐行写控制台，收口后按成功台数更新状态与工程结果。
    #[test]
    fn launch_events_are_logged_and_update_outcome() {
        let mut deck = demo_deck();
        let project = "d:\\repo\\easyhome";
        let (tx, rx) = std::sync::mpsc::channel();
        deck.launches.push(LaunchStep {
            project: project.to_string(),
            action_label: "安装 Debug 并打开".to_string(),
            rx,
            history_path: None,
        });
        tx.send(launch::Event::Line {
            ok: true,
            text: "已打开 com.demo/.MainActivity（设备 emulator-5554）".to_string(),
        })
        .ok();
        deck.poll_launch();
        assert_eq!(deck.launches.len(), 1, "还没收到 Done 要继续等");
        assert!(deck
            .logs
            .iter()
            .any(|line| line.text.contains("已打开 com.demo/.MainActivity")));

        tx.send(launch::Event::Done {
            opened: 1,
            total: 1,
        })
        .ok();
        deck.poll_launch();
        assert!(deck.launches.is_empty(), "收口后清掉启动步骤");
        assert_eq!(deck.outcome.get(project), Some(&Outcome::Ok));
        assert!(
            deck.status_line.contains("已打开（1/1 台设备）"),
            "{}",
            deck.status_line
        );
        assert!(deck
            .logs
            .iter()
            .any(|line| line.text.contains("安装 Debug 并打开：已打开（1/1 台设备）")));
    }

    /// 一台都没打开：工程结果改标失败，状态栏说明原因。
    #[test]
    fn a_failed_launch_marks_the_project_failed() {
        let mut deck = demo_deck();
        let project = "d:\\repo\\easyhome";
        let (tx, rx) = std::sync::mpsc::channel();
        deck.launches.push(LaunchStep {
            project: project.to_string(),
            action_label: "安装 Release 并打开".to_string(),
            rx,
            history_path: None,
        });
        tx.send(launch::Event::Line {
            ok: false,
            text: "设备 emulator-5554：没找到启动入口".to_string(),
        })
        .ok();
        tx.send(launch::Event::Done {
            opened: 0,
            total: 1,
        })
        .ok();
        deck.poll_launch();
        assert!(deck.launches.is_empty());
        assert_eq!(deck.outcome.get(project), Some(&Outcome::Failed));
        assert!(
            deck.status_line.contains("应用没能打开"),
            "{}",
            deck.status_line
        );
        assert!(deck
            .logs
            .iter()
            .any(|line| line.text.contains("设备 emulator-5554：没找到启动入口")));
    }

    #[test]
    fn a_stopping_job_exits_as_aborted_not_failed() {
        let mut deck = demo_deck();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut job = job_on("d:\\repo\\easyhome", TaskAction::GradleDebug, rx);
        job.stopping = Some(Instant::now());
        deck.jobs.push(job);
        // taskkill 之后进程常见退出码非 0，不能算失败
        tx.send(RunEvent::Exit(Some(1))).ok();

        deck.poll();

        assert!(deck.jobs.is_empty());
        assert_eq!(
            deck.outcome.get("d:\\repo\\easyhome"),
            Some(&Outcome::Aborted)
        );
    }

    #[test]
    fn a_stopping_job_times_out_into_aborted() {
        let mut deck = demo_deck();
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut job = job_on("d:\\repo\\easyhome", TaskAction::GradleDebug, rx);
        job.stopping = Instant::now().checked_sub(Duration::from_secs(5));
        deck.jobs.push(job);

        deck.settle_stopping();

        assert!(deck.jobs.is_empty(), "超时兜底要清掉运行态");
        assert_eq!(
            deck.outcome.get("d:\\repo\\easyhome"),
            Some(&Outcome::Aborted)
        );
        assert!(deck.logs.iter().any(|line| line.text.contains("已中止")));
    }

    /// 重启的第一步：标记 + 中止；第二步在旧任务收口后自己把同一条运行动作压回队列。
    #[test]
    fn restart_reruns_the_run_action_after_the_old_job_exits() {
        let mut deck = demo_deck();
        // 车位占满：重启的任务只能先进队列，测试不会真起进程
        deck.parallel_limit = 0;
        let (tx, rx) = std::sync::mpsc::channel();
        let mut job = job_on("d:\\repo\\easyhome", TaskAction::CargoRun, rx);
        job.restart_after_exit = true;
        job.stopping = Some(Instant::now());
        deck.jobs.push(job);
        tx.send(RunEvent::Exit(Some(1))).ok();

        deck.poll();

        assert!(deck.jobs.is_empty(), "旧任务已经收口");
        assert_eq!(deck.queue.len(), 1, "重启要重新排一次运行");
        let queued = deck.queue.front().expect("队列里要有重启的任务");
        assert_eq!(queued.project, "d:\\repo\\easyhome");
        assert_eq!(queued.action, TaskAction::CargoRun);
        assert!(
            deck.logs.iter().any(|line| line.text.contains("已中止（重启）")),
            "旧进程这次收口记成中止（重启）"
        );
        assert!(
            deck.logs.iter().any(|line| line.text.contains("重启：重新启动")),
            "队列里排上了新一轮"
        );
    }

    /// 停不下来就不起新的：超时兜底要把重启计划一起取消。
    #[test]
    fn restart_times_out_without_rerunning() {
        let mut deck = demo_deck();
        deck.parallel_limit = 0;
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut job = job_on("d:\\repo\\easyhome", TaskAction::CargoRun, rx);
        job.restart_after_exit = true;
        job.stopping = Instant::now().checked_sub(Duration::from_secs(5));
        deck.jobs.push(job);

        deck.settle_stopping();

        assert!(deck.jobs.is_empty());
        assert!(deck.queue.is_empty(), "中止超时后不该再起新的");
        assert!(deck.logs.iter().any(|line| line.text.contains("已取消重启")));
    }

    /// 两档运行各自独立：Debug 在跑时点「重启 Release」不能把 Debug 停掉。
    #[test]
    fn restart_only_targets_its_own_configuration() {
        let mut deck = demo_deck();
        deck.selected = Some(2); // d:\repo\bridge\windowsreceiver（C#）
        let id = deck.projects[2].id.clone();
        let (_tx, rx) = std::sync::mpsc::channel();
        deck.jobs.push(job_on(&id, TaskAction::DotnetRun, rx));

        deck.restart_run(TaskAction::DotnetRunRelease);

        assert_eq!(deck.jobs.len(), 1);
        assert!(deck.jobs[0].stopping.is_none(), "Debug 那档不该被停");
        assert!(!deck.jobs[0].restart_after_exit);
        assert!(deck.queue.is_empty(), "没跑起来的档不该排队");
        assert!(
            deck.status_line.contains("运行 Debug"),
            "状态栏要指名是哪一档在跑：{}",
            deck.status_line
        );

        // 点自己这一档才真停
        deck.restart_run(TaskAction::DotnetRun);
        assert!(deck.jobs[0].restart_after_exit);
        assert!(deck.jobs[0].stopping.is_some());
    }

    /// 手动中止优先于重启计划：点了停止就真的停住，不会又偷偷起一个。
    #[test]
    fn a_manual_stop_drops_the_pending_restart() {
        let mut deck = demo_deck();
        let (_tx, rx) = std::sync::mpsc::channel();
        let job = job_on("d:\\repo\\easyhome", TaskAction::CargoRun, rx);
        let id = job.id;
        deck.jobs.push(job);

        deck.begin_restart(id);
        assert!(deck.jobs[0].restart_after_exit, "重启要先打标记");

        deck.stop_job(id);
        assert!(
            !deck.jobs[0].restart_after_exit,
            "手动中止要把重启计划清掉"
        );
    }

    #[test]
    fn drain_keeps_tail_lines_that_land_after_exit() {
        let (tx, rx) = std::sync::mpsc::channel();
        let job = job_on("d:\\demo", TaskAction::CargoBuildDebug, rx);
        tx.send(RunEvent::Line("first".to_string())).ok();
        tx.send(RunEvent::Exit(Some(0))).ok();
        // Exit 由另一个线程发出，最后几行可能排在它后面
        tx.send(RunEvent::Line("tail".to_string())).ok();

        let mut lines = Vec::new();
        let exit = drain_job(&job, &mut lines);

        assert_eq!(exit, Some(Some(0)));
        assert_eq!(
            lines,
            vec![(1, "first".to_string()), (1, "tail".to_string())],
            "见到 Exit 也不能把尾巴丢掉"
        );
    }

    #[test]
    fn job_for_matches_only_its_own_project() {
        let mut deck = demo_deck();
        let (_tx, rx) = std::sync::mpsc::channel();
        deck.jobs.push(job_on(
            "d:\\repo\\easyhome",
            TaskAction::CargoBuildDebug,
            rx,
        ));

        assert_eq!(
            deck.job_for("d:\\repo\\easyhome").map(|job| job.id),
            Some(1)
        );
        assert!(deck.job_for("d:\\repo\\bridge").is_none());
    }

    // ---------- 调度（P2：队列与车道） ----------

    /// 摆两条假任务占满容量，不真起进程。
    fn fill_the_deck(deck: &mut TaskDeck) {
        let (_tx1, rx1) = std::sync::mpsc::channel();
        let (_tx2, rx2) = std::sync::mpsc::channel();
        deck.jobs
            .push(job_on("d:\\repo\\easyhome", TaskAction::GradleDebug, rx1));
        let mut second = job_on("d:\\repo\\bridge", TaskAction::GradleDebug, rx2);
        second.id = 2;
        deck.jobs.push(second);
    }

    #[test]
    fn a_full_deck_queues_instead_of_refusing() {
        let mut deck = demo_deck();
        fill_the_deck(&mut deck);
        // 选中 bridge\androidapp（下标 1），它在跑的是父目录那条假任务，不同工程
        deck.selected = Some(1);

        deck.request(TaskAction::GradleDebug);

        assert_eq!(deck.queue.len(), 1, "满了应该排队，而不是被拒绝");
        assert_eq!(deck.jobs.len(), 2, "排队不上进程");
        assert!(deck.status_line.contains("已排队"), "{}", deck.status_line);
    }

    #[test]
    fn the_same_task_is_not_queued_twice() {
        let mut deck = demo_deck();
        let (_tx, rx) = std::sync::mpsc::channel();
        deck.jobs
            .push(job_on("d:\\repo\\easyhome", TaskAction::GradleDebug, rx));
        deck.selected = demo_index(&deck, "d:\\repo\\easyhome");

        deck.request(TaskAction::GradleDebug);

        assert!(deck.queue.is_empty(), "已在跑的同名任务不该再排一份");
        assert!(deck.status_line.contains("已在运行或排队中"));
    }

    #[test]
    fn removing_a_project_drops_its_queued_tasks() {
        let mut deck = demo_deck();
        deck.queue.push_back(Candidate::new(
            "d:\\repo\\easyhome",
            TaskAction::GradleDebug,
        ));
        deck.queue
            .push_back(Candidate::new("d:\\repo\\bridge", TaskAction::GradleDebug));

        deck.forget("d:\\repo\\easyhome");

        assert_eq!(deck.queue.len(), 1);
        assert_eq!(deck.queue[0].project, "d:\\repo\\bridge");
    }

    #[test]
    fn prefix_only_shows_up_when_projects_are_mixed() {
        let mut labels = HashMap::new();
        labels.insert("d:\\repo\\easyhome".to_string(), "easyhome".to_string());
        let line = LogLine {
            tone: Tone::Normal,
            text: "building".to_string(),
            project: Some("d:\\repo\\easyhome".to_string()),
        };
        assert_eq!(
            log_line_text(&line, &labels, false),
            "building",
            "只看一个工程时不加前缀"
        );
        assert_eq!(
            log_line_text(&line, &labels, true),
            "[easyhome] building",
            "几个工程的输出混在一起才标来源"
        );

        let mine = LogLine {
            tone: Tone::Normal,
            text: "界面自己说的话".to_string(),
            project: None,
        };
        assert_eq!(log_line_text(&mine, &labels, true), "界面自己说的话");
    }

    #[test]
    fn join_log_rows_keeps_lines_without_trailing_newline() {
        let rows = vec![
            (Tone::Cmd, "> gradlew assembleDebug".to_string()),
            (Tone::Warn, "warning: deprecated api".to_string()),
            (Tone::Err, "error: boom".to_string()),
        ];
        assert_eq!(
            join_log_rows(&rows),
            "> gradlew assembleDebug\nwarning: deprecated api\nerror: boom"
        );
        assert_eq!(join_log_rows(&[]), "");
    }

    #[test]
    fn update_busy_notice_explains_blocked_download() {
        assert_eq!(update_busy_notice(0, 0), None);
        assert_eq!(
            update_busy_notice(1, 0).as_deref(),
            Some("有任务正在执行（运行 1），等任务结束或中止后才能更新。")
        );
        assert_eq!(
            update_busy_notice(2, 1).as_deref(),
            Some("有任务正在执行（运行 2 · 排队 1），等任务结束或中止后才能更新。")
        );
    }

    #[test]
    fn console_tabs_follow_the_lines_and_clear_keeps_the_one_asked() {
        let mut deck = demo_deck();
        let easyhome = "d:\\repo\\easyhome";
        let android = "d:\\repo\\bridge\\androidapp";
        deck.push_job_log(android, Tone::Normal, "b");
        deck.push_job_log(easyhome, Tone::Normal, "a");
        deck.push_log(Tone::Normal, "界面自己说的话");

        // 按左栏顺序排（androidapp 在 easyhome 前面），不是按谁先输出
        let tabs: Vec<String> = deck.console_tabs().into_iter().map(|(id, _)| id).collect();
        assert_eq!(tabs, vec![android.to_string(), easyhome.to_string()]);
        let label = deck.project_label(easyhome);
        assert!(!label.is_empty(), "tab 上得有工程名");

        // 看着某个工程时「清空」只清它，别的工程和界面日志都留着，视角也不跳走
        deck.log_filter = Some(easyhome.to_string());
        deck.clear_logs();
        assert!(deck
            .logs
            .iter()
            .all(|line| line.project.as_deref() != Some(easyhome)));
        assert!(deck
            .logs
            .iter()
            .any(|line| line.project.as_deref() == Some(android)));
        assert!(deck.logs.iter().any(|line| line.project.is_none()));
        assert_eq!(
            deck.log_filter,
            Some(easyhome.to_string()),
            "清完还停在原工程上"
        );
    }

    #[test]
    fn console_tabs_show_the_run_state() {
        let theme = cpui::Theme::light();
        let mut deck = demo_deck();
        let easyhome = "d:\\repo\\easyhome";
        assert!(
            deck.tab_status(easyhome, theme).is_none(),
            "没跑过就没有状态"
        );

        deck.outcome.insert(easyhome.to_string(), Outcome::Failed);
        assert_eq!(deck.tab_status(easyhome, theme).unwrap().0, "失败");
        deck.outcome.insert(easyhome.to_string(), Outcome::Ok);
        assert_eq!(deck.tab_status(easyhome, theme).unwrap().0, "成功");
        deck.outcome.insert(easyhome.to_string(), Outcome::Aborted);
        assert_eq!(deck.tab_status(easyhome, theme).unwrap().0, "已中止");

        // 排队中压过上次结果：现在没在跑，但也没轮到它
        deck.queue
            .push_back(Candidate::new(easyhome, TaskAction::GradleDebug));
        assert!(
            deck.tab_status(easyhome, theme)
                .unwrap()
                .0
                .starts_with("排队"),
            "排队时先说排队"
        );

        // 真跑起来就报已运行秒数
        let (_tx, rx) = std::sync::mpsc::channel();
        deck.jobs
            .push(job_on(easyhome, TaskAction::GradleDebug, rx));
        assert!(
            deck.tab_status(easyhome, theme).unwrap().0.ends_with('s'),
            "跑着报秒数"
        );
    }

    #[test]
    fn short_names_are_cut_to_eight_chars() {
        assert_eq!(short_name("bridge"), "bridge");
        assert_eq!(short_name("一个特别长的工程名字"), "一个特别长的工程…");
    }

    #[test]
    fn stopping_everything_also_drains_the_queue() {
        let mut deck = demo_deck();
        deck.queue.push_back(Candidate::new(
            "d:\\repo\\easyhome",
            TaskAction::GradleDebug,
        ));

        deck.stop_all();

        assert!(deck.queue.is_empty(), "全部中止连排队的也清掉");
        assert!(deck.status_line.contains("排队"), "{}", deck.status_line);
    }

    fn demo_index(deck: &TaskDeck, id: &str) -> Option<usize> {
        deck.projects.iter().position(|project| project.id == id)
    }

    #[test]
    fn parallel_limit_comes_from_the_config_and_is_clamped() {
        assert_eq!(clamp_parallel(0), 1);
        assert_eq!(clamp_parallel(9), crate::settings::MAX_PARALLEL);

        let saved = Saved {
            max_parallel: 3,
            ..Saved::default()
        };
        let deck = TaskDeck::new(saved, Vec::new(), crate::instance::idle());
        assert_eq!(deck.parallel_limit, 3, "配置里的上限要读进来");

        // 0 表示没配过（或旧配置），回到默认
        let saved = Saved {
            max_parallel: 0,
            ..Saved::default()
        };
        let deck = TaskDeck::new(saved, Vec::new(), crate::instance::idle());
        assert_eq!(deck.parallel_limit, DEFAULT_PARALLEL);
    }

    /// 端到端：两个临时工程各跑一个 1 秒的假 gradlew，验证它们真的同时在跑。
    /// 只在 Windows 上跑：Gradle 入口走 `cmd /c gradlew.bat`。
    #[cfg(windows)]
    #[test]
    fn two_projects_really_run_at_the_same_time() {
        let base = std::env::temp_dir().join("td-parallel");
        let _ = std::fs::remove_dir_all(&base);
        let mut deck = TaskDeck::new(Saved::default(), Vec::new(), crate::instance::idle());
        deck.history_dir = base.join("history");
        let mut ids = Vec::new();
        for name in ["alpha", "beta"] {
            let dir = base.join(name);
            std::fs::create_dir_all(&dir).expect("建临时工程");
            // 假 gradlew：打印一行，停 1 秒，再打印一行
            std::fs::write(
                dir.join("gradlew.bat"),
                "@echo off\r\necho building %1\r\nping -n 2 127.0.0.1 >nul\r\necho done\r\n",
            )
            .expect("写假 gradlew");
            let id = dir.display().to_string().to_lowercase();
            deck.projects.push(Project {
                id: id.clone(),
                path: dir.clone(),
                build_root: dir.clone(),
                display_name: name.to_string(),
                kind: ProjectKind::Android,
                modules: Vec::new(),
                module: None,
                entry: None,
                note: String::new(),
                parent: None,
                implicit: false,
                child_count: 0,
                platforms: FlutterPlatforms::default(),
                run_target: None,
                runnable: false,
                install_device: None,
            });
            ids.push(id);
        }

        deck.selected = Some(0);
        deck.request(TaskAction::GradleDebug);
        deck.selected = Some(1);
        deck.request(TaskAction::GradleDebug);

        assert_eq!(deck.jobs.len(), 2, "两个工程应该同时在跑");
        assert_eq!(deck.parallel_limit, 2);
        // 点了按钮的那个工程，控制台跟过去
        assert_eq!(deck.log_filter.as_deref(), Some(ids[1].as_str()));

        let deadline = Instant::now() + Duration::from_secs(30);
        while !deck.jobs.is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            deck.poll();
        }

        assert!(deck.jobs.is_empty(), "两个任务都该收口");
        assert_eq!(deck.outcome.get(&ids[0]), Some(&Outcome::Ok));
        assert_eq!(deck.outcome.get(&ids[1]), Some(&Outcome::Ok));
        // 两路的输出都进来了，各自挂在各自的工程名下
        let labels: std::collections::HashMap<String, String> = deck
            .projects
            .iter()
            .map(|project| (project.id.clone(), project.display_name.clone()))
            .collect();
        assert!(
            deck.logs.iter().any(|line| {
                line.project.as_deref() == Some(ids[0].as_str())
                    && log_line_text(line, &labels, true).starts_with("[alpha] building")
            }),
            "缺 alpha 的输出"
        );
        assert!(
            deck.logs.iter().any(|line| {
                line.project.as_deref() == Some(ids[1].as_str())
                    && log_line_text(line, &labels, true).starts_with("[beta] building")
            }),
            "缺 beta 的输出"
        );
        std::fs::remove_dir_all(&base).ok();
    }
}
