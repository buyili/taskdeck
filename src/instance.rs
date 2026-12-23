//! 单实例：第二次启动（从资源管理器右键菜单点目录）把路径交给已在跑的窗口。
//!
//! 主实例绑 `127.0.0.1:6767`（Debug）/ `6768`（Release），后来的实例把目录逐行写进 socket
//! 就退出；主实例收到后加进工程列表并把窗口拉到前台。端口避开 ADBTools 的 6765/6766，
//! 两个程序带各自的右键菜单项，可以同时开着。

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Mutex, OnceLock};

use cpui::Waker;

/// 界面的唤醒器：窗口不重绘时也会因为收到路径而立刻跑一帧。
static WAKER: OnceLock<Mutex<Option<Waker>>> = OnceLock::new();

fn waker_slot() -> &'static Mutex<Option<Waker>> {
    WAKER.get_or_init(|| Mutex::new(None))
}

/// 界面第一帧把 `ui.waker()` 交进来；之后每收到一个目录就唤醒一次界面。
pub fn set_waker(waker: Waker) {
    if let Ok(mut slot) = waker_slot().lock() {
        *slot = Some(waker);
    }
}

fn wake_ui() {
    if let Ok(slot) = waker_slot().lock() {
        if let Some(waker) = slot.as_ref() {
            waker.wake();
        }
    }
}

/// Debug 与 Release 分开，两份能同时开。
pub fn port() -> u16 {
    if cfg!(debug_assertions) {
        6767
    } else {
        6768
    }
}

/// 抢主实例位置。
///
/// - 返回 `Some((dirs, incoming))`：本进程当主实例，`incoming` 会陆续收到别的实例转来的目录。
/// - 返回 `None`：已有实例在跑，目录已经交出去，本进程应当直接退出。
pub fn claim(dirs: Vec<PathBuf>) -> Option<(Vec<PathBuf>, Receiver<PathBuf>)> {
    let addr = (Ipv4Addr::LOCALHOST, port());
    match TcpListener::bind(addr) {
        Ok(listener) => {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    for line in BufReader::new(stream).lines().map_while(Result::ok) {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        if tx.send(PathBuf::from(line)).is_err() {
                            return;
                        }
                        // CPUI 空闲时不重绘，得主动叫醒界面去收这条路径
                        wake_ui();
                    }
                    // 窗口可能压在别的程序后面，收到就把人叫回来。
                    bring_to_front();
                }
            });
            Some((dirs, rx))
        }
        Err(_) => {
            // 连得上说明真的是同一个程序；连不上就是端口被别的软件占了，照常启动。
            if let Ok(mut stream) = TcpStream::connect(addr) {
                for dir in &dirs {
                    let _ = writeln!(stream, "{}", dir.display());
                }
                let _ = stream.flush();
                return None;
            }
            Some((dirs, idle()))
        }
    }
}

/// 端口被别的软件占着、单实例能力用不上时，给界面一个永远空的收件箱。
pub fn idle() -> Receiver<PathBuf> {
    let (_tx, rx) = channel();
    rx
}

#[cfg(windows)]
fn bring_to_front() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumWindows(cb: extern "system" fn(isize, isize) -> i32, lparam: isize) -> i32;
        fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
        fn GetWindowTextLengthW(hwnd: isize) -> i32;
        fn IsWindowVisible(hwnd: isize) -> i32;
        fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn IsIconic(hwnd: isize) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
        fn SwitchToThisWindow(hwnd: isize, alt: i32);
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    // 按标题找窗口太脆（标题里带版本号，改个文案就找不到），直接认自己进程的第一个可见窗口。
    extern "system" fn first_visible(hwnd: isize, out: isize) -> i32 {
        unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            let mine = pid == GetCurrentProcessId();
            let visible = IsWindowVisible(hwnd) != 0;
            let titled = GetWindowTextLengthW(hwnd) > 0;
            // 只要带标题栏的窗口：IME、MSCTFIME 这些隐藏辅助窗口也是本进程的，会抢在前面
            let caption = GetWindowLongW(hwnd, -16) & 0x00C0_0000 != 0;
            if mine && visible && titled && caption {
                *(out as *mut isize) = hwnd;
                return 0; // 找到一个就停
            }
            1
        }
    }

    std::thread::spawn(move || unsafe {
        let mut found: isize = 0;
        EnumWindows(first_visible, &mut found as *mut isize as isize);
        if found == 0 {
            return;
        }
        if IsIconic(found) != 0 {
            ShowWindow(found, 9); // SW_RESTORE
        }
        SetForegroundWindow(found);
        // 前台锁（Windows 不允许后台进程抢焦点）会让上面那步无效，这个更宽松
        SwitchToThisWindow(found, 1);
    });
}

#[cfg(not(windows))]
fn bring_to_front() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_are_separate_per_channel() {
        let expected = if cfg!(debug_assertions) { 6767 } else { 6768 };
        assert_eq!(port(), expected);
        // 和 ADBTools 的 6765/6766 错开，两个程序的右键菜单可以同时用
        assert!(!matches!(port(), 6765 | 6766));
    }

    #[test]
    fn idle_receiver_is_empty() {
        let rx = idle();
        assert!(rx.try_recv().is_err());
    }
}
