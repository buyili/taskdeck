# TaskDeck 功能规格说明书 V1.0

## 1 文档说明

### 1.1 编写目的

定义 TaskDeck 的需求范围、工程识别规则、命令模板、执行约束与验收标准，作为开发、自测和版本迭代的依据。

### 1.2 适用范围

TaskDeck 是 Rust + CPUI 实现的 Windows 桌面工具，用于 Android（Gradle）、Flutter、C#（.NET）与 Rust（Cargo）工程的快捷构建操作。

### 1.3 术语

| 术语 | 含义 |
| --- | --- |
| 工程识别 | 读取工程根目录特征文件，判断其类型的过程 |
| 模块 | Android 多模块仓库内的 Gradle 子模块 |
| 动作 | 一个按钮对应的预设命令，如「编译 Debug」 |
| 任务 | 一次动作执行实例，含命令、输出、退出码与耗时 |
| 构建互斥 | 同一工程在同一时间只允许一个任务运行 |
| 特征文件 | 用于判定工程类型的标志性文件，如 settings.gradle、pubspec.yaml |

### 1.4 版本记录

| 版本 | 日期 | 变更 |
| --- | --- | --- |
| V1.0 | 2026-12-23 | 初版，确定不读取 .vscode/tasks.json，改为特征文件识别 + 固定按钮组 |
| V1.1 | 2026-12-23 | 增加右键菜单：左栏工程行右键菜单、资源管理器「用 TaskDeck 打开」注册表项，以及配套的单实例目录转发 |
| V1.2 | 2026-12-24 | 资源管理器菜单补上『文件夹空白处』一处（`Directory\Background`，传 `%V`），三处并存 |
| V1.3 | 2026-12-24 | Flutter「运行」带目标设备与真实设备查询；「运行」类动作改在独立控制台窗口里跑，输出同步抄进面板 |
| V1.4 | 2026-12-28 | 增加逐任务日志与最近 100 次任务历史；增加工程级自定义命令 |
| V1.5 | 2026-12-29 | 带「运行」动作的工程增加「重启」按钮：先停旧进程，退出收口后自动用同一条命令重跑 |
| V1.6 | 2026-12-29 | C#/.NET 增加「运行」：可运行的 `.csproj` 走 `dotnet run --project`，同时获得「重启」；类库与 `.sln` 入口不给 |
| V1.7 | 2026-12-29 | C# 拆成「运行 Debug」与「运行 Release」两枚并排，各自带独立的重启；重启只停自己那一档 |
| V1.8 | 2026-12-30 | Android「安装」按钮旁增加安装设备选择：`adb devices -l` 列设备，选中哪台就 `adb -s` 装到哪台 |

## 2 产品概述

### 2.1 背景

移动端工程日常反复执行编译、安装、打包，命令和参数基本固定，但每换一个工程就要重新确认脚本、模块与参数。VS Code 的做法是把命令写进 `.vscode/tasks.json` 由用户维护，各工程写法不统一，工具难以稳定基于它渲染界面。

### 2.2 定位

TaskDeck 是本地桌面工具。添加工程目录后，按特征文件识别工程类型，直接展示匹配的构建按钮，点击即执行命令并实时回显输出。

### 2.3 设计取舍

V1.0 不读取 tasks.json，原因有三：该文件允许注释、自定义变量与 shell 配置，完整兼容需重写 VS Code 的任务解析逻辑；文件由用户维护，同一动作在不同工程中标签、参数、工作目录差异很大；固定动作由程序统一维护命令模板，便于统一处理 Windows 批处理启动、环境缺失检查和错误提示。自定义命令以工程级配置补足特殊脚本场景，但仍不解析 VS Code 任务文件。

### 2.4 运行环境

| 项目 | 要求 |
| --- | --- |
| 操作系统 | Windows 10 1809 及以上、Windows 11，64 位 |
| 技术栈 | Rust + CPUI |
| 运行时 | 程序自带，不要求安装 .NET 或 JRE |
| 外部依赖 | JDK、Android SDK、Gradle Wrapper、Flutter SDK、ADB、.NET SDK、Rust 工具链（cargo）由工程或系统提供，程序不自带 |
| 显示 | 支持 100% 至 200% 的 DPI 缩放 |

## 3 功能范围

### 3.1 包含功能

| 编号 | 功能 | 说明 |
| --- | --- | --- |
| F-01 | 工程管理 | 添加、移除、改显示名、重新识别、在资源管理器打开 |
| F-02 | 工程识别 | 判定 Android、Flutter、C#/.NET、Rust 或未知，定位可操作模块与可执行目标 |
| F-03 | 按钮组渲染 | 按工程类型、模块能力与环境状态展示固定动作 |
| F-04 | 环境检测 | 检测 Gradle Wrapper、JDK、Android SDK、Flutter SDK、ADB、.NET SDK、cargo |
| F-05 | 任务执行 | 启动子进程，流式采集输出，记录退出码与耗时；「运行」类动作开独立控制台窗口，输出同步抄进面板 |
| F-06 | 任务控制 | 中止任务、清空控制台、复制日志（「复制全部」一键复制当前视图；正文可拖选/双击/三击选中片段，Ctrl+C 或右键「复制全部日志」复制）、查看历史任务与载入持久化日志 |
| F-07 | 状态显示 | 空闲、运行中、成功、失败、已中止 |
| F-08 | 数据持久化 | 工程列表、模块选择、窗口与分栏尺寸、运行目标、运行方式、自定义命令、任务历史 |
| F-09 | 右键菜单 | 左栏工程行右键菜单（打开目录、复制路径、修改显示名、重新识别、折叠展开、移除）；资源管理器右键「用 TaskDeck 打开」——`*\shell` 管文件、`Directory\shell` 管文件夹、`Directory\Background\shell` 管文件夹空白处（`%V`，文件取所在工程目录），菜单项的注册、更新与移除；已有窗口在跑时按单实例把路径转发过去 |
| F-10 | 设置页 | 四个分类：环境（dotnet 位置与候选、工具链只读表、同时运行任务数）、集成（资源管理器右键菜单、配置与日志路径）、外观（主题三态）、关于（版本、安装方式、检查更新）；改动即时生效，结果就地提示 |
| F-11 | 自定义命令 | 每个工程分别管理命令按钮；可配置按钮名、程序和参数，复用工程工作目录、任务调度与输出管道 |
| F-12 | 任务历史 | 将每次已启动任务的输出保存为文本日志，记录命令、工程、退出结果与耗时；可查看最近 100 次并载入日志 |
| F-13 | 安装设备 | Android 工程可在「安装」按钮旁选择目标设备（`adb devices -l` 发现），选中后 Debug 与 Release 都装到那一台；不选时仍由 Gradle 装到所有已连接设备 |

### 3.2 不包含

不解析 tasks.json、launch.json、settings.json；不提供代码编辑、断点调试、模拟器管理；不自动下载或升级 JDK、SDK、Flutter；不做签名配置与渠道上传，只生成构建产物；不支持远程构建与流水线触发。

## 4 工程识别

### 4.1 识别流程

读取根目录特征文件 → 判定类型 → Android 额外解析模块列表并标注模块能力 → 保存识别结果。识别只读文件，不执行构建命令。

### 4.2 识别规则

| 类型 | 判定条件 | 说明 |
| --- | --- | --- |
| Flutter | 根目录存在 pubspec.yaml，且文件内含顶层 flutter 节点 | 优先判定。即使存在 android 子目录的 build.gradle 也按 Flutter 处理 |
| Android | 根目录存在 build.gradle 或 build.gradle.kts，且满足任一：存在 settings.gradle / settings.gradle.kts；存在 src/main/AndroidManifest.xml | 同时存在 gradlew 或 gradlew.bat 为强信号，可直接判定 |
| C#/.NET | 根目录存在 `.csproj` 或 `.sln` | 唯一的 `.csproj` 优先，多个时用排序第一个并提示，没有 `.csproj` 时退回 `.sln` |
| Rust | 根目录存在 Cargo.toml | 解析可执行目标：`[[bin]]`、`src/bin/*.rs`、`src/bin/<名字>/main.rs`、默认的 `src/main.rs`（名字取 `[package] name`） |
| 未知 | 以上均不满足 | 只展示提示与重新识别按钮 |

判定顺序固定为 Flutter → Android → C#/.NET → Rust，避免把自带 android 子目录的 Flutter 工程误判为 Android 工程；Rust 放在 C# 之后，让同时带 `.csproj` 的混合仓库（C# 壳 + Rust 原生库）仍按 C# 处理。

### 4.3 边界与冲突

根目录只有 build.gradle 而无 settings 文件、无 src/main/AndroidManifest.xml 时，按 Android 单模块工程处理，模块即根工程。pubspec.yaml 存在但不含 flutter 节点（纯 Dart 包）时标记为未知。用户显式添加的是 Flutter 工程的 android 子目录且含 gradlew 时，按 Android 处理。工程被移动或删除时，启动阶段校验路径存在性，判定为路径失效，全部按钮置灰。

### 4.4 多模块 Android 工程

解析 settings.gradle / settings.gradle.kts 的 include 声明得到模块列表，再检查各模块构建脚本是否应用 `com.android.application` 插件。判定同时兼容三种写法：`com.android.application`、版本目录别名 `alias(libs.plugins.android.application)`（按 `android.application` 子串匹配）、以及显式声明 `applicationId`（部分工程把插件别名简写为 `alias(libs.plugins.android)`）。命中任一条即视为可安装模块，其余（library、dynamic-feature）只保留编译类动作。界面在工程卡片内提供模块下拉框：只有一个可安装模块时默认选中，多个时全列出并记忆用户选择。

### 4.5 Rust 可执行目标

Cargo 工程的构建动作统一在工程根目录执行，不区分 bin / lib。可执行目标从四处汇总、去重并按名字排序：`[[bin]]` 段的 `name`、`src/bin/*.rs` 的文件名、`src/bin/<名字>/main.rs` 的目录名，以及默认的 `src/main.rs`（目标名取 `[package] name`）。

只有一个目标时「运行」执行 `cargo run --bin <目标>`；多个目标时默认取排序第一个，并在详情区说明「N 个可执行目标，默认运行 X」；一个目标都没有（纯库、虚拟工作区）时不生成「运行」按钮并说明原因。`[package]` 缺失、只有 `[workspace]` 时按工作区处理，按钮作用于整个工作区。

### 4.6 识别失败处理

未识别出类型时不渲染构建按钮，显示已检查的特征文件清单与失败原因，并提供重新识别入口。修正工程结构后可直接重新识别。

## 5 任务按钮组

### 5.1 生成规则

按钮组由三个条件决定：工程类型决定动作集合，模块能力裁剪动作，环境检测结果决定按钮可用性。按钮显示固定中文文案（Flutter 的「运行」会带上目标，如 `运行 · windows`），悬浮提示显示完整命令行。动作集在代码中集中维护，新增动作只需增加一条模板记录。

带「运行」动作的工程（Flutter 有可跑目标、Rust 识别出可执行目标、C# 识别出可运行的 `.csproj`）在「运行」按钮右侧多一枚「重启」：先停掉当前实例，退出收口后用同一条命令自动重跑一遍，详见 §7.3.1。它是运行类动作的附属按钮，不新增动作模板。

### 5.2 Android 动作

| 按钮 | 命令 | 适用模块 | 说明 |
| --- | --- | --- | --- |
| 清理 | gradlew clean | App、Library | 删除 build 目录 |
| 编译 Debug | gradlew :模块:assembleDebug | App、Library | 产物位于模块 build/outputs 下 |
| 编译 Release | gradlew :模块:assembleRelease | App、Library | 签名按工程自身配置 |
| 安装 Debug | gradlew :模块:installDebug | 仅 App | 需连接设备；选了安装设备时改走 `adb -s <序列号> install -r -t <APK>`（见 5.2.1） |
| 安装 Release | gradlew :模块:installRelease | 仅 App | 同上 |
| 安装 Debug 并打开 | 同「安装 Debug」 | 仅 App | 安装成功后自动启动应用（见 5.2.2） |
| 安装 Release 并打开 | 同「安装 Release」 | 仅 App | 同上 |

#### 5.2.1 安装设备

「安装」这一组下面挂一行「安装设备」下拉，决定这次装到哪台机器：

- 默认「自动（全部已连接设备）」：命令仍是 `gradlew :模块:installDebug` / `installRelease`，与旧版一致，Gradle 自己装到所有已连接设备。
- 「刷新设备」按需起一次 `adb devices -l`：可用设备是 adb 报 `device` 的那些（序列号 + 型号）；`unauthorized` / `offline` 的设备也列出来并标状态，用来说明为什么少了一台。查询和 Flutter 的设备查询一样不进任务队列、不占设备车道，最多等 15 秒，超时杀进程并保留原来的选择。
- 选中某一台后命令换成 `adb -s <序列号> install -r -t <APK>`，只装那一台。AGP 的 install 任务没有选设备的入口（会装到所有已连接设备），所以有明确目标时绕开 Gradle 走 adb。
- 装的是已经生成的产物：Debug 取 `模块/build/outputs/apk/debug`，Release 取 `.../release`；优先 `<模块>-<模式>.apk`（通用包），否则取目录里排序第一个 APK，`androidTest` 包不参与。包还没生成时两枚安装按钮置灰，提示先「编译 Debug / Release」，或把安装设备改回「自动」。
- 选中的序列号按工程写进配置：重启程序、重新识别、设备暂时拔掉都留着，下拉里标「未连接」，插上后刷新即恢复。

#### 5.2.2 安装并打开

「安装 Debug 并打开 / 安装 Release 并打开」的安装部分与对应安装动作完全一致（命令、设备选择、缺 APK 禁用都一样），只在安装任务**成功（退出码 0、未被中止）后**追加一步「打开应用」；安装失败或被中止不打开。

- 包名：优先读 `<模块>/build/outputs/apk/<模式>/output-metadata.json` 的 `applicationId`（AGP 4.1+ 标准产物，已含 `applicationIdSuffix` 与 flavor 后缀）；文件缺失或没有该字段时，用 Android SDK `build-tools` 里版本号最高的 `aapt2 dump packagename <APK>`，再没有就 `aapt dump badging` 解析 `package: name='…'`。都拿不到时只报「已安装，但没法打开应用：…」，安装结果仍算成功。
- 设备：选了安装设备就只打开那一台；自动模式现场查 `adb devices -l`，对全部 `state = device` 的在线设备逐个打开。
- 启动：`adb -s <序列号> shell cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER <包名>` 取 `包名/.Activity`，再 `adb -s <序列号> shell am start -W -n <组件>`；输出含 `Status: ok`（或应用已在前台的 `delivered to currently running top-most instance`）且退出码为 0 才算成功，其余情况把 am / pm 的原始输出附在错误后面。
- 过程与结果按行写进该工程的控制台和该任务的历史日志；全部设备都失败时工程结果标为失败，否则保持成功。启动步骤不占调度车道，排队任务照常派发。
- 边界：`cmd package` 需要 Android 7.0+；解析不到启动入口直接报错，不做 `monkey` 回退。

### 5.3 Flutter 动作

Flutter 的按钮组跟着**启用的目标平台**长：平台由工程根目录的平台宿主目录判定（`android/`、`web/`、`windows/`、`ios/`、`macos/`、`linux/`，由 `flutter create` 生成），纯目录判断，不执行 `flutter config`。

| 按钮 | 命令 | 出现条件 | 说明 |
| --- | --- | --- | --- |
| 获取依赖 | flutter pub get | 总是 | 修改 pubspec.yaml 后执行 |
| 清理 | flutter clean | 总是 | 清理 build 与 .dart_tool |
| 运行 | flutter run -d <目标> | 存在 android/、web/ 或 windows/ 之一 | 按钮上写「运行 · windows」，目标可切换（见 5.3.1） |
| 重启 | 同上（先停旧进程再跑） | 同上 | 紧挨在「运行」右侧；没有实例在跑时等于再跑一次（见 7.3.1） |
| 编译 APK | flutter build apk | 存在 android/ | 默认 release，产物在 build/app/outputs/flutter-apk（debug 与 release 的包同目录） |
| 编译 AAB | flutter build appbundle | 存在 android/ | 上架用，产物在 build/app/outputs/bundle/release；调试包在 bundle/debug |
| 编译 Web | flutter build web | 存在 web/ | 产物在 build/web，两种模式同目录 |
| 编译 Windows | flutter build windows | 存在 windows/ | 产物在 build/windows/x64/runner/Release（旧版无 x64 层）；flutter run -d windows 落同层 …\runner\Debug；需 Visual Studio 的 C++ 桌面开发工作负载 |

产物按钮跟着平台与构建模式走：目录真的分模式的地方成对给出（AAB 的 `bundle/debug`、`bundle/release`，Windows 的 `runner/Debug`、`runner/Release`），debug 与 release 写进同一目录的地方只留一枚并把模式写进文案（APK 的 `flutter-apk`、Web 的 `build/web`），不为凑对而给出两个指向同一目录的按钮。

iOS / macOS / Linux 宿主目录只作为信息展示，不生成按钮（Windows 上构建不了），详情区平台一行注明「需要在对应系统上构建」。一个平台目录都没有时只保留依赖与清理，并在详情区提示先执行 `flutter create .`。

#### 5.3.1 Flutter 运行目标

「运行」始终带 `-d <目标>`：不带 `-d` 时设备多于一台，`flutter run` 会进交互式选择，而 TaskDeck 的子进程 stdin 是空的，那个提问会一直挂着。

- 默认目标：`windows/` 存在就用 `-d windows`（唯一不依赖 adb、浏览器和模拟器的目标）；否则 `web/` 存在用 `-d chrome`；只有 `android/` 时留空，按钮置灰并提示先选目标。
- 详情区「运行目标」下拉列出静态目标（`windows`、`chrome`）与 `flutter devices --machine` 查到的设备（真机 / 模拟器 serial），选中的值写进配置，重新识别工程后仍保留；平台目录被删掉的目标自动作废。
- 「刷新设备」按需起一次 `flutter devices --machine`（`--machine` 输出 JSON，只取 id / name / targetPlatform / isSupported）。查询不进队列、不占设备车道，最多等 15 秒，超时杀进程并退回静态目标；`isSupported:false` 的设备不列出。
- 设置页可开「选中工程时自动查询设备」，默认关：每个工程每次运行只自动查一次，手动「刷新设备」始终可用。
- 只有目标是 Android 设备时才要求 adb、才走设备车道；`-d windows` / `-d chrome` 是本机进程，可以和 Gradle install 并行。

### 5.4 C#/.NET 与 Rust 动作

C#/.NET 的入口是唯一的 `.csproj`（没有就用 `.sln`）；Rust 统一在工程根目录执行，不用选入口文件。

| 按钮 | C#/.NET 命令 | Rust 命令 | 说明 |
| --- | --- | --- | --- |
| 清理 | dotnet clean <入口> | cargo clean | 删除构建产物 |
| 编译 Debug | dotnet build <入口> -c Debug | cargo build | C# 产物在 bin\Debug，Rust 在 target\debug |
| 编译 Release | dotnet build <入口> -c Release | cargo build --release | Rust 产物在 target\release |
| 发布 Release | dotnet publish <入口> -c Release | — | 仅 C# |
| 运行 Debug | dotnet run --project <入口> | — | 仅 C#，只在「可运行」的工程上出现（见下） |
| 运行 Release | dotnet run -c Release --project <入口> | — | 仅 C#，同上 |
| 运行 | — | cargo run --bin <目标> | 仅 Rust，只在识别出可执行目标时出现 |
| 重启 | 同上，各档各一枚（重启 Debug / 重启 Release） | 同上（先停旧进程再跑） | 紧挨在「运行」右侧，没有实例在跑时等于再跑一次；C# 两档互不串台（见 7.3.1） |

C# 的「可运行」由 `.csproj` 的 `<OutputType>` 决定：`Exe` / `WinExe`（带 `Condition` 的写法也认）或 `Microsoft.NET.Sdk.Web` 工程给运行按钮；类库（不写 `OutputType` 时 SDK 默认就是 Library）与只找到 `.sln` 的入口不给，因为 `dotnet run` 在这两种情况下只会报 "project is not runnable"。判定在识别阶段完成，只读 csproj 头部属性、不跑 MSBuild，也不引入额外的探测进程。

`dotnet run` 不认位置参数，工程一律写成 `--project <入口>`，否则会被当成传给应用本身的参数。Debug 那枚不写 `-c`（与「编译 Debug」对齐），Release 那枚显式带 `-c Release`，起的是 `bin\Release\` 下的可执行文件。

`run -c Release` 只换构建配置，不等于发布：`PublishSingleFile`、`PublishTrimmed`、`SelfContained`、`ReadyToRun` 这些是发布阶段属性，普通 build 输出不会套用。要跑真正发布出来的单文件 exe，先「发布 Release」，再用自定义命令指向 `publish\` 里的文件。

### 5.5 命令构造规则

1. 优先使用工程自带 Gradle Wrapper：Windows 用 gradlew.bat；wrapper 缺失时按钮置灰并提示执行 `gradle wrapper`，不回退系统 gradle。
2. 工作目录固定为工程根目录，多模块通过模块前缀指定目标。
3. 程序与参数分别作为独立进程参数传入，不拼接命令行字符串，避免路径含空格出错。
4. Windows 上批处理统一通过 `cmd /c` 启动；Flutter 同理调用 flutter.bat。
5. 命令模板用占位符表示模块名，运行时替换。
6. 实际命令行在执行前写入输出面板首行，便于复现。
7. 自定义命令单独保存程序与参数，直接启动可执行文件，不将用户参数拼接到 shell 命令中；含空格的单个参数用双引号括起。

### 5.7 工程级自定义命令

详情区「自定义命令」可添加、编辑、删除当前工程的命令按钮；每条命令包含按钮名、可执行程序和参数。命令在工程构建根目录启动，继承当前进程环境，并沿用任务队列、工程互斥、输出分类和中止行为。参数支持空格分隔与双引号分组，不支持 shell 变量、管道或通配符展开；需要运行批处理时可显式将 `cmd.exe` 设为程序并自行配置 `/c` 参数。

命令配置按工程路径写入 `config.json`，未知类型工程也可配置自定义命令。无效参数（如未闭合双引号）或未填写程序 / 按钮名时不保存。

### 5.6 产物定位

任务成功且动作属于编译类时，从输出解析 `Built` 行得到产物路径，显示绝对路径与打开所在文件夹入口；解析失败不影响任务状态判定，只不显示产物信息。

详情区「产物」分组按平台给出目录入口：Android 按当前模块定位到 `build/outputs/apk/debug|release`，Flutter 分 debug / release（APK 与 Web 两种模式同目录，各留一枚，见 5.3），C#/.NET 与 Rust 分 `Debug` / `Release`。目录还没生成时退到最近的已存在上级，在状态行说明。

## 6 环境检测

| 检测项 | 检测方式 | 通过标准 | 不满足的影响 |
| --- | --- | --- | --- |
| Gradle Wrapper | 检查根目录 gradlew / gradlew.bat | 文件存在 | Android 动作置灰 |
| JDK | 执行 java -version | 退出码 0 | Android 动作置灰 |
| Android SDK | ANDROID_HOME / ANDROID_SDK_ROOT 或 local.properties 的 sdk.dir | 目录存在 | 仅警告 |
| Flutter SDK | 执行 flutter --version | 退出码 0 | Flutter 动作置灰 |
| ADB | 执行 adb version | 退出码 0 | 安装类、运行类动作置灰 |
| .NET SDK | 扫 PATH 找 dotnet，并检查同根目录下的 sdk\ 是否有版本子目录 | 文件存在且 SDK 在 | C# 动作置灰 |
| cargo | 扫 PATH 找 cargo.exe，找不到再查 %USERPROFILE%\.cargo\bin 与 CARGO_HOME\bin | 文件存在 | Rust 动作置灰 |

工程添加或重新识别后异步检测，单项超时 3 秒，超时按不满足处理。检测期间按钮禁用并标注检测中；检测完成后按结果启用或置灰，置灰按钮悬停显示缺失原因。

## 7 执行引擎

### 7.1 执行流程

检查工程路径有效 → 检查该工程无运行中任务 → 检查环境 → 生成命令 → 启动子进程 → 界面置运行中并追加输出 → 进程退出后按退出码置成功或失败并记录耗时。任一前置检查不通过则直接提示且不启动进程。

### 7.2 进程与输出

Windows 批处理入口统一经 `cmd.exe /c` 启动。标准输出与标准错误合并按行读取；先按 UTF-8 解码，失败回退 GBK，仍失败以替代字符显示。内存保留最近 5000 行，界面按不低于 100 毫秒间隔批量追加。

**两种跑法**，按动作是否常驻区分：

| 跑法 | 用于 | 进程形态 | 输出 |
| --- | --- | --- | --- |
| 管道采集 | 构建、安装、清理、发布 | `CREATE_NO_WINDOW`，stdin 丢弃 | 管道按行进面板，退出码判成功/失败 |
| 独立控制台窗口 | 「运行」类（`flutter run`、`cargo run`） | `CREATE_NEW_CONSOLE`，stdin / stdout 挂在窗口上 | 窗口里实时交互，同时经 `--tee` 抄一份进面板 |

独立窗口的存在理由：`flutter run` 的热重载（`r`）、退出（`q`）要读键盘，管道模式下 stdin 是空的，按键无处可去。窗口由 `cmd /c <临时批处理>` 拉起，批处理里 `chcp 65001` 后接 `命令 2>&1 | "<本程序>" --tee "<日志>"`：`--tee` 是 TaskDeck 自己的隐藏入口（`--tee <路径>`），把 stdin 原样写进日志并回写 stdout，所以窗口照常有输出、面板也拿得到同一份。路径经环境变量传入批处理，脚本里不出现中文路径。

面板侧由后台线程按 80 毫秒跟随日志文件，按整行转发；进程退出后再补一轮把尾巴读完才报退出码。出发前清空同一任务的旧日志，退出码、耗时、中止（`taskkill /T /F` 收掉 cmd 与它派生的整棵树）与管道模式一致。批处理与日志放在 `%TEMP%\TaskDeck\runs\job-<序号>\`，启动时整目录清一次。

设置页「运行方式」可关掉这个行为，退回纯管道：面板里一样看得到输出，但按键交互就没有了。

### 7.3 并发与互斥

互斥粒度为单个工程，运行期间该工程全部按钮禁用；不同工程允许并行，上限默认 2 个，设置页可调 1–4（调小不打断正在跑的任务，收口后按新上限补位）。唯一的例外是运行类工程的「重启」按钮：实例在跑时它反而要能点，见 §7.3.1。

超过上限、或该工程已有任务在跑时，点击不拒绝而是进入先进先出队列，任务行显示排队位次并可取消排队；任一任务收口后自动从队首补位（队首被车道或工程互斥挡住时，跳过它先跑后面的，不整队阻塞）。

需要设备的动作（安装 Debug/Release、安装并打开、真机 `flutter run`）走同一条车道：同一时刻只跑一个，避免并发 install 抢同一个 adb、`flutter run` 的日志互相污染。按设备安装（`adb -s`）也在这条车道里，两台设备之间同样串行。`flutter run -d windows` / `-d chrome` 这类本机目标不占这条车道，只受工程互斥与并行上限约束。

控制台按**工程**分栏：tab 是「全部」+ 每个出过输出的工程（按左栏顺序，同一工程跑多少次都是一个 tab）。点左栏工程、或在某工程上点动作按钮，控制台都自动切到该工程的输出；看着的工程被移除才回到「全部」，暂时没输出时停在该工程上并提示。

tab 上带执行状态：运行中显示已运行秒数、正在换进程显示「重启」、排队显示位次（`排队` / `排队 +2`），结束后显示成功 / 失败 / 已中止，失败项用警示色，扫一眼 tab 行就知道哪一路结束了、哪一路挂了。状态优先级为运行中 > 排队 > 上次结果。

「全部」里混着多个工程的输出时，每行带工程短名前缀（`[工程名] `）；只看单个工程时不加前缀。日志总量 5000 行按活跃任务数均分，单个工程下限 600 行，同一工程多轮运行共用一份预算。

中止时结束整棵进程树（Windows 使用 `taskkill /T /F`），回收 Gradle 守护进程派生的编译进程；中止只影响被点的那个任务。

#### 7.3.1 重启

只有带「运行」动作的工程有「重启」按钮，位置紧挨「运行」右侧，命令与「运行」完全相同（不是 `flutter run` 的 `R` 热重启，是整进程重启；终端窗口里的 `R` / `r` 照旧可用）。

- 实例在跑：打上重启标记 → `taskkill /T /F` 收掉整棵进程树 → 等退出事件收口 → 用同一条命令重新压进队列。重新入队仍走正常调度（排队、工程互斥、设备车道都不绕过），历史里旧的一轮记「已中止（重启）」，新一轮是独立一条。
- 一档对一枚：C# 有「运行 Debug」「运行 Release」两枚，各自跟一枚「重启 Debug」「重启 Release」，只盯自己那一档的任务；另一档在跑时按钮置灰并提示「`运行 Debug` 正在跑，等它结束再重启」，绝不顺手把另一档停掉。
- 没有实例在跑：等同于再跑一次，直接按「运行」的流程入队。
- 运行任务已在排队：只提示「已排队」，不重复入队。
- 该工程正跑着编译 / 安装 / 自定义命令：置灰并提示等它结束（同一个 `build\`、`target\` 不能两条一起踩）。
- 已请求中止、正在重启：按钮显示「重启中…」并置灰；底部运行态行与 tab 状态改显示「重启中 / 重启」。
- 手动「中止任务」「全部中止」清掉重启标记，不会自动重跑。
- 中止后 4 秒（`ABORT_TIMEOUT`）仍收不到退出事件：记「已中止」并取消重启，提示手动再点运行——旧进程可能还占着目录，硬起只会互相踩。

### 7.4 状态机

| 状态 | 进入条件 | 界面表现 | 可执行操作 |
| --- | --- | --- | --- |
| 运行中 | 进程已启动 | 显示进度与已运行时长 | 中止、重启 |
| 重启中 | 点「重启」后旧进程还没退出 | 按钮「重启中…」，tab 与运行态行显示重启 | 中止（取消重启） |
| 排队中 | 点击时容量已满或该工程在忙 | 显示排队位次 | 取消排队 |
| 成功 | 退出码 0 | 成功标识与耗时 | 查看日志、打开产物 |
| 失败 | 退出码非 0 | 失败标识与耗时，定位首个错误行 | 重新执行 |
| 已中止 | 用户中止 | 已中止标识；重启引起的中止文案为「已中止（重启）」 | 重新执行 |

### 7.5 设置页

弹窗内分「环境 / 集成 / 外观 / 关于」四页，分段切换；分类只在内存里记，重开沿用。

内容区固定高度、只有它滚动：cpui 的弹窗面板固定 512 宽且没有内置滚动与 footer，候选再多也得让「完成」留在窗口里（旧版把三块设置塞进一列，候选到六七个时底部按钮会被裁到窗口外）。

环境页尾部分两组开关：**Flutter 运行目标**（选中工程时自动查设备，默认关）与**运行方式**（「运行」开独立终端窗口，默认开）。两个都是即时写配置，关掉自动查询后「刷新设备」仍可手动查，关掉终端窗口后「运行」退回面板里直跑。

改动即时生效，没有保存 / 取消：主题与顶栏按钮同源，任务数改完立即写配置并补位，dotnet 换完立即重算全部工程环境。来源是外部副作用——右键菜单写的是注册表，无法用「取消」回滚，所以干脆不给这个错觉。底部左侧「恢复默认」按当前分类展开成具体动作（环境 → 跟随 PATH + 并行 2；外观 → 跟随系统；集成与关于不出现）。

渲染只读一份快照：打开弹窗、重新扫描、切换 dotnet 各取一次（dotnet 探测、候选扫描、工具链查找、注册表状态），打开期间不再逐帧扫盘。操作结果就地显示在按钮上方一行固定高度的提示里，关窗时最后一条回填主窗口状态栏。

### 7.6 任务历史与持久化日志

每次成功启动的预设或自定义任务都会单独写入 `logs/task-<id>.log`，文件包含实际命令、工作目录、进程输出与结束摘要；`logs/history.json` 保存工程名、动作、命令、开始时间、耗时、退出码和结果。界面按最近优先列出最近 100 次，可将选中日志载入输出面板，或打开日志目录查看 / 导出。清空当前输出面板不删除历史日志；超出 100 条时自动清除最旧条目的对应日志文件。

写日志或保存历史索引失败时，错误会显示在输出面板，不影响正在运行的进程；损坏的历史索引不会被静默覆盖。

## 8 数据与持久化

Windows 存放于 `%APPDATA%\TaskDeck\`：`config.json`（工程列表、窗口与分栏尺寸、最近选中工程、主题、dotnet 位置、同时运行的任务数、运行目标、运行方式、自定义命令）、`logs\history.json`（最近 100 次任务索引）与 `logs\task-<id>.log`（任务日志）。Debug 与 Release **共用这一份**，早期 Debug 写的 `config.debug.json` 只在主配置缺失时兜底读一次。exe 同目录或其上两级有 `.portable` 标记时，配置改放标记所在目录（`target\debug` 与 `target\release` 因此在工程根共用一份）。程序不在工程目录内写任何文件；运行窗口用的临时批处理与抄写日志写在 `%TEMP%\TaskDeck\runs\`，启动时清理。

工程记录字段：id、path、displayName、type、module、modules、lastScanAt、run_target（Flutter 运行目标）、install_device（Android 安装设备序列号）。移除工程只删除记录，不删除磁盘文件。

## 9 非功能需求

冷启动 1 秒内可交互；添加工程到识别完成不超过 500 毫秒；控制台在每秒 2000 行输出下保持可操作；空闲内存不超过 120 MB；工程路径含中文、空格、括号时识别与执行正常；关闭窗口时若有任务运行，先确认再清理进程退出。

## 10 验收标准

AC-01：标准 Android（单 App 模块）与 Flutter 工程可正确识别并显示对应按钮组。
AC-02：多模块 Android 能列出可安装模块，library 模块不出现安装类按钮。
AC-03：点击编译 Debug 后 5 秒内出现输出，结束时状态与退出码一致。
AC-04：中止后 3 秒内进程树退出，再次执行同一动作不受影响。
AC-05：移除 JDK 后 Android 按钮置灰并给出修复指引。
AC-06：重启后工程列表、模块选择、分栏尺寸完整恢复。
AC-07：工程路径含中文与空格时编译与安装均成功，日志无乱码。
AC-08：每次任务生成独立日志文件，导出内容与界面显示一致。
AC-09：带 `Cargo.toml` 的目录识别为 Rust，显示清理 / 编译 / 运行按钮；纯库工程（无 `src/main.rs`、无 bin）不出现运行按钮并说明原因。
AC-10：左栏工程行右键出菜单，六项动作各自生效，移除必须经菜单确认不误删；设置里安装资源管理器右键菜单后（`HKCU\Software\Classes\*\shell`、`Directory\shell` 与 `Directory\Background\shell`），右键文件、文件夹、文件夹空白处都出现「用 TaskDeck 打开」，点击时已有窗口则加进列表并前置、无窗口则新起一个；文件夹直接用，文件落到它所在的工程目录；重复点同一工程不会出现第二条记录；移除菜单项后注册表键不残留。
AC-11：Flutter 工程的「运行」按钮带目标（`运行 · windows`），实际命令为 `flutter run -d windows`；未装 adb 时桌面 / Web 目标仍可运行且不提示 adb；只有 `android/` 的工程在选定设备前按钮置灰并说明原因；移除 `windows/` 目录后重新识别，保存的 `windows` 目标自动作废。
AC-12：点「运行」开一个独立控制台窗口并前置，窗口里能按键（回车 / `r` / `q` 都进到子进程），同一份输出同时出现在输出面板；子进程退出后面板给出成功或失败与耗时；点「全部中止」后窗口连同 cmd、cargo、被测程序一起退出，面板记「已中止」；构建类动作不开窗口，仍在面板里跑。
AC-13：只有带「运行」的工程出现「重启」，位置在「运行」右侧；实例在跑时点它，旧窗口 / 进程树在 4 秒内退干净，随后自动开新一轮并出现在输出面板，历史多出一条「已中止（重启）」与一条新一轮；点「中止任务」后不再自动重跑；编译类动作旁边没有这枚按钮。
AC-14：`OutputType` 为 `Exe` / `WinExe` 或 Web SDK 的 `.csproj` 并排显示「运行 Debug」「运行 Release」与各自的「重启 Debug」「重启 Release」，命令分别为 `dotnet run --project <入口>` 与 `dotnet run -c Release --project <入口>`，点击后在独立终端窗口里跑起来、面板同步输出；Debug 在跑时点 Release 的重启不会停掉 Debug；类库与 `.sln` 入口不出现运行按钮但仍可清理 / 编译 / 发布。
AC-15：Android 工程「安装 Debug / 安装 Release」旁有「安装设备」下拉，点「刷新设备」列出 `adb devices -l` 看到的设备（未授权 / 离线也列出并标注）；选中一台后安装命令为 `adb -s <序列号> install -r -t <现有 APK>`，只装那一台，Debug 与 Release 各自找自己那一档的包；选「自动」时仍是 `gradlew :模块:installDebug`；包还没生成时安装按钮置灰并说明先编译；选中的序列号写进配置，重启后仍是它，设备拔掉时标「未连接」。

## 11 后续规划

V1.9：扩展 Node（package.json）工程类型。
远期：ADB 设备状态联动、只读查询流水线最近一次构建结果。
