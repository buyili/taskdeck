# TaskDeck 页面状态机

## 核心约束

- 单个工程：同一时刻最多一个任务在运行。
- 不同工程：允许并行运行，上限默认 2 个，设置页可调 1–4。
- 超过上限或该工程已有任务在跑：点击不拒绝，进队列（先进先出），行上显示排队位次；
  任一任务收口后自动从队首补位，队首被挡住时跳过它先跑后面的。
- 需要设备的任务（安装 / 真机运行）走同一条车道，同一时刻只跑一个；
  `flutter run -d windows` / `-d chrome` 是本机进程，不占这条车道。
- 「运行」类动作开独立控制台窗口，键盘输入归窗口；中止按进程树收掉窗口，
  状态仍按退出码落到成功 / 失败 / 已中止。
- 全局状态只用于统计与提示，不跨工程锁死按钮。

## 状态定义

### 全局状态

| 状态 | 含义 |
| --- | --- |
| G_Idle | 无任何任务运行 |
| G_Running | 至少一个任务运行中 |

### 工程状态

| 状态 | 含义 |
| --- | --- |
| P_Unselected | 未选中 |
| P_Checking | 识别 / 环境校验中 |
| P_Ready | 已选中，识别成功，环境通过 |
| P_EnvWarn | 已选中，识别成功，依赖缺失 |
| P_IdentifyFail | 已选中，无法识别 |
| P_Running | 该工程正在执行任务 |
| P_Queued | 已排进队列，等空位或等本工程前一个任务收口 |
| P_Success | 上次任务成功 |
| P_Failed | 上次任务失败 |
| P_Aborted | 上次任务被用户中止 |

## 事件

| 事件 | 来源 |
| --- | --- |
| E_SelectProject | 点击列表项 |
| E_RefreshProject | 重新识别（单个 / 全部） |
| E_ChangeModule | 切换 Android 模块 |
| E_ChangeInstallDevice | 切换 Android 安装设备（下拉选「自动」或某一台） |
| E_RefreshInstallDevices | 点「刷新设备」，起一次 `adb devices -l` |
| E_ClickTask | 点击任务按钮 |
| E_ClickStop | 请求中止 |
| E_StopConfirmed | 确认中止 |
| E_ProcessExitOk | 进程退出码为 0 |
| E_ProcessExitErr | 退出码非 0 |
| E_ProcessAborted | 进程被中止 |
| E_AddProject | 添加工程 |
| E_RemoveProject | 移除工程 |
| E_OpenRowMenu | 左栏工程行右键 |
| E_RowMenuAction | 选中右键菜单里的项（打开目录 / 复制路径 / 修改显示名 / 重新识别 / 折叠 / 移除） |
| E_RenameProject | 修改显示名确认 |
| E_IncomingDir | 资源管理器右键菜单转来的目录（第二个实例把路径交给已开的窗口） |
| E_ShellMenuToggle | 设置里安装 / 更新 / 移除资源管理器右键菜单 |
| E_AppStart | 启动加载配置 |

## 主流转路径

1. 选中可用工程并正常执行
   `P_Unselected` → E_SelectProject → `P_Checking` → `P_Ready`
   → E_ClickTask → `P_Running`（全局 `G_Idle → G_Running`）
   → E_ProcessExitOk → `P_Success` →（无其他运行任务）`G_Idle`

2. 运行中手动中止
   `P_Running` → E_ClickStop → 弹出确认
   - 取消：保持 `P_Running`
   - 确认：E_StopConfirmed → 终止进程树 → `P_Aborted`

3. 进程异常退出
   `P_Running` → E_ProcessExitErr → `P_Failed`

4. 识别失败
   `P_Unselected` → E_SelectProject → `P_Checking` → `P_IdentifyFail`

5. 识别成功但环境缺失
   `P_Unselected` → E_SelectProject → `P_Checking` → `P_EnvWarn`

6. 切换模块（仅 Android 多模块）
   `P_Ready / P_EnvWarn` → E_ChangeModule → `P_Checking` → `P_Ready / P_EnvWarn / P_IdentifyFail`

7. 切换其他工程，原任务继续
   工程 A 保持 `P_Running`；工程 B 按识别结果进入对应状态；全局保持 `G_Running`

8. 右键菜单转发目录（单实例）
   `G_Idle / G_Running` → E_IncomingDir → 目录已在列表：选中该工程，状态行「已在列表中」；
   不在列表：写入列表并识别（同 E_AddProject），状态行给出识别结果。窗口同时被拉到前台。
   收路径时界面可能空闲未重绘，靠 `ui.waker()` 唤醒一帧再处理。

9. 选择安装设备（仅 Android）
   `P_Ready / P_EnvWarn` → E_RefreshInstallDevices → 起一次 `adb devices -l`（后台子进程，
   不进队列、不占设备车道、不改变工程状态）→ 结果落地：`P_Ready / P_EnvWarn` 不变，
   「安装设备」下拉多出设备项，状态行给出查到几台 / 为什么没有。
   → E_ChangeInstallDevice（选中某一台或改回「自动」）→ 写配置，状态与按钮不变；
   选中设备后若对应模式的 APK 还没生成，两枚安装按钮进入禁用并提示先编译。

## 状态跳转表

| 当前状态 | 事件 | 目标状态 | 行为 |
| --- | --- | --- | --- |
| P_Unselected | E_SelectProject | P_Checking | 异步识别 + 环境校验 |
| P_Checking | 识别完成且环境通过 | P_Ready | 渲染按钮组 |
| P_Checking | 识别完成但依赖缺失 | P_EnvWarn | 渲染按钮组并置灰 |
| P_Checking | 识别失败 | P_IdentifyFail | 显示失败原因 |
| P_Ready | E_ClickTask | P_Running | 启动子进程，输出首行写命令行 |
| P_Ready | E_ClickTask（容量已满 / 本工程在忙） | P_Queued | 入队，行上显示排队位次 |
| P_EnvWarn | E_ClickTask（可用按钮） | P_Running | 同上 |
| P_EnvWarn | E_ClickTask（禁用按钮） | 不变 | 无响应 |
| P_Queued | 空出位置且车道允许 | P_Running | 从队列补位，记开始时间 |
| P_Queued | E_CancelQueue | P_Ready | 从队列摘掉，恢复按钮 |
| P_Ready / P_EnvWarn | E_ChangeInstallDevice | 不变 | 写配置；选中设备而 APK 未生成时安装按钮置灰 |
| P_Ready / P_EnvWarn | E_RefreshInstallDevices | 不变 | 后台查 `adb devices -l`，只更新下拉与说明 |
| P_Running | E_ProcessExitOk | P_Success | 记录耗时，解析产物 |
| P_Running | E_ProcessExitErr | P_Failed | 定位首个错误行 |
| P_Running | E_StopConfirmed | P_Aborted | 终止该任务的进程树，其它任务不受影响 |
| P_Success / P_Failed / P_Aborted | E_ClickTask | P_Running | 清除上次结果标记 |
| 任意 | E_RefreshProject | P_Checking | 重新识别 |
| 任意 | E_RemoveProject | （移除） | 若运行中先中止再移除 |

## 弹窗状态机

### 中止确认

`Modal_Closed` → E_ClickStop → `Modal_StopConfirmOpen`
- 确认：E_StopConfirmed，关闭弹窗
- 取消：关闭弹窗，维持 `P_Running`

### 添加工程

`Modal_Closed` → E_AddProject → `Modal_AddOpen`
- 确认：写入列表并识别，关闭弹窗
- 取消：不改动，关闭弹窗

### 选择工程目录（叠在添加工程之上）

`Modal_AddOpen` → E_BrowseDir → `Modal_PickerOpen`
- 浏览：E_PickerEnter（双击行 / 回车唯一结果 / 点常用工作区 / 点面包屑上级）
  → `dir` 切换，`query` 清空，列表重算
- 上退：盘符根上 E_PickerUp → `Modal_Computer`（列所有盘符），这一层不再有上级，
  也不给「选择此目录」；双击盘符回到该盘的目录层
- 搜索：E_PickerQuery 有词 → 在「当前目录 + 常用工作区」里递归按目录名找
  （词里带 `\` 时连整条路径一起比）；词清空 → 回到当前目录子目录列表
- 固定：E_PickerPinCurrent → 当前目录插到 `recent_dirs` 最前（去重、上限 8，写配置）
- 移除：E_PickerUnpin（右键常用工作区胶囊）→ 从 `recent_dirs` 移除并写配置
- 确认：E_PickConfirm → 回填「工程目录」、显示名为空时取目录名、`recent_dirs` 记该目录，
  关闭选择器，回到 `Modal_AddOpen`
- 取消：关闭选择器，回到 `Modal_AddOpen`，不改动
- 在添加工程里取消：一并关闭选择器

### 设置

`Modal_Closed` → 打开设置 → `Modal_SettingsOpen`（取一次快照：dotnet 探测、工具链查找、注册表状态）
- 切分类：只切页面，不改配置；分类记在内存里，重开沿用
- 换 dotnet（点候选 / 选择… / 跟随 PATH）：写配置 → 重算全部工程环境 → 只重测 dotnet，不重扫候选
- 改任务数：写配置并补位排队任务；调小不打断在跑的，收口后按新上限走
- 改主题：立刻 `set_appearance` 并写配置，与顶栏按钮同源
- 安装 / 更新 / 移除右键菜单：写 / 删 HKCU 后重查状态，结果就地提示
- 恢复默认：按当前分类展开成上面的动作，再走同一套落地路径
- 检查更新：关设置、开更新窗口，两个弹窗不叠着开
- 完成（或 Esc / 点遮罩）：关窗，最后一条提示回填主窗口状态栏

### 修改显示名

`Modal_Closed` → E_RowMenuAction（修改显示名…）→ `Modal_RenameOpen`
- 确认（回车 / 保存）：改 `display_name`（空则回退目录名）、写配置、关闭弹窗
- 取消：不改动，关闭弹窗
- 只能从顶层工程行打开；分组带出的子工程在菜单里是禁用项

### 左栏右键菜单

不是模态框：`ui.context_menu` 附着在行上，点菜单外、Esc 或选中任一项即关。
选中项后按 E_RowMenuAction 分派，「移除工程」是菜单最后一项（红字），
分组带出的子工程不可单独移除。

### 资源管理器右键菜单

不属于界面状态机：注册表项（`HKCU\Software\Classes\*\shell\<key>` 管文件、`…\Directory\shell\<key>` 管文件夹、`…\Directory\Background\shell\<key>` 管文件夹空白处）
由 E_ShellMenuToggle 写入 / 删除，Windows 由它拉起 `taskdeck.exe --add "<路径>"`（右键的是文件，程序先落到
该文件所在的工程目录；右键的是文件夹就直接用它），之后走 E_IncomingDir / E_AddProject。

## 边界规则

1. 切换选中工程不中止其他工程运行中的任务。
2. 移除运行中的工程：先中止，再移除记录（不删磁盘文件）。
3. 关闭窗口时若存在运行任务，先确认再清理进程。
4. 识别与环境校验异步执行，期间界面为 `P_Checking`，不阻塞其他工程操作。
5. 任务中止与失败分开统计，状态颜色区分（失败红、中止灰）。
