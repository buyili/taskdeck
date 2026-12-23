# 资源管理器右键菜单：注册表写法（可复制到别的项目）

给一个 exe 加「用 XXX 打开」的右键菜单，不需要管理员权限，全部写在 `HKCU`。
下面这份是 TaskDeck 实际在用的写法，复制到别的项目时把 `<App>`、`<exe 路径>`、文案换掉即可。

## 1. 三个位置

| 右键对象 | 注册表位置 | 传给程序的占位符 |
| --- | --- | --- |
| 任意文件 | `HKCU\Software\Classes\*\shell\<App>` | `%1` |
| 文件夹 | `HKCU\Software\Classes\Directory\shell\<App>` | `%1` |
| 文件夹空白处 | `HKCU\Software\Classes\Directory\Background\shell\<App>` | `%V` |

`Directory\Background` 没有 `%1`，只能用 `%V`（当前所在目录）。
Debug 与正式版用不同的 `<App>` 即可共存、互不覆盖：正式版 `TaskDeck`、Debug `TaskDeck_Debug`。

## 2. 每个键下面放什么

菜单项那层（`…\shell\<App>`）只放两个东西：**默认值**和一个名为 `Icon` 的**值**；命令行放在 `command` 子键的默认值里。

| 位置 | 值名 | 内容 |
| --- | --- | --- |
| `…\shell\<App>` | `(默认)` | 菜单文案，例如 `用 TaskDeck 打开` |
| `…\shell\<App>` | `Icon` | `<exe 路径>,0`（逗号加图标序号） |
| `…\shell\<App>\command` | `(默认)` | `"<exe 路径>" --add "%1"` |

三条硬规则：

1. **`Icon` 是值，不是子键。** 用 `reg add <键> /v Icon`，别用 `/ve` 写到 `<键>\Icon` 上——那样会生成一个名叫 Icon 的子键，资源管理器不认，菜单项没有图标。
2. **`Icon` 必须带 `,0`。** 只写路径时 Shell 取不出图标；路径带空格时把引号只包路径、`,0` 留在引号外：`"C:\Program Files\App\app.exe",0`。
3. **ico 里的小尺寸要存 DIB。** 16/24/32/48 走 PNG 的 ico 在旧式菜单里取不出小图标（菜单项前面空白），256 用 PNG 即可。参考 `scripts/make-icon.ps1`。

## 3. 可直接用的 .reg（把占位符换成真实值）

```reg
Windows Registry Editor Version 5.00

; 文件
[HKEY_CURRENT_USER\Software\Classes\*\shell\TaskDeck]
@="用 TaskDeck 打开"
"Icon"="D:\\Apps\\TaskDeck\\taskdeck.exe,0"

[HKEY_CURRENT_USER\Software\Classes\*\shell\TaskDeck\command]
@="\"D:\\Apps\\TaskDeck\\taskdeck.exe\" --add \"%1\""

; 文件夹
[HKEY_CURRENT_USER\Software\Classes\Directory\shell\TaskDeck]
@="用 TaskDeck 打开"
"Icon"="D:\\Apps\\TaskDeck\\taskdeck.exe,0"

[HKEY_CURRENT_USER\Software\Classes\Directory\shell\TaskDeck\command]
@="\"D:\\Apps\\TaskDeck\\taskdeck.exe\" --add \"%1\""

; 文件夹空白处
[HKEY_CURRENT_USER\Software\Classes\Directory\Background\shell\TaskDeck]
@="用 TaskDeck 打开"
"Icon"="D:\\Apps\\TaskDeck\\taskdeck.exe,0"

[HKEY_CURRENT_USER\Software\Classes\Directory\Background\shell\TaskDeck\command]
@="\"D:\\Apps\\TaskDeck\\taskdeck.exe\" --add \"%V\""
```

`.reg` 里反斜杠双写、内层引号写成 `\"`；导入前把路径换成目标机器上的真实位置，否则菜单项指向不存在的 exe。

## 4. 用命令注册（脚本 / 程序里调）

```bat
reg add "HKCU\Software\Classes\*\shell\TaskDeck" /ve /t REG_SZ /d "用 TaskDeck 打开" /f
reg add "HKCU\Software\Classes\*\shell\TaskDeck" /v Icon /t REG_SZ /d "D:\Apps\TaskDeck\taskdeck.exe,0" /f
reg add "HKCU\Software\Classes\*\shell\TaskDeck\command" /ve /t REG_SZ /d "\"D:\Apps\TaskDeck\taskdeck.exe\" --add \"%1\"" /f
```

程序里调 `reg.exe` 的两点注意：

- 加 `CREATE_NO_WINDOW`（`0x08000000`），否则每次注册都会闪一下黑框。
- `reg.exe` 按控制台代码页输出（中文系统是 GBK），读它的输出要用 `MultiByteToWideChar(CP_ACP)` 转，直接当 UTF-8 会读成乱码。

## 5. NSIS 安装 / 卸载段

```nsis
; 安装后登记（放到顶级 exe 目录）
WriteRegStr HKCU "Software\Classes\*\shell\${APPID}" "" "用 ${APPNAME} 打开"
WriteRegStr HKCU "Software\Classes\*\shell\${APPID}" "Icon" "$INSTDIR\${EXENAME},0"
WriteRegStr HKCU "Software\Classes\*\shell\${APPID}\command" "" '"$INSTDIR\${EXENAME}" --add "%1"'
; Directory、Directory\Background 同上，占位符分别用 %1 / %V

; 卸载段
DeleteRegKey HKCU "Software\Classes\*\shell\${APPID}"
DeleteRegKey HKCU "Software\Classes\Directory\shell\${APPID}"
DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\${APPID}"
```

## 6. 装完/删完让资源管理器立刻认

`*`（文件）那一处写完通常就生效；`Directory` 和 `Directory\Background` 会被 Shell 缓存，不刷新就得重启 explorer，删掉后还会留一条灰色死项。实测这两步配合即可，不用重启：

```c
// 必须带 SHCNF_FLUSHNOWAIT(0x2000)，不带时实测不生效
SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST | SHCNF_FLUSHNOWAIT, NULL, NULL);
```

再跑一次 `ie4uinit.exe -show`（隐藏窗口）让 shell 界面刷新。

## 7. 坑清单

- Win11 默认的新式右键菜单不显示这类旧式动词，要点「显示更多选项」（Shift+F10 也会先出新式菜单）。菜单项不存在别急着怀疑注册表。
- 从菜单启动的进程拿到的是 `%1` / `%V` 展开后的完整路径，**带引号整体传入**；程序解析时要么接受裸路径，要么统一加 `--add`（TaskDeck 用后者，语义更明确，也不和将来的其他参数打架）。
- exe 挪位置后菜单项不会自愈：读回 `command` 里的 exe 与当前 exe 比较，不一致就提示用户重新注册（TaskDeck 的 `stale()`）。
- 不同构建用不同键名（`<App>` / `<App>_Debug`），安装/卸载只动自己那一条，避免调试版把正式版覆盖掉。
- 注册表改完用 `reg query "HKCU\Software\Classes\*\shell\<App>" /s` 自检：应该看到 `Icon` 是 `REG_SZ` 值行，且**没有** `Icon` 子键段。
