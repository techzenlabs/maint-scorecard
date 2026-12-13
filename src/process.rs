//! Running an external program with a deadline and a cap on what it may write.
//!
//! Both bounds are spent while the program runs: the reader stops at the cap and the program is
//! killed, rather than the output being measured after it has all been buffered. The deadline
//! covers the program's pipes as well as its exit, since a process it started can hold them open
//! after it exits, and the program runs in a process group of its own, so a deadline stops what it
//! started too.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process_group};

use crate::error::Refusal;

/// How long a program may run and how much it may print to stdout.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub timeout: Duration,
    pub max_stdout: u64,
}

/// stderr is kept for the refusal message only, so it gets a small fixed cap.
const MAX_STDERR: u64 = 64 * 1024;
const POLL: Duration = Duration::from_millis(10);

/// A finished program: its exit code (None when a signal ended it) and its output.
#[derive(Debug)]
pub struct Done {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// Run `program` with `args` in `cwd`, feeding `stdin` when given, and return what it printed.
///
/// Refuses when the program cannot start, when it or anything holding its pipes runs past
/// `limits.timeout`, and when it writes more than `limits.max_stdout` bytes. The exit code is
/// returned, not judged: see [`run_ok`].
pub fn run<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    cwd: Option<&Path>,
    stdin: Option<Vec<u8>>,
    limits: Limits,
) -> Result<Done, Refusal> {
    let shown = describe(args);
    let mut command = Command::new(program);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    command.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let started = Instant::now();
    let mut child = command.spawn().map_err(|source| Refusal::Spawn {
        program: program.to_owned(),
        source,
    })?;
    let feeder = stdin.and_then(|bytes| {
        child.stdin.take().map(|mut pipe| {
            // A write error means the program exited early; its exit code says why.
            thread::spawn(move || drop(pipe.write_all(&bytes)))
        })
    });
    let out = capture(child.stdout.take(), limits.max_stdout);
    let err = capture(child.stderr.take(), MAX_STDERR);
    let pipe_error = |source| Refusal::Pipe {
        program: program.to_owned(),
        args: shown.clone(),
        source,
    };
    let status = wait(&mut child, started, limits.timeout).map_err(pipe_error)?;
    // Exited is not finished: a process the program started may still hold its pipes, and the
    // readers below would wait for it with no deadline.
    let settled = status.is_some()
        && settle(started, limits.timeout, || {
            finished(feeder.as_ref()) && finished(out.as_ref()) && finished(err.as_ref())
        });
    let Some(status) = status.filter(|_| settled) else {
        stop(&mut child);
        return Err(Refusal::Timeout {
            program: program.to_owned(),
            args: shown,
            seconds: limits.timeout.as_secs(),
        });
    };
    let code = status.code();
    if let Some(handle) = feeder {
        drop(handle.join());
    }
    let stdout = joined(out, program, &shown)?;
    if u64::try_from(stdout.len()).unwrap_or(u64::MAX) > limits.max_stdout {
        return Err(Refusal::OutputTooLarge {
            program: program.to_owned(),
            args: shown,
            limit: limits.max_stdout,
        });
    }
    let stderr = joined(err, program, &shown)?;
    Ok(Done {
        code,
        stdout,
        stderr: String::from_utf8_lossy(&stderr).trim().to_owned(),
    })
}

/// [`run`], refusing any exit code outside `ok`.
pub fn run_ok<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    cwd: Option<&Path>,
    stdin: Option<Vec<u8>>,
    limits: Limits,
    ok: &[i32],
) -> Result<Done, Refusal> {
    let done = run(program, args, cwd, stdin, limits)?;
    match done.code {
        Some(code) if ok.contains(&code) => Ok(done),
        code => Err(Refusal::Exit {
            program: program.to_owned(),
            args: describe(args),
            code: code.map_or_else(|| "on a signal".to_owned(), |c| c.to_string()),
            stderr: tail(&done.stderr, 400),
        }),
    }
}

/// Whether `error` is a program that could not start because it is not installed: the one
/// failure an optional reading treats as no reading rather than a refusal.
pub fn is_absent(error: &Refusal) -> bool {
    matches!(error, Refusal::Spawn { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
}

type Capture = Option<JoinHandle<std::io::Result<Vec<u8>>>>;

fn capture<R: Read + Send + 'static>(pipe: Option<R>, limit: u64) -> Capture {
    pipe.map(|pipe| {
        thread::spawn(move || {
            let mut buffer = Vec::new();
            // One byte past the limit is how an overrun is seen without reading all of it.
            pipe.take(limit.saturating_add(1))
                .read_to_end(&mut buffer)?;
            Ok(buffer)
        })
    })
}

fn joined(capture: Capture, program: &str, shown: &str) -> Result<Vec<u8>, Refusal> {
    let Some(handle) = capture else {
        return Ok(Vec::new());
    };
    let pipe_error = |source| Refusal::Pipe {
        program: program.to_owned(),
        args: shown.to_owned(),
        source,
    };
    match handle.join() {
        Ok(result) => result.map_err(pipe_error),
        Err(_) => Err(pipe_error(std::io::Error::other(
            "the reader thread panicked",
        ))),
    }
}

/// The program's exit status, or none when it is still running at `timeout` after `started`.
/// Elapsed time is compared with `timeout`, so no timeout, however long, overflows a deadline.
fn wait(
    child: &mut Child,
    started: Instant,
    timeout: Duration,
) -> std::io::Result<Option<ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if started.elapsed() >= timeout {
            return Ok(None);
        }
        thread::sleep(POLL);
    }
}

/// Whether `done` holds before `timeout` after `started`, checked every [`POLL`].
fn settle(started: Instant, timeout: Duration, done: impl Fn() -> bool) -> bool {
    loop {
        if done() {
            return true;
        }
        if started.elapsed() >= timeout {
            return false;
        }
        thread::sleep(POLL);
    }
}

fn finished<T>(handle: Option<&JoinHandle<T>>) -> bool {
    handle.is_none_or(JoinHandle::is_finished)
}

/// Kill the program's process group, which holds what it started, then the program itself.
/// The run is being abandoned, so a kill that fails leaves nothing more to do; a thread still
/// reading a pipe is left to end when the pipe closes.
fn stop(child: &mut Child) {
    kill_process_group(Pid::from_child(child), Signal::KILL).ok();
    drop(child.kill());
    drop(child.wait());
}

fn describe<S: AsRef<OsStr>>(args: &[S]) -> String {
    args.iter()
        .take(3)
        .map(|arg| arg.as_ref().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn tail(text: &str, keep: usize) -> String {
    let start = text
        .char_indices()
        .rev()
        .nth(keep)
        .map_or(0, |(index, _)| index);
    text[start..].to_owned()
}
