//! Windows 资源管理器右键菜单「用 TaskDeck 打开」。
//!
//! 菜单项注册在 HKCU 下，不需要管理员权限，写三处：
//!
//! | 右键位置 | 注册表位置 | 传进来的路径 |
//! | --- | --- | --- |
//! | 任意文件 | `HKCU\Software\Classes\*\shell\<key>` | `%1` |
//! | 文件夹 | `HKCU\Software\Classes\Directory\shell\<key>` | `%1` |
//! | 文件夹空白处 | `HKCU\Software\Classes\Directory\Background\shell\<key>` | `%V` |
//!
//! `command` 里留占位符，Shell 把被右键的路径替换进去；程序拿这个路径找工程目录——
//! 本身是目录就用它，是文件就从它所在目录往上找最近的可识别工程根（右键 `src\main.rs`
//! 也能落到 `Cargo.toml` 那一层）。`Directory\Background`（文件夹里的空白处）没有 `%1`，
//! 用 `%V` 拿当前所在目录，于是「在某个工程目录里点空白处」也能直接加进来。
//!
//! 0.3.14 写过 `Directory\Background`，0.3.16 一度删掉，0.3.18 起恢复为正式的一处。
//!
//! Debug 与 Release 用不同的 key，能共存、互不覆盖：
//!
//! | 构建 | key | 菜单文案 |
//! | --- | --- | --- |
//! | Debug | `TaskDeck_Debug` | 用 TaskDeck (Debug) 打开 |
//! | Release | `TaskDeck` | 用 TaskDeck 打开 |
//!
//! 被点的路径不在列表里就加进去，已经在列表里就选中它。
//! 实现走 `reg.exe`（与 ADBTools 一致），子进程带 `CREATE_NO_WINDOW`，不会闪黑框。

use std::process::{Command, Stdio};

/// 菜单项都挂在 HKCU 的这个根下面，不需要管理员权限。
const REG_ROOT: &str = "HKEY_CURRENT_USER\\Software\\Classes";

/// 右键对象、它传给程序的占位符、设置页里的短名：`*` 管文件，`Directory` 管文件夹，
/// `Directory\Background` 管文件夹里的空白处（那里没有 `%1`，用 `%V` 拿当前目录）。
const SCOPES: [(&str, &str, &str); 3] = [
    ("*", "%1", "文件"),
    ("Directory", "%1", "文件夹"),
    ("Directory\\Background", "%V", "空白处"),
];

/// 当前构建模式对应的 key 与文案。
pub struct Menu {
    pub key: &'static str,
    pub label: &'static str,
    /// `Debug` / `Release`，给界面展示用。
    pub mode: &'static str,
}

pub const fn current() -> Menu {
    if cfg!(debug_assertions) {
        Menu {
            key: "TaskDeck_Debug",
            label: "用 TaskDeck (Debug) 打开",
            mode: "Debug",
        }
    } else {
        Menu {
            key: "TaskDeck",
            label: "用 TaskDeck 打开",
            mode: "Release",
        }
    }
}

impl Menu {
    /// 主菜单项（右键文件那一处）的注册表路径，带 `HKEY_CURRENT_USER\` 前缀。
    pub fn reg_path(&self) -> String {
        self.path_for(SCOPES[0].0)
    }

    fn path_for(&self, scope: &str) -> String {
        format!("{REG_ROOT}\\{scope}\\shell\\{}", self.key)
    }

    /// 去掉 `HKEY_CURRENT_USER\Software\Classes\` 前缀的注册表路径，
    /// 设置页按 460 宽排，一行放得下（`Directory\Background\shell\TaskDeck`）。
    fn short_path_for(&self, scope: &str) -> String {
        format!("{scope}\\shell\\{}", self.key)
    }

    /// 要写的每一处菜单项：注册表路径 + 传给程序的占位符。
    pub fn scopes(&self) -> Vec<(String, &'static str)> {
        SCOPES
            .iter()
            .map(|(scope, arg, _)| (self.path_for(scope), *arg))
            .collect()
    }

    /// 设置页展示用：每一处的中文短名 + 短注册表路径。
    pub fn entries(&self) -> Vec<(&'static str, String)> {
        SCOPES
            .iter()
            .map(|(scope, _, label)| (*label, self.short_path_for(scope)))
            .collect()
    }
}

/// 菜单项的注册状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// 没注册。
    Missing,
    /// 已注册；`path` 是注册表里那个 exe，`None` 表示键在但 command 空。
    Installed { path: Option<String> },
}

impl State {
    pub fn installed(&self) -> bool {
        matches!(self, State::Installed { .. })
    }

    /// 已注册的 exe 和当前 exe 不是同一个 → 建议更新（exe 被挪走了或换了构建）。
    pub fn stale(&self, exe: &str) -> bool {
        match self {
            State::Installed { path: Some(path) } => !path.eq_ignore_ascii_case(exe),
            _ => false,
        }
    }
}

/// 当前 exe 的绝对路径。
pub fn exe_path() -> String {
    std::env::current_exe()
        .map(|path| path.display().to_string())
        .unwrap_or_default()
}

/// 写进 `command` 的整条命令行。
fn command_line(exe: &str, arg: &str) -> String {
    format!("\"{exe}\" --add \"{arg}\"")
}

/// 查当前构建模式菜单项的注册状态（以 `*\shell` 那处为准）。
pub fn status() -> State {
    let menu = current();
    if let Some(command) = read_default(&format!("{}\\command", menu.reg_path())) {
        return State::Installed {
            path: quoted_path(&command),
        };
    }
    if read_default(&menu.reg_path()).is_some() {
        return State::Installed { path: None };
    }
    State::Missing
}

/// 写进 `Icon` 的图标位置。
///
/// 只写带引号的 exe 路径（0.3.14～0.3.18 早期）时资源管理器解析不出图标，菜单项前面是空的；
/// 必须写成「路径 + 逗号 + 图标序号」。路径带空格时只把路径本身引起来，`,0` 留在引号外面，
/// 否则整串会被当成文件名的一部分。
fn icon_value(exe: &str) -> String {
    if exe.contains(' ') {
        format!("\"{exe}\",0")
    } else {
        format!("{exe},0")
    }
}

/// 注册（或更新）菜单项。失败时带上出错的子键和 reg.exe 的原话。
///
/// 菜单项那层只放两个东西：默认值（菜单文案）和一个名叫 `Icon` 的**值**。0.3.18 及以前
/// 把 `Icon` 当子键写（`reg add <key>\Icon /ve`），资源管理器只认同名值，于是菜单项没图标、
/// regedit 里还多出一个可展开的 `Icon` 节点；这里先清掉那类脏子键，再按值写。
pub fn install() -> Result<(), String> {
    let menu = current();
    let exe = exe_path();
    for (key, arg) in menu.scopes() {
        let dirty = format!("{key}\\Icon");
        if read_default(&dirty).is_some() {
            let _ = run_reg(&["delete", &dirty, "/f"]);
        }
        add_default(&key, menu.label).map_err(|err| format!("{key}：{err}"))?;
        add_value(&key, "Icon", &icon_value(&exe)).map_err(|err| format!("{key}\\Icon：{err}"))?;
        add_default(&format!("{key}\\command"), &command_line(&exe, arg))
            .map_err(|err| format!("{key}\\command：{err}"))?;
    }
    refresh_shell();
    Ok(())
}

/// 删掉整棵菜单项子树（文件 / 文件夹 / 文件夹空白处三处）；没装过也算成功。
pub fn uninstall() -> Result<(), String> {
    let menu = current();
    let mut errors = Vec::new();
    let keys = menu.scopes().into_iter().map(|(key, _)| key);
    for key in keys {
        if !exists(&key) {
            continue;
        }
        let (code, output) = run_reg(&["delete", &key, "/f"]);
        if code != 0 {
            errors.push(format!("{key}：{}", output.trim()));
        }
    }
    refresh_shell();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("reg delete 失败：{}", errors.join("；")))
    }
}

/// 键或它的 `command` 子键在不在。
fn exists(key: &str) -> bool {
    read_default(key).is_some() || read_default(&format!("{key}\\command")).is_some()
}

/// 写一个子键的默认值。
fn add_default(key: &str, value: &str) -> Result<(), String> {
    let (code, output) = run_reg(&["add", key, "/ve", "/t", "REG_SZ", "/d", value, "/f"]);
    if code == 0 {
        Ok(())
    } else {
        Err(format!("reg add 退出码 {code}：{}", output.trim()))
    }
}

/// `reg add` 写一个命名值时的参数（不含最后的 `/f`），单独拆出来方便测。
fn named_value_args<'a>(key: &'a str, name: &'a str, data: &'a str) -> Vec<&'a str> {
    vec!["add", key, "/v", name, "/t", "REG_SZ", "/d", data]
}

/// 在 `key` 这一层写一个命名值（`Icon` 这种），不会建子键。
fn add_value(key: &str, name: &str, data: &str) -> Result<(), String> {
    let mut args = named_value_args(key, name, data);
    args.push("/f");
    let (code, output) = run_reg(&args);
    if code == 0 {
        Ok(())
    } else {
        Err(format!(
            "reg add /v {name} 退出码 {code}：{}",
            output.trim()
        ))
    }
}

/// 读一个命名值；键或值不存在返回 `None`。
///
/// 只给 `registry_roundtrip` 用（验证 `Icon` 是值而不是子键），所以只在测试构建里编进来，
/// 正式产物里不留这个没人调的函数。
#[cfg(test)]
fn read_value(key: &str, name: &str) -> Option<String> {
    let (code, output) = run_reg(&["query", key, "/v", name]);
    if code != 0 {
        return None;
    }
    for line in output.lines() {
        if let Some(index) = line.find("REG_SZ") {
            let value = line[index + "REG_SZ".len()..].trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// 读一个子键的默认值；键或值不存在返回 `None`。
///
/// 顺着 `winc` 也用：`App Paths\winc.exe` 的默认值就是 `winc.exe` 的完整路径，
/// 那边借这里现成的 `reg.exe` 调用和 GBK 解码，省得再写一份。
pub(crate) fn read_default(key: &str) -> Option<String> {
    let (code, output) = run_reg(&["query", key, "/ve"]);
    if code != 0 {
        return None;
    }
    // 输出形如：
    //   HKEY_CURRENT_USER\...\command
    //       (默认)    REG_SZ    "C:\path\taskdeck.exe" --add "%1"
    for line in output.lines() {
        if let Some(index) = line.find("REG_SZ") {
            let value = line[index + "REG_SZ".len()..].trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// `"C:\path\taskdeck.exe" --add "%1"` → `C:\path\taskdeck.exe`。
fn quoted_path(command: &str) -> Option<String> {
    if let Some(start) = command.find('"') {
        let rest = &command[start + 1..];
        if let Some(end) = rest.find('"') {
            return Some(rest[..end].to_string());
        }
        return None;
    }
    // 没带引号（老记录）：取第一个空格前。
    command
        .split_whitespace()
        .next()
        .map(|path| path.to_string())
}

/// 让资源管理器重新读一遍右键菜单。
///
/// `*` 那一处写完就生效，但 `Directory` 与 `Directory\Background` 两处被资源管理器缓存着：
/// 不刷新就得重启 explorer 才出现，删掉之后还会在菜单里留一条灰的死项。实测下面两步配合
/// 之后不用重启：先 `SHChangeNotify(SHCNE_ASSOCCHANGED)`（必须带 `SHCNF_FLUSHNOWAIT`），
/// 再跑一次 `ie4uinit.exe -show` 让 shell 界面刷新。任何一步失败都只当刷新失败，不影响注册。
fn refresh_shell() {
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn SHChangeNotify(event: i32, flags: u32, item1: *const u16, item2: *const u16);
        }
        const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
        const SHCNF_IDLIST: u32 = 0x0000;
        const SHCNF_FLUSHNOWAIT: u32 = 0x2000;
        unsafe {
            SHChangeNotify(
                SHCNE_ASSOCCHANGED,
                SHCNF_IDLIST | SHCNF_FLUSHNOWAIT,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
        let mut command = Command::new("ie4uinit.exe");
        crate::install::no_window(&mut command);
        let _ = command
            .arg("-show")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

/// 跑一次 `reg.exe`，返回 (退出码, 合并后的输出)。不弹黑框。
fn run_reg(args: &[&str]) -> (i32, String) {
    let mut command = Command::new("reg");
    crate::install::no_window(&mut command);
    let spawned = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    match spawned {
        Ok(out) => {
            let code = out.status.code().unwrap_or(-1);
            let mut text = decode(&out.stdout);
            text.push_str(&decode(&out.stderr));
            (code, text)
        }
        Err(err) => (-1, format!("无法运行 reg.exe：{err}")),
    }
}

/// `reg.exe` 按控制台代码页输出（中文系统是 GBK），直接当 UTF-8 读会把中文路径读成乱码，
/// 路径比较就不准了。这里按 ANSI 代码页转成 UTF-16。
#[cfg(windows)]
fn decode(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            text: *const u8,
            text_len: i32,
            out: *mut u16,
            out_len: i32,
        ) -> i32;
    }
    unsafe {
        // CP_ACP = 0：跟随系统当前 ANSI 代码页
        let need = MultiByteToWideChar(
            0,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            std::ptr::null_mut(),
            0,
        );
        if need <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut buf = vec![0u16; need as usize];
        let got = MultiByteToWideChar(
            0,
            0,
            bytes.as_ptr(),
            bytes.len() as i32,
            buf.as_mut_ptr(),
            need,
        );
        String::from_utf16_lossy(&buf[..got.max(0) as usize])
    }
}

#[cfg(not(windows))]
fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_and_release_use_different_keys() {
        let menu = current();
        assert!(menu.key.starts_with("TaskDeck"));
        assert!(menu.label.contains("用 TaskDeck"));
        assert!(menu
            .reg_path()
            .starts_with("HKEY_CURRENT_USER\\Software\\Classes\\*\\shell\\TaskDeck"));
        if cfg!(debug_assertions) {
            assert_eq!(menu.key, "TaskDeck_Debug");
        } else {
            assert_eq!(menu.key, "TaskDeck");
        }
    }

    #[test]
    fn entries_show_short_registry_names() {
        // 设置页只放短路径，前缀单独一行说明
        let menu = current();
        let entries = menu.entries();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].0, "文件");
        assert_eq!(entries[0].1, format!("*\\shell\\{}", menu.key));
        assert_eq!(entries[1].1, format!("Directory\\shell\\{}", menu.key));
        assert_eq!(entries[2].0, "空白处");
        assert_eq!(
            entries[2].1,
            format!("Directory\\Background\\shell\\{}", menu.key)
        );
        // 短路径去掉的正是这个前缀
        assert_eq!(entries[0].1, menu.reg_path()[REG_ROOT.len() + 1..].to_string());
    }

    #[test]
    fn scopes_cover_files_folders_and_background() {
        let menu = current();
        let scopes = menu.scopes();
        assert_eq!(scopes.len(), 3);
        assert_eq!(scopes[0].0, menu.reg_path());
        assert!(scopes[0].0.contains("\\Classes\\*\\shell\\"));
        assert!(scopes[1].0.contains("\\Classes\\Directory\\shell\\"));
        assert!(scopes[2].0.contains("\\Classes\\Directory\\Background\\shell\\"));
        // 文件和文件夹用 %1，文件夹空白处没有 %1，用 %V
        assert_eq!(scopes[0].1, "%1");
        assert_eq!(scopes[1].1, "%1");
        assert_eq!(scopes[2].1, "%V");
    }

    #[test]
    fn command_line_quotes_exe_and_placeholder() {
        assert_eq!(
            command_line(r"C:\Program Files\TaskDeck\taskdeck.exe", "%1"),
            r#""C:\Program Files\TaskDeck\taskdeck.exe" --add "%1""#
        );
    }

    #[test]
    fn icon_value_keeps_index_outside_quotes() {
        // 无空格：路径,0，不加引号
        assert_eq!(icon_value(r"D:\App\taskdeck.exe"), r"D:\App\taskdeck.exe,0");
        // 有空格：只引路径，,0 在引号外
        assert_eq!(
            icon_value(r"C:\Program Files\TaskDeck\taskdeck.exe"),
            r#""C:\Program Files\TaskDeck\taskdeck.exe",0"#
        );
    }

    #[test]
    fn stale_compares_ignoring_case() {
        let state = State::Installed {
            path: Some("C:\\App\\taskdeck.exe".to_string()),
        };
        assert!(!state.stale("c:\\app\\taskdeck.exe"));
        assert!(state.stale("C:\\Other\\taskdeck.exe"));
        assert!(!State::Missing.stale("whatever"));
    }

    #[test]
    fn quoted_path_takes_the_exe() {
        assert_eq!(
            quoted_path(r#""C:\Program Files\x\a.exe" --add "%1""#).as_deref(),
            Some(r"C:\Program Files\x\a.exe")
        );
        // 老记录没引号
        assert_eq!(quoted_path("C:\\a\\b.exe %1").as_deref(), Some("C:\\a\\b.exe"));
        assert_eq!(quoted_path("\"broken"), None);
    }

    #[test]
    fn named_value_args_write_a_value_not_a_subkey() {
        // 写 Icon 必须走 /v，不能是 /ve（/ve 会把它当成子键的默认值）
        let args = named_value_args("HKEY_CURRENT_USER\\x", "Icon", "D:\\a.exe,0");
        assert_eq!(
            args,
            vec![
                "add",
                "HKEY_CURRENT_USER\\x",
                "/v",
                "Icon",
                "/t",
                "REG_SZ",
                "/d",
                "D:\\a.exe,0"
            ]
        );
        assert!(!args.contains(&"/ve"));
    }

    /// 手动跑：`cargo test registry_roundtrip -- --ignored`。
    /// 会真的写 HKCU 的菜单项，跑完自己删掉，机器上不留痕。
    #[test]
    #[ignore = "会写真实注册表，手动跑"]
    fn registry_roundtrip() {
        uninstall().expect("先清掉可能存在的旧项");
        assert_eq!(status(), State::Missing);

        install().expect("注册");
        let state = status();
        assert!(state.installed());
        assert!(!state.stale(&exe_path()), "装好之后不该是过期状态");
        assert!(state.stale("C:\\nowhere\\other.exe"));
        // 三处 command 都要落好，且带各自的占位符
        for (key, arg) in current().scopes() {
            let command =
                read_default(&format!("{key}\\command")).unwrap_or_else(|| panic!("缺 command：{key}"));
            assert!(command.ends_with(&format!("--add \"{arg}\"")));
            // Icon 是这一层的值，不是子键
            let icon =
                read_value(&key, "Icon").unwrap_or_else(|| panic!("缺 Icon 值：{key}"));
            assert!(icon.ends_with(",0"), "Icon 要带序号：{icon}");
            assert!(
                read_default(&format!("{key}\\Icon")).is_none(),
                "Icon 不该是子键：{key}"
            );
        }

        uninstall().expect("移除");
        assert_eq!(status(), State::Missing);
    }
}
