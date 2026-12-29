# 更新日志

TaskDeck 各版本的变化。格式参照 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，版本号遵循[语义化版本](https://semver.org/lang/zh-CN/)。

版本号只在 `Cargo.toml` 里写一处；「未发布」里攒的条目，发版时整段挪到新版本标题下，再打 `v<版本>` tag 触发构建与发布。

## [未发布]

### 新增

- 为每个工程添加自定义命令按钮，程序与参数分开配置并通过任务调度执行。
- 保存任务输出日志与最近 100 次任务历史，可在界面查看并载入历史日志。
- 带「运行」动作的工程增加「重启」按钮：先停掉当前进程，退出后自动用同一条命令重跑。
- C#/.NET 工程增加「运行 Debug」与「运行 Release」两枚按钮（`dotnet run --project <入口>` / `dotnet run -c Release --project <入口>`），各自带一枚独立的「重启」；类库与 `.sln` 入口不出运行按钮。

### 修复

- 中间栏的工程动作按钮区改为可上下滚动：控制台拉高或窗口变矮时，底部的自定义命令与产物按钮不再被裁掉；工程信息固定在顶部，运行 / 排队状态行固定在底部。

## [0.5.1] — 2026-12-26

### 新增

- Flutter 产物按钮按 debug / release 拆分：目录真的分模式的平台成对给按钮（AAB 的 `bundle\debug` 与 `bundle\release`、Windows 的 `runner\Debug` 与 `runner\Release`，两枚共用同一套 `x64` / 平铺目录退回规则）；APK 与 Web 的两种模式写在同一目录，只留一枚并把模式写进文案。

## [0.5.0] — 2026-12-24

### 新增

- 运行类动作开独立终端窗口，输出同时抄进输出面板（`--tee`），在终端里也能直接看全过程。
- Flutter 运行按钮带目标设备，按目标判断走 adb 还是本机设备车道。

### 变更

- Debug 与 Release 共用一份配置（`%APPDATA%\TaskDeck\config.json`），调试时加的工程切回正式版就能看到；便携版标记支持往上两级目录查找。

## [0.4.1] — 2026-12-24

### 新增

- 左栏工程行右键菜单加「在 Winc 中打开」，把这一行的构建根交给 Winc，已在跑的窗口默认复用。
- `scripts/clean-target.ps1`：清理 `target` 里堆积的构建暂存目录。

### 变更

- Debug 构建换成橙色底图标，任务栏、Alt+Tab、资源管理器里与正式版一眼分开。

## [0.4.0] — 2026-12-24

### 新增

- 并行执行：不同工程可同时跑，超出并行上限的进队列；涉及 adb 设备的任务走单车道串行。
- 控制台按工程分栏，切到哪个工程就只看它的输出；按任务分 tab，tab 上直接显示执行状态。
- 顶栏并行胶囊与「全部中止」。
- 设置页可调同时运行的任务数（1–4），写进配置。

### 变更

- 运行态从单个 `running` 改成 Job 列表，日志按任务记账。
- 设置页抽成独立模块，四分类导航 + 内容区滚动。

## [0.3.18] — 2026-12-24

### 新增

- 资源管理器右键菜单增加文件夹空白处一处（`Directory\Background`，用 `%V` 拿当前目录）。
- 设置页显示注册表键名与三处短路径，方便自查。

### 修复

- 菜单项 `Icon` 写成命名值，不再建 `Icon` 子键，右键菜单能正常显示图标。
- 小尺寸图标改存 DIB，右键菜单不再丢图标。
- 安装 / 移除菜单项后主动刷新资源管理器，文件夹右键不用再重启。

### 文档

- 右键菜单的注册表写法单独成文（`docs/right-menu.md`），别的项目可以照抄。

## 0.3.17 — 2026-12-23

### 修复

- 右键菜单拉起时窗口前置改认自己进程，不再抢别的窗口。
- 菜单内容抽成可测函数，补上回归测试。

## 0.3.16 — 2026-12-23

### 修复

- 右键菜单同时对文件夹生效：`Directory\shell` 与 `*\shell` 双写。

## 0.3.15 — 2026-12-23

### 变更

- 右键菜单改写到 `HKCU\Software\Classes\*\shell`，不需要管理员权限。

## 0.3.14 — 2026-12-23

### 新增

- 右键菜单：左栏工程行上下文菜单 + 资源管理器「用 TaskDeck 打开」。

## [0.3.13] — 2026-12-23

### 变更

- 添加工程改用自绘目录选择器：搜索 + 常用工作区 + 此电脑盘符。

## [0.3.12] — 2026-12-23

### 新增

- Flutter 按启用的目标平台生成按钮，没启用的平台不出现。
- GitHub Actions 发布流程（`.github/workflows/release.yml`）：打 tag 即构建并发布 Release，手动触发只留产物。

### 变更

- README 加界面预览图。
- workflow 里的 action 升到 `actions/checkout@v5`、`actions/upload-artifact@v7`、`softprops/action-gh-release@v3`，消掉 Node20 弃用告警。

## 0.3.11 — 2026-12-23

### 变更

- 分组行的折叠状态改用图标表达，去掉 `▸` / `▾` 箭头。

## 0.3.10 — 2026-12-23

### 新增

- 左栏工程改为树形：一个目录里并排多个工程时显示为可折叠分组。

### 变更

- 代理构建根用 `pin_root` 固定。

## 0.3.9 — 2026-12-23

### 新增

- 工程类型用图标区分：Android 绿机器人 / Flutter 蓝斜杠 / C# 紫方块 / 未知灰问号。

## 0.3.9 之前（按功能归并）

早期提交没留下逐版的版本边界，这里按功能归并。

### 新增

- 工程识别：Android / Flutter / C#（.NET）/ Rust，靠特征文件判定，扫描模块，根目录不像工程时下探一层子目录。
- 内置命令模板（编译 / 安装 / 打包 / 运行），输出面板实时回传，可中止整棵进程树。
- 环境检测：wrapper / java / flutter / adb / SDK / dotnet / cargo，扫 `PATH` 与 `PATHEXT` 并缓存，启动不再闪控制台窗口。
- 详情区「产物」分组，一键在资源管理器打开输出目录；C# 下探到框架目录，直接落在 exe 那一层。
- 设置页可手动指定 `dotnet.exe`，并列出环境里所有候选以供切换。
- Debug / Release 构建区分、顶栏版本号与在线更新：安装版拉 `*-setup.exe` 走 `runas` 交 UAC（不再报 `os error 740`），便携版下载 zip 自替换并保住配置。
- 应用图标与发布打包：绿色 zip + NSIS 安装包。
- 初始化骨架，以及 `docs/` 下的功能规格、界面线框图、页面状态机。

[未发布]: https://github.com/buyili/taskdeck/compare/v0.5.0...HEAD
[0.5.0]: https://github.com/buyili/taskdeck/compare/v0.4.1...v0.5.0
[0.4.1]: https://github.com/buyili/taskdeck/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/buyili/taskdeck/compare/v0.3.18...v0.4.0
[0.3.18]: https://github.com/buyili/taskdeck/compare/v0.3.13...v0.3.18
[0.3.13]: https://github.com/buyili/taskdeck/compare/v0.3.12...v0.3.13
[0.3.12]: https://github.com/buyili/taskdeck/compare/v0.3.12
