//! 起帮手进程（`docs/design.md` §12）：喂标准输入、收标准输出和标准错误、轮询取消和时限。
//!
//! 引擎借系统的程序做事（`textutil`、`osascript`、`sandbox-exec` 起的渲染器、App 起的 `engine`）都走这一份。
//! 只用标准库；SIGTERM 借 `/bin/kill`。

use crate::cancel::Cancel;
use std::{
    fmt,
    io::{self, Read, Write},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

/// 一次怎么跑。
#[derive(Clone, Copy)]
pub struct Run<'a> {
    /// 写进标准输入后关上；`None` 是不给（接 `/dev/null`）。
    pub input: Option<&'a [u8]>,
    /// 每次轮询看一眼。
    pub cancel: Option<&'a Cancel>,
    /// 另一种取消（App 的停止按钮）：返回 true 就停。
    pub stop: Option<&'a (dyn Fn() -> bool + Sync)>,
    /// 最长跑多久，到了当超时停下。
    pub limit: Option<Duration>,
    /// 停下时先 SIGTERM，过了这么久还没退再杀；`None` 直接杀。
    pub grace: Option<Duration>,
    /// 标准错误一行一行先交给它（进度这类）：交回 true 的行算它收走了，不进 `stderr`。
    pub lines: Option<&'a (dyn Fn(&str) -> bool + Sync)>,
    /// 轮询间隔。
    pub poll: Duration,
}

impl Default for Run<'_> {
    fn default() -> Self {
        Self {
            input: None,
            cancel: None,
            stop: None,
            limit: None,
            grace: None,
            lines: None,
            poll: Duration::from_millis(20),
        }
    }
}

/// 跑完了（不论退出码）。
#[derive(Debug)]
pub struct Finished {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// 没跑完就停下了。停下时进程已结束、等过了（不留僵尸），已读到的输出随着交回。
#[derive(Debug)]
pub enum Stopped {
    Cancelled {
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    TimedOut {
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// 起不来（程序不在、没权限）。
    Spawn(io::Error),
    /// 等它退出时出错。
    Wait(io::Error),
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled { .. } => f.write_str("已取消"),
            Self::TimedOut { .. } => f.write_str("超时"),
            Self::Spawn(_) => f.write_str("帮手程序起不来"),
            Self::Wait(_) => f.write_str("等帮手程序退出时出错"),
        }
    }
}

impl std::error::Error for Stopped {}

/// 起 `command`，照 `run` 跑完。标准输入、输出、错误由这里接管（`command` 上设的会被换掉）。
/// Unix 上它自成一个进程组：停下时连它起的子进程一起结束（不然孙进程拿着管道，读输出会一直等）。
pub fn run(command: &mut Command, run: &Run<'_>) -> Result<Finished, Stopped> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    command
        .stdin(if run.input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(Stopped::Spawn)?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let input = run.input;
    thread::scope(|s| {
        // 喂输入和读输出各一条线程：管道满了不会两头卡住
        if let (Some(mut pipe), Some(bytes)) = (stdin, input) {
            s.spawn(move || {
                let _ = pipe.write_all(bytes);
            });
        }
        let out = s.spawn(move || read_all(stdout));
        let lines = run.lines;
        let err = s.spawn(move || match lines {
            Some(take) => read_lines(stderr, take),
            None => read_all(stderr),
        });
        let ended = poll(&mut child, run);
        // 不管怎么结束的，组里留下的都结束掉：孙进程拿着管道，读输出会一直等到它们退出
        signal(&child, "-KILL");
        let stdout = out.join().unwrap_or_default();
        let stderr = err.join().unwrap_or_default();
        match ended {
            Ok(status) => Ok(Finished {
                status,
                stdout,
                stderr,
            }),
            Err(Ended::Cancelled) => Err(Stopped::Cancelled { stdout, stderr }),
            Err(Ended::TimedOut) => Err(Stopped::TimedOut { stdout, stderr }),
            Err(Ended::Wait(e)) => Err(Stopped::Wait(e)),
        }
    })
}

enum Ended {
    Cancelled,
    TimedOut,
    Wait(io::Error),
}

fn poll(child: &mut Child, run: &Run<'_>) -> Result<ExitStatus, Ended> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) => {}
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Ended::Wait(e));
            }
        }
        let cancelled =
            run.cancel.is_some_and(Cancel::is_cancelled) || run.stop.is_some_and(|f| f());
        let timed_out = run.limit.is_some_and(|limit| start.elapsed() >= limit);
        if cancelled || timed_out {
            stop(child, run.grace, run.poll);
            return Err(if cancelled {
                Ended::Cancelled
            } else {
                Ended::TimedOut
            });
        }
        thread::sleep(run.poll);
    }
}

/// 先给整组 SIGTERM（给了 `grace` 时），过了还没退再杀它、等它退出；组里剩下的由 [`run`] 清。
fn stop(child: &mut Child, grace: Option<Duration>, poll: Duration) {
    if let Some(grace) = grace {
        signal(child, "-TERM");
        let since = Instant::now();
        while since.elapsed() < grace {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(poll);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// 发给它那一组（[`run`] 起的自成一组，连子进程一起）。
#[cfg(unix)]
fn signal(child: &Child, sig: &str) {
    let group = format!("-{}", child.id());
    let _ = Command::new("/bin/kill")
        .args([sig, "--", &group])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(unix))]
fn signal(_child: &Child, _sig: &str) {}

fn read_lines(pipe: Option<impl Read>, take: &(dyn Fn(&str) -> bool + Sync)) -> Vec<u8> {
    use std::io::BufRead;
    let mut kept = Vec::new();
    let Some(pipe) = pipe else { return kept };
    let mut reader = io::BufReader::new(pipe);
    let mut line = Vec::new();
    while matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0) {
        let text = String::from_utf8_lossy(&line);
        if !take(text.trim_end_matches(['\n', '\r'])) {
            kept.extend_from_slice(&line);
        }
        line.clear();
    }
    kept
}

fn read_all(pipe: Option<impl Read>) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        let _ = pipe.read_to_end(&mut bytes);
    }
    bytes
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn feeds_input_and_reads_both_pipes() {
        let input = vec![b'x'; 300_000]; // 比管道的缓冲大：两头都不能卡住
        let done = run(
            &mut sh("cat; echo oops >&2"),
            &Run {
                input: Some(&input),
                ..Run::default()
            },
        )
        .unwrap();
        assert!(done.status.success());
        assert_eq!(done.stdout.len(), input.len());
        assert_eq!(done.stderr, b"oops\n");
    }

    #[test]
    fn stderr_lines_can_be_taken() {
        let seen = std::sync::Mutex::new(Vec::new());
        let take = |line: &str| {
            seen.lock().unwrap().push(line.to_owned());
            line.starts_with("p:")
        };
        let done = run(
            &mut sh("echo p:1 >&2; echo real >&2; echo p:2 >&2"),
            &Run {
                lines: Some(&take),
                ..Run::default()
            },
        )
        .unwrap();
        assert_eq!(done.stderr, b"real\n");
        assert_eq!(*seen.lock().unwrap(), ["p:1", "real", "p:2"]);
    }

    #[test]
    fn leftover_background_children_do_not_hold_it_open() {
        let start = Instant::now();
        let done = run(&mut sh("sleep 20 & echo hi"), &Run::default()).unwrap();
        assert_eq!(done.stdout, b"hi\n");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn exit_code_is_not_an_error() {
        let done = run(&mut sh("exit 3"), &Run::default()).unwrap();
        assert_eq!(done.status.code(), Some(3));
    }

    #[test]
    fn times_out_and_kills() {
        let start = Instant::now();
        let got = run(
            &mut sh("echo started; sleep 30"),
            &Run {
                limit: Some(Duration::from_millis(300)),
                ..Run::default()
            },
        );
        assert!(start.elapsed() < Duration::from_secs(5));
        match got {
            Err(Stopped::TimedOut { stdout, .. }) => assert_eq!(stdout, b"started\n"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn cancel_stops_it() {
        let cancel = Cancel::new();
        let c = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(200));
            c.cancel();
        });
        let start = Instant::now();
        let got = run(
            &mut sh("sleep 30"),
            &Run {
                cancel: Some(&cancel),
                ..Run::default()
            },
        );
        assert!(matches!(got, Err(Stopped::Cancelled { .. })));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn grace_lets_it_clean_up_on_sigterm() {
        let start = Instant::now();
        let stop = move || start.elapsed() > Duration::from_millis(300); // 等 trap 设好
        let got = run(
            &mut sh("trap 'echo bye; exit 0' TERM; while :; do sleep 0.05; done"),
            &Run {
                stop: Some(&stop),
                grace: Some(Duration::from_secs(5)),
                ..Run::default()
            },
        );
        match got {
            Err(Stopped::Cancelled { stdout, .. }) => assert_eq!(stdout, b"bye\n"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn grandchild_ignoring_sigterm_does_not_hold_it_open() {
        let start = Instant::now();
        let stop = move || start.elapsed() > Duration::from_millis(300); // 等 trap 设好
        let got = run(
            &mut sh(
                "trap 'echo bye; exit 0' TERM; (trap '' TERM; exec sleep 20) & while :; do sleep 0.05; done",
            ),
            &Run {
                stop: Some(&stop),
                grace: Some(Duration::from_secs(5)),
                ..Run::default()
            },
        );
        assert!(start.elapsed() < Duration::from_secs(8));
        match got {
            Err(Stopped::Cancelled { stdout, .. }) => assert_eq!(stdout, b"bye\n"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn missing_program_is_spawn_error() {
        let got = run(&mut Command::new("/no/such/program"), &Run::default());
        assert!(matches!(got, Err(Stopped::Spawn(_))));
    }
}
