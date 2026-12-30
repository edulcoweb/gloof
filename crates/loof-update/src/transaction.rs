//! The durable automaton of one update.
//!
//! ```text
//! prepared ─► quiescing ─► swapped ─► probing ─► committed
//!    │            │           │          │
//!    └────────────┴─► aborted └──────────┴─► rolling_back ─► rolled_back
//! ```
//!
//! `aborted` keeps N−1 untouched (nothing was swapped); `rolled_back` re-applied N−1 after a swap.
//! Both, like `committed`, close the transaction: a new one may then open.
//!
//! A transaction is an update ([`Kind::Update`]), or the repair ([`Kind::Repair`]): the
//! installed version re-applied over itself, through the same automaton, data copy, probation and
//! rollback. A repair is written in format 2, which a guardian or a core older than the repair
//! refuses as unreadable (the shell starts, the file stays, updates are refused), where
//! a format 1 file would let it drive a repair it does not know as an update. An update keeps
//! format 1, byte for byte, so that every release still reads it.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use loof_profile::install::update;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The format of an update transaction, as every release reads it.
const FORMAT: u32 = 1;
/// The format of a transaction of another kind than an update.
const KIND_FORMAT: u32 = 2;

/// What a transaction does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// N−1 → N.
    #[default]
    Update,
    /// The installed version re-applied over itself: source and target are the same
    /// version, N−1's package is the same full package, set aside before the swap.
    Repair,
}

impl Kind {
    pub fn is_update(&self) -> bool {
        *self == Self::Update
    }

    /// The format a transaction of this kind is written in.
    fn format(self) -> u32 {
        match self {
            Self::Update => FORMAT,
            Self::Repair => KIND_FORMAT,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Opened by the core: N−1 kept aside, N downloaded and verified.
    Prepared,
    /// The core restored the taskbar, stopped its session and is exiting.
    Quiescing,
    /// The guardian applied N.
    Swapped,
    /// N runs; the guardian waits for its health proof.
    Probing,
    Committed,
    /// Nothing was swapped: N−1 is intact.
    Aborted,
    RollingBack,
    RolledBack,
}

impl State {
    /// A closed transaction: nothing left to drive.
    pub fn is_closed(self) -> bool {
        matches!(self, Self::Committed | Self::Aborted | Self::RolledBack)
    }

    /// Whether the automaton allows `self` → `next`.
    pub fn allows(self, next: State) -> bool {
        use State::*;
        matches!(
            (self, next),
            (Prepared, Quiescing | Aborted)
                // A guardian resumed after the core died before writing `quiescing` drives on.
                | (Prepared, Swapped)
                | (Quiescing, Swapped | Aborted)
                | (Swapped, Probing | RollingBack)
                | (Probing, Committed | RollingBack)
                | (RollingBack, RolledBack)
        )
    }
}

/// One update, as written in `update\transaction.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transaction {
    pub format: u32,
    /// Absent from an update, which keeps the file of format 1 as it always was.
    #[serde(default, skip_serializing_if = "Kind::is_update")]
    pub kind: Kind,
    pub id: String,
    pub state: State,
    /// The Velopack install root the transaction belongs to.
    pub install_root: PathBuf,
    pub source_version: String,
    pub target_version: String,
    /// The core that opened the transaction: the guardian waits for its exit before the swap.
    pub core_pid: Option<u32>,
    /// Publisher (simple display name of the signer) of N−1, recorded before the swap: when set,
    /// every PE of N must be validly signed by the same publisher.
    pub publisher: Option<String>,
    /// Why the transaction left its normal path (aborted, rolled back), for the diagnostic.
    pub reason: Option<String>,
    /// The data root the guardian copies before the swap and restores on rollback
    /// (`%APPDATA%\gloof` for the default profile), written by the core.
    #[serde(default)]
    pub data_root: Option<PathBuf>,
    /// The core of N the guardian launched for its probation: its exit before the proof rolls back.
    #[serde(default)]
    pub probe_pid: Option<u32>,
    /// The creation time of [`Self::probe_pid`] (`FILETIME`, 100 ns since 1601): after a reboot the
    /// pid may name another process, which only this tells apart. Absent from older files.
    #[serde(default)]
    pub probe_created: Option<u64>,
    /// The user's explicit choice after two rollbacks of this target: commit N as soon as
    /// it runs, without waiting for the health proof.
    #[serde(default)]
    pub unproven: bool,
    /// The user dismissed the outcome in Settings (or saw it fail live): no banner for it later.
    #[serde(default)]
    pub acknowledged: bool,
    /// SHA-256 of `n.nupkg` as the feed announced it: the guardian checks it again before the swap,
    /// since the copy in `update\<id>\` is not protected.
    #[serde(default)]
    pub target_sha256: Option<String>,
    /// The file name of N−1's full package in `packages\`, which the download of N deletes: an
    /// abort or a rollback puts it back, so that a new attempt finds it.
    #[serde(default)]
    pub previous_package_name: Option<String>,
    /// The PEs the applied package lists, which `current\` must hold after the swap besides the
    /// product executables (a repair). Empty for an update opened by an older core.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_files: Vec<String>,
    pub created_unix_ms: u64,
    pub updated_unix_ms: u64,
}

impl Transaction {
    /// The last transaction of `root`, closed, or `None`: refuses an open one and an unreadable
    /// file, which is never overwritten.
    pub fn ensure_none_open(root: &Path) -> io::Result<Option<Self>> {
        match Self::load(root)? {
            Some(open) if !open.state.is_closed() => Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("transaction {} is still open ({:?})", open.id, open.state),
            )),
            last => Ok(last),
        }
    }

    /// Opens a transaction in `prepared`. Refused while another one is still open. The packages and
    /// data copies of the older transactions go, except the last one's; their logs and
    /// records stay for the history Settings shows.
    pub fn create(
        root: &Path,
        source_version: &str,
        target_version: &str,
        core_pid: Option<u32>,
    ) -> io::Result<Self> {
        Self::open(root, Kind::Update, source_version, target_version, core_pid)
    }

    /// Opens the repair of `version`, the installed one, in `prepared`. The same rules as
    /// [`Self::create`]: refused while another transaction is open or unreadable.
    pub fn create_repair(root: &Path, version: &str, core_pid: Option<u32>) -> io::Result<Self> {
        Self::open(root, Kind::Repair, version, version, core_pid)
    }

    fn open(
        root: &Path,
        kind: Kind,
        source_version: &str,
        target_version: &str,
        core_pid: Option<u32>,
    ) -> io::Result<Self> {
        let last = Self::ensure_none_open(root)?;
        purge_folders(root, last.as_ref().map(|last| last.id.as_str()));
        let now = crate::unix_ms();
        let transaction = Self {
            format: kind.format(),
            kind,
            id: format!("{now}-{}", std::process::id()),
            state: State::Prepared,
            install_root: root.to_path_buf(),
            source_version: source_version.to_owned(),
            target_version: target_version.to_owned(),
            core_pid,
            publisher: None,
            reason: None,
            data_root: None,
            probe_pid: None,
            probe_created: None,
            unproven: false,
            acknowledged: false,
            target_sha256: None,
            previous_package_name: None,
            expected_files: Vec::new(),
            created_unix_ms: now,
            updated_unix_ms: now,
        };
        transaction.save()?;
        Ok(transaction)
    }

    pub fn is_repair(&self) -> bool {
        self.kind == Kind::Repair
    }

    /// The transaction of an install root, if one was ever written.
    pub fn load(root: &Path) -> io::Result<Option<Self>> {
        Self::load_file(&update::transaction_file(root))
    }

    pub fn load_file(path: &Path) -> io::Result<Option<Self>> {
        let body = match std::fs::read_to_string(path) {
            Ok(body) => body,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let transaction: Self = serde_json::from_str(&body).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid transaction {}: {error}", path.display()),
            )
        })?;
        // A future format is refused, and so is a kind written in a format that does not carry
        // it: a repair in format 1 is a file no release wrote.
        if transaction.format != transaction.kind.format() {
            let error = if matches!(transaction.format, FORMAT | KIND_FORMAT) {
                format!(
                    "transaction format {} does not carry a {:?}",
                    transaction.format, transaction.kind
                )
            } else {
                format!("unknown transaction format {}", transaction.format)
            };
            return Err(io::Error::new(io::ErrorKind::InvalidData, error));
        }
        Ok(Some(transaction))
    }

    /// Moves to `next` and writes it, or refuses a transition the automaton does not allow.
    pub fn advance(&mut self, next: State) -> io::Result<()> {
        if !self.state.allows(next) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("transition {:?} -> {next:?} refused", self.state),
            ));
        }
        self.state = next;
        self.updated_unix_ms = crate::unix_ms();
        self.save()
    }

    /// Records why the transaction leaves its normal path, then moves to `next`.
    pub fn fail(&mut self, next: State, reason: impl Into<String>) -> io::Result<()> {
        self.reason = Some(reason.into());
        self.advance(next)
    }

    /// Writes the current state without changing it (fields such as `publisher`).
    pub fn save(&self) -> io::Result<()> {
        let body = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        crate::write_atomic(&update::transaction_file(&self.install_root), &body)
    }

    /// The working folder of this transaction (`update\<id>\`).
    pub fn dir(&self) -> PathBuf {
        update::transaction_dir(&self.install_root, &self.id)
    }

    pub fn previous_package(&self) -> PathBuf {
        self.dir().join(update::PREVIOUS_PACKAGE)
    }

    pub fn target_package(&self) -> PathBuf {
        self.dir().join(update::TARGET_PACKAGE)
    }

    /// The copy of the data root taken before the swap.
    pub fn data_copy(&self) -> PathBuf {
        self.dir().join(update::DATA_COPY)
    }

    /// Where a rollback sets the data root N left aside, for the diagnostic.
    pub fn failed_data(&self) -> PathBuf {
        self.dir().join(update::FAILED_DATA)
    }

    /// Checks `n.nupkg` against [`Self::target_sha256`]. A transaction opened by an
    /// older core, without the digest, is only checked for presence.
    pub fn verify_target_package(&self) -> Result<(), String> {
        let package = self.target_package();
        if !package.is_file() {
            return Err(format!("package missing: {}", package.display()));
        }
        let Some(expected) = self.target_sha256.as_deref() else {
            return Ok(());
        };
        let actual =
            sha256_of(&package).map_err(|error| format!("{}: {error}", package.display()))?;
        if actual.eq_ignore_ascii_case(expected.trim()) {
            Ok(())
        } else {
            Err(format!(
                "{}: SHA-256 mismatch ({actual}, the feed announced {expected})",
                package.display()
            ))
        }
    }

    /// Puts N−1's full package back in `packages\` when the download of N deleted it,
    /// after an abort or a rollback. `Ok(false)` when nothing had to be done.
    pub fn put_back_previous_package(&self) -> io::Result<bool> {
        let packages = self.install_root.join("packages");
        let marker = format!("-{}-", self.source_version);
        let present = std::fs::read_dir(&packages).is_ok_and(|entries| {
            entries.flatten().any(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.contains(&marker) && name.ends_with("full.nupkg"))
            })
        });
        let previous = self.previous_package();
        if present || !previous.is_file() {
            return Ok(false);
        }
        let name = self
            .previous_package_name
            .clone()
            .filter(|name| {
                name.contains(&marker)
                    && name.ends_with("full.nupkg")
                    && !name.contains(['\\', '/'])
            })
            .unwrap_or_else(|| format!("gloof-{}-full.nupkg", self.source_version));
        std::fs::create_dir_all(&packages)?;
        let staging = packages.join(format!("{name}.restoring"));
        std::fs::copy(&previous, &staging)?;
        loof_winsys::fs::rename(&staging, packages.join(name))?;
        Ok(true)
    }
}

/// The SHA-256 of a file, in lowercase hexadecimal.
pub fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut digest = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 16];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    Ok(crate::lower_hex(&digest.finalize()))
}

/// Empties the working folders of `update\` but `keep`'s of what weighs (packages, data copies,
/// health proof) for transactions nobody will resume; `guardian.log` and the other small files
/// stay. Best effort: what is in use stays until the next transaction.
fn purge_folders(root: &Path, keep: Option<&str>) {
    let Ok(entries) = std::fs::read_dir(update::dir(root)) else {
        return;
    };
    for entry in entries.flatten() {
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if !is_dir || keep.is_some_and(|keep| entry.file_name() == keep) {
            continue;
        }
        let dir = entry.path();
        for file in [
            update::PREVIOUS_PACKAGE,
            update::TARGET_PACKAGE,
            update::HEALTH_FILE,
        ] {
            let _ = std::fs::remove_file(dir.join(file));
        }
        let Ok(inner) = std::fs::read_dir(&dir) else {
            continue;
        };
        for item in inner.flatten() {
            let name = item.file_name();
            let name = name.to_string_lossy();
            let heavy = [update::DATA_COPY, update::FAILED_DATA]
                .iter()
                .any(|copy| name == *copy || name.starts_with(&format!("{copy}.")));
            if heavy && item.file_type().is_ok_and(|kind| kind.is_dir()) {
                let _ = std::fs::remove_dir_all(item.path());
            } else if heavy {
                let _ = std::fs::remove_file(item.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Root;

    #[test]
    fn the_automaton_allows_only_its_transitions() {
        use State::*;
        let all = [
            Prepared,
            Quiescing,
            Swapped,
            Probing,
            Committed,
            Aborted,
            RollingBack,
            RolledBack,
        ];
        let allowed = [
            (Prepared, Quiescing),
            (Prepared, Aborted),
            (Prepared, Swapped),
            (Quiescing, Swapped),
            (Quiescing, Aborted),
            (Swapped, Probing),
            (Swapped, RollingBack),
            (Probing, Committed),
            (Probing, RollingBack),
            (RollingBack, RolledBack),
        ];
        for from in all {
            for to in all {
                assert_eq!(
                    from.allows(to),
                    allowed.contains(&(from, to)),
                    "{from:?} -> {to:?}"
                );
            }
        }
        // Closed states lead nowhere.
        for closed in [Committed, Aborted, RolledBack] {
            assert!(closed.is_closed());
            assert!(all.iter().all(|next| !closed.allows(*next)));
        }
    }

    #[test]
    fn a_transaction_survives_on_disk_and_resumes_where_it_was() {
        let root = Root::new("resume");
        let mut opened = Transaction::create(root.path(), "0.1.0-a", "0.1.0-b", Some(42)).unwrap();
        opened.advance(State::Quiescing).unwrap();
        opened.publisher = Some("Yann Mithieux".into());
        opened.save().unwrap();
        opened.advance(State::Swapped).unwrap();

        let resumed = Transaction::load(root.path()).unwrap().unwrap();
        assert_eq!(resumed, opened);
        assert_eq!(resumed.state, State::Swapped);
        assert!(resumed.dir().starts_with(update::dir(root.path())));
        assert!(resumed.previous_package().ends_with("n-1.nupkg"));
        // No temporary file is left next to it.
        let names: Vec<_> = std::fs::read_dir(update::dir(root.path()))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["transaction.json"]);
    }

    #[test]
    fn a_second_transaction_waits_for_the_first_to_close() {
        let root = Root::new("concurrent");
        let mut first = Transaction::create(root.path(), "a", "b", None).unwrap();
        let refused = Transaction::create(root.path(), "a", "c", None).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        first.fail(State::Aborted, "current\\ locked").unwrap();
        let second = Transaction::create(root.path(), "a", "c", None).unwrap();
        assert_ne!(second.id, first.id);
        assert_eq!(second.state, State::Prepared);
    }

    #[test]
    fn a_new_transaction_purges_the_older_packages_and_copies() {
        let root = Root::new("purge");
        let fill = |transaction: &Transaction| {
            let dir = transaction.dir();
            std::fs::create_dir_all(dir.join("data/themes")).unwrap();
            std::fs::create_dir_all(dir.join("failed-data")).unwrap();
            std::fs::write(dir.join("data/themes/t.toml"), b"t").unwrap();
            std::fs::write(dir.join("failed-data.restored"), b"").unwrap();
            for file in [
                "n-1.nupkg",
                "n.nupkg",
                "health.json",
                "guardian.log",
                "transaction.json",
            ] {
                std::fs::write(dir.join(file), b"x").unwrap();
            }
        };
        let mut first = Transaction::create(root.path(), "a", "b", None).unwrap();
        fill(&first);
        first.fail(State::Aborted, "x").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut second = Transaction::create(root.path(), "a", "b", None).unwrap();
        // The first one is the last closed transaction: kept whole.
        assert!(first.previous_package().is_file());
        assert!(first.data_copy().is_dir());
        fill(&second);
        second.fail(State::Aborted, "y").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let third = Transaction::create(root.path(), "a", "b", None).unwrap();
        // Now the second is the last; the first keeps only its log and its record.
        let left: std::collections::BTreeSet<_> = std::fs::read_dir(first.dir())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            left,
            ["guardian.log", "transaction.json"]
                .map(String::from)
                .into()
        );
        assert!(second.previous_package().is_file());
        assert!(second.data_copy().is_dir());
        assert!(update::transaction_file(root.path()).is_file());
        assert_eq!(third.state, State::Prepared);
    }

    #[test]
    fn the_target_package_is_checked_against_the_feed_digest() {
        let root = Root::new("sha");
        let mut transaction = Transaction::create(root.path(), "a", "b", None).unwrap();
        assert!(
            transaction
                .verify_target_package()
                .unwrap_err()
                .contains("package missing")
        );
        std::fs::create_dir_all(transaction.dir()).unwrap();
        std::fs::write(transaction.target_package(), b"abc").unwrap();
        // An older transaction without the digest is only checked for presence.
        assert_eq!(transaction.verify_target_package(), Ok(()));
        transaction.target_sha256 =
            Some("BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD".into());
        assert_eq!(transaction.verify_target_package(), Ok(()));
        // Truncated: refused before anything is swapped.
        std::fs::write(transaction.target_package(), b"a").unwrap();
        assert!(
            transaction
                .verify_target_package()
                .unwrap_err()
                .contains("SHA-256 mismatch")
        );
    }

    #[test]
    fn the_previous_package_goes_back_to_packages_once() {
        let root = Root::new("put-back");
        let packages = root.path().join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        let mut transaction =
            Transaction::create(root.path(), "0.1.0-b1.70", "0.1.0-b1.71", None).unwrap();
        transaction.previous_package_name =
            Some("gloof.velopack-probe-0.1.0-b1.70-full.nupkg".into());
        std::fs::create_dir_all(transaction.dir()).unwrap();
        std::fs::write(transaction.previous_package(), b"n-1").unwrap();
        // The download of N left only N in packages\.
        std::fs::write(
            packages.join("gloof.velopack-probe-0.1.0-b1.71-b1-full.nupkg"),
            b"n",
        )
        .unwrap();
        assert!(transaction.put_back_previous_package().unwrap());
        let restored = packages.join("gloof.velopack-probe-0.1.0-b1.70-full.nupkg");
        assert_eq!(std::fs::read(&restored).unwrap(), b"n-1");
        assert!(!transaction.put_back_previous_package().unwrap());
        // A name that does not carry the version, or a path, falls back to a safe one.
        std::fs::remove_file(&restored).unwrap();
        transaction.previous_package_name = Some(r"..\elsewhere-0.1.0-b1.70-full.nupkg".into());
        assert!(transaction.put_back_previous_package().unwrap());
        assert!(packages.join("gloof-0.1.0-b1.70-full.nupkg").is_file());
    }

    #[test]
    fn a_file_written_before_the_probe_creation_time_still_loads() {
        let root = Root::new("old-probe");
        let mut transaction = Transaction::create(root.path(), "a", "b", None).unwrap();
        transaction.probe_pid = Some(4242);
        transaction.probe_created = Some(133_000_000_000_000_000);
        transaction.save().unwrap();
        assert_eq!(
            Transaction::load(root.path())
                .unwrap()
                .unwrap()
                .probe_created,
            Some(133_000_000_000_000_000)
        );
        let mut old: serde_json::Value = serde_json::to_value(&transaction).unwrap();
        old.as_object_mut().unwrap().remove("probe_created");
        std::fs::write(update::transaction_file(root.path()), old.to_string()).unwrap();
        let loaded = Transaction::load(root.path()).unwrap().unwrap();
        assert_eq!(loaded.probe_pid, Some(4242));
        assert_eq!(loaded.probe_created, None);
    }

    #[test]
    fn a_refused_transition_changes_nothing_on_disk() {
        let root = Root::new("refused");
        let mut transaction = Transaction::create(root.path(), "a", "b", None).unwrap();
        assert!(transaction.advance(State::Committed).is_err());
        assert_eq!(transaction.state, State::Prepared);
        assert_eq!(
            Transaction::load(root.path()).unwrap().unwrap().state,
            State::Prepared
        );
    }

    #[test]
    fn a_damaged_or_future_file_is_an_error_not_a_reset() {
        let root = Root::new("damaged");
        let path = update::transaction_file(root.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(
            Transaction::load(root.path()).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        // And it blocks a new transaction rather than being overwritten.
        assert!(Transaction::create(root.path(), "a", "b", None).is_err());
        let mut future: serde_json::Value = serde_json::to_value(Transaction {
            format: 3,
            kind: Kind::Update,
            id: "x".into(),
            state: State::Prepared,
            install_root: root.path().into(),
            source_version: "a".into(),
            target_version: "b".into(),
            core_pid: None,
            publisher: None,
            reason: None,
            data_root: None,
            probe_pid: None,
            probe_created: None,
            unproven: false,
            acknowledged: false,
            target_sha256: None,
            previous_package_name: None,
            expected_files: Vec::new(),
            created_unix_ms: 0,
            updated_unix_ms: 0,
        })
        .unwrap();
        future["format"] = 3.into();
        std::fs::write(&path, future.to_string()).unwrap();
        let error = Transaction::load(root.path()).unwrap_err();
        assert!(error.to_string().contains("unknown transaction format 3"));
    }

    #[test]
    fn an_update_stays_in_format_1_as_every_release_reads_it() {
        let root = Root::new("kind-update");
        let update = Transaction::create(root.path(), "a", "b", None).unwrap();
        assert_eq!(update.kind, Kind::Update);
        let body = std::fs::read_to_string(update::transaction_file(root.path())).unwrap();
        let written: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(written["format"], 1);
        // No field an older release does not know of: the file is the same as for an update.
        assert!(written.get("kind").is_none(), "{body}");
        assert!(written.get("expected_files").is_none(), "{body}");
        assert!(!update.is_repair());
    }

    #[test]
    fn a_repair_is_written_in_format_2_from_the_installed_version_to_itself() {
        let root = Root::new("kind-repair");
        let mut repair = Transaction::create_repair(root.path(), "0.1.0-b1.9", Some(7)).unwrap();
        assert!(repair.is_repair());
        assert_eq!(repair.source_version, repair.target_version);
        repair.expected_files = vec!["gloof-core.exe".into(), "x.dll".into()];
        repair.save().unwrap();
        let body = std::fs::read_to_string(update::transaction_file(root.path())).unwrap();
        let written: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(written["format"], 2);
        assert_eq!(written["kind"], "repair");
        let loaded = Transaction::load(root.path()).unwrap().unwrap();
        assert_eq!(loaded, repair);
        // It blocks another transaction like an update does.
        assert!(Transaction::create(root.path(), "0.1.0-b1.9", "0.1.0-b1.10", None).is_err());
        repair.fail(State::Aborted, "x").unwrap();
        assert!(Transaction::create(root.path(), "0.1.0-b1.9", "0.1.0-b1.10", None).is_ok());
    }

    #[test]
    fn a_kind_in_the_wrong_format_or_an_unknown_kind_is_unreadable() {
        let root = Root::new("kind-refused");
        let repair = Transaction::create_repair(root.path(), "v", None).unwrap();
        let path = update::transaction_file(root.path());
        let mut value = serde_json::to_value(&repair).unwrap();
        // A repair in format 1: what an older guardian would take for an update.
        value["format"] = 1.into();
        std::fs::write(&path, value.to_string()).unwrap();
        let error = Transaction::load(root.path()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(
            error.to_string().contains("does not carry a Repair"),
            "{error}"
        );
        // An update in format 2.
        let mut update = value.clone();
        update.as_object_mut().unwrap().remove("kind");
        update["format"] = 2.into();
        std::fs::write(&path, update.to_string()).unwrap();
        assert!(Transaction::load(root.path()).is_err());
        // A kind of a later release.
        value["format"] = 2.into();
        value["kind"] = "downgrade".into();
        std::fs::write(&path, value.to_string()).unwrap();
        let error = Transaction::load(root.path()).unwrap_err();
        assert!(error.to_string().contains("invalid transaction"), "{error}");
        // None of them is overwritten by a new transaction.
        assert!(Transaction::create_repair(root.path(), "v", None).is_err());
    }
}
