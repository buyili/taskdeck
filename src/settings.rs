//! 设置弹窗：分类、只读快照与动作收集。
//!
//! 这里只画界面、把用户操作收成 [`Action`]；改配置、刷环境、写注册表都由
//! `app.rs` 的 `apply_settings` 执行。渲染只读 [`Snapshot`]：打开弹窗、重新扫描、
//! 切换 dotnet 各取一次快照，不会像以前那样每帧 `probe_dotnet` 扫盘。

use std::path::{Path, PathBuf};

use cpui::{Color, Style, Theme, Ui};

use crate::env::{self, DotnetCandidate};
use crate::install;
use crate::shell_menu;
use crate::store;
use crate::version;

/// 内容宽度：cpui 的弹窗面板固定 512，两侧内边距吃掉一些，460 正好不撑破。
const CONTENT_WIDTH: f32 = 460.0;
/// 内容区固定高度：头部和底部不滚动，窗口压到最小时「完成」也还在窗口里，
/// 这也正是候选多到六七个以后旧设置页按钮被裁掉的那个问题的解法。
const BODY_HEIGHT: f32 = 350.0;

/// 同时跑几个任务。默认 2：两个 Gradle 各带一个守护进程，再多内存先扛不住。
pub const DEFAULT_PARALLEL: usize = 2;
/// 设置页能选的上限。
pub const MAX_PARALLEL: usize = 4;

/// 并行上限收进 1–4：配置被手改成 0 或 99 也不至于让调度卡死或放羊。
pub fn clamp_parallel(value: usize) -> usize {
    value.clamp(1, MAX_PARALLEL)
}

/// 设置页的分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Env,
    Integration,
    Appearance,
    About,
}

impl Tab {
    pub const ALL: [Tab; 4] = [Tab::Env, Tab::Integration, Tab::Appearance, Tab::About];

    /// 分类名压到两个字：弹窗只有 512 宽，四个分段要能一行放下。
    pub fn label(self) -> &'static str {
        match self {
            Tab::Env => "环境",
            Tab::Integration => "集成",
            Tab::Appearance => "外观",
            Tab::About => "关于",
        }
    }
}

/// 状态语气：徽章和就地提示共用一套。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Ok,
    Warn,
    Err,
}

/// 弹窗里就地显示的操作结果。以前写进主窗口状态栏，被遮罩压暗，基本看不见。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub level: Level,
    pub text: String,
}

/// 渲染时用的一份只读快照。所有文件系统 / 注册表查询都在 [`Snapshot::capture`] 里做完。
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub dotnet_used: Option<PathBuf>,
    pub dotnet_sdk: Option<PathBuf>,
    /// 用户是否手动指定了 `dotnet.exe`（决定「跟随 PATH」能不能点）。
    pub dotnet_manual: bool,
    pub candidates: Vec<DotnetCandidate>,
    /// 全局工具链：名字 + 在 PATH 上找到的路径。
    pub tools: Vec<(&'static str, Option<PathBuf>)>,
    pub menu_label: &'static str,
    pub menu_mode: &'static str,
    pub menu_key: &'static str,
    pub menu_state: shell_menu::State,
    pub menu_stale: bool,
    pub menu_entries: Vec<(&'static str, String)>,
    pub install_label: &'static str,
    pub config_file: PathBuf,
    pub version: String,
    pub debug: bool,
    pub theme: Option<bool>,
    pub parallel: usize,
    /// 选中 Flutter 工程时自动查一次 `flutter devices`。
    pub query_devices: bool,
    /// 「运行」类动作是否放独立终端窗口里跑。
    pub run_in_terminal: bool,
    /// 正在跑的任务数，用来提示「调小不打断它们」。
    pub running: usize,
}

impl Snapshot {
    /// 空快照：弹窗还没开过时占位，界面不会用它渲染。
    pub fn empty() -> Self {
        Snapshot {
            dotnet_used: None,
            dotnet_sdk: None,
            dotnet_manual: false,
            candidates: Vec::new(),
            tools: TOOLS.iter().map(|(label, _)| (*label, None)).collect(),
            menu_label: "",
            menu_mode: "",
            menu_key: "",
            menu_state: shell_menu::State::Missing,
            menu_stale: false,
            menu_entries: Vec::new(),
            install_label: "",
            config_file: PathBuf::new(),
            version: String::new(),
            debug: version::IS_DEBUG,
            theme: None,
            parallel: DEFAULT_PARALLEL,
            query_devices: false,
            run_in_terminal: true,
            running: 0,
        }
    }

    /// 打开弹窗、重扫时各调一次：这里才碰磁盘和注册表。
    pub fn capture(
        dotnet_override: Option<&Path>,
        theme: Option<bool>,
        parallel: usize,
        query_devices: bool,
        run_in_terminal: bool,
        running: usize,
    ) -> Self {
        let (dotnet_used, dotnet_sdk) = env::probe_dotnet(dotnet_override);
        let menu = shell_menu::current();
        let menu_entries = menu.entries();
        let menu_state = shell_menu::status();
        let menu_stale = menu_state.stale(&shell_menu::exe_path());
        Snapshot {
            dotnet_used,
            dotnet_sdk,
            dotnet_manual: dotnet_override.is_some(),
            candidates: env::dotnet_candidates(),
            tools: TOOLS
                .iter()
                .map(|(label, name)| (*label, env::tool(name)))
                .collect(),
            menu_label: menu.label,
            menu_mode: menu.mode,
            menu_key: menu.key,
            menu_state,
            menu_stale,
            menu_entries,
            install_label: install::mode().label(),
            config_file: store::dir().join(version::config_file()),
            version: version::label(),
            debug: version::IS_DEBUG,
            theme,
            parallel,
            query_devices,
            run_in_terminal,
            running,
        }
    }

    /// 换完 dotnet 只重算探测结果：候选列表没变，不必再扫一遍 PATH。
    pub fn refresh_dotnet(&mut self, dotnet_override: Option<&Path>) {
        let (used, sdk) = env::probe_dotnet(dotnet_override);
        self.dotnet_used = used;
        self.dotnet_sdk = sdk;
        self.dotnet_manual = dotnet_override.is_some();
    }

    /// 装 / 更新 / 移除右键菜单之后重查一次注册表。
    pub fn refresh_menu(&mut self) {
        self.menu_state = shell_menu::status();
        self.menu_stale = self.menu_state.stale(&shell_menu::exe_path());
    }
}

/// 工具链表里的固定四项：只认 PATH，工程内的配置（local.properties 之类）不在这里看。
const TOOLS: [(&str, &str); 4] = [
    ("JDK（java）", "java"),
    ("Flutter（flutter）", "flutter"),
    ("adb", "adb"),
    ("Rust（cargo）", "cargo"),
];

/// 用户在设置页能做的一件事。真正的副作用由 `app.rs` 执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Rescan,
    /// 打开系统文件选择器挑 `dotnet.exe`。
    PickDotnet,
    UseDotnet(PathBuf),
    ClearDotnet,
    SetParallel(usize),
    SetTheme(Option<bool>),
    /// 选中 Flutter 工程时是否自动 `flutter devices`。
    SetQueryDevices(bool),
    /// 「运行」类动作是否放独立终端窗口里跑。
    SetRunInTerminal(bool),
    /// 安装 / 更新走同一条路：`shell_menu::install` 本身是幂等的。
    InstallMenu,
    RemoveMenu,
    CopyRegistryPath,
    OpenConfigDir,
    CheckUpdate,
    /// 恢复当前分类的默认值，具体动作见 [`reset_actions`]。
    ResetDefaults,
    Close,
}

/// 「恢复默认」按当前分类该做哪些事：集成和关于没有可恢复的项。
pub fn reset_actions(tab: Tab) -> Vec<Action> {
    match tab {
        Tab::Env => vec![
            Action::ClearDotnet,
            Action::SetParallel(DEFAULT_PARALLEL),
            Action::SetQueryDevices(false),
            Action::SetRunInTerminal(true),
        ],
        Tab::Appearance => vec![Action::SetTheme(None)],
        Tab::Integration | Tab::About => Vec::new(),
    }
}

/// 设置页的状态：当前分类、上次的快照、就地提示。
pub struct State {
    tab: Tab,
    pub snapshot: Snapshot,
    pub notice: Option<Notice>,
}

impl State {
    pub fn new() -> Self {
        State {
            tab: Tab::Env,
            snapshot: Snapshot::empty(),
            notice: None,
        }
    }

    /// 打开弹窗：换一份新快照，清掉上次的提示；分类保留，算是一点上下文。
    pub fn open(&mut self, snapshot: Snapshot) {
        self.snapshot = snapshot;
        self.notice = None;
    }

    /// 重扫：只换快照。
    pub fn rescan(&mut self, snapshot: Snapshot) {
        self.snapshot = snapshot;
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
    }

    pub fn notify(&mut self, level: Level, text: impl Into<String>) {
        self.notice = Some(Notice {
            level,
            text: text.into(),
        });
    }

    /// 关窗时把最后一条提示交给主窗口状态栏，别让刚才发生了什么彻底消失。
    pub fn take_summary(&mut self) -> Option<String> {
        self.notice.as_ref().map(|notice| notice.text.clone())
    }
}

/// 颜色语义只在这里定义一次，各个分区不再各写一份 `theme.warning` / `theme.danger`。
fn level_color(theme: &Theme, level: Level) -> Color {
    match level {
        Level::Info => theme.muted_foreground,
        Level::Ok => theme.success,
        Level::Warn => theme.warning,
        Level::Err => theme.danger,
    }
}

fn badge(ui: &mut Ui<'_>, text: impl std::fmt::Display, level: Level) {
    match level {
        Level::Info => drop(ui.badge(text)),
        Level::Ok => drop(ui.badge(text).success()),
        Level::Warn => drop(ui.badge(text).warning()),
        Level::Err => drop(ui.badge(text).danger()),
    }
}

fn heading(ui: &mut Ui<'_>, text: &str) {
    let theme = ui.theme();
    ui.text(text).text_color(theme.foreground);
}

fn hint(ui: &mut Ui<'_>, text: impl Into<String>, level: Level) {
    let theme = ui.theme();
    ui.text(text.into())
        .text_sm()
        .text_color(level_color(&theme, level));
}

/// 一行「标签 —— 值」，值可选中复制、放不下就截断。
fn labeled(ui: &mut Ui<'_>, label: &str, value: &str) {
    let theme = ui.theme();
    ui.row().w_fill().gap(8).children(|ui| {
        ui.text(label).text_sm().text_color(theme.muted_foreground);
        ui.text(value.to_string())
            .text_sm()
            .truncate()
            .selectable()
            .text_color(theme.foreground);
    });
}

/// 画整个弹窗，返回这一帧用户做了什么。
pub fn view(ui: &mut Ui<'_>, state: &mut State) -> Vec<Action> {
    let mut actions = Vec::new();
    let mut tab = state.tab;
    let notice = state.notice.clone();

    {
        // 只读借用：渲染期不碰 app 的状态，也不碰磁盘。
        let snapshot = &state.snapshot;
        let _ = ui.dialog("settings").title("设置").children(|ui| {
            ui.column().w(CONTENT_WIDTH).gap(10).children(|ui| {
                ui.segmented(&mut tab)
                    .w_fill()
                    .aria_label("设置分类")
                    .children(|group| {
                        for item in Tab::ALL {
                            group.item(item, item.label());
                        }
                    });
                ui.separator();
                // 只有内容区滚动：候选再多，分段和底部按钮都待在原地。
                ui.scroll().w_fill().h(BODY_HEIGHT).gap(10).children(|ui| {
                    match tab {
                        Tab::Env => env_page(ui, &mut actions, snapshot),
                        Tab::Integration => integration_page(ui, &mut actions, snapshot),
                        Tab::Appearance => appearance_page(ui, &mut actions, snapshot),
                        Tab::About => about_page(ui, &mut actions, snapshot),
                    }
                });
                ui.separator();
                footer(ui, &mut actions, tab, notice.as_ref());
            });
        });
    }

    state.set_tab(tab);
    actions
}

fn footer(ui: &mut Ui<'_>, actions: &mut Vec<Action>, tab: Tab, notice: Option<&Notice>) {
    let theme = ui.theme();
    // 固定一行高度：提示出现或消失时，弹窗不跟着上下跳
    ui.row().w_fill().h(18.0).items_center().children(|ui| {
        if let Some(notice) = notice {
            // 操作结果就摆在按钮上面，关窗之前一定看得见。
            ui.text(notice.text.clone())
                .text_sm()
                .text_color(level_color(&theme, notice.level));
        }
    });
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        if !reset_actions(tab).is_empty() && ui.button("恢复默认").small().clicked() {
            actions.push(Action::ResetDefaults);
        }
        ui.spacer();
        if ui.button("完成").small().primary().clicked() {
            actions.push(Action::Close);
        }
    });
}

fn env_page(ui: &mut Ui<'_>, actions: &mut Vec<Action>, snapshot: &Snapshot) {
    let theme = ui.theme();

    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text("dotnet 位置");
        ui.spacer();
        let (text, level) = match (&snapshot.dotnet_used, &snapshot.dotnet_sdk) {
            (None, _) => ("未找到 dotnet", Level::Err),
            (Some(_), None) => ("只有运行时", Level::Warn),
            (Some(_), Some(_)) => ("SDK 已就绪", Level::Ok),
        };
        badge(ui, text, level);
    });
    match &snapshot.dotnet_used {
        Some(path) => hint(ui, format!("实际使用 {}", path.display()), Level::Info),
        None => hint(ui, "没有找到 dotnet.exe，C# 工程无法构建", Level::Err),
    }
    match &snapshot.dotnet_sdk {
        Some(dir) => hint(ui, format!("SDK 目录 {}", dir.display()), Level::Info),
        None => hint(ui, "缺少 SDK（只有运行时）：dotnet build 无法执行", Level::Warn),
    }

    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(format!("检测到的 dotnet（{}）", snapshot.candidates.len()))
            .text_sm()
            .text_color(theme.muted_foreground);
        ui.spacer();
        if ui.button("重新扫描").small().clicked() {
            actions.push(Action::Rescan);
        }
        if ui.button("选择…").small().clicked() {
            actions.push(Action::PickDotnet);
        }
    });
    hint(
        ui,
        "PATH 与常见安装位置各扫一遍，装了 SDK 的排前面；点一行就切过去",
        Level::Info,
    );

    if snapshot.candidates.is_empty() {
        hint(ui, "PATH 和常见安装目录里都没有 dotnet.exe", Level::Err);
    }
    for candidate in &snapshot.candidates {
        candidate_row(ui, actions, snapshot, candidate);
    }

    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let text = if snapshot.dotnet_manual {
            "已手动指定 dotnet.exe"
        } else {
            "跟随 PATH 自动查找"
        };
        ui.text(text).text_sm().text_color(theme.muted_foreground);
        ui.spacer();
        if ui
            .button("跟随 PATH")
            .small()
            .outline()
            .disabled(!snapshot.dotnet_manual)
            .clicked()
        {
            actions.push(Action::ClearDotnet);
        }
    });

    ui.separator();
    heading(ui, "工具链");
    hint(ui, "只读；这些按 PATH 查找，改完环境变量需要重启 TaskDeck", Level::Info);
    for (label, path) in &snapshot.tools {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.text(*label).text_sm().text_color(theme.foreground);
            match path {
                Some(path) => {
                    ui.text(path.display().to_string())
                        .text_sm()
                        .truncate()
                        .text_color(theme.muted_foreground);
                }
                None => {
                    badge(ui, "未找到", Level::Warn);
                }
            }
        });
    }
    hint(
        ui,
        "Android SDK 按工程里的 local.properties / ANDROID_HOME 读，见工程详情",
        Level::Info,
    );

    ui.separator();
    heading(ui, "同时运行的任务");
    hint(
        ui,
        "1 最稳，2 是默认，3–4 看内存（每路 Gradle 各带一个守护进程）",
        Level::Info,
    );
    let mut parallel = snapshot.parallel;
    ui.segmented(&mut parallel).children(|group| {
        for n in 1..=MAX_PARALLEL {
            group.item(n, n.to_string());
        }
    });
    if parallel != snapshot.parallel {
        actions.push(Action::SetParallel(parallel));
    }
    if snapshot.running > parallel {
        hint(
            ui,
            format!(
                "{} 个任务正在跑，调小不打断它们，收口后按新上限补位",
                snapshot.running
            ),
            Level::Warn,
        );
    }

    ui.separator();
    heading(ui, "Flutter 运行目标");
    let mut query = snapshot.query_devices;
    if ui
        .switch(&mut query, "选中工程时自动查询设备（flutter devices）")
        .changed()
    {
        actions.push(Action::SetQueryDevices(query));
    }
    hint(
        ui,
        "关掉也能在工程详情里点「刷新设备」按需查；查询最多等 15 秒，失败不影响手动选目标",
        Level::Info,
    );

    ui.separator();
    heading(ui, "运行方式");
    let mut terminal = snapshot.run_in_terminal;
    if ui
        .switch(&mut terminal, "「运行」开独立终端窗口（可按键交互）")
        .changed()
    {
        actions.push(Action::SetRunInTerminal(terminal));
    }
    hint(
        ui,
        "flutter run 的 r 热重载、q 退出要靠键盘，只有独立窗口里有；输出同时抄一份进下面的输出面板。构建类动作仍在面板里跑",
        Level::Info,
    );
}

fn candidate_row(
    ui: &mut Ui<'_>,
    actions: &mut Vec<Action>,
    snapshot: &Snapshot,
    candidate: &DotnetCandidate,
) {
    let theme = ui.theme();
    let current = snapshot.dotnet_used.as_deref() == Some(candidate.exe.as_path());
    let background = if current {
        theme.background.mix(theme.accent, 0.14)
    } else {
        theme.background
    };
    let sdk_color = if candidate.has_sdk() {
        theme.muted_foreground
    } else {
        theme.warning
    };
    let sdk_label = candidate.sdk_label();
    let exe = candidate.exe.clone();
    let (_, response) = ui
        .container(
            Style::column()
                .w_fill()
                .p(7)
                .gap(3)
                .rounded(6)
                .bg(background),
        )
        .hover(|style| style.bg(theme.muted))
        .children_with_response(|ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text(candidate.source)
                    .text_sm()
                    .text_color(theme.muted_foreground);
                ui.spacer();
                ui.text(sdk_label.clone()).text_sm().text_color(sdk_color);
                if current {
                    ui.text("当前").text_sm().text_color(theme.accent);
                }
            });
            ui.text(exe.display().to_string())
                .text_sm()
                .truncate()
                .text_color(theme.foreground);
        });
    // 点当前那行不重复写配置，免得每点一下都刷一遍全部工程的环境。
    if response.clicked() && !current {
        actions.push(Action::UseDotnet(exe));
    }
}

fn integration_page(ui: &mut Ui<'_>, actions: &mut Vec<Action>, snapshot: &Snapshot) {
    let theme = ui.theme();

    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(format!("菜单项「{}」", snapshot.menu_label)).text_sm();
        ui.spacer();
        let (text, level) = if !snapshot.menu_state.installed() {
            ("未注册", Level::Info)
        } else if snapshot.menu_stale {
            ("建议更新", Level::Warn)
        } else {
            ("已注册", Level::Ok)
        };
        badge(ui, text, level);
    });
    hint(
        ui,
        format!("构建 {} · 注册表键名 {}", snapshot.menu_mode, snapshot.menu_key),
        Level::Info,
    );
    match &snapshot.menu_state {
        shell_menu::State::Missing => hint(ui, "未注册，右键时看不到 TaskDeck", Level::Info),
        shell_menu::State::Installed { path } => {
            if snapshot.menu_stale {
                hint(ui, "已注册，但指向别的 exe，建议更新", Level::Warn);
            } else {
                hint(
                    ui,
                    "已注册：右键文件、文件夹或文件夹空白处可用，文件取它所在的工程目录",
                    Level::Info,
                );
            }
            if let Some(path) = path {
                hint(ui, path.clone(), Level::Info);
            }
        }
    }
    hint(
        ui,
        "注册表位置 HKCU\\Software\\Classes\\（写在当前用户下，不需要管理员）",
        Level::Info,
    );
    for (label, key) in &snapshot.menu_entries {
        ui.row().w_fill().gap(8).children(|ui| {
            // 三种名字 2~3 个字，补一个全角空格让路径左边对齐
            let pad = if label.chars().count() < 3 { "　" } else { "" };
            ui.text(format!("{label}{pad}"))
                .text_sm()
                .text_color(theme.muted_foreground);
            ui.text(key.clone())
                .text_sm()
                .selectable()
                .text_color(theme.foreground);
        });
    }
    ui.row().w_fill().gap(8).children(|ui| {
        if !snapshot.menu_state.installed() {
            if ui.button("安装到右键菜单").small().primary().clicked() {
                actions.push(Action::InstallMenu);
            }
        } else {
            let label = if snapshot.menu_stale {
                "更新菜单项"
            } else {
                "重新注册"
            };
            if ui.button(label).small().clicked() {
                actions.push(Action::InstallMenu);
            }
            if ui.button("移除").small().danger().clicked() {
                actions.push(Action::RemoveMenu);
            }
        }
        if ui.button("复制注册表路径").small().outline().clicked() {
            actions.push(Action::CopyRegistryPath);
        }
    });

    ui.separator();
    heading(ui, "配置与日志");
    labeled(ui, "配置文件", &snapshot.config_file.display().to_string());
    hint(
        ui,
        "Debug 与 Release 共用一份配置；便携版放在 .portable 标记所在目录（exe 同目录或其上两级）",
        Level::Info,
    );
    if ui.button("打开配置目录").small().clicked() {
        actions.push(Action::OpenConfigDir);
    }
}

fn appearance_page(ui: &mut Ui<'_>, actions: &mut Vec<Action>, snapshot: &Snapshot) {
    heading(ui, "主题");
    hint(ui, "顶栏那个按钮和这里是同一项，三态循环", Level::Info);
    let mut value = snapshot.theme;
    ui.segmented(&mut value).children(|group| {
        group.item(None, "跟随系统");
        group.item(Some(false), "浅色");
        group.item(Some(true), "深色");
    });
    if value != snapshot.theme {
        actions.push(Action::SetTheme(value));
    }

    ui.separator();
    heading(ui, "生效方式");
    hint(
        ui,
        "外观和任务数改完立刻生效并写进配置，没有「保存 / 取消」这一步",
        Level::Info,
    );
}

fn about_page(ui: &mut Ui<'_>, actions: &mut Vec<Action>, snapshot: &Snapshot) {
    let theme = ui.theme();

    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text("TaskDeck 任务台").text_sm();
        ui.spacer();
        badge(
            ui,
            snapshot.version.clone(),
            if snapshot.debug { Level::Warn } else { Level::Info },
        );
    });
    hint(ui, "Android / Flutter / C# / Rust 工程构建操作台", Level::Info);

    ui.separator();
    labeled(ui, "安装方式", snapshot.install_label);
    labeled(ui, "配置文件", &snapshot.config_file.display().to_string());
    labeled(ui, "日志目录", &store::dir().join("logs").display().to_string());

    ui.separator();
    ui.row().w_fill().gap(8).children(|ui| {
        if ui.button("检查更新").small().clicked() {
            actions.push(Action::CheckUpdate);
        }
        ui.text("检查完会在这个位置换成更新窗口")
            .text_sm()
            .text_color(theme.muted_foreground);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_a_short_label() {
        for tab in Tab::ALL {
            let label = tab.label();
            assert!(!label.is_empty());
            // 四个分段要和 460 的宽度打配合，名字必须短
            assert!(label.chars().count() <= 2, "{label} 太长，分段放不下");
        }
    }

    #[test]
    fn reset_actions_only_touch_the_open_tab() {
        assert_eq!(
            reset_actions(Tab::Env),
            vec![
                Action::ClearDotnet,
                Action::SetParallel(DEFAULT_PARALLEL),
                Action::SetQueryDevices(false),
                Action::SetRunInTerminal(true)
            ]
        );
        assert_eq!(reset_actions(Tab::Appearance), vec![Action::SetTheme(None)]);
        // 注册表和更新没有「默认值」可恢复，别给用户一个假按钮
        assert!(reset_actions(Tab::Integration).is_empty());
        assert!(reset_actions(Tab::About).is_empty());
    }

    #[test]
    fn clamp_parallel_stays_within_one_and_four() {
        assert_eq!(clamp_parallel(0), 1);
        assert_eq!(clamp_parallel(9), MAX_PARALLEL);
        assert_eq!(clamp_parallel(3), 3);
    }

    #[test]
    fn empty_snapshot_is_safe_to_render() {
        let snapshot = Snapshot::empty();
        assert_eq!(snapshot.parallel, DEFAULT_PARALLEL);
        assert!(!snapshot.query_devices);
        assert!(snapshot.candidates.is_empty());
        assert!(!snapshot.dotnet_manual);
        // 工具链表固定四项，未探测时全是「未找到」
        assert_eq!(snapshot.tools.len(), TOOLS.len());
        assert!(snapshot.tools.iter().all(|(_, path)| path.is_none()));
    }

    #[test]
    fn reopening_keeps_the_last_tab_but_drops_the_old_notice() {
        let mut state = State::new();
        state.set_tab(Tab::About);
        state.notify(Level::Err, "boom");
        state.open(Snapshot::empty());
        assert_eq!(state.tab(), Tab::About);
        assert!(state.notice.is_none());
    }

    #[test]
    fn the_summary_survives_until_the_dialog_closes() {
        let mut state = State::new();
        state.notify(Level::Ok, "右键菜单已注册");
        assert_eq!(state.take_summary().as_deref(), Some("右键菜单已注册"));
        // 拿走摘要不清空：同一帧里可能还要再画一次
        assert!(state.notice.is_some());
    }
}
