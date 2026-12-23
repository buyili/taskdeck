# TaskDeck

Android / Flutter 工程的构建操作台。添加工程目录后自动识别类型，直接给出编译、安装、打包按钮，点击即执行命令并实时输出日志。

不做 VS Code 任务文件的解析，命令由程序内置模板维护，稳定可控。

## 技术栈

- Rust（edition 2021）
- [CPUI](https://crates.io/crates/cpui) 0.2.1：CPU 渲染的即时模式 UI，无 GPU 依赖
- 目标平台：Windows 10 1809+ / Windows 11

## 目录结构

```
TaskDeck/
├── Cargo.toml
├── docs/
│   ├── spec.md            功能规格说明书
│   ├── ui-wireframe.md    界面线框图
│   └── state-machine.md   页面状态机
└── src/
    ├── main.rs      程序入口、窗口参数
    ├── app.rs       三栏布局、状态与交互
    ├── model.rs     工程、模块、动作与命令模板
    ├── detector.rs  工程识别（特征文件 + 模块扫描）
    ├── env.rs       环境检测（wrapper / java / flutter / adb / SDK）
    ├── runner.rs    子进程启动、输出回传、进程树中止
    └── store.rs     配置持久化
```

## 运行

```powershell
cargo run
```

发布构建：

```powershell
cargo build --release
# 产物：target\release\taskdeck.exe
```

## 已实现

- 工程管理：添加（文件夹选择器）、移除、刷新识别、搜索过滤
- 工程识别：Flutter（pubspec.yaml 含 flutter 节点）优先，其次 Android（Gradle + settings 或 AndroidManifest），其余标记未知
- 多模块 Android：解析 settings.gradle 的 include，按 `com.android.application` 标记可安装模块，界面可切换目标模块
- 按钮组：Android（清理 / 编译 Debug / 编译 Release / 安装 Debug / 安装 Release）、Flutter（获取依赖 / 清理 / 运行 / 编译 APK / 编译 AAB），Library 模块自动隐藏安装类按钮
- 环境检测：Gradle Wrapper、JDK、Android SDK、Flutter、ADB，缺失时按钮置灰并给出说明
- 任务执行：`cmd /c gradlew.bat …`、`cmd /c flutter.bat …`，标准输出与标准错误合并按行回显，错误行标红，退出码判定成功/失败
- 单工程互斥：同一工程同一时间只跑一个任务，其他工程不受影响
- 中止：`taskkill /T /F` 结束整棵进程树
- 持久化：`%APPDATA%\TaskDeck\config.json` 保存工程列表、选中模块、分栏尺寸、主题
- 快捷键：Ctrl+O 添加工程，F5 重新识别，Ctrl+L 清空输出

## 待办

- GBK 输出兜底（目前按 UTF-8 有损解码，中文 Windows 下 Gradle 的中文提示可能乱码）
- 自定义命令面板与任务历史
- 环境路径手动指定（设置页）
- 产物路径解析与「打开所在文件夹」
- 打包脚本（NSIS / 绿色包）与图标
- 任务日志落盘与导出
