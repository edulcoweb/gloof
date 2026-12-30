//! Which gloof runs: the words of the Overview's Updates card and of Advanced > About for
//! the version and provenance the core gave in its connection ticket. Pure, over
//! [`loof_ipc::settings::BuildInfo`]: Settings never reads the disk to find out.

use loof_ipc::settings::{BuildInfo, Provenance};

/// A commit is shown short, as `git rev-parse --short=8` writes it.
pub const SHORT_COMMIT_LEN: usize = 8;

/// What the user reads where a value is missing.
const UNKNOWN: &str = "Not reported";

/// One row of the About section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub label: &'static str,
    pub value: String,
}

/// How the installation is called: *Public release*, *Daily install*, *Development build*.
pub fn installation_label(provenance: Provenance) -> &'static str {
    match provenance {
        Provenance::Public => "Public release",
        Provenance::Daily => "Daily install",
        Provenance::Development => "Development build",
        Provenance::Unknown => UNKNOWN,
    }
}

/// The first characters of a commit.
pub fn short_commit(commit: &str) -> &str {
    commit.get(..SHORT_COMMIT_LEN).unwrap_or(commit)
}

/// The line the Overview's Updates card adds under the version, only when this is not the public
/// release: *Daily install · 1a2b3c4d*, *Development build · 1a2b3c4d (uncommitted changes)*. The
/// public release is the normal case and says nothing more than its version.
pub fn card_line(build: &BuildInfo) -> Option<String> {
    if matches!(build.provenance, Provenance::Public | Provenance::Unknown) {
        return None;
    }
    let label = installation_label(build.provenance);
    if build.commit.is_empty() {
        return Some(label.to_owned());
    }
    let dirty = if build.dirty {
        " (uncommitted changes)"
    } else {
        ""
    };
    Some(format!(
        "{label} \u{b7} {}{dirty}",
        short_commit(&build.commit)
    ))
}

/// The same, short enough to sit beside the logo: *Daily · 1a2b3c4d*, *Dev · 1a2b3c4d*. The whole of
/// [`card_line`] stays in its tooltip.
pub fn logo_line(build: &BuildInfo) -> Option<String> {
    let label = match build.provenance {
        Provenance::Daily => "Daily",
        Provenance::Development => "Dev",
        Provenance::Public | Provenance::Unknown => return None,
    };
    if build.commit.is_empty() {
        return Some(label.to_owned());
    }
    Some(format!("{label} \u{b7} {}", short_commit(&build.commit)))
}

/// The Commit row: the short commit, or why there is none.
pub fn commit_label(build: &BuildInfo) -> String {
    if build.commit.is_empty() {
        return match build.provenance {
            Provenance::Public => "Not recorded in a release".to_owned(),
            _ => "Not recorded".to_owned(),
        };
    }
    let short = short_commit(&build.commit);
    if build.dirty {
        format!("{short} (uncommitted changes)")
    } else {
        short.to_owned()
    }
}

/// The Built row: `2026-10-20` as *20 Oct 2026*; what cannot be read stays as the core wrote it.
pub fn built_label(built: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let mut parts = built.split('-');
    let date = (|| {
        let year: u32 = parts.next()?.parse().ok()?;
        let month: usize = parts.next()?.parse().ok()?;
        let day: u32 = parts.next()?.parse().ok()?;
        let name = MONTHS.get(month.checked_sub(1)?)?;
        (parts.next().is_none() && (1..=31).contains(&day)).then(|| format!("{day} {name} {year}"))
    })();
    match date {
        Some(date) => date,
        None if built.is_empty() => UNKNOWN.to_owned(),
        None => built.to_owned(),
    }
}

/// The Location row: the executable's path with the user folder written `%USERPROFILE%`. `home` is
/// that folder; the comparison ignores case and the kind of slash, as Windows does.
pub fn location_label(exe: &str, home: Option<&str>) -> String {
    if exe.is_empty() {
        return UNKNOWN.to_owned();
    }
    let Some(home) = home.map(|home| home.trim_end_matches(['\\', '/'])) else {
        return exe.to_owned();
    };
    let prefix_len = home.len();
    let inside = exe.len() > prefix_len
        && exe.is_char_boundary(prefix_len)
        && exe[..prefix_len].replace('/', "\\").to_lowercase()
            == home.replace('/', "\\").to_lowercase()
        && matches!(exe.as_bytes()[prefix_len], b'\\' | b'/');
    if prefix_len > 0 && inside {
        format!("%USERPROFILE%{}", &exe[prefix_len..])
    } else {
        exe.to_owned()
    }
}

/// The Profile row: *Default*, or the name of the named profile.
pub fn profile_label(profile: &str) -> String {
    if profile.is_empty() {
        "Default".to_owned()
    } else {
        profile.to_owned()
    }
}

/// The rows of Advanced > About, in order: Version, Installation, Commit, Built, Location, Profile.
/// `version` is the product version the core reported; `None` before it did.
pub fn rows(version: Option<&str>, build: &BuildInfo, home: Option<&str>) -> Vec<Row> {
    let row = |label, value: String| Row { label, value };
    vec![
        row(
            "Version",
            version
                .filter(|version| !version.is_empty())
                .map_or_else(|| "\u{2014}".to_owned(), str::to_owned),
        ),
        row(
            "Installation",
            installation_label(build.provenance).to_owned(),
        ),
        row("Commit", commit_label(build)),
        row("Built", built_label(&build.built)),
        row("Location", location_label(&build.exe, home)),
        row("Profile", profile_label(&build.profile)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(provenance: Provenance, commit: &str, dirty: bool) -> BuildInfo {
        BuildInfo {
            provenance,
            commit: commit.into(),
            dirty,
            built: "2026-10-20".into(),
            exe: r"C:\Users\alex\AppData\Local\gloof-daily\bin\gloof-core.exe".into(),
            profile: String::new(),
        }
    }

    #[test]
    fn the_card_says_nothing_more_for_the_public_release_or_an_unknown_core() {
        assert_eq!(card_line(&build(Provenance::Public, "", false)), None);
        assert_eq!(card_line(&build(Provenance::Unknown, "", false)), None);
        assert_eq!(
            logo_line(&build(Provenance::Public, "1a2b3c4d", false)),
            None
        );
        assert_eq!(logo_line(&build(Provenance::Unknown, "", false)), None);
        assert_eq!(
            logo_line(&build(Provenance::Daily, "1a2b3c4d5e", true)).as_deref(),
            Some("Daily \u{b7} 1a2b3c4d")
        );
        assert_eq!(
            logo_line(&build(Provenance::Development, "", false)).as_deref(),
            Some("Dev")
        );
    }

    #[test]
    fn the_card_names_a_daily_install_or_a_development_build_with_its_short_commit() {
        assert_eq!(
            card_line(&build(Provenance::Daily, "1a2b3c4d", false)).as_deref(),
            Some("Daily install \u{b7} 1a2b3c4d")
        );
        assert_eq!(
            card_line(&build(
                Provenance::Development,
                "0123456789abcdef0123456789abcdef01234567",
                true
            ))
            .as_deref(),
            Some("Development build \u{b7} 01234567 (uncommitted changes)")
        );
        assert_eq!(
            card_line(&build(Provenance::Development, "", false)).as_deref(),
            Some("Development build")
        );
    }

    #[test]
    fn the_commit_row_is_short_or_explains_its_absence() {
        assert_eq!(
            commit_label(&build(Provenance::Daily, "1a2b3c4d", false)),
            "1a2b3c4d"
        );
        assert_eq!(
            commit_label(&build(Provenance::Development, "1a2b3c4d", true)),
            "1a2b3c4d (uncommitted changes)"
        );
        assert_eq!(
            commit_label(&build(Provenance::Public, "", false)),
            "Not recorded in a release"
        );
        assert_eq!(
            commit_label(&build(Provenance::Development, "", false)),
            "Not recorded"
        );
        assert_eq!(short_commit("abc"), "abc");
    }

    #[test]
    fn the_build_day_reads_as_a_date() {
        assert_eq!(built_label("2026-10-20"), "20 Oct 2026");
        assert_eq!(built_label("2027-01-03"), "3 Jan 2027");
        assert_eq!(built_label(""), "Not reported");
        assert_eq!(built_label("last Tuesday"), "last Tuesday");
        assert_eq!(built_label("2026-13-01"), "2026-13-01");
        assert_eq!(built_label("2026-10-00"), "2026-10-00");
    }

    #[test]
    fn the_user_folder_is_written_as_the_environment_variable() {
        let home = Some(r"C:\Users\alex");
        assert_eq!(
            location_label(
                r"C:\Users\alex\AppData\Local\gloof\current\gloof-core.exe",
                home
            ),
            r"%USERPROFILE%\AppData\Local\gloof\current\gloof-core.exe"
        );
        // Case, a trailing slash and the other slash do not matter.
        assert_eq!(
            location_label(
                r"c:\users\ALEX\target\debug\gloof-core.exe",
                Some("C:/Users/alex/")
            ),
            r"%USERPROFILE%\target\debug\gloof-core.exe"
        );
        // Another folder that starts the same, or a path outside it, stays whole.
        assert_eq!(
            location_label(r"C:\Users\alexander\x.exe", home),
            r"C:\Users\alexander\x.exe"
        );
        assert_eq!(
            location_label(r"D:\src\loof\target\debug\gloof-core.exe", home),
            r"D:\src\loof\target\debug\gloof-core.exe"
        );
        assert_eq!(location_label(r"C:\x.exe", None), r"C:\x.exe");
        assert_eq!(location_label(r"C:\x.exe", Some("")), r"C:\x.exe");
        assert_eq!(location_label("", home), "Not reported");
    }

    #[test]
    fn the_rows_are_version_installation_commit_built_location_profile() {
        let rows = rows(
            Some("0.1.0-alpha.7"),
            &build(Provenance::Daily, "1a2b3c4d", false),
            Some(r"C:\Users\alex"),
        );
        let shown: Vec<(&str, &str)> = rows
            .iter()
            .map(|row| (row.label, row.value.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Version", "0.1.0-alpha.7"),
                ("Installation", "Daily install"),
                ("Commit", "1a2b3c4d"),
                ("Built", "20 Oct 2026"),
                (
                    "Location",
                    r"%USERPROFILE%\AppData\Local\gloof-daily\bin\gloof-core.exe"
                ),
                ("Profile", "Default"),
            ]
        );
        // A core that reported nothing: every row still has words.
        let unknown = super::rows(None, &BuildInfo::default(), None);
        assert_eq!(unknown[0].value, "\u{2014}");
        assert_eq!(unknown[1].value, "Not reported");
        assert_eq!(unknown[3].value, "Not reported");
        assert_eq!(unknown[4].value, "Not reported");
        assert_eq!(profile_label("work"), "work");
    }
}
