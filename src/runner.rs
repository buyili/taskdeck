//! 任务执行：启动子进程、按行回传输出、按进程树中止。

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::thread;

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
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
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

/// 结束整棵进程树。Gradle 会派生编译进程，必须连子进程一起回收。
pub fn stop(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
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
