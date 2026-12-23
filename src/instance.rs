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
    use std::sync::OnceLock;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(class: *const u16, title: *const u16) -> isize;
        fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
    }

    static TITLE: OnceLock<Vec<u16>> = OnceLock::new();
    let title = TITLE.get_or_init(|| {
        let mut title = crate::version::title().encode_utf16().collect::<Vec<u16>>();
        title.push(0);
        title
    });
    // 主实例的窗口标题含版本号，和本进程一致。
    std::thread::spawn(move || unsafe {
        let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
        if hwnd != 0 {
            // SW_RESTORE = 9：最小化的窗口先还原
            ShowWindow(hwnd, 9);
            SetForegroundWindow(hwnd);
        }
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
