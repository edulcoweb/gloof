//! Reading of the connection ticket that the core publishes in the profile's local folder. The
//! format and its validation are those of `loof-ipc` (shared with the core and the old Settings).

use std::path::Path;

use loof_ipc::settings::{ConnectionTicket, TICKET_FILE_NAME};

/// Ticket of the current profile's core.
pub fn load() -> Result<ConnectionTicket, String> {
    let profile = loof_profile::Profile::current().map_err(|error| error.to_string())?;
    let root = profile
        .local_dir()
        .ok_or("local app-data directory is unavailable")?;
    load_from(&root)
}

/// Ticket published in `directory`.
pub fn load_from(directory: &Path) -> Result<ConnectionTicket, String> {
    let path = directory.join(TICKET_FILE_NAME);
    let body = std::fs::read_to_string(&path)
        .map_err(|error| format!("core connection ticket is unavailable: {error}"))?;
    ConnectionTicket::parse(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    fn scratch(name: &str) -> std::path::PathBuf {
        let directory =
            std::env::temp_dir().join(format!("loof-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn a_published_ticket_is_read_and_validated() {
        let directory = scratch("ticket-ok");
        let ticket = ConnectionTicket::new(43123, TOKEN, 42, "0.1.0-dev".into());
        std::fs::write(
            directory.join(TICKET_FILE_NAME),
            serde_json::to_string(&ticket).unwrap(),
        )
        .unwrap();
        assert_eq!(load_from(&directory).unwrap(), ticket);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn a_missing_ticket_says_the_core_is_not_running() {
        let directory = scratch("ticket-missing");
        let error = load_from(&directory).unwrap_err();
        assert!(error.contains("unavailable"), "{error}");
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn a_ticket_for_another_protocol_or_with_a_bad_bearer_is_refused() {
        let directory = scratch("ticket-bad");
        let mut ticket = ConnectionTicket::new(43123, TOKEN, 42, String::new());
        ticket.protocol += 1;
        std::fs::write(
            directory.join(TICKET_FILE_NAME),
            serde_json::to_string(&ticket).unwrap(),
        )
        .unwrap();
        assert!(load_from(&directory).unwrap_err().contains("protocol"));

        std::fs::write(directory.join(TICKET_FILE_NAME), "{not json").unwrap();
        assert!(load_from(&directory).unwrap_err().contains("invalid"));
        let _ = std::fs::remove_dir_all(directory);
    }
}
