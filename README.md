# TaskDeck

Android / Flutter / C#（.NET）/ Rust 工程的构建操作台。添加工程目录后自动识别类型，直接给出编译、安装、打包按钮，点击即执行命令并实时输出日志。

不做 VS Code 任务文件的解析，命令由程序内置模板维护，稳定可控。

## 预览

左栏是工程树，选中工程后右侧按类型给出按钮组，点一下就在下方输出区执行：

![主界面](docs/preview.png)

一个目录里并排放着多个工程时（如 `NotifyBridge` 下的 `AndroidApp` 与 `WindowsReceiver`），父目录收成一个分组行，文件夹图标表示开合，点子工程单独执行：

![分组](docs/preview-group.png)

## 技术栈

- Rust（edition 2021）
- [CPUI](https://crates.io/crates/cpui) 0.2.1：CPU 渲染的即时模式 UI，无 GPU 依赖
- 目标平台：Windows 10 1809+ / Windows 11

## 目录结构

```
TaskDeck/
├── Cargo.toml
├── CHANGELOG.md           各版本变更记录
├── AGENTS.md              协作约定：构建/打包命令、新增工程类型的步骤
├── build.rs               把 app.ico 嵌进 exe 资源，并写版本信息
├── assets/
│   ├── icon-source.png    图标源图（透明底，1536×1536）
│   ├── icon.png           512×512，窗口图标（Release）
│   ├── app.ico            16/24/32/48/64/128/256，exe 与安装包图标（Release）
│   ├── icon-debug.png     同款图标换橙色底，Debug 窗口图标
│   ├── app-debug.ico      多尺寸橙色版，Debug 构建的 exe 资源
│   └── icons/             图标 64×64 PNG：android / flutter / dotnet / rust / unknown / folder-closed / folder-open
│                          同名 SVG 源（android-icon / csharp / flutter / rust / rust_dark）也在这一目录
├── docs/
│   ├── spec.md            功能规格说明书
│   ├── ui-wireframe.md    界面线框图
│   ├── state-machine.md   页面状态机
│   ├── preview.png        README 主界面截图
│   ├── preview-group.png  README 分组行截图
│   └── preview-build-icons.png  README 的 Release / Debug 图标对比
├── .github/
│   └── workflows/release.yml  打 tag 时构建并发布 Release
├── packaging/windows/
│   └── installer.nsi      NSIS 安装包脚本
├── scripts/
│   ├── make-icon.ps1      源图 → icon.png + app.ico
│   ├── make-folders.ps1   分组行图标 → folder-closed.png / folder-open.png
│   ├── make-rust-icon.ps1 Rust 类型图标 → rust.png
│   ├── pack.ps1           构建 + 绿色 zip + setup.exe + sha256
│   └── clean-target.ps1   清理 target 里堆积的构建暂存目录
└── src/
    ├── main.rs      程序入口、启动参数与窗口图标
    ├── app.rs       三栏布局、状态与交互
    ├── model.rs     工程、模块、动作与命令模板
    ├── icons.rs     工程类型图标（内嵌 PNG 解码，启动时一次）
    ├── detector.rs  工程识别（特征文件 + 模块扫描 + 子目录下探 + 多候选归组）
    ├── env.rs       环境检测（wrapper / java / flutter / adb / SDK / dotnet / cargo）
    ├── runner.rs    子进程启动（管道 / 独立控制台窗口 + `--tee` 抄写）、输出回传、进程树中止
    ├── schedule.rs  并发调度：容量上限、工程互斥、设备车道、队列补位
    ├── shell_menu.rs 资源管理器右键菜单「用 TaskDeck 打开」的注册与移除
    ├── instance.rs  单实例：右键菜单再开一个目录时转发给已在跑的窗口
    ├── store.rs     配置持久化
    ├── version.rs   版本号 / 构建类型 / 配置文件名（单一来源）
    ├── winc.rs      「在 Winc 中打开」：定位 winc.exe、把工程目录交出去
    ├── install.rs   安装版 / 便携版判定、配置落点、可写性探测
    └── update.rs    查 GitHub Release、下载资产、setup 安装或便携版自替换
```

## 右键菜单

两处都能加，互不影响：

**左栏工程行**（界面里）：右键弹出菜单——打开目录、在 Winc 中打开、复制路径、修改显示名、重新识别、容器行折叠/展开，最后一项才是「移除工程」（以前是右键即删，手一滑就没了）。分组带出来的子工程不给改名和单独移除，跟着父目录走。

「在 Winc 中打开」把这一行的构建根（子工程是自己的目录，不是父目录）交给 Winc 编辑器：`winc <目录>`，已经在跑的 Winc 默认复用窗口，不会点一次多开一个。找 exe 的顺序是注册表 `App Paths\winc.exe`（Winc 安装时自己写的）→ `%LOCALAPPDATA%\Programs\winc\winc.exe` → PATH 里的 `winc.exe`，**不用 PATH 上的 `bin\winc.cmd`**——那是给 cmd / WSL 的 shim，走 cmd.exe 会开一个控制台。Winc 是 GUI 子系统程序，直接 spawn 不闪黑框。没装 Winc 时这一项置灰；查到没查到在进程内只判一次，装完要重启 TaskDeck 才亮。

**Windows 资源管理器**：「设置」里有「资源管理器右键菜单」一栏，点「安装到右键菜单」后，右键文件、文件夹或文件夹空白处 → 「用 TaskDeck 打开」。

菜单项写三处，都不需要管理员权限：`HKCU\Software\Classes\*\shell\<key>`（所有文件类型，传 `%1`）、`HKCU\Software\Classes\Directory\shell\<key>`（文件夹，传 `%1`）、`HKCU\Software\Classes\Directory\Background\shell\<key>`（文件夹里的空白处，没有 `%1`，用 `%V` 拿当前目录）。Debug 构建用 `TaskDeck_Debug`、正式版用 `TaskDeck`，两份能共存。

Win11 默认的新式右键菜单不显示这类旧式菜单项，要再点一次「显示更多选项」（或直接 Shift+右键 / Shift+F10）才看得到。装完或移除后程序会主动刷新资源管理器（`SHChangeNotify(SHCNE_ASSOCCHANGED)` + `ie4uinit.exe -show`），所以文件夹那两处也不用重启资源管理器；万一菜单还是旧样子，把那个右键菜单关掉重开一次即可。

被点的是文件时，程序用它所在的工程目录：从文件所在目录往上找最近的可识别工程根（右键 `src\main.rs` 落到 `Cargo.toml` 那一层，右键 `pubspec.yaml` 就是 Flutter 根），找不到就用文件的父目录；被点的是文件夹或文件夹空白处就直接用那个目录。EXE 挪了位置时设置页会标「建议更新」，点「更新菜单项」即可；卸载安装包时会顺手删掉正式版那三处。

点菜单后如果 TaskDeck 已经开着，新进程把目录通过 `127.0.0.1:6767/6768`（Debug / Release 各一个）交给已开的窗口就退出，主窗口把目录加进列表、选中并把窗口拉到前台；目录已在列表里就只选中，不会加出第二份。

注册表的具体写法（三处键、`Icon` 值、`.reg` 模板、NSIS 片段、刷新与坑）整理在 [docs/right-menu.md](docs/right-menu.md)，别的项目可以直接照着抄。

## 版本与构建类型

版本号只写在 `Cargo.toml` 的 `version`，代码里统一走 `version.rs`：

| 信息 | Release 构建 | Debug 构建（`cargo build` / `cargo run`） |
| --- | --- | --- |
| 窗口标题 | `TaskDeck <版本> — 任务台` | `TaskDeck <版本> [Debug] — 任务台` |
| 顶栏标签 | `v<版本> · Release`（灰） | `v<版本> · Debug`（橙） |
| exe / 窗口图标 | 蓝紫底 `>_` | 橙色底 `>_` |
| 任务管理器说明 | `TaskDeck 任务台` | `TaskDeck 任务台 (Debug)` |
| 配置文件 | `%APPDATA%\TaskDeck\config.json`（**两个通道共用一份**） | 同左 |

两个通道共用同一份工程列表：调试时加的工程，切回正式版就能看到，不用来回搬。区分构建只靠标题、图标和标签；端口也仍各占一个，两份可以同时开。更新弹窗在 Debug 下会额外提示这一点。

图标分两套是为了**任务栏上认得出谁是谁**：装好的正式版和 `cargo run` 起来的调试版同时开着时，标题再清楚也得先切到那个窗口才看得到，图标在任务栏、Alt+Tab、资源管理器里直接就能区分。

![Release / Debug 图标](docs/preview-build-icons.png)

Debug 那张是同一枚图标换了配色（`scripts/make-icon.ps1` 里的 `Get-OrangeVariant`）：按亮度查一张「深橙 `#C2410C` → 亮橙 `#FB923C` → 白」的色表重新上色，原图的明暗关系（左上偏亮、右下偏暗、顶部那道高光）原样保留，白字形和它的抗锯齿边缘不会被染橙，alpha 也不动，圆角和投影都在。`build.rs` 按 Cargo 传进来的 `PROFILE=debug|release` 选 `app-debug.ico` / `app.ico`，`main.rs` 按 `cfg!(debug_assertions)` 选窗口图标。资源管理器右键菜单的图标指向 `taskdeck.exe,0`，所以它也跟着自动分开了。

## 检查更新

顶栏「检查更新」→ 请求 `https://api.github.com/repos/buyili/taskdeck/releases/latest`，比对 `tag_name` 与本机版本：

- 已是最新：显示远端版本号
- 有新版本：显示版本、发布日期、Release 说明，可「打开下载页」或「下载并自动更新」
- **安装版**（NSIS 装的，注册表 `HKLM\Software\TaskDeck\InstallDir` 与 exe 目录一致）：`curl.exe` 把 `*-setup.exe` 落到 `%TEMP%\TaskDeck-update\`，校验字节数后停在「安装包已就绪」，不自动启动安装程序。点「退出并安装」（旁边有「打开所在文件夹」可手动装）才走 `ShellExecuteW` + `runas` 交系统弹 UAC 并拉起交互式 NSIS 向导（不用 `/S`，让用户自己点）；安装包带 `requireAdministrator`，TaskDeck 平时是普通权限跑的，直接 `Command::spawn()` 会报 `os error 740`。同意 UAC 后 TaskDeck 保存配置并退出进程，由安装向导接手覆盖安装，不再弹「TaskDeck 正在运行」也不靠强杀；取消 UAC 则留在就绪态、原因就地显示在弹窗里，可以再点一次。
- **便携版**（绿色 zip 解压出来的，注册表对不上）：下 `*-x64.zip` → 系统自带 `tar.exe` 解压 → 写一个替换脚本 → 本进程退出，脚本等 PID 消失后用 `robocopy /MIR` 覆盖 exe 所在目录并重新拉起新版本

便携版替换的几条硬性保证：

| 事项 | 做法 |
| --- | --- |
| 不能覆盖运行中的 exe | 脚本轮询 PID，等本进程完全退出再动手 |
| 安装前应用还在跑 | 点「退出并安装」后本进程先保存配置并退出；安装程序的 `StopRunningApp` 也先等约 3 秒看它是否自己退干净，等不到才弹警告或 `taskkill /F` |
| 配置不能丢 | `robocopy /MIR /XF config.json config.debug.json`，配置文件排除在同步之外 |
| 中文路径不乱码 | 脚本里不写任何具体路径，全部靠环境变量 `TD_SRC` / `TD_TARGET` / `TD_EXE` 传入 |
| 没写权限时 | 提前探测目录可写性，失败就提示并打开包所在文件夹，不硬来 |
| 正在跑构建任务 | 「下载并安装 / 下载并自动替换」按钮禁用并说明当前运行/排队数，等任务结束或中止后再点 |

安装形态在「检查更新」弹窗里直接标出来（`安装版 / 便携版`），按钮文字也随形态变化。判定逻辑在 `src/install.rs`，分不清时按便携版处理。

### 让绿色版把配置放在自己旁边

默认两个通道都用 `%APPDATA%\TaskDeck`。想让绿色版真正“绿色”（配置跟着 exe 走，可放 U 盘），在 exe 同目录放一个空的 `.portable` 文件即可：

```powershell
New-Item -ItemType File .\taskdeck.exe的目录\.portable
```

此时配置文件变成标记所在目录的 `config.json`，更新替换时脚本会跳过它，工程列表不会因为更新被重置。

标记还支持放在 exe 的**上两级目录**里，这是为了让 Debug 和 Release 在源码树里共用一份配置：`target\debug\taskdeck.exe` 与 `target\release\taskdeck.exe` 都是工程根的下两级，只要在工程根放一个 `.portable`，两个构建就都读写工程根下的 `config.json`。

更新源可用环境变量临时覆盖，便于本地联调：

```powershell
$env:TASKDECK_UPDATE_API = 'http://127.0.0.1:8765/latest.json'
target\release\taskdeck.exe
```

失败会区分「连不上更新源」「HTTP 401/403（私有仓库或频率限制）」「404（还没有 Release）」「数据解析失败」，原文显示在弹窗里。

## 运行

```powershell
cargo run
```

发布构建：

```powershell
cargo build --release
# 产物：target\release\taskdeck.exe
```

每次构建都会在 `target\<profile>\build\<包>\<哈希>\` 下新开一份暂存目录，源码一改指纹就变、旧目录不再复用，只占空间（debug 下单个 `taskdeck.pdb` 就一百多 MB，堆几十个就是几个 GB）。攒多了跑一次：

```powershell
pwsh -File scripts\clean-target.ps1 -DryRun   # 先看能省多少，不动文件
pwsh -File scripts\clean-target.ps1           # 每个包只留最新 1 个暂存目录
```

保留最新的那份，所以仍是增量编译；`-Incremental` 连增量缓存一起清，`-All` 等价 `cargo clean`。

## 打包

```powershell
# 一条命令出两个产物：绿色 zip + NSIS 安装包，都在 dist\ 下
pwsh -File scripts\pack.ps1

# 只出绿色版（没装 NSIS 时）
pwsh -File scripts\pack.ps1 -SkipInstaller

# 已经编译好了，只重新打包
pwsh -File scripts\pack.ps1 -SkipBuild
```

产物（`<版本>` 取自 `Cargo.toml`）：

| 文件 | 说明 |
| --- | --- |
| `TaskDeck-<版本>-x64.zip` | 绿色版，解压即用（taskdeck.exe / app.ico / README.md） |
| `TaskDeck-<版本>-x64-setup.exe` | NSIS 安装包，装到 `%ProgramFiles%\TaskDeck`，含开始菜单与可选桌面快捷方式 |
| `*.sha256` | 每个产物的 SHA-256 校验值 |

图标：换掉 `assets/icon-source.png` 后跑 `pwsh -File scripts\make-icon.ps1`，再重新构建即可（`build.rs` 负责把 `app.ico` / `app-debug.ico` 按 profile 嵌进 exe，`src/main.rs` 用 `icon.png` / `icon-debug.png` 当窗口图标）。这个脚本一次出四份：`icon.png`、`app.ico`、`icon-debug.png`、`app-debug.ico`，Debug 那两份是同一张图换橙色底；安装包和绿色版只用 Release 那套。

安装包静默安装：`TaskDeck-<版本>-x64-setup.exe /S /D=C:\path`；静默卸载：`uninstall.exe /S`。
卸载不会删除 `%APPDATA%\TaskDeck\config.json`（工程列表属于用户数据）。

## 发版

`.github/workflows/release.yml` 在 `windows-latest` 上跑同一套 `pack.ps1`，产物直接挂到 Release：

```powershell
# 1. 先改 Cargo.toml 的 version，提交推送
# 2. 打 tag 推上去，CI 自动构建并发布
git tag v0.8.0
git push origin v0.8.0
```

- tag 必须和 `Cargo.toml` 的版本一致，不一致时 workflow 会在第一步就失败，避免发出「版本号对不上」的包。
- 发布前会核对产物大小和 `taskdeck.exe` 的 `FileVersion`，对不上直接停。
- 资产名固定以 `-setup.exe` / `-x64.zip` 结尾，程序内的「检查更新」按这两个后缀挑包，改名会让更新失效。
- Actions 页面手动触发（workflow_dispatch）只构建不上传 Release，产物留在那次运行的 Artifacts 里，适合试跑。

## 已实现

- 工程管理：添加、移除、刷新识别、搜索过滤
- 右键菜单：左栏工程行右键出菜单（打开目录 / 在 Winc 中打开 / 复制路径 / 修改显示名 / 重新识别 / 折叠展开 / 移除），Windows 资源管理器里可注册「用 TaskDeck 打开」（写 `HKCU\Software\Classes\*\shell`、`Directory\shell` 与 `Directory\Background\shell` 三处，右键文件、文件夹、文件夹空白处都能用；文件取它所在的工程目录，安装、更新、移除都在「设置」里，不用管理员）
- 单实例：从资源管理器右键菜单点目录时，若已有窗口在跑就把路径交给它、自己退出，主窗口加进列表并拉到前台（Debug / Release 各占一个端口，两份能同时开）
- 目录选择器：添加工程时点「浏览…」弹出的是自绘选择器（不再调 Windows 的「浏览文件夹」系统对话框）。顶部是搜索框——空着列当前目录的子目录；有词就在「当前目录 + 常用工作区」里递归按目录名找（最多 3 层、一次最多扫 800 个目录、收 200 条，跳过 `node_modules`/`target`/`build`/`dist`/`bin`/`obj`/`.git` 这些明显不是工程本体的目录），搜索词里带 `\` 时（如 `flutter\adb`）才连整条路径一起比，避免搜 `repo` 把 `D:\MyRepository` 底下几百个目录全捞出来；回车且只有一个结果时直接进入。下一行是「常用工作区」胶囊（最近选用过的目录在前、现有工程父目录在后，去重后最多 6 个，「固定当前」把当前目录钉到最前，右键胶囊移除），再往下面是可点的面包屑（第一段「此电脑」可直接点回盘符列表）、目录列表（单击选中、双击进入）与「选择此目录」。盘符根上再点「上一级」会退到「此电脑」，列出所有有卷的盘符（C:\、D:\…），所以 C 盘、U 盘里的目录一样能选；盘符根这一层不隐藏 `Windows`、`ProgramData`，只藏 `$Recycle.Bin`、`System Volume Information` 这类系统目录，而递归搜索时会把 `node_modules`/`target`/`build`/`dist`/`bin`/`obj`/`.git` 这些整棵跳过。选完回填路径、显示名留空时取目录名，并把该目录记进 `recent_dirs`
- 类型图标：左栏每个工程名前面是类型图标，不再占位显示「Android」「C#」文字——Android 用绿色机器人头、Flutter 用蓝青双斜杠、C# 用紫色六边形 `C#`、Rust 用黑色齿轮 `R`、未识别目录用灰色问号；分组行仍是琥珀色文件夹（开合两态）。四张品牌图标由同目录同名 SVG（`android-icon.svg` / `csharp.svg` / `flutter.svg` / `rust.svg`）转出；以后新增工程类型时，SVG 统一从 [svgl 的语言目录](https://svgl.app/directory/language) 下载对应品牌图标。转换流程：Chrome headless 按 256×256 透明画布渲染（ImageMagick 内置的 SVG 渲染会把 Rust 齿轮的镂空糊成一个黑饼，别用），再由 Lanczos 缩到 56×56、叠在 64×64 白色圆角底上（半径 14，与分组行文件夹同款，四周留 4px 白边）——白底是为了深色主题下黑色齿轮也看得清，`rust_dark.svg` 那张纯白版在这个方案下反而看不见，暂不使用。图标是 64×64 PNG，`include_bytes!` 内嵌进 exe、启动时解码一次，详情区标题同样带图标并保留类型文字
- 工程识别：Flutter（pubspec.yaml 含 flutter 节点）优先，其次 Android（Gradle + settings 或 AndroidManifest），再是 C#/.NET（目录里有 `.csproj`，没有就退回 `.sln`），最后 Rust（目录里有 `Cargo.toml`），其余标记未知。Rust 排最后是为了让同时带 `.csproj` 的混合仓库（C# 壳 + Rust 原生库）仍按 C# 处理，老条目的按钮组不变。Rust 还会解析可执行目标：`[[bin]]`、`src/bin/*.rs`、`src/bin/<名字>/main.rs`、默认的 `src/main.rs`（名字取 `[package] name`）——只有一个就用它，多个取名字排序第一个并在详情区说明，一个都没有（纯库、虚拟工作区）时不出「运行」按钮。根目录特征文件不全时会**下探一层子目录**：像 `NotifyBridge\AndroidApp`、`NotifyBridge\WindowsReceiver` 这种「一个仓库里并排放 Android 与 C# 工程」的布局，直接把子目录当作构建根。子目录里**恰好一个**可识别工程时，父目录就是这个子工程的代理（图标与按钮组按子工程算，地址栏显示真实构建根）；**多个**时父目录不再强行挑一个，而是变成分组（见下条）
- 树形结构：仓库根目录自身不是工程、子目录里又摆着多个候选工程时，父目录显示成可折叠的**分组行**——琥珀色文件夹图标、「N 个工程」，不显示状态点（它不是工程，没有环境可检测）。开合状态由文件夹图标本身表达：合着时是标准文件夹，展开时右上角有个翘起的盖子，不再单独画 ▸/▾ 箭头。点击分组行=折叠/展开（同时选中，详情区列出子工程入口）；子工程缩进挂在下面，各自是一行完整工程，可单独选中执行。分组行本身不写进配置，每次启动按目录重算；搜索命中子工程时保留父行并自动展开
- 分组固定（`pin_root`）：按目录重算意味着识别规则一改，老条目就可能从「代理某个子工程」掉成「分组」，按钮组随之消失。所以添加/刷新时若判定为代理，会把这个子工程记进配置的 `pin_root`；之后即使规则变化或目录里多出别的工程，仍沿用它当构建根。`pin_root` 指向的子目录被删掉时自动作废、退回按目录重算
- 多模块 Android：解析 settings.gradle 的 include，按 `com.android.application` 标记可安装模块，界面可切换目标模块
- Android 安装设备：「安装」按钮下面一行「安装设备」下拉，点「刷新设备」按 `adb devices -l` 列出已连接设备（序列号 + 型号，未授权 / 离线也列出来并标状态）。选「自动（全部已连接设备）」时仍走 `gradlew :模块:installDebug`，交给 Gradle 装到所有设备；选中某一台后 Debug / Release 都改成 `adb -s <序列号> install -r -t <现有 APK>`，只装那一台（AGP 的 install 任务没有选设备的口子）。装的是已经编译出来的包：对应模式的 APK 还没生成时两枚安装按钮置灰，提示先编译或改回「自动」。选中的序列号按工程写进配置，设备拔掉后仍留着并标「未连接」，插上刷新即恢复
- Android 安装并打开：「安装 Debug 并打开 / 安装 Release 并打开」两枚按钮的安装部分与普通安装完全相同（命令、设备选择、缺 APK 置灰都一样），只在安装成功（退出码 0、未被中止）后追加一步启动应用。包名优先读 `<模块>\build\outputs\apk\<模式>\output-metadata.json` 的 `applicationId`（已含 debug 后缀与 flavor 后缀），缺了再用 SDK `build-tools` 的 `aapt2 dump packagename` / `aapt dump badging` 读已生成的 APK；设备按「安装设备」来——选了哪台就只开哪台，自动模式对 `adb devices -l` 里全部在线设备逐个打开；启动用 `cmd package resolve-activity --brief -a MAIN -c LAUNCHER <包名>` 拿 `包名/.Activity` 再 `am start -W -n`。过程与结果写进控制台和该任务的历史日志，全部设备没打开才把结果标失败；包名读不到只在日志里说明原因，不推翻安装成功
- 按钮组：Android（清理 / 编译 Debug / 编译 Release / 安装 Debug / 安装 Debug 并打开 / 安装 Release / 安装 Release 并打开）、Flutter（获取依赖 / 清理 / 运行、重启，再按启用的平台追加 编译 APK / 编译 AAB / 编译 Web / 编译 Windows）、C#/.NET（清理 / 编译 Debug / 编译 Release / 运行 Debug 与 运行 Release，各带一枚自己的重启 / 发布 Release）、Rust（清理 / 编译 Debug / 编译 Release / 运行、重启），Library 模块与库工程自动隐藏安装、运行类按钮
- 重启：带「运行」的工程在「运行」右侧多一枚「重启」，命令与运行完全相同、只是先停后跑——实例在跑时点它，用 `taskkill /T /F` 收掉整棵进程树，等退出事件收口后自动重新入队；没在跑时等于再跑一次。重新入队仍走正常排队与车道，不插队；历史里旧的一轮记「已中止（重启）」，新一轮是独立一条。手动「中止任务 / 全部中止」会清掉重启标记，不会自动再起一个；4 秒兜底仍收不到退出事件就取消重启并提示手动重跑（旧进程可能还占着 `target\` / `.dart_tool` / `bin\`）。Flutter、Rust、C#/.NET 都有，C# 的 Debug / Release 两档各一枚、只盯自己那一档；它是整进程重启，不是 `flutter run` 的 `R` 热重启，终端窗口里的按键照旧可用
- Flutter 平台检测：按根目录的平台宿主目录（`android/`、`web/`、`windows/`、`ios/`、`macos/`、`linux/`）判断工程启用了哪些目标，纯目录判断、不跑 `flutter config`，所以探测不会弹控制台窗口。没有 `android/` 就不给 APK / AAB 按钮（像 `flutter\adb-tools` 这种只做桌面的工程，之前会白给两个必然失败的按钮），有 `web/` 才给「编译 Web」、有 `windows/` 才给「编译 Windows」。iOS / macOS / Linux 只作信息展示并注明需要在对应系统上构建；一个宿主目录都没有时只留依赖与清理，提示先跑 `flutter create .`。产物按钮同样按平台分派，并按 debug / release 拆：Android 那一档给 APK 一枚（`flutter build apk [--debug]` 的 `app-debug.apk` 与 `app-release.apk` 都落在 `build\app\outputs\flutter-apk` 一个目录里，拆两枚只会指向同一处，模式写进按钮文案）、AAB 两枚（`bundle\debug`、`bundle\release`）；`build\web` 一枚（web 两种模式同目录）；Windows 两枚（`build\windows\x64\runner\Debug` 给 `flutter run -d windows`，`…\runner\Release` 给 `flutter build windows`，旧版没有 `x64` 那层时两枚都自动退回平铺目录）
- Flutter 运行目标：「运行」始终带 `-d`，按钮上直接写目标（`运行 · windows`），tooltip 是完整命令 `flutter run -d windows`。不带 `-d` 时设备多于一台，`flutter run` 会进交互式选择，而子进程的 stdin 是空的，那个提问会一直挂着。默认目标是 `windows`（唯一不依赖 adb、浏览器、模拟器的目标），其次 `chrome`；只有 `android/` 时留空、按钮置灰并提示先选目标。详情区的「运行目标」下拉列出静态目标与 `flutter devices --machine` 查到的真机 / 模拟器，选中值写进配置、重新识别后仍保留，平台目录被删掉的目标自动作废。「刷新设备」按需查询：后台子进程、不进队列、不占车道，15 秒超时杀进程退回静态目标，`isSupported:false` 的不列出；设置页可开「选中工程时自动查询设备」（默认关，每工程只自动查一次）。只有目标是 Android 设备时才要求 adb、才走设备车道，`-d windows` / `-d chrome` 可以和 Gradle install 并行
- 环境检测：Gradle Wrapper、JDK、Android SDK、Flutter、ADB、.NET SDK、cargo，缺失时按钮置灰并给出说明。找可执行文件靠扫 `PATH` + `PATHEXT`，**不起子进程**（以前用 `where.exe`，GUI 进程每查一个工具就闪一个控制台窗口）；结果按 `PATH|PATHEXT` 指纹缓存在进程内，切换工程不重扫。.NET 只看 `dotnet` 同根目录下有没有 `sdk\<版本>`，只有运行时（`shared\`）时按钮置灰并说明；Rust 先找 PATH 上的 `cargo`，找不到再退到 rustup 的 `%USERPROFILE%\.cargo\bin`（或 `CARGO_HOME\bin`），PATH 没刷新也能认出工具链
- 设置：顶栏「设置」分四页——环境（dotnet 位置、工具链只读表、同时运行的任务数、Flutter 运行目标与运行方式两个开关）、集成（资源管理器右键菜单、配置与日志路径）、外观（主题三态，与顶栏按钮同源）、关于（版本、安装方式、检查更新）。内容区固定高度、只有它滚动，候选再多底部按钮也不会被挤出窗口。改动即时生效，没有保存 / 取消；结果就地显示在按钮上方一行，关窗时回填状态栏。dotnet 可手动挑 `dotnet.exe`（换机器、换安装位置、PATH 里没有时用），选完立刻重新检测全部工程；「跟随 PATH」改回自动。路径存在 `dotnet_path` 里，跟着配置文件走。同时运行的任务数（1–4）调高后排队任务立刻上车，调小不打断正在跑的，只在收口后按新上限补位
- dotnet 候选列表：设置页直接列出环境里所有能找到的 `dotnet.exe`——`PATH` 的每个目录，加上 `Program Files`、`Program Files (x86)`、`%LOCALAPPDATA%\Microsoft\dotnet`、`DOTNET_ROOT`、`DOTNET_ROOT(x86)`。每条标出来源、SDK 版本（或多个版本）或「只有运行时」，有 SDK 的排前面，当前在用的标「当前」；点一下即切换，另有「重新扫描」。同一台机器上装了多个 .NET（比如用户目录下的 `~\.dotnet` 与 `C:\Program Files\dotnet`）时，不必知道路径也能挑到带 SDK 的那个
- C#/.NET 运行：`dotnet run --project <入口>` 给 Debug，`dotnet run -c Release --project <入口>` 给 Release，两枚并排、各自带一枚独立的「重启 Debug」/「重启 Release」（重启只盯自己那一档，Debug 在跑时点 Release 的重启不会把 Debug 停掉）。`.csproj` 里 `<OutputType>` 是 `Exe` / `WinExe`、或者工程是 `Microsoft.NET.Sdk.Web` 时才出运行按钮（识别时只读 csproj 头部属性，不跑 MSBuild）；类库（不写 `OutputType` 时 SDK 默认就是 Library）和只找到 `.sln` 的入口不给——`dotnet run` 在这两种工程上只会报 "project is not runnable"。运行同样走 `--tee` 抄输出、开独立终端窗口。注意 `run -c Release` 走的是普通 build 输出（`bin\Release\`），不套 `PublishSingleFile` / `PublishTrimmed` 这些发布属性；要跑真正发布出来的那个 exe，先「发布 Release」再用自定义命令指向 `publish\` 里的文件
- 任务执行：`cmd /c gradlew.bat …`、`cmd /c flutter.bat …`、`dotnet build|publish|clean|run …`、`cargo build|clean|run …`，标准输出与标准错误合并按行回显，错误行标红，退出码判定成功/失败
- 自定义命令：每个工程可独立添加、编辑、删除命令按钮，配置按钮名、可执行程序和参数；参数按空格分隔并支持双引号分组，直接作为进程参数运行，不经 shell 展开。自定义命令同样进入任务队列并显示输出
- 任务历史：顶栏「历史」查看最近 100 次任务的工程、动作、结果与耗时；可将历史日志载入控制台，或打开日志目录查看 / 导出文本日志。日志和索引保存在配置目录下的 `logs/`
- 产物：「产物」分组一键在资源管理器里打开输出目录——Android 按当前模块定位到 `build\outputs\apk\debug|release`，Flutter 打开 `build\app\outputs\flutter-apk`（debug 与 release 的包同目录，一枚按钮）、`build\app\outputs\bundle\debug|release`、`build\web`、`build\windows\x64\runner\Debug|Release`，C# 打开 `bin\Debug`、`bin\Release`（只有一层框架子目录时自动进到 `net8.0-…` 里，直接看到 exe），Rust 打开 `target\debug`、`target\release`。目录还没生成时退到最近的已存在上级并在状态行说明，不弹错误框
- 单工程互斥：同一工程同一时间只跑一个任务（Gradle 共用 `build\`、Cargo 共用 `target\`、Flutter 抢 `.dart_tool`，并行只会互相踩），不同工程可并行，上限默认 2 个、设置页可调 1–4
- 并行与队列：超出上限的任务按 FIFO 排队，同工程同动作不重复入队；任务收口后自动补位，队首被别的车道挡住时先跳过去跑后面的，排队中的任务可单独取消。安装/运行这类要抢 adb 的任务走全局单车道。并行时输出行带 `[工程名] ` 前缀，日志总预算按活跃任务数均分（单任务保底 600 行），避免一个刷屏的把别的挤没
- 控制台按工程分栏：底部 tab 是「全部」+ 每个出过输出的工程（按左栏顺序，跑几次都是一个 tab），**点左栏工程或点它的动作按钮，控制台自动切到它的输出**，不用手动去 tab 里找；切到某工程时清空/复制只作用于它，且视角不跳走。tab 上直接带执行状态——跑着是已运行秒数、排队是位次、跑完是成功/失败/已中止（失败标红）。并行时「全部」里的行带 `[工程名] ` 前缀标明来源，只看单个工程时不加。顶栏常驻「运行 n/上限 · 排队 m」胶囊，满额时高亮，「全部中止」一次性结束所有任务并清空队列
- 日志复制：控制台正文可像终端一样用鼠标拖选任意片段（可跨行），双击选词、三击全选，Ctrl+C 复制选区；在日志上右键可「复制全部日志」。工具栏「复制全部」一键复制当前视图（「全部」或某个工程 tab）的全部可见文本，复制出的行与屏幕一致（含并行时的 `[工程名] ` 前缀），复制后「清空」按钮左侧就地提示「已复制 N 行日志」约 2 秒
- 运行开在独立终端窗口：「运行」类动作（`flutter run`、`cargo run`、`dotnet run`）不再把输出吸进管道，而是 `CREATE_NEW_CONSOLE` 开一个自己的控制台窗口并前置——`flutter run` 的热重载 `r`、退出 `q` 要读键盘，管道模式下 stdin 是空的，按键无处可去。窗口里跑的是临时批处理（`chcp 65001` + `命令 2>&1 | taskdeck.exe --tee <日志>`），`--tee` 是程序自己的隐藏入口，把 stdin 原样写进日志并回写 stdout，所以窗口照常滚动、输出面板也拿到同一份（80ms 跟随日志文件，整行转发）。退出码、耗时、中止（`taskkill /T /F` 连窗口一起收）与原来一致，构建类动作仍在面板里直跑。临时脚本与日志在 `%TEMP%\TaskDeck\runs\job-<序号>\`，启动时清空。设置页「运行方式」可关掉，退回纯管道。「重启」走的就是这条路：旧窗口收掉后在新的一轮 `job-<序号>` 里把窗口重新开起来
- 中止：`taskkill /T /F` 结束整棵进程树
- 持久化：`%APPDATA%\TaskDeck\config.json` 保存工程列表、选中模块、分栏尺寸、主题、常用工作区（`recent_dirs`）、dotnet 位置、同时运行的任务数、每个工程的 Flutter 运行目标、是否自动查询设备、是否开终端窗口（`run_in_terminal`）
- 快捷键：Ctrl+O 添加工程，F5 重新识别，Ctrl+L 清空控制台（看着某工程时只清它）
- 图标与打包：多尺寸 ico 嵌入 exe 资源、窗口图标、版本信息；绿色 zip 与 NSIS 安装包一条命令产出
- 构建类型区分：标题与顶栏标注 Debug/Release，图标分两套（Debug 是橙色底）；配置文件两个构建**共用一份** `config.json`，调试时加的工程正式版直接可见。便携版（exe 同目录或其上两级放 `.portable`）把配置放到标记所在目录，`target\debug` 与 `target\release` 因此在工程根共用同一份
- 版本显示：顶栏常驻 `v<版本> · <通道>`
- 在线更新：查 GitHub 最新 Release、版本比对；安装版走 setup.exe，便携版下载 zip 后自动替换自己并重启，替换时排除配置文件

## 待办

- GBK 输出兜底（目前按 UTF-8 有损解码，中文 Windows 下 Gradle 的中文提示可能乱码）
