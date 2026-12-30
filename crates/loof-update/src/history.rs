//! Rollbacks per target version, kept across transactions in `update\history.json`. After two
//! rollbacks of the same target, the update to it is no longer offered on its own: Settings
//! exposes the diagnostic and the explicit choice instead. A new target version starts at zero.
//!
//! The history also keeps the SHA-256 of the full package of each version a transaction committed:
//! offline, a repair re-applies the package `packages\` holds for the installed version
//! only when its digest is the one recorded here.
//!
//! A version the setup installed has had no transaction: the core records the digest of its
//! package once, the first time it reaches the feed, and only when the package in `packages\` has
//! the size and the SHA-256 the feed announces for exactly that version
//! ([`History::record_installed_package`]). The feed is the only authority, as for an update: a
//! package nothing authenticates is never recorded, so an offline repair never restores it.

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::path::Path;

use loof_profile::install::update;
use serde::{Deserialize, Serialize};

use crate::transaction::{Transaction, sha256_of};

/// Rollbacks after which a target is no longer offered automatically.
pub const MAX_AUTOMATIC_ROLLBACKS: u32 = 2;
/// How many counted transactions the history remembers, to count each one once.
const REMEMBERED_TRANSACTIONS: usize = 16;
/// How many committed packages the history remembers: the installed one is always the last.
const REMEMBERED_PACKAGES: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    rollbacks: BTreeMap<String, u32>,
    /// The last transactions already counted: a guardian resumed after it wrote the history but
    /// before it closed the transaction does not count the same rollback twice.
    #[serde(default)]
    counted: VecDeque<String>,
    /// The full packages of the versions committed, the most recent last.
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    packages: VecDeque<CommittedPackage>,
}

/// The full package of a version a transaction committed, as the feed announced it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommittedPackage {
    pub version: String,
    pub sha256: String,
}

/// The feed's entry for a full package: what a local package must match to be recorded.
#[derive(Clone, Copy, Debug)]
pub struct Announced<'a> {
    pub version: &'a str,
    pub sha256: &'a str,
    pub size: u64,
}

/// What [`History::record_installed_package`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstalledPackage {
    /// A digest is already recorded for the version: the package was not read.
    Known,
    /// The package matched the feed's entry: its SHA-256 is now recorded.
    Recorded(String),
    /// The package does not match the feed's entry: nothing recorded.
    Mismatch(String),
    /// Nothing to compare now (an open transaction, an entry without a digest, no package):
    /// nothing recorded.
    Unavailable(String),
}

impl History {
    /// The history of an install root; absent or unreadable, it starts empty (a lost counter only
    /// offers one more attempt, it never blocks an update).
    pub fn load(root: &Path) -> Self {
        std::fs::read(update::history_file(root))
            .ok()
            .and_then(|body| Self::parse(&body))
            .unwrap_or_default()
    }

    /// The history in `body`; a BOM, as an editor may add, is not part of the JSON.
    fn parse(body: &[u8]) -> Option<Self> {
        serde_json::from_slice(body.strip_prefix(b"\xef\xbb\xbf").unwrap_or(body)).ok()
    }

    /// Counts the rollback of `target` by the transaction `transaction_id` and writes the history.
    /// Idempotent per transaction. Returns the count of `target`.
    pub fn record_rollback(root: &Path, target: &str, transaction_id: &str) -> io::Result<u32> {
        let mut history = Self::load(root);
        if history.counted.iter().any(|id| id == transaction_id) {
            return Ok(history.rollbacks(target));
        }
        let count = history.rollbacks.entry(target.to_owned()).or_insert(0);
        *count += 1;
        let count = *count;
        history.counted.push_back(transaction_id.to_owned());
        while history.counted.len() > REMEMBERED_TRANSACTIONS {
            history.counted.pop_front();
        }
        history.save(root)?;
        Ok(count)
    }

    pub fn rollbacks(&self, target: &str) -> u32 {
        self.rollbacks.get(target).copied().unwrap_or(0)
    }

    /// Whether `target` may still be applied without the user's explicit choice.
    pub fn offers(&self, target: &str) -> bool {
        self.rollbacks(target) < MAX_AUTOMATIC_ROLLBACKS
    }

    /// Records the SHA-256 of the full package of `version`, which a transaction just committed,
    /// and writes the history. The same version again replaces its entry and becomes the latest.
    pub fn record_package(root: &Path, version: &str, sha256: &str) -> io::Result<()> {
        let mut history = Self::load(root);
        history.push_package(version, sha256);
        history.save(root)
    }

    /// Records the SHA-256 of `package`, the full package `packages\` holds for `version`, the
    /// installed one, when no digest is known for it yet and the package matches `announced`, the
    /// feed's entry for exactly that version: same size, same SHA-256. The digest recorded
    /// is the feed's, as a commit records it.
    ///
    /// A known digest returns at once, without reading the package: an installation hashes its
    /// package once. A digest a transaction recorded is never replaced here, and nothing is
    /// written while a transaction is open: its guardian owns the history until it closes.
    pub fn record_installed_package(
        root: &Path,
        version: &str,
        package: &Path,
        announced: Announced,
    ) -> io::Result<InstalledPackage> {
        if Self::load(root).package_sha256(version).is_some() {
            return Ok(InstalledPackage::Known);
        }
        if announced.version != version {
            return Ok(InstalledPackage::Mismatch(format!(
                "the feed's entry is for {}, not the installed {version}",
                announced.version
            )));
        }
        let expected = announced.sha256.trim().to_ascii_lowercase();
        if expected.len() != 64 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Ok(InstalledPackage::Unavailable(format!(
                "the feed announces no SHA-256 for {version}"
            )));
        }
        if let Some(open) = Self::open_transaction(root) {
            return Ok(InstalledPackage::Unavailable(open));
        }
        let name = package.file_name().map_or_else(
            || package.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        // The size first: a package of another build is told apart without reading it.
        let size = std::fs::metadata(package)?.len();
        if size != announced.size {
            return Ok(InstalledPackage::Mismatch(format!(
                "{name}: {size} bytes, the feed announces {}",
                announced.size
            )));
        }
        let actual = sha256_of(package)?;
        if actual != expected {
            return Ok(InstalledPackage::Mismatch(format!(
                "{name}: SHA-256 {actual}, the feed announces {expected}"
            )));
        }
        // Read again after the hashing: a guardian may have recorded the version meanwhile.
        let mut history = Self::load(root);
        if history.package_sha256(version).is_some() {
            return Ok(InstalledPackage::Known);
        }
        if let Some(open) = Self::open_transaction(root) {
            return Ok(InstalledPackage::Unavailable(open));
        }
        history.push_package(version, &expected);
        history.save(root)?;
        Ok(InstalledPackage::Recorded(expected))
    }

    /// Why the history belongs to a guardian now: a transaction open, or unreadable.
    fn open_transaction(root: &Path) -> Option<String> {
        match Transaction::load(root) {
            Ok(Some(transaction)) if !transaction.state.is_closed() => Some(format!(
                "transaction {} is open ({:?})",
                transaction.id, transaction.state
            )),
            Ok(_) => None,
            Err(error) => Some(format!("the transaction cannot be read: {error}")),
        }
    }

    /// `version` as the latest package, replacing its earlier entry.
    fn push_package(&mut self, version: &str, sha256: &str) {
        self.packages.retain(|known| known.version != version);
        self.packages.push_back(CommittedPackage {
            version: version.to_owned(),
            sha256: sha256.trim().to_ascii_lowercase(),
        });
        while self.packages.len() > REMEMBERED_PACKAGES {
            self.packages.pop_front();
        }
    }

    fn save(&self, root: &Path) -> io::Result<()> {
        let body = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let path = update::history_file(root);
        // A history that could not be read is replaced, never lost: it is kept beside as
        // `history.json.<unix ms>.bak` first, and nothing is written when that copy fails.
        if std::fs::read(&path).is_ok_and(|previous| Self::parse(&previous).is_none()) {
            let backup = path.with_extension(format!("json.{}.bak", crate::unix_ms()));
            std::fs::copy(&path, &backup)?;
        }
        crate::write_atomic(&path, &body)
    }

    /// The SHA-256 recorded for the full package of `version`, if a transaction committed it.
    pub fn package_sha256(&self, version: &str) -> Option<&str> {
        self.packages
            .iter()
            .rev()
            .find(|known| known.version == version)
            .map(|known| known.sha256.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;
    use crate::transaction::State;

    #[test]
    fn two_rollbacks_of_the_same_target_stop_the_automatic_offer() {
        let root = Root::new("history");
        assert!(History::load(root.path()).offers("0.2.0"));
        assert_eq!(
            History::record_rollback(root.path(), "0.2.0", "t1").unwrap(),
            1
        );
        assert!(History::load(root.path()).offers("0.2.0"));
        assert_eq!(
            History::record_rollback(root.path(), "0.2.0", "t2").unwrap(),
            2
        );
        let history = History::load(root.path());
        assert!(!history.offers("0.2.0"));
        // Another target starts afresh.
        assert!(history.offers("0.2.1"));
        assert_eq!(history.rollbacks("0.2.1"), 0);
    }

    #[test]
    fn an_unreadable_history_offers_rather_than_blocks() {
        let root = Root::new("history-bad");
        let path = update::history_file(root.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "garbage").unwrap();
        assert!(History::load(root.path()).offers("0.2.0"));
        assert_eq!(
            History::record_rollback(root.path(), "0.2.0", "t1").unwrap(),
            1
        );
        // The unreadable history was kept beside before it was replaced.
        let kept: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.starts_with("history.json.") && name.ends_with(".bak")
            })
            .map(|entry| std::fs::read_to_string(entry.path()).unwrap())
            .collect();
        assert_eq!(kept, ["garbage"]);
        // A readable history is replaced without a copy.
        History::record_rollback(root.path(), "0.2.0", "t2").unwrap();
        let copies = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".bak"))
            .count();
        assert_eq!(copies, 1);
    }

    /// The files of `update\` the core and the guardian read, damaged in every way: each
    /// reader falls back without a panic, and the transaction refuses rather than guesses.
    #[test]
    fn damaged_update_files_fall_back_without_panic() {
        let valid_history = br#"{"rollbacks":{"0.2.0":1},"counted":["t1"],"packages":[{"version":"0.2.0","sha256":"ab"}]}"#;
        let mut cases: Vec<(&str, Vec<u8>)> = vec![
            ("empty", Vec::new()),
            ("half", valid_history[..valid_history.len() / 2].to_vec()),
            ("not UTF-8", vec![0xff, 0xfe, 0x7b, 0x00]),
            ("wrong type", br#"{"rollbacks":[1,2]}"#.to_vec()),
            ("negative count", br#"{"rollbacks":{"0.2.0":-1}}"#.to_vec()),
            (
                "count overflow",
                br#"{"rollbacks":{"0.2.0":99999999999}}"#.to_vec(),
            ),
            ("unknown key", br#"{"rollbacks":{},"future":true}"#.to_vec()),
            ("nested 10 000 deep", {
                let mut deep = "[".repeat(10_000);
                deep.push_str(&"]".repeat(10_000));
                deep.into_bytes()
            }),
            ("100 000 transactions", {
                let ids = vec!["\"t\""; 100_000].join(",");
                format!(r#"{{"rollbacks":{{}},"counted":[{ids}]}}"#).into_bytes()
            }),
        ];
        for cut in 1..8 {
            cases.push((
                "cut",
                valid_history[..valid_history.len() * cut / 8].to_vec(),
            ));
        }
        let root = Root::new("update-damaged");
        let dir = update::history_file(root.path())
            .parent()
            .unwrap()
            .to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        for (case, bytes) in &cases {
            for file in [
                update::history_file(root.path()),
                update::transaction_file(root.path()),
                update::channel_file(root.path()),
                update::auto_check_file(root.path()),
                update::dismissed_file(root.path()),
            ] {
                std::fs::write(&file, bytes).unwrap();
            }
            std::fs::write(dir.join(update::HEALTH_FILE), bytes).unwrap();
            let result = std::panic::catch_unwind(|| {
                let _ = History::load(root.path()).offers("0.2.0");
                assert!(
                    Transaction::load(root.path()).is_err(),
                    "{case}: a damaged transaction must be refused"
                );
                let _ = crate::channel::load_channel(root.path());
                let _ = crate::auto_check::load(root.path());
                let _ = crate::offer::load_dismissed(root.path());
                let _ = crate::health::Health::read(&dir);
            });
            assert!(result.is_ok(), "a reader panicked on `{case}`");
            assert_eq!(
                std::fs::read(update::transaction_file(root.path())).unwrap(),
                *bytes,
                "{case}: the transaction must stay as it is"
            );
        }
        // A BOM is read.
        std::fs::write(
            update::history_file(root.path()),
            [b"\xef\xbb\xbf".as_slice(), valid_history].concat(),
        )
        .unwrap();
        assert_eq!(History::load(root.path()).rollbacks("0.2.0"), 1);
    }

    #[test]
    fn a_resumed_guardian_counts_its_rollback_once() {
        let root = Root::new("history-once");
        assert_eq!(
            History::record_rollback(root.path(), "0.2.0", "t1").unwrap(),
            1
        );
        // The guardian died after writing the history, before closing the transaction: resumed,
        // it records the same rollback again.
        assert_eq!(
            History::record_rollback(root.path(), "0.2.0", "t1").unwrap(),
            1
        );
        assert_eq!(History::load(root.path()).rollbacks("0.2.0"), 1);
        assert_eq!(
            History::record_rollback(root.path(), "0.2.0", "t2").unwrap(),
            2
        );
        // An older history, without the counted transactions, still reads.
        let path = update::history_file(root.path());
        std::fs::write(&path, r#"{"rollbacks":{"0.3.0":1}}"#).unwrap();
        assert_eq!(History::load(root.path()).rollbacks("0.3.0"), 1);
        // Only the last transactions are remembered.
        for index in 0..40 {
            History::record_rollback(root.path(), "0.4.0", &format!("x{index}")).unwrap();
        }
        assert_eq!(
            History::load(root.path()).counted.len(),
            REMEMBERED_TRANSACTIONS
        );
    }

    #[test]
    fn the_committed_packages_are_remembered_without_losing_the_rollbacks() {
        let root = Root::new("history-packages");
        History::record_rollback(root.path(), "0.2.0", "t1").unwrap();
        assert_eq!(History::load(root.path()).package_sha256("0.2.0"), None);
        History::record_package(root.path(), "0.2.0", " AB12 ").unwrap();
        let history = History::load(root.path());
        assert_eq!(history.package_sha256("0.2.0"), Some("ab12"));
        assert_eq!(history.rollbacks("0.2.0"), 1);
        // The same version committed again (a repair) keeps one entry, with the new digest.
        History::record_package(root.path(), "0.2.0", "cd34").unwrap();
        History::record_rollback(root.path(), "0.3.0", "t2").unwrap();
        let history = History::load(root.path());
        assert_eq!(history.package_sha256("0.2.0"), Some("cd34"));
        assert_eq!(history.packages.len(), 1);
        for index in 0..20 {
            History::record_package(root.path(), &format!("0.4.{index}"), "ef").unwrap();
        }
        let history = History::load(root.path());
        assert_eq!(history.packages.len(), REMEMBERED_PACKAGES);
        assert_eq!(history.package_sha256("0.2.0"), None);
        assert_eq!(history.package_sha256("0.4.19"), Some("ef"));
        // A history written by an older version still reads, and is written back without the field.
        let path = update::history_file(root.path());
        std::fs::write(&path, r#"{"rollbacks":{"0.3.0":1},"counted":["t2"]}"#).unwrap();
        History::record_rollback(root.path(), "0.3.0", "t3").unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("packages"));
    }

    const INSTALLED: &str = "0.1.0-b1.90";

    /// A fresh installation's full package in `packages\`, and the feed's entry for it.
    fn installed_package(root: &Root, body: &[u8]) -> (std::path::PathBuf, String) {
        let packages = root.path().join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        let package = packages.join(format!("gloof.velopack-probe-{INSTALLED}-full.nupkg"));
        std::fs::write(&package, body).unwrap();
        let sha = sha256_of(&package).unwrap();
        (package, sha)
    }

    fn announced(sha256: &str, size: u64) -> Announced<'_> {
        Announced {
            version: INSTALLED,
            sha256,
            size,
        }
    }

    #[test]
    fn a_fresh_installation_records_its_authenticated_package_once() {
        let root = Root::new("history-installed");
        History::record_rollback(root.path(), "0.0.9", "t0").unwrap();
        let body = b"the full package the setup installed".repeat(1000);
        let (package, sha) = installed_package(&root, &body);
        let size = body.len() as u64;
        // The feed's entry, in capitals as some feeds write it: recorded in lowercase.
        let recorded = History::record_installed_package(
            root.path(),
            INSTALLED,
            &package,
            announced(&sha.to_ascii_uppercase(), size),
        )
        .unwrap();
        assert_eq!(recorded, InstalledPackage::Recorded(sha.clone()));
        let history = History::load(root.path());
        assert_eq!(history.package_sha256(INSTALLED), Some(sha.as_str()));
        assert_eq!(history.rollbacks("0.0.9"), 1, "the rollbacks are kept");
        // The next start does not read the package again: even gone, it is known.
        std::fs::remove_file(&package).unwrap();
        assert_eq!(
            History::record_installed_package(
                root.path(),
                INSTALLED,
                &package,
                announced(&sha, size)
            )
            .unwrap(),
            InstalledPackage::Known
        );
        // A repair of the same version commits it again: one entry, never two.
        History::record_package(root.path(), INSTALLED, &sha).unwrap();
        History::record_package(root.path(), "0.2.0", &"2".repeat(64)).unwrap();
        let history = History::load(root.path());
        assert_eq!(history.packages.len(), 2);
        assert_eq!(history.package_sha256(INSTALLED), Some(sha.as_str()));
    }

    #[test]
    fn nothing_unauthenticated_is_recorded() {
        let root = Root::new("history-unauthenticated");
        let body = b"the full package the setup installed".repeat(1000);
        let (package, sha) = installed_package(&root, &body);
        let size = body.len() as u64;
        let record = |announced: Announced| {
            History::record_installed_package(root.path(), INSTALLED, &package, announced).unwrap()
        };
        // The feed's entry of another version.
        let other = Announced {
            version: "0.1.0-b1.91",
            sha256: &sha,
            size,
        };
        assert!(matches!(record(other), InstalledPackage::Mismatch(_)));
        // An entry without a usable digest.
        assert!(matches!(
            record(announced("", size)),
            InstalledPackage::Unavailable(_)
        ));
        assert!(matches!(
            record(announced(&"z".repeat(64), size)),
            InstalledPackage::Unavailable(_)
        ));
        // Another build of the same size, or of another size.
        assert!(matches!(
            record(announced(&"0".repeat(64), size)),
            InstalledPackage::Mismatch(why) if why.contains("SHA-256")
        ));
        assert!(matches!(
            record(announced(&sha, size + 1)),
            InstalledPackage::Mismatch(why) if why.contains("bytes")
        ));
        // The package altered after the setup: one byte flipped, same size.
        let mut altered = body.clone();
        altered[100] ^= 0x01;
        std::fs::write(&package, &altered).unwrap();
        assert!(matches!(
            record(announced(&sha, size)),
            InstalledPackage::Mismatch(_)
        ));
        // A transaction open: its guardian owns the history.
        std::fs::write(&package, &body).unwrap();
        let mut open = Transaction::create(root.path(), INSTALLED, "0.2.0", None).unwrap();
        assert!(matches!(
            record(announced(&sha, size)),
            InstalledPackage::Unavailable(why) if why.contains("open")
        ));
        assert_eq!(History::load(root.path()).package_sha256(INSTALLED), None);
        assert!(
            !update::history_file(root.path()).exists(),
            "nothing was written"
        );
        // Closed, the same package is recorded.
        open.fail(State::Aborted, "test").unwrap();
        assert_eq!(
            record(announced(&sha, size)),
            InstalledPackage::Recorded(sha.clone())
        );
    }

    #[test]
    fn a_digest_a_commit_recorded_is_never_replaced() {
        let root = Root::new("history-committed");
        let body = b"package".repeat(100);
        let (package, sha) = installed_package(&root, &body);
        History::record_package(root.path(), INSTALLED, &"c".repeat(64)).unwrap();
        assert_eq!(
            History::record_installed_package(
                root.path(),
                INSTALLED,
                &package,
                announced(&sha, body.len() as u64)
            )
            .unwrap(),
            InstalledPackage::Known
        );
        assert_eq!(
            History::load(root.path()).package_sha256(INSTALLED),
            Some("c".repeat(64).as_str())
        );
    }
}
