//! The diagnostic of *Repair gloof…*: what is wrong with `current\`, before anything is
//! done about it.
//!
//! Every PE (`.exe`, `.dll`) the installed package expects in `current\` is checked, and only that:
//! missing, a signature Windows refuses (a tampered or truncated file), or a publisher other than
//! the installation's. Nothing else is compared: the installed package publishes no per-file hash.
//! The policy is the guardian's ([`crate::trust`]): with a publisher, every PE must carry its valid
//! signature; without one (development and probe builds), an unsigned PE passes but a broken
//! signature never does.
//!
//! The diagnostic has no effect: it reads `current\` and nothing else.

use std::collections::BTreeSet;
use std::path::Path;

use loof_profile::install;

use crate::trust::{self, Signature};

/// The product executables every release carries, whatever its package lists.
pub const PRODUCT_EXES: [&str; 5] = [
    install::CORE_EXE,
    install::GPUI_HOST_EXE,
    install::SETTINGS_EXE,
    install::JUMPLIST_EXE,
    install::RESCUE_EXE,
];

/// What is wrong with one file of `current\`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Missing,
    /// Present, but Windows refuses its signature: the `HRESULT` of `WinVerifyTrust`.
    InvalidSignature(i32),
    /// Validly signed by someone else (`Some`), or unsigned (`None`), where the installation is
    /// signed by `expected`.
    OtherPublisher {
        found: Option<String>,
        expected: String,
    },
}

impl Problem {
    /// The words of the guardian's log and of the command line; Settings has its own.
    pub fn describe(&self) -> String {
        match self {
            Self::Missing => "missing".to_owned(),
            Self::InvalidSignature(status) => format!("invalid signature (0x{status:08X})"),
            Self::OtherPublisher {
                found: Some(found),
                expected,
            } => format!("signed by '{found}', expected '{expected}'"),
            Self::OtherPublisher {
                found: None,
                expected,
            } => format!("unsigned, expected '{expected}'"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The file name, relative to `current\`.
    pub file: String,
    pub problem: Problem,
}

/// The diagnostic of `current\`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diagnosis {
    /// The PEs checked, in order.
    pub checked: Vec<String>,
    /// What is wrong, in the order of [`Self::checked`]; empty when `current\` is intact.
    pub findings: Vec<Finding>,
    /// The publisher the PEs were checked against, if the installation is signed.
    pub publisher: Option<String>,
}

impl Diagnosis {
    pub fn is_intact(&self) -> bool {
        self.findings.is_empty()
    }
}

/// Whether `name` is a PE the diagnostic checks.
pub fn is_pe(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("exe") || extension.eq_ignore_ascii_case("dll")
        })
}

/// Whether Velopack keeps `name`, listed in the package's application folder, out of `current\`:
/// the execution stub goes to the install root, and `Squirrel.exe` is not installed (trial of
/// 2026-10-26, Velopack 1.2.161: `current\` holds the 8 other files of a package of 10 PEs and
/// notes).
fn kept_out_of_current(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with("_executionstub.exe") || lower == "squirrel.exe"
}

/// The PEs `current\` must hold: the product executables, and every PE the installed package lists
/// (`listed`, file names at the root of the package's application folder) that Velopack installs
/// there. Sorted, without duplicates (case-insensitive, the first spelling kept).
pub fn expected_pes<'a>(listed: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut expected: Vec<String> = PRODUCT_EXES
        .iter()
        .copied()
        .chain(listed)
        .filter(|name| is_pe(name) && !name.contains(['\\', '/']) && !kept_out_of_current(name))
        .filter(|name| seen.insert(name.to_ascii_lowercase()))
        .map(str::to_owned)
        .collect();
    expected.sort_by_key(|name| name.to_ascii_lowercase());
    expected
}

/// The diagnostic of `current` for the `expected` PEs (see [`expected_pes`]), against `publisher`.
pub fn diagnose(current: &Path, expected: &[String], publisher: Option<&str>) -> Diagnosis {
    diagnose_with(current, expected, publisher, trust::signature)
}

/// [`diagnose`] with the signature reader given (tests).
fn diagnose_with(
    current: &Path,
    expected: &[String],
    publisher: Option<&str>,
    signature: impl Fn(&Path) -> Signature,
) -> Diagnosis {
    let findings = expected
        .iter()
        .filter_map(|name| {
            let path = current.join(name);
            let problem = if path.is_file() {
                problem_of(name, &signature(&path), publisher)?
            } else {
                Problem::Missing
            };
            Some(Finding {
                file: name.clone(),
                problem,
            })
        })
        .collect();
    Diagnosis {
        checked: expected.to_vec(),
        findings,
        publisher: publisher.map(str::to_owned),
    }
}

/// The guardian's policy ([`crate::trust`]) as a [`Problem`].
fn problem_of(name: &str, signature: &Signature, publisher: Option<&str>) -> Option<Problem> {
    match (signature, publisher) {
        (Signature::Invalid(status), _) => Some(Problem::InvalidSignature(*status)),
        (Signature::Valid { publisher: found }, Some(expected))
            if found != expected && !trust::may_keep_signer(name, found) =>
        {
            Some(Problem::OtherPublisher {
                found: Some(found.clone()),
                expected: expected.to_owned(),
            })
        }
        (Signature::Unsigned, Some(expected)) => Some(Problem::OtherPublisher {
            found: None,
            expected: expected.to_owned(),
        }),
        _ => None,
    }
}

/// The publisher of the installation: the signer of its core when it is validly signed, else the
/// publisher the last transaction recorded (an installation whose core lost its signature is still
/// a signed one).
pub fn installation_publisher(current: &Path, recorded: Option<&str>) -> Option<String> {
    trust::publisher_of(&current.join(install::CORE_EXE)).or_else(|| recorded.map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;

    const MINE: &str = "Yann Mithieux";

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_expected_pes_are_the_product_and_what_the_package_lists() {
        let expected = expected_pes([
            "gloof-core.exe",
            "Microsoft.WindowsAppRuntime.Bootstrap.dll",
            "THIRD-PARTY-NOTICES.md",
            "sq.version",
            "GLOOF-RESCUE.EXE",
            r"nested\other.dll",
            // Velopack's own: the stub goes to the root, Squirrel.exe is not installed.
            "gloof probe (gloof.velopack-probe)_ExecutionStub.exe",
            "Squirrel.exe",
        ]);
        assert_eq!(
            expected,
            names(&[
                "gloof-core.exe",
                "gloof-gpui-host.exe",
                "gloof-jumplist.exe",
                "gloof-rescue.exe",
                "gloof-settings.exe",
                "Microsoft.WindowsAppRuntime.Bootstrap.dll",
            ])
        );
        // Without a package to read, the product executables are still expected.
        assert_eq!(expected_pes([]).len(), PRODUCT_EXES.len());
    }

    #[test]
    fn a_missing_file_a_broken_signature_and_another_publisher_are_found() {
        let root = Root::new("repair-diagnose");
        let current = root.path().join("current");
        std::fs::create_dir_all(&current).unwrap();
        for name in ["a.exe", "b.exe", "c.dll", "d.exe"] {
            std::fs::write(current.join(name), name).unwrap();
        }
        let signature = |path: &Path| match path.file_name().and_then(|name| name.to_str()) {
            Some("a.exe") => Signature::Valid {
                publisher: MINE.into(),
            },
            Some("b.exe") => Signature::Invalid(0x800B_0003_u32 as i32),
            Some("c.dll") => Signature::Valid {
                publisher: "Someone Else".into(),
            },
            _ => Signature::Unsigned,
        };
        let expected = names(&["a.exe", "b.exe", "c.dll", "d.exe", "e.exe"]);
        let diagnosis = diagnose_with(&current, &expected, Some(MINE), signature);
        assert!(!diagnosis.is_intact());
        assert_eq!(diagnosis.checked, expected);
        assert_eq!(diagnosis.publisher.as_deref(), Some(MINE));
        let found: Vec<(&str, String)> = diagnosis
            .findings
            .iter()
            .map(|finding| (finding.file.as_str(), finding.problem.describe()))
            .collect();
        assert_eq!(
            found,
            [
                ("b.exe", "invalid signature (0x800B0003)".to_owned()),
                (
                    "c.dll",
                    "signed by 'Someone Else', expected 'Yann Mithieux'".to_owned()
                ),
                ("d.exe", "unsigned, expected 'Yann Mithieux'".to_owned()),
                ("e.exe", "missing".to_owned()),
            ]
        );
        // An unsigned installation (development and probe builds): only the broken signature and
        // the missing file remain.
        let diagnosis = diagnose_with(&current, &expected, None, signature);
        let files: Vec<&str> = diagnosis
            .findings
            .iter()
            .map(|finding| finding.file.as_str())
            .collect();
        assert_eq!(files, ["b.exe", "e.exe"]);
    }

    #[test]
    fn a_redistributed_file_signed_by_its_author_needs_no_repair() {
        let microsoft = Signature::Valid {
            publisher: "Microsoft Corporation".into(),
        };
        let bootstrap = "Microsoft.WindowsAppRuntime.Bootstrap.dll";
        assert_eq!(problem_of(bootstrap, &microsoft, Some(MINE)), None);
        assert!(problem_of("gloof-core.exe", &microsoft, Some(MINE)).is_some());
    }

    #[test]
    fn an_intact_unsigned_release_has_nothing_to_repair() {
        let root = Root::new("repair-intact");
        let current = root.path().join("current");
        std::fs::create_dir_all(&current).unwrap();
        // The test binary itself: a real, unsigned PE.
        let exe = std::env::current_exe().unwrap();
        std::fs::copy(&exe, current.join("gloof-core.exe")).unwrap();
        let expected = names(&["gloof-core.exe"]);
        let diagnosis = diagnose(&current, &expected, None);
        assert!(diagnosis.is_intact(), "{diagnosis:?}");
        assert_eq!(installation_publisher(&current, None), None);
        assert_eq!(
            installation_publisher(&current, Some(MINE)).as_deref(),
            Some(MINE)
        );
        // Its header overwritten, the PE no longer parses: Windows refuses its signature.
        let mut bytes = std::fs::read(current.join("gloof-core.exe")).unwrap();
        bytes[..4].copy_from_slice(&[0, 0, 0, 0]);
        std::fs::write(current.join("gloof-core.exe"), bytes).unwrap();
        let diagnosis = diagnose(&current, &expected, None);
        assert!(
            matches!(
                diagnosis.findings.as_slice(),
                [Finding { file, problem: Problem::InvalidSignature(_) }] if file == "gloof-core.exe"
            ),
            "{diagnosis:?}"
        );
    }
}
