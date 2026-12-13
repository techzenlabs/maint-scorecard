//! Running an external program with a deadline and a cap on what it may write.
//!
//! Both bounds are spent while the program runs: the reader stops at the cap and the program is
//! killed, rather than the output being measured after it has all been buffered.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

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
/// Refuses when the program cannot start, runs past `limits.timeout` or writes more than
/// `limits.max_stdout` bytes. The exit code is returned, not judged: see [`run_ok`].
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
        .stderr(Stdio::piped());
    command.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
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
    let code = wait(&mut child, limits.timeout, program, &shown)?;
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

type Capture = Option<thread::JoinHandle<std::io::Result<Vec<u8>>>>;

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

fn wait(
    child: &mut Child,
    timeout: Duration,
    program: &str,
    shown: &str,
) -> Result<Option<i32>, Refusal> {
    let deadline = Instant::now() + timeout;
    loop {
        let status = child.try_wait().map_err(|source| Refusal::Pipe {
            program: program.to_owned(),
            args: shown.to_owned(),
            source,
        })?;
        if let Some(status) = status {
            return Ok(status.code());
        }
        if Instant::now() >= deadline {
            // The program is being abandoned; a failed kill leaves nothing more to do.
            drop(child.kill());
            drop(child.wait());
            return Err(Refusal::Timeout {
                program: program.to_owned(),
                args: shown.to_owned(),
                seconds: timeout.as_secs(),
            });
        }
        thread::sleep(POLL);
    }
}

fn describe<S: AsRef<OsStr>>(args: &[S]) -> String {
    args.iter()
        .take(3)
        .map(|arg| arg.as_ref().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

fn tail(text: &str, keep: usize) -> String {
    let start = text
        .char_indices()
        .rev()
        .nth(keep)
        .map_or(0, |(index, _)| index);
    text[start..].to_owned()
}
