//! 跑一条用户写的命令 / 打开一个程序。
//!
//! 自定义气泡球最终都落到这里：`command` 是用户在设置面板里填的那一行。
//! 三种情况分开处理，因为它们的"正确行为"并不一样：
//!
//! 1. 就是一个存在的 `.exe`（或任何可执行文件路径）→ **直接** spawn。
//!    走 `cmd /C` 会多出一个 cmd 窗口一闪，而且带空格的路径要额外加引号；
//! 2. 其他命令行（`notepad.exe`, `code .`, `mstsc /v:host`）→ `cmd /C`。
//!    `cmd` 负责解析引号、找 PATH 里的程序、执行 `start` 这类内建命令；
//! 3. 空 → 用户还没填，什么都不做，也不算错误。
//!
//! **不等待子进程退出**：这是托盘小工具的动作按钮，不是脚本解释器。
//! 一个 `npm run dev` 会把整个程序卡到死。

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// 不弹黑色控制台窗口。0x0800_0000 = CREATE_NO_WINDOW。
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 跑一条命令。返回 `Err` 时调用方应该弹窗告诉用户（托盘工具没人看日志）。
pub fn run(command: &str) -> Result<(), String> {
    let raw = command.trim();
    if raw.is_empty() {
        return Ok(());
    }

    let direct = Path::new(raw);
    let mut cmd = if direct.is_file() {
        let mut cmd = Command::new(direct);
        // 工作目录设成程序自己所在的目录：很多绿色软件按相对路径找自己的资源，
        // 而我们的当前目录是 zouwu 的安装目录。
        if let Some(dir) = direct.parent() {
            cmd.current_dir(dir);
        }
        cmd
    } else {
        let mut cmd = Command::new(if cfg!(windows) { "cmd.exe" } else { "sh" });
        cmd.arg(if cfg!(windows) { "/C" } else { "-c" }).arg(raw);
        cmd
    };

    // 三个标准流都丢掉：
    // - stdout/stderr 接着父进程的话，子进程的输出会写进 zouwu 自己的日志管道，
    //   长驻程序（`ping -t`）还会把管道塞满（ADR-037 就是这么卡死的）；
    // - stdin 继承的话，子进程可能抢走键盘输入。
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    // Windows：不弹黑色控制台窗口。0x0800_0000 = CREATE_NO_WINDOW。
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    match cmd.spawn() {
        Ok(child) => {
            log::info!("launched `{raw}` (pid {})", child.id());
            Ok(())
        }
        Err(err) => Err(format!("{raw}: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::{capture, run};
    use std::time::Duration;

    #[test]
    fn empty_command_is_a_no_op() {
        // 用户刚加了一颗球、还没填命令：按下去什么都不该发生。
        assert!(run("").is_ok());
        assert!(run("   ").is_ok());
    }

    #[test]
    fn capture_returns_stdout_and_gives_up_on_timeout() {
        assert_eq!(
            capture("echo zouwu", Duration::from_secs(10)).unwrap(),
            "zouwu"
        );
        assert!(capture("", Duration::from_secs(1)).is_err());
        // 卡住的脚本：超时返回，不会把启动器的 UI 线程一起带走。
        let start = std::time::Instant::now();
        assert!(capture("ping -n 20 127.0.0.1", Duration::from_millis(200)).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
        // 命令失败时给的是 stderr，而不是空串。
        assert!(
            !capture("zouwu-definitely-not-a-command", Duration::from_secs(10))
                .unwrap()
                .is_empty()
        );
    }
}

/// 跑一条命令，**等它的 stdout**（启动器的自定义指令，ADR-077）。
///
/// 在单独的线程里跑 + `recv_timeout`：脚本卡死时 UI 只是这一条结果不出来，
/// 不会冻住整个搜索框。超时后那条子进程不会被杀（拿不到句柄），它自己跑完就没了。
/// ponytail: 不杀超时的子进程；要长跑的脚本别挂到启动器上。
pub fn capture(command: &str, timeout: Duration) -> Result<String, String> {
    let raw = command.trim();
    if raw.is_empty() {
        return Err("empty command".to_string());
    }
    let (tx, rx) = mpsc::channel();
    let owned = raw.to_string();
    std::thread::spawn(move || {
        // stdout 空就拿 stderr：PS 5.1 的报错走 stderr，丢掉它用户只会看到一行空白。
        let out = capture_child(&owned).output().map(|out| {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if stdout.is_empty() {
                String::from_utf8_lossy(&out.stderr).trim().to_string()
            } else {
                stdout
            }
        });
        let _ = tx.send(out);
    });
    match rx.recv_timeout(timeout) {
        Ok(Ok(text)) => Ok(text),
        Ok(Err(err)) => Err(format!("{raw}: {err}")),
        Err(_) => Err(format!("{raw}: timeout {} ms", timeout.as_millis())),
    }
}

fn capture_child(command: &str) -> Command {
    let direct = Path::new(command);
    let mut cmd = if direct.is_file() {
        Command::new(direct)
    } else {
        let mut cmd = Command::new(if cfg!(windows) { "cmd.exe" } else { "sh" });
        cmd.arg(if cfg!(windows) { "/C" } else { "-c" })
            .arg(command);
        cmd
    };
    // stdin 丢掉：脚本不该抢键盘。stderr 收下来：stdout 空时退回去当结果。
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}
