//! 任务执行：启动子进程、按行回传输出、按进程树中止。
//!
//! 两种跑法：
//! - `start`：管道采集，输出只进界面（构建类动作用它）。
//! - `start_console`：开独立控制台窗口，输出既在窗口里看得到，也用自带的 `--tee`
//!   抄一份到日志文件再喂回界面（会常驻、要按 r/q 的动作用它）。

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 给自己开一个新控制台窗口：stdin / stdout 都挂在那个窗口上，
/// 子进程因此能读键盘（`flutter run` 的 r / q 靠它）。
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

/// 抄日志的轮询间隔：够快能看出进度，又不至于把 CPU 烧了。
const TAIL_INTERVAL: Duration = Duration::from_millis(80);

pub enum RunEvent {
    Line(String),
    Exit(Option<i32>),
}

/// 启动命令，返回进程号与输出通道。输出在后台线程按行转发。
pub fn start(
    program: &str,
    args: &[String],
    cwd: &Path,
) -> std::io::Result<(u32, Receiver<RunEvent>)> {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 不额外弹控制台窗口，输出仍通过管道采集。
        command.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = command.spawn()?;
    let pid = child.id();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (sender, receiver) = channel();

    let out_channel = sender.clone();
    if let Some(stream) = stdout {
        thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let _ = out_channel.send(RunEvent::Line(line));
            }
        });
    }
    let err_channel = sender.clone();
    if let Some(stream) = stderr {
        thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let _ = err_channel.send(RunEvent::Line(line));
            }
        });
    }

    thread::spawn(move || {
        let status = child.wait();
        let code = status.ok().and_then(|status| status.code());
        let _ = sender.send(RunEvent::Exit(code));
    });

    Ok((pid, receiver))
}

/// 在独立控制台窗口里跑一行命令，返回进程号与输出通道。
///
/// 窗口里可以按键盘（`flutter run` 的 r 热重载、q 退出），输出同时经 `--tee`
/// 抄进 `work\run.log`，由后台线程跟着喂回界面——两边看到的是同一份。
///
/// `inner` 是已经剥掉 `cmd /c` 的那一行（见 [`crate::model::Invocation::console_command`]）。
pub fn start_console(
    inner: &str,
    cwd: &Path,
    work: &Path,
) -> std::io::Result<(u32, Receiver<RunEvent>)> {
    std::fs::create_dir_all(work)?;
    let log = work.join("run.log");
    let script = work.join("run.cmd");
    let _ = std::fs::remove_file(&log);
    // 每轮重写一遍脚本：内容只跟命令有关，不带任何本机路径
    std::fs::write(&script, console_script(inner))?;
    let exe = std::env::current_exe()?;

    let mut command = Command::new("cmd");
    command
        .arg("/c")
        .arg(&script)
        .current_dir(cwd)
        // 路径走环境变量：批处理里不出现中文，换哪台机器都不会被 codepage 咬
        .env("TD_TEE_EXE", exe)
        .env("TD_TEE_LOG", &log);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NEW_CONSOLE);
    }

    let mut child = command.spawn()?;
    let pid = child.id();
    let (sender, receiver) = channel();
    let done = Arc::new(AtomicBool::new(false));
    let exit: Arc<Mutex<Option<Option<i32>>>> = Arc::new(Mutex::new(None));

    {
        let sender = sender.clone();
        let log = log.clone();
        let done = done.clone();
        let exit = exit.clone();
        thread::spawn(move || tail(&log, &done, &exit, sender));
    }
    thread::spawn(move || {
        let code = child.wait().ok().and_then(|status| status.code());
        if let Ok(mut slot) = exit.lock() {
            *slot = Some(code);
        }
        done.store(true, Ordering::SeqCst);
    });

    Ok((pid, receiver))
}

/// 控制台窗口里跑的那段批处理。
///
/// 先切 UTF-8 代码页、打一行提示（窗口别一上来就空白，也省得以为键盘没接上），
/// 再把输出接给本程序的 `--tee`：`2>&1` 让 stderr 一起走管道，
/// `--tee` 又原样回写屏幕，所以窗口里照常滚动，日志文件里也留了一份。
fn console_script(inner: &str) -> String {
    format!(
        concat!(
            "@echo off\r\n",
            "chcp 65001>nul\r\n",
            "echo [TaskDeck] 命令跑在这个窗口里：键盘输入直接给它，关掉窗口等于中止\r\n",
            "{inner} 2>&1 | \"%TD_TEE_EXE%\" --tee \"%TD_TEE_LOG%\"\r\n"
        ),
        inner = inner
    )
}

/// 盯住日志文件：出现新行就转发；进程退出后再补一轮，把尾巴读完才发 `Exit`。
///
/// 文件是 cmd 那边建的，启动瞬间可能还不存在，所以整轮循环都容忍打不开。
fn tail(log: &Path, done: &AtomicBool, exit: &Mutex<Option<Option<i32>>>, tx: Sender<RunEvent>) {
    let mut file: Option<File> = None;
    let mut pending: Vec<u8> = Vec::new();
    loop {
        if file.is_none() {
            file = File::open(log).ok();
        }
        let mut fresh = false;
        if let Some(handle) = file.as_mut() {
            let mut chunk = [0u8; 8192];
            loop {
                match handle.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => {
                        fresh = true;
                        pending.extend_from_slice(&chunk[..read]);
                    }
                    Err(_) => break,
                }
            }
        }
        // 按整行切：没收尾的半行留到下一轮，免得把一行劈成两条
        while let Some(at) = pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = pending.drain(..=at).collect();
            let _ = tx.send(RunEvent::Line(trim_line(&line)));
        }
        if done.load(Ordering::SeqCst) && !fresh {
            if !pending.is_empty() {
                let _ = tx.send(RunEvent::Line(trim_line(&pending)));
                pending.clear();
            }
            let code = exit.lock().ok().and_then(|slot| *slot).flatten();
            let _ = tx.send(RunEvent::Exit(code));
            return;
        }
        thread::sleep(TAIL_INTERVAL);
    }
}

fn trim_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches(['\r', '\n'])
        .to_string()
}

/// `--tee <日志>` 的实现：stdin 原样抄一份进日志、一份回 stdout。
///
/// Windows 没有 tee 命令，管道里用自己干这活最省事：起进程开销为零，
/// 编码也不会被别的工具的代码页二次转码。
/// 上屏走 `CONOUT$` 而不是继承来的 stdout：本程序是 GUI 子系统，被 cmd 放进
/// 管道的右半边时**连控制台都没附着**（stdout 写入会假装成功、字全丢），
/// 日志里有内容、窗口却一片空白。所以先贴到父进程（cmd）的控制台上再取屏幕缓冲区。
fn console_screen() -> Option<File> {
    OpenOptions::new().write(true).open("CONOUT$").ok()
}

/// 贴到父进程（cmd）的控制台上，好让 `CONOUT$` 指向那个窗口。
///
/// 有个坑：`AttachConsole` 会把进程的标准句柄换成控制台的，管道给的 stdin 就这么丢了，
/// 于是「读 stdin」永远等不到东西。所以先把管道句柄复制一份，贴完再塞回 STD_INPUT。
#[cfg(windows)]
fn attach_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(which: u32) -> isize;
        fn SetStdHandle(which: u32, handle: isize) -> i32;
        fn AttachConsole(pid: u32) -> i32;
        fn GetCurrentProcess() -> isize;
        fn DuplicateHandle(
            process: isize,
            source: isize,
            target: isize,
            out: *mut isize,
            access: u32,
            inherit: i32,
            options: u32,
        ) -> i32;
    }
    const STD_INPUT_HANDLE: u32 = 0xFFFF_FFF6;
    const DUPLICATE_SAME_ACCESS: u32 = 0x0000_0002;
    unsafe {
        let pipe = GetStdHandle(STD_INPUT_HANDLE);
        let mut copy: isize = 0;
        let copied = DuplicateHandle(
            GetCurrentProcess(),
            pipe,
            GetCurrentProcess(),
            &mut copy,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        );
        AttachConsole(u32::MAX);
        if copied != 0 {
            SetStdHandle(STD_INPUT_HANDLE, copy);
        } else if pipe != 0 {
            SetStdHandle(STD_INPUT_HANDLE, pipe);
        }
    }
}

pub fn tee(log: &Path) -> std::io::Result<()> {
    let mut file = OpenOptions::new().create(true).append(true).open(log)?;
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let screen = match console_screen() {
        Some(screen) => Some(screen),
        #[cfg(windows)]
        None => {
            attach_parent_console();
            console_screen()
        }
        #[cfg(not(windows))]
        None => None,
    };
    match screen {
        Some(mut screen) => copy_through(&mut input, &mut file, &mut screen),
        // 连父进程也没有控制台（比如被别的工具当过滤器用）时，照旧写 stdout
        None => {
            let mut stdout = std::io::stdout();
            copy_through(&mut input, &mut file, &mut stdout)
        }
    }
}


/// [`tee`] 的正文：读到多少抄多少，日志和屏幕各一份。抽出来才好在单测里喂假输入输出。
///
/// 按块转发而不是按行：`print!` 出来还没换行的提示语（`> `、进度）要立刻出现，
/// 卡在行缓冲里会让交互式命令看着像死掉了。
fn copy_through(
    input: &mut impl Read,
    log: &mut impl Write,
    out: &mut impl Write,
) -> std::io::Result<()> {
    let mut buffer = [0u8; 4096];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                let _ = log.write_all(&buffer[..read]);
                let _ = log.flush();
                // 窗口被关掉时写 stdout 会失败：别再读了，让上游尽快收工
                if out.write_all(&buffer[..read]).is_err() {
                    break;
                }
                let _ = out.flush();
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// 清掉上一轮留下的抄写目录（`%TEMP%\TaskDeck\runs`）：启动时调一次，
/// 里面只剩已经不存在的任务的日志。
pub fn clean_work(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

/// 结束整棵进程树。Gradle 会派生编译进程，必须连子进程一起回收。
pub fn stop(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).output();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_script_turns_on_utf8_and_pipes_through_tee() {
        let script = console_script("flutter.bat run -d windows");
        assert!(script.contains("chcp 65001"), "中文输出要靠 65001：{script}");
        assert!(
            script.contains("[TaskDeck] 命令跑在这个窗口里"),
            "窗口一上来要有行提示，免得以为键盘没接上：{script}"
        );
        assert!(
            script.contains("flutter.bat run -d windows 2>&1 | \"%TD_TEE_EXE%\" --tee \"%TD_TEE_LOG%\""),
            "stderr 要并进管道、再抄一份：{script}"
        );
        // 路径不进脚本，全走环境变量
        assert!(!script.contains('\\'), "脚本里不该出现具体路径：{script}");
    }

    #[test]
    fn tee_copies_every_byte_to_both_sides() {
        // 没有换行的提示语也要照抄，别等凑够一行才出去
        let mut input = std::io::Cursor::new(b"first\r\nsecond\nprompt> ".to_vec());
        let mut log: Vec<u8> = Vec::new();
        let mut screen: Vec<u8> = Vec::new();
        copy_through(&mut input, &mut log, &mut screen).expect("抄一遍");
        assert_eq!(log, b"first\r\nsecond\nprompt> ".to_vec());
        assert_eq!(screen, log);
    }

    #[test]
    fn trim_line_drops_crlf_and_keeps_text() {
        assert_eq!(trim_line(b"hello\r\n"), "hello");
        assert_eq!(trim_line(b"hello\n"), "hello");
        assert_eq!(trim_line(b"\xe4\xb8\xad"), "中");
    }
}


