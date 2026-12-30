//! Bounded bridge to the isolated jump-list helper.
//!
//! The core never parses jump-list files. It launches `gloof-jumplist.exe` with a hard deadline,
//! drains both pipes concurrently under byte caps, and validates the display/action records before
//! handing them to the opaque action registry.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use loof_ipc::dock::RawJumpTask;

use crate::kill_job::KillJob;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const HELPER_TIMEOUT: Duration = Duration::from_secs(2);
const WAIT_POLL: Duration = Duration::from_millis(10);
const MAX_STDOUT_BYTES: usize = 256 * 1024;
const MAX_STDERR_BYTES: usize = 16 * 1024;
const MAX_TASKS: usize = 64;
const MAX_LABEL_BYTES: usize = 1024;
const MAX_FIELD_BYTES: usize = 8 * 1024;

struct Captured {
    bytes: Vec<u8>,
    truncated: bool,
}

struct HelperOutput {
    status: ExitStatus,
    stdout: Captured,
    stderr: Captured,
    timed_out: bool,
}

fn helper_path() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let dir = exe
        .parent()
        .ok_or_else(|| std::io::Error::other("current executable has no parent directory"))?;
    Ok(dir.join(loof_profile::install::JUMPLIST_EXE))
}

/// Reads the tasks of one application. Every helper, transport, JSON, or budget failure is a
/// fail-closed empty list so the static context menu remains available.
pub fn read_tasks(exe: &str) -> Vec<RawJumpTask> {
    let path = match helper_path() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("[loof-core] jump list: helper path unavailable ({error})");
            return Vec::new();
        }
    };
    let mut command = Command::new(path);
    command
        .arg(exe)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null());

    match collect_output(&mut command, HELPER_TIMEOUT) {
        Ok(output) if output.timed_out => {
            eprintln!("[loof-core] jump list: helper exceeded {HELPER_TIMEOUT:?} and was killed");
            Vec::new()
        }
        Ok(output) if output.stdout.truncated || output.stderr.truncated => {
            eprintln!(
                "[loof-core] jump list: helper output exceeded budgets (stdout={} KiB, stderr={} KiB)",
                MAX_STDOUT_BYTES / 1024,
                MAX_STDERR_BYTES / 1024
            );
            Vec::new()
        }
        Ok(output) if output.status.success() => {
            parse_tasks(&output.stdout.bytes).unwrap_or_else(|error| {
                eprintln!("[loof-core] jump list: helper payload rejected ({error})");
                Vec::new()
            })
        }
        Ok(output) => {
            eprintln!(
                "[loof-core] jump list: helper exit {:?} — {}",
                output.status.code(),
                diagnostic(&output.stderr.bytes)
            );
            Vec::new()
        }
        Err(error) => {
            eprintln!("[loof-core] jump list: helper unavailable ({error})");
            Vec::new()
        }
    }
}

fn collect_output(command: &mut Command, timeout: Duration) -> std::io::Result<HelperOutput> {
    let job = KillJob::new()?;
    let mut child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    if let Err(error) = job.assign(&child) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("helper stdout pipe unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| std::io::Error::other("helper stderr pipe unavailable"))?;
    let stdout_reader = std::thread::spawn(move || read_bounded(stdout, MAX_STDOUT_BYTES));
    let stderr_reader = std::thread::spawn(move || read_bounded(stderr, MAX_STDERR_BYTES));

    let deadline = Instant::now() + timeout;
    let (status, timed_out) = loop {
        if let Some(status) = child.try_wait()? {
            break (status, false);
        }
        if Instant::now() >= deadline {
            job.terminate();
            break (child.wait()?, true);
        }
        std::thread::sleep(WAIT_POLL.min(timeout));
    };
    // Closing a kill-on-close job also terminates descendants that retained our pipe handles.
    drop(job);
    let stdout = stdout_reader
        .join()
        .map_err(|_| std::io::Error::other("helper stdout reader panicked"))??;
    let stderr = stderr_reader
        .join()
        .map_err(|_| std::io::Error::other("helper stderr reader panicked"))??;
    Ok(HelperOutput {
        status,
        stdout,
        stderr,
        timed_out,
    })
}

fn read_bounded(mut reader: impl Read, limit: usize) -> std::io::Result<Captured> {
    let mut bytes = Vec::with_capacity(limit.min(16 * 1024));
    reader
        .by_ref()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    Ok(Captured { bytes, truncated })
}

fn parse_tasks(bytes: &[u8]) -> Result<Vec<RawJumpTask>, &'static str> {
    let tasks: Vec<RawJumpTask> = serde_json::from_slice(bytes).map_err(|_| "invalid JSON")?;
    if tasks.len() > MAX_TASKS {
        return Err("too many tasks");
    }
    if tasks.iter().any(|task| {
        task.label
            .as_ref()
            .is_some_and(|value| value.len() > MAX_LABEL_BYTES)
            || task
                .path
                .as_ref()
                .is_some_and(|value| value.len() > MAX_FIELD_BYTES)
            || task.args.len() > MAX_FIELD_BYTES
            || task
                .icon
                .as_ref()
                .is_some_and(|value| value.len() > MAX_FIELD_BYTES)
    }) {
        return Err("task field exceeds budget");
    }
    Ok(tasks)
}

fn diagnostic(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .chars()
        .filter(|character| !character.is_control() || matches!(character, '\n' | '\r' | '\t'))
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn bounded_reader_reports_and_truncates_excess() {
        let captured = read_bounded(Cursor::new(vec![7; 33]), 32).unwrap();
        assert_eq!(captured.bytes.len(), 32);
        assert!(captured.truncated);
    }

    #[test]
    fn task_count_and_fields_are_rejected_over_budget() {
        let too_many = serde_json::to_vec(&vec![
            RawJumpTask {
                label: None,
                path: None,
                args: String::new(),
                icon: None,
                separator: true,
            };
            MAX_TASKS + 1
        ])
        .unwrap();
        assert_eq!(parse_tasks(&too_many), Err("too many tasks"));

        let oversized = serde_json::to_vec(&[RawJumpTask {
            label: Some("x".repeat(MAX_LABEL_BYTES + 1)),
            path: None,
            args: String::new(),
            icon: None,
            separator: false,
        }])
        .unwrap();
        assert_eq!(parse_tasks(&oversized), Err("task field exceeds budget"));
    }

    #[test]
    fn helper_deadline_kills_a_stuck_process() {
        let mut command = Command::new("cmd.exe");
        command.args(["/D", "/C", "ping -n 6 127.0.0.1 >NUL"]);
        let started = Instant::now();
        let output = collect_output(&mut command, Duration::from_millis(50)).unwrap();
        assert!(output.timed_out);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn helper_path_is_a_sibling_executable() {
        let helper = helper_path().unwrap();
        assert_eq!(
            helper.file_name().unwrap(),
            loof_profile::install::JUMPLIST_EXE
        );
        assert_eq!(helper.extension().unwrap(), "exe");
        assert_eq!(helper.parent(), std::env::current_exe().unwrap().parent());
    }
}
