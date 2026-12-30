//! Core restart from Settings: same contract as the old Settings'
//! `restart_core_and_wait_for_endpoint`. `gloof-core.exe` (sibling of this binary) is relaunched;
//! the new core takes over the old one's session and publishes a ticket at its own PID. We wait for
//! that ticket; the client's link, which rereads the ticket at each attempt, then joins the new
//! core by itself.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use loof_ipc::settings::ConnectionTicket;

/// Time granted to the replacement core to publish its ticket.
pub const TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);

/// Relaunches the core and waits for the ticket of a core with a PID other than
/// `previous_core_pid`.
pub fn restart_core_and_wait(
    previous_core_pid: u32,
    timeout: Duration,
) -> Result<ConnectionTicket, String> {
    restart_with(
        previous_core_pid,
        timeout,
        POLL,
        spawn_core,
        crate::ticket::load,
    )
}

fn spawn_core() -> Result<(), String> {
    let settings_exe = std::env::current_exe()
        .map_err(|error| format!("Settings executable path is unavailable: {error}"))?;
    let core_exe = sibling_executable(&settings_exe, loof_profile::install::CORE_EXE)?;
    Command::new(&core_exe)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("cannot launch {}: {error}", core_exe.display()))
}

fn sibling_executable(current: &Path, name: &str) -> Result<PathBuf, String> {
    current
        .parent()
        .map(|directory| directory.join(name))
        .ok_or_else(|| "product executable directory is unavailable".to_owned())
}

fn restart_with(
    previous_core_pid: u32,
    timeout: Duration,
    poll: Duration,
    spawn: impl FnOnce() -> Result<(), String>,
    mut load: impl FnMut() -> Result<ConnectionTicket, String>,
) -> Result<ConnectionTicket, String> {
    spawn()?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Ok(ticket) = load()
            && ticket.core_pid != previous_core_pid
            && ticket.core_pid != 0
        {
            return Ok(ticket);
        }
        std::thread::sleep(poll);
    }
    Err(format!(
        "the replacement core did not publish its Settings endpoint within {} seconds",
        timeout.as_secs()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    const FAST: Duration = Duration::from_millis(1);

    fn ticket(core_pid: u32) -> ConnectionTicket {
        ConnectionTicket::new(5000 + core_pid as u16, TOKEN, core_pid, String::new())
    }

    #[test]
    fn waits_for_a_ticket_with_a_new_core_pid() {
        let spawned = Cell::new(false);
        let polls = Cell::new(0);
        let found = restart_with(
            10,
            Duration::from_secs(5),
            FAST,
            || {
                spawned.set(true);
                Ok(())
            },
            || {
                polls.set(polls.get() + 1);
                match polls.get() {
                    // Old core gone, then its stale ticket, then the replacement's.
                    1 => Err("core connection ticket is unavailable".into()),
                    2 | 3 => Ok(ticket(10)),
                    _ => Ok(ticket(11)),
                }
            },
        )
        .unwrap();
        assert!(spawned.get());
        assert_eq!(found.core_pid, 11);
        assert_eq!(polls.get(), 4);
    }

    #[test]
    fn gives_up_when_the_replacement_core_never_publishes() {
        let error = restart_with(
            10,
            Duration::from_millis(30),
            FAST,
            || Ok(()),
            || Ok(ticket(10)),
        )
        .unwrap_err();
        assert!(error.contains("did not publish"), "{error}");
    }

    #[test]
    fn a_core_that_cannot_be_launched_is_reported_without_waiting() {
        let error = restart_with(
            10,
            Duration::from_secs(60),
            FAST,
            || Err("cannot launch gloof-core.exe".into()),
            || panic!("no ticket is read when the launch failed"),
        )
        .unwrap_err();
        assert!(error.contains("cannot launch"));
    }

    #[test]
    fn the_core_is_a_sibling_of_the_settings_binary() {
        let path = sibling_executable(
            Path::new(r"C:\gloof\bin\gloof-settings.exe"),
            "gloof-core.exe",
        )
        .unwrap();
        assert_eq!(path, Path::new(r"C:\gloof\bin\gloof-core.exe"));
    }
}
