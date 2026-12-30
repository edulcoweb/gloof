//! The words of the crash banner of Home, and the email it prepares. Pure, so that they are
//! tested without a window.
//!
//! ```text
//! (!) gloof stopped unexpectedly                                   Save report…  Dismiss
//!     14:07 (0xC0000374). It started again on its own. A report helps fix it; nothing is sent
//!     without you.
//! ```
//!
//! Once a report is saved: `Email` opens Windows' Share panel with the zip attached and the message
//! ([`share_text`]), for Outlook or any app that takes a file; the panel cannot fill the recipient, so
//! the message names [`EMAIL`]. Without the panel, a `mailto:` link ([`mailto`]) with the file shown in
//! the Explorer. `GitHub issue` opens a new issue of the public repository ([`ISSUES`]) and attaches
//! nothing: an issue is public, and a report can hold personal details.

use loof_ipc::maintenance::CrashReport;
use loof_settings_model::update::when_text;

/// Where a report is sent by email.
pub(crate) const EMAIL: &str = "hey@gloof.app";
/// A new issue of gloof's public repository.
pub(crate) const ISSUES: &str = "https://github.com/edulcoweb/gloof/issues/new";
/// The title of the banner, the core's toast's too.
pub(crate) const TITLE: &str = "gloof stopped unexpectedly";

/// The text of the banner: when and how, what happened next, then what to do.
pub(crate) fn text(report: &CrashReport, now_ms: u64, utc_offset_secs: i64) -> String {
    let when = when_text(report.unix_ms, now_ms, utc_offset_secs);
    let when = capitalized(&when);
    let what = if report.gave_up {
        format!(
            "It stopped {} times in ten minutes and was not started again.",
            report.in_window
        )
    } else {
        "It started again on its own.".to_owned()
    };
    let next = if report.saved {
        "Send the saved report by email. A GitHub issue is public: describe the crash there, without the report."
    } else {
        "A report helps fix it; nothing is sent without you."
    };
    format!("{when} ({}). {what} {next}", report.exit_code)
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// The subject of the message: the version and the code.
pub(crate) fn subject(report: &CrashReport, version: Option<&str>) -> String {
    format!(
        "gloof crash report ({}, {})",
        version.unwrap_or("unknown version"),
        report.exit_code
    )
}

/// The body of the message: the crash, the attached file, and room for what the user was doing.
fn body(
    report: &CrashReport,
    version: Option<&str>,
    file: Option<&str>,
    now_ms: u64,
    utc_offset_secs: i64,
) -> String {
    let version = version.unwrap_or("unknown version");
    let attached = file.map_or_else(
        || "The diagnostic bundle is attached.".to_owned(),
        |file| format!("The diagnostic bundle is attached: {file}"),
    );
    format!(
        "Hello,\n\ngloof {version} stopped unexpectedly ({}, {}).\n{attached}\n\nWhat I was doing:\n\n",
        when_text(report.unix_ms, now_ms, utc_offset_secs),
        report.exit_code
    )
}

/// The text the Share panel hands to the app the user picks: the recipient first, since the panel
/// cannot fill it, then the body.
pub(crate) fn share_text(
    report: &CrashReport,
    version: Option<&str>,
    file: Option<&str>,
    now_ms: u64,
    utc_offset_secs: i64,
) -> String {
    format!(
        "To: {EMAIL}\n\n{}",
        body(report, version, file, now_ms, utc_offset_secs)
    )
}

/// The `mailto:` link of `Email` when the Share panel is not there: to [`EMAIL`], the subject and the
/// body, which names the saved file the user attaches (a link cannot carry it).
pub(crate) fn mailto(
    report: &CrashReport,
    version: Option<&str>,
    file: Option<&str>,
    now_ms: u64,
    utc_offset_secs: i64,
) -> String {
    format!(
        "mailto:{EMAIL}?subject={}&body={}",
        encode(&subject(report, version)),
        encode(&body(report, version, file, now_ms, utc_offset_secs))
    )
}

/// Percent-encoding of a `mailto:` field (RFC 6068): everything but the unreserved characters.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000_000;

    fn report() -> CrashReport {
        CrashReport {
            unix_ms: NOW - 12 * 60_000,
            exit_code: "0xC0000374".to_owned(),
            in_window: 1,
            gave_up: false,
            saved: false,
        }
    }

    #[test]
    fn the_banner_says_when_how_and_what_to_do() {
        assert_eq!(
            text(&report(), NOW, 0),
            "12 min ago (0xC0000374). It started again on its own. A report helps fix it; nothing \
             is sent without you."
        );
        let gave_up = CrashReport {
            in_window: 3,
            gave_up: true,
            unix_ms: NOW - 30_000,
            ..report()
        };
        assert_eq!(
            text(&gave_up, NOW, 0),
            "Just now (0xC0000374). It stopped 3 times in ten minutes and was not started again. A \
             report helps fix it; nothing is sent without you."
        );
        let saved = CrashReport {
            saved: true,
            ..report()
        };
        assert!(
            text(&saved, NOW, 0).ends_with(
                "Send the saved report by email. A GitHub issue is public: describe the crash there, without the report."
            )
        );
    }

    #[test]
    fn the_email_names_the_crash_and_the_file_to_attach() {
        let link = mailto(
            &report(),
            Some("0.1.0-beta.8"),
            Some("gloof-diagnostics-2026-11-16T14-23-12.zip"),
            NOW,
            0,
        );
        assert!(link.starts_with("mailto:hey@gloof.app?subject=gloof%20crash%20report%20%280.1.0-beta.8%2C%200xC0000374%29&body="));
        assert!(link.contains("gloof-diagnostics-2026-11-16T14-23-12.zip"));
        assert!(link.contains("Hello%2C%0A%0Agloof%200.1.0-beta.8%20stopped%20unexpectedly"));
        // Nothing that would end a field or the link.
        let fields = link.split_once('?').unwrap().1;
        assert!(!fields.contains(' ') && !fields.contains('\n') && !fields.contains('#'));
        assert_eq!(fields.matches('&').count(), 1);
    }

    #[test]
    fn the_shared_text_names_the_recipient_first() {
        let text = share_text(
            &report(),
            Some("0.1.0-beta.8"),
            Some("gloof-diagnostics-2026-11-16T14-23-12.zip"),
            NOW,
            0,
        );
        assert!(
            text.starts_with(
                "To: hey@gloof.app\n\nHello,\n\ngloof 0.1.0-beta.8 stopped unexpectedly"
            )
        );
        assert!(text.contains("attached: gloof-diagnostics-2026-11-16T14-23-12.zip"));
        assert_eq!(
            subject(&report(), Some("0.1.0-beta.8")),
            "gloof crash report (0.1.0-beta.8, 0xC0000374)"
        );
    }

    #[test]
    fn the_email_reads_without_a_version_or_a_file() {
        let link = mailto(&report(), None, None, NOW, 0);
        assert!(link.contains("unknown%20version"));
        assert!(link.contains("The%20diagnostic%20bundle%20is%20attached."));
    }

    #[test]
    fn the_places_are_the_owner_s() {
        assert_eq!(EMAIL, "hey@gloof.app");
        assert!(ISSUES.starts_with("https://github.com/"));
    }
}
