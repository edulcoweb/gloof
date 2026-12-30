//! The core's side of the update transaction: it opens the transaction and hands
//! over to the guardian, and at startup it hands back an interrupted one.
//!
//! - `gloof-core --update-apply <feed> <version> [--no-launch]` (`<feed>`: a folder or an
//!   address, see [`Feed`]), started as a second process,
//!   takes the instance from the running session through the usual cooperative handoff: the shell
//!   is stopped and its taskbar restored before anything else. It then sets N−1 aside (an SDK
//!   download deletes it), downloads N from the feed through Velopack and checks it, writes
//!   `prepared`, then `quiescing`, copies the guardian outside the install root and starts it, and
//!   exits. Settings' *Update and restart* reaches the same functions from the running
//!   session, through [`session`].
//! - At startup, under the instance guard and before any shell mutation, an open transaction that
//!   is not this process's own probation goes back to the guardian. An unreadable transaction file
//!   no longer blocks the shell: the core starts, keeps the file as it is, writes a
//!   shell incident, and refuses updates until someone looks at it. A core the guardian relaunched
//!   after a rollback it could not finish, or after any other error, starts its shell with the
//!   taskbar visible; so does a core that cannot hand the transaction back (a full disk).
//!
//! Never in a candidate session. On the public install only the default profile updates; the
//! disposable probe identity also accepts a named profile, which keeps its tests away from the
//! developer's session.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use loof_profile::Profile;
use loof_profile::install::{self, update};
use loof_update::fault;
use loof_update::health::Health;
use loof_update::history::History;
use loof_update::transaction::{State, Transaction};
use sha2::{Digest, Sha256};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use velopack::locator::VelopackLocatorConfig;
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, UpdateOptions, VelopackAsset};

mod channel;
pub mod offer;
pub mod repair;
pub mod session;
mod source;

const FLAG: &str = "--update-apply";
const NO_LAUNCH: &str = "--no-launch";
/// The explicit choice left to the user after two rollbacks of the same target: apply it
/// without waiting for the health proof.
const UNPROVEN: &str = "--accept-unproven";
/// Test harness: `1` keeps every guardian this core starts from launching a release, the one it
/// resumes at startup included. Never on the public install.
const NO_LAUNCH_ENV: &str = "LOOF_UPDATE_NO_LAUNCH";
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// Is this launch an `--update-apply`? Read before the instance is taken.
pub fn apply_requested() -> bool {
    std::env::args_os().nth(1).is_some_and(|arg| arg == FLAG)
}

/// Handles `--update-apply`. `Ok(false)` when the flag is absent: the core starts normally.
pub fn run_if_requested() -> io::Result<bool> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_none_or(|arg| arg != FLAG) {
        return Ok(false);
    }
    let usage = || {
        io::Error::other(format!(
            "usage: {FLAG} FEED VERSION [{NO_LAUNCH}] [{UNPROVEN}]"
        ))
    };
    let [_, feed, version, flags @ ..] = args.as_slice() else {
        return Err(usage());
    };
    let (mut no_launch, mut unproven) = (false, false);
    for flag in flags {
        match flag.to_str() {
            Some(NO_LAUNCH) => no_launch = true,
            Some(UNPROVEN) => unproven = true,
            _ => return Err(usage()),
        }
    }
    let version = version
        .to_str()
        .ok_or_else(|| io::Error::other("the target version is not text"))?;
    let feed = Feed::parse(feed)
        .map_err(io::Error::other)?
        .ok_or_else(usage)?;
    let root = updatable_root()?;
    let mut transaction = prepare(&root, &feed, version, unproven, None)?;
    hand_over(&mut transaction, no_launch)?;
    eprintln!(
        "[loof-core] update {} -> {} handed to the guardian",
        transaction.source_version, transaction.target_version
    );
    Ok(true)
}

/// What the core does at startup with the transaction of its install root.
#[derive(Debug)]
enum Resume {
    /// No transaction, a closed one, or this core is N on probation: the shell starts.
    Start,
    /// Q1: the file cannot be read; the shell starts, the file stays, updates are refused.
    Unreadable(String),
    /// Q2: relaunched after a rollback that could not finish; the shell starts, taskbar visible.
    Fallback(Transaction),
    /// An interrupted transaction goes back to the guardian; this core exits.
    HandBack(Transaction),
}

/// [`Resume`] from what was read and from the ids the guardian passed to this process.
fn resume_decision(
    loaded: io::Result<Option<Transaction>>,
    probation_id: Option<&str>,
    fallback_id: Option<&str>,
) -> Resume {
    let transaction = match loaded {
        Ok(Some(transaction)) if !transaction.state.is_closed() => transaction,
        Ok(_) => return Resume::Start,
        Err(error) => return Resume::Unreadable(error.to_string()),
    };
    // N started by the guardian for its probation: this core is the one being proven.
    if transaction.state == State::Probing && probation_id == Some(transaction.id.as_str()) {
        return Resume::Start;
    }
    // Relaunched by a guardian that could not go on: a rollback that cannot finish, or any
    // error once it held the transaction (a full disk), whatever state it left.
    if fallback_id == Some(transaction.id.as_str()) {
        return Resume::Fallback(transaction);
    }
    Resume::HandBack(transaction)
}

/// At startup: an open transaction the guardian must finish. `true` when the core handed it back
/// and must exit without starting the shell. Never an error: whatever fails here, the shell starts
/// (the taskbar visible when a transaction stays open).
pub fn resume_if_open() -> bool {
    let Ok(root) = updatable_root() else {
        return false;
    };
    let probation_id = std::env::var(update::TRANSACTION_ENV).ok();
    let fallback_id = std::env::var(update::FALLBACK_ENV).ok();
    match resume_decision(
        Transaction::load(&root),
        probation_id.as_deref(),
        fallback_id.as_deref(),
    ) {
        Resume::Start => false,
        // Q1: a shell that never starts is worse than a blocked update. The file stays as it is
        // (`Transaction::create` refuses to open another one), the incident says why.
        Resume::Unreadable(error) => {
            eprintln!("[loof-core] update transaction unreadable, updates refused: {error}");
            crate::diagnostics::record(
                "update_transaction_unreadable",
                serde_json::json!({
                    "file": update::transaction_file(&root),
                    "error": error,
                }),
            );
            false
        }
        // Q2: relaunched by a guardian whose rollback could not finish. This session gives the
        // user a shell, taskbar visible; the next start hands the transaction back again.
        Resume::Fallback(transaction) => {
            FALLBACK_SESSION.store(true, Ordering::Release);
            eprintln!(
                "[loof-core] update to {} could not finish ({:?}): shell started, taskbar kept visible",
                transaction.target_version, transaction.state
            );
            crate::diagnostics::record(
                "update_rollback_stuck",
                serde_json::json!({
                    "transaction": transaction.id,
                    "state": transaction.state,
                    "target": transaction.target_version,
                    "reason": transaction.reason,
                }),
            );
            false
        }
        Resume::HandBack(mut transaction) => {
            eprintln!(
                "[loof-core] update {} -> {} interrupted at {:?}: back to the guardian",
                transaction.source_version, transaction.target_version, transaction.state
            );
            match hand_back(&mut transaction, |transaction| {
                start_guardian(transaction, false)
            }) {
                Ok(()) => true,
                // A full disk, a guardian that cannot be copied: exiting here would leave the
                // taskbar hidden by the last session, at every logon. The shell starts instead,
                // taskbar visible; the open transaction keeps refusing updates.
                Err(error) => {
                    FALLBACK_SESSION.store(true, Ordering::Release);
                    eprintln!(
                        "[loof-core] update transaction not handed back ({error}): shell started, taskbar kept visible"
                    );
                    crate::diagnostics::record(
                        "update_hand_back_failed",
                        serde_json::json!({
                            "transaction": transaction.id,
                            "state": transaction.state,
                            "error": error.to_string(),
                        }),
                    );
                    false
                }
            }
        }
    }
}

/// Gives an interrupted transaction back to the guardian `start` launches, this core recorded as
/// the one it waits for.
fn hand_back(
    transaction: &mut Transaction,
    start: impl FnOnce(&Transaction) -> io::Result<()>,
) -> io::Result<()> {
    transaction.core_pid = Some(std::process::id());
    transaction.save()?;
    start(transaction)
}

/// N on probation: launched by the guardian with the id of a `probing`
/// transaction. A candidate session may be on probation too: it opens no transaction, but nothing
/// stops it from proving its health.
struct Probation {
    root: PathBuf,
    dir: PathBuf,
    transaction_file: PathBuf,
    id: String,
    version: String,
    config_loaded: AtomicBool,
    proved: AtomicBool,
    committed: AtomicBool,
    last_look: Mutex<Option<Instant>>,
}

static PROBATION: OnceLock<Option<Probation>> = OnceLock::new();
/// This session was relaunched after a rollback that could not finish.
static FALLBACK_SESSION: AtomicBool = AtomicBool::new(false);

/// How often a core on probation looks for the commit before it hides the taskbar.
const COMMIT_LOOK: Duration = Duration::from_secs(1);

fn probation() -> Option<&'static Probation> {
    PROBATION
        .get_or_init(|| {
            let id = std::env::var(update::TRANSACTION_ENV).ok()?;
            let root = velopack_root(&std::env::current_exe().ok()?)?;
            let transaction = Transaction::load(&root).ok()??;
            (transaction.id == id && transaction.state == State::Probing).then(|| {
                eprintln!(
                    "[loof-core] on probation for {} (transaction {id})",
                    transaction.target_version
                );
                Probation {
                    root: root.clone(),
                    dir: transaction.dir(),
                    transaction_file: update::transaction_file(&root),
                    id,
                    version: transaction.target_version,
                    config_loaded: AtomicBool::new(false),
                    proved: AtomicBool::new(false),
                    committed: AtomicBool::new(false),
                    last_look: Mutex::new(None),
                }
            })
        })
        .as_ref()
}

/// Called once the configuration is read: a fallback to safe defaults withholds the proof, since N
/// would then run without the user's configuration.
pub fn note_config(loaded_without_fallback: bool) {
    if let Some(probation) = probation() {
        // K1 `core.migration`: N breaks the configuration it just read and withholds its proof.
        let loaded_without_fallback = if fault::armed(&probation.root, "core.migration") {
            break_configuration();
            false
        } else {
            loaded_without_fallback
        };
        probation
            .config_loaded
            .store(loaded_without_fallback, Ordering::Release);
        if !loaded_without_fallback {
            eprintln!("[loof-core] configuration fell back to defaults: no health proof");
        }
    }
}

/// K1 `core.migration`: a faulty migration, as the rollback sees it: invalid TOML in place of the
/// user's configuration.
fn break_configuration() {
    let Some(file) = Profile::current()
        .ok()
        .and_then(|profile| profile.roaming_dir())
        .map(|root| root.join(loof_profile::CONFIG_FILE))
    else {
        return;
    };
    match std::fs::write(&file, "[fault core.migration\nversion = = broken\n") {
        Ok(()) => eprintln!("[fault] core.migration: {} overwritten", file.display()),
        Err(error) => eprintln!("[fault] core.migration: {}: {error}", file.display()),
    }
}

/// Called on every readiness of the session: on probation, the first one writes the proof.
pub fn on_session_ready(generation: u64) {
    let Some(probation) = probation() else {
        return;
    };
    if !probation.config_loaded.load(Ordering::Acquire)
        || probation.proved.swap(true, Ordering::AcqRel)
    {
        return;
    }
    if withholds_proof() {
        eprintln!(
            "[loof-core] {WITHHOLD_PROOF_ENV}=1: health proof withheld, the guardian rolls back"
        );
        return;
    }
    match Health::new(&probation.id, &probation.version, generation).write(&probation.dir) {
        Ok(()) => eprintln!(
            "[loof-core] health proof written (generation {generation}) for {}",
            probation.version
        ),
        Err(error) => {
            probation.proved.store(false, Ordering::Release);
            eprintln!("[loof-core] health proof not written: {error}");
        }
    }
}

/// Test harness: `1` makes N on probation withhold its health proof, so that the rollback and the
/// double failure can be played from Settings. Never on
/// the public installation.
const WITHHOLD_PROOF_ENV: &str = "LOOF_UPDATE_WITHHOLD_PROOF";

fn withholds_proof() -> bool {
    std::env::var(WITHHOLD_PROOF_ENV).is_ok_and(|value| value == "1")
        && std::env::current_exe().is_ok_and(|exe| install::public_install_root(&exe).is_none())
}

/// Whether the session may hide the taskbar: always, except on probation until the guardian
/// commits (the taskbar stays visible while N proves itself), and never in the session relaunched
/// after a rollback that could not finish.
pub fn taskbar_may_hide() -> bool {
    if FALLBACK_SESSION.load(Ordering::Acquire) {
        return false;
    }
    let Some(probation) = probation() else {
        return true;
    };
    if probation.committed.load(Ordering::Acquire) {
        return true;
    }
    if let Ok(mut last) = probation.last_look.lock() {
        if last.is_some_and(|at| at.elapsed() < COMMIT_LOOK) {
            return false;
        }
        *last = Some(Instant::now());
    }
    let committed = Transaction::load_file(&probation.transaction_file)
        .ok()
        .flatten()
        .is_some_and(|transaction| {
            transaction.id == probation.id && transaction.state == State::Committed
        });
    if committed {
        probation.committed.store(true, Ordering::Release);
        eprintln!("[loof-core] update committed: the taskbar may be hidden");
    }
    committed
}

/// Why this core does not update.
enum Refusal {
    Candidate,
    NotInstalled,
    NonDefaultProfile,
    Unreadable(String),
}

impl Refusal {
    /// The sentence Settings shows (`UpdateStatus::blocked`).
    fn for_user(&self) -> String {
        match self {
            Self::Candidate => "A candidate session does not update.".into(),
            Self::NotInstalled => {
                "Development build: only an installed release updates itself.".into()
            }
            Self::NonDefaultProfile => {
                "On the public installation, only the default profile updates.".into()
            }
            Self::Unreadable(error) => format!("Updates are unavailable: {error}"),
        }
    }

    /// The sentence the repair's diagnostic shows.
    fn for_repair(&self) -> String {
        match self {
            Self::Candidate => "A candidate session does not repair gloof.".into(),
            Self::NotInstalled => {
                "Development build: only gloof installed by its setup can be repaired.".into()
            }
            Self::NonDefaultProfile => {
                "On the public installation, only the default profile repairs gloof.".into()
            }
            Self::Unreadable(error) => format!("Repair is unavailable: {error}"),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Candidate => "a candidate session never updates",
            Self::NotInstalled => "not running from a Velopack installation",
            Self::NonDefaultProfile => {
                "on the public installation only the default profile updates"
            }
            Self::Unreadable(error) => error,
        })
    }
}

/// The Velopack install root this core may update, or why not.
fn eligible_root() -> Result<PathBuf, Refusal> {
    let profile = Profile::current().map_err(|error| Refusal::Unreadable(error.to_string()))?;
    if profile.is_candidate() {
        return Err(Refusal::Candidate);
    }
    let exe = std::env::current_exe().map_err(|error| Refusal::Unreadable(error.to_string()))?;
    let root = velopack_root(&exe).ok_or(Refusal::NotInstalled)?;
    let public = install::public_install_root(&exe).is_some();
    if public && !profile.is_default() {
        return Err(Refusal::NonDefaultProfile);
    }
    Ok(root)
}

fn updatable_root() -> io::Result<PathBuf> {
    eligible_root().map_err(|refusal| io::Error::other(refusal.to_string()))
}

/// The install root when `exe` runs from its `current\`, next to Velopack's `Update.exe`.
fn velopack_root(exe: &Path) -> Option<PathBuf> {
    let current = exe.parent()?;
    let named_current = current
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("current"));
    let root = current.parent()?;
    (named_current && install::update_exe(root).is_file()).then(|| root.to_path_buf())
}

/// What `prepare` reports to a session that shows it (Settings).
enum Step {
    /// N being downloaded, from 0 to 100.
    Downloading(u8),
    /// N downloaded: checking it and copying it next to N−1.
    Verifying,
}

type Progress<'a> = Option<&'a (dyn Fn(Step) + Sync)>;

/// The feed of the public installation: one folder for every channel, which Velopack tells
/// apart by file name (`releases.<channel>.json`). A version names one package
/// (`gloof-<version>-<channel>-full.nupkg`, after the channel it was first published on), which a
/// promotion lists in the manifest of a more stable channel too.
///
/// The folder above, `updates/`, is the one releases before 0.2.0 read. They install whatever
/// it lists, and roll back a release signed by another publisher: it stays on the last release
/// signed like them, which reads this one and knows how to ask for a manual download.
pub const PUBLIC_FEED: &str = "https://gloof.app/updates/v2/";

/// Where the releases of a channel are published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Feed {
    /// A local folder: the disposable identity's tests, before anything is online.
    Folder(PathBuf),
    /// A web site. Always `https://`, except a server on this machine (tests).
    Http(String),
}

impl Feed {
    /// A feed as `LOOF_UPDATE_FEED` or `--update-apply` gives it: an address or a folder. `None`
    /// when empty; an error for plain `http://` to another machine, which nobody may tamper with.
    pub fn parse(text: &std::ffi::OsStr) -> Result<Option<Self>, String> {
        let Some(text) = text.to_str() else {
            return Ok(Some(Self::Folder(PathBuf::from(text))));
        };
        let text = text.trim();
        let lower = text.to_ascii_lowercase();
        if text.is_empty() {
            Ok(None)
        } else if lower.starts_with("https://") {
            Ok(Some(Self::Http(text.to_owned())))
        } else if let Some(rest) = lower.strip_prefix("http://") {
            let host = match rest.find(']') {
                Some(end) if rest.starts_with('[') => &rest[..=end],
                _ => rest.split(['/', ':']).next().unwrap_or_default(),
            };
            if matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
                Ok(Some(Self::Http(text.to_owned())))
            } else {
                Err(format!(
                    "{text}: an update source on the network must use https://"
                ))
            }
        } else {
            Ok(Some(Self::Folder(PathBuf::from(text))))
        }
    }
}

/// The Velopack manager reading `channel` in `feed`, and how to name the feed in messages.
/// `channel` is always explicit: left to Velopack, it would be the one inscribed in the
/// installed package, which a promoted release does not change. Never a downgrade.
fn open_feed(feed: &Feed, channel: &str) -> io::Result<(UpdateManager, String)> {
    open_feed_located(feed, channel, None)
}

/// [`open_feed`] with an explicit Velopack locator (tests); `None` locates the running
/// installation from the current executable.
fn open_feed_located(
    feed: &Feed,
    channel: &str,
    locator: Option<VelopackLocatorConfig>,
) -> io::Result<(UpdateManager, String)> {
    let options = Some(UpdateOptions {
        AllowVersionDowngrade: false,
        ExplicitChannel: Some(channel.to_owned()),
        MaximumDeltasBeforeFallback: -1,
    });
    let (source, name) = feed_source(feed)?;
    let manager = UpdateManager::new(source, options, locator).map_err(io::Error::other)?;
    Ok((manager, format!("{name} (channel {channel})")))
}

/// The source reading `feed`, with the name the logs give it.
fn feed_source(feed: &Feed) -> io::Result<(source::FeedSource, String)> {
    Ok(match feed {
        Feed::Folder(folder) => {
            let folder = std::fs::canonicalize(folder)?;
            let name = folder.display().to_string();
            (source::FeedSource::folder(&folder), name)
        }
        Feed::Http(url) => (source::FeedSource::http(url), url.clone()),
    })
}

/// Whether the manifest of `channel` in `feed` lists a full release. A channel that has no
/// manifest yet has none; a manifest that cannot be read is an error, not an answer.
fn channel_has_release(feed: &Feed, channel: &str) -> io::Result<bool> {
    use velopack::sources::UpdateSource;
    let (source, _) = feed_source(feed)?;
    let assets = source
        .get_release_feed(channel, &velopack::bundle::Manifest::default(), "")
        .map_err(io::Error::other)?
        .Assets;
    Ok(assets.iter().any(is_full_release))
}

/// A plain `*.nupkg` file name: no folder, drive, stream or parent in it.
fn is_package_file_name(name: &str) -> bool {
    name.len() <= 255
        && name.ends_with(".nupkg")
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':', '\0'])
        && !name.contains("..")
}

/// A full package with a version: what the channel's latest release is picked among.
fn is_full_release(asset: &velopack::VelopackAsset) -> bool {
    asset.Type.eq_ignore_ascii_case("Full") && semver::Version::parse(&asset.Version).is_ok()
}

/// Downloads N. The SDK reports its percentage on a channel that only a second thread can drain
/// while the download blocks this one.
fn download(manager: &UpdateManager, update: &UpdateInfo, progress: Progress) -> io::Result<()> {
    let Some(report) = progress else {
        return manager
            .download_updates(update, None)
            .map_err(io::Error::other);
    };
    let (sender, receiver) = mpsc::channel::<i16>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for percent in receiver {
                report(Step::Downloading(percent.clamp(0, 100) as u8));
            }
        });
        manager
            .download_updates(update, Some(sender))
            .map_err(io::Error::other)
    })
}

/// Opens the transaction: N−1 aside, N downloaded and checked, `prepared` written. `progress`
/// follows the download for a session that shows it; the command line passes none.
fn prepare(
    root: &Path,
    feed: &Feed,
    target: &str,
    unproven: bool,
    progress: Progress,
) -> io::Result<Transaction> {
    // Q1: an open or unreadable transaction refuses the update before anything is written.
    Transaction::ensure_none_open(root)?;
    // After two rollbacks of the same target, only the user's explicit choice applies it.
    let history = History::load(root);
    if !history.offers(target) && !unproven {
        return Err(io::Error::other(format!(
            "{target} was rolled back {} times: apply it only by explicit choice ({UNPROVEN})",
            history.rollbacks(target)
        )));
    }
    // The channel is written down before anything changes, so that N, whatever channel its
    // package names, keeps reading the user's.
    let channel = channel::freeze(root)?;
    let (manager, feed) = open_feed(feed, &channel)?;
    let source = manager.get_current_version_as_string();
    let update = match manager.check_for_updates().map_err(io::Error::other)? {
        UpdateCheck::UpdateAvailable(update) => update,
        UpdateCheck::RemoteIsEmpty | UpdateCheck::NoUpdateAvailable => {
            return Err(io::Error::other(format!("no update in {feed}")));
        }
    };
    let asset = &update.TargetFullRelease;
    if asset.Version != target || !asset.Type.eq_ignore_ascii_case("Full") {
        return Err(io::Error::other(format!(
            "the feed offers {} {}, not the full {target}",
            asset.Type, asset.Version
        )));
    }
    // The package is downloaded to `packages\<FileName>`: a name the feed gives must stay a file
    // name in that folder.
    if !is_package_file_name(&asset.FileName) {
        return Err(io::Error::other(format!(
            "the feed names its package {:?}, not a package file name",
            asset.FileName
        )));
    }
    let previous = installed_package(root, &source)?;
    let mut transaction = Transaction::create(root, &source, target, Some(std::process::id()))?;
    // B4: the guardian copies this root before the swap and restores it on rollback.
    transaction.data_root = Profile::current().map_err(io::Error::other)?.roaming_dir();
    transaction.unproven = unproven;
    // Q5: the guardian checks n.nupkg against the feed's digest again before the swap.
    transaction.target_sha256 = Some(asset.SHA256.clone());
    // D8: an abort or a rollback puts N−1 back where the download of N deletes it from.
    transaction.previous_package_name = previous
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned);
    let opened = (|| {
        transaction.save()?;
        std::fs::create_dir_all(transaction.dir())?;
        // Before the download: Velopack deletes the older packages when it downloads N.
        std::fs::copy(&previous, transaction.previous_package())?;
        download(&manager, &update, progress)?;
        if let Some(report) = progress {
            report(Step::Verifying);
        }
        let downloaded = root.join("packages").join(&asset.FileName);
        verify_package(&downloaded, asset)?;
        if fault::armed(root, "core.prepare_enospc") {
            return Err(fault::disk_full());
        }
        std::fs::copy(&downloaded, transaction.target_package())?;
        verify_package(&transaction.target_package(), asset)
    })();
    if let Err(error) = opened {
        let _ = transaction.fail(State::Aborted, format!("preparation failed: {error}"));
        if let Err(put_back) = transaction.put_back_previous_package() {
            eprintln!("[loof-core] package of N-1 not put back in packages\\: {put_back}");
        }
        return Err(error);
    }
    Ok(transaction)
}

/// The full package of the installed release in `packages\`: `<id>-<version>-full.nupkg` after a
/// setup, `<id>-<version>-<channel>-full.nupkg` after a download.
fn installed_package(root: &Path, version: &str) -> io::Result<PathBuf> {
    let packages = root.join("packages");
    let marker = format!("-{version}-");
    std::fs::read_dir(&packages)?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.contains(&marker) && name.ends_with("full.nupkg"))
        })
        .ok_or_else(|| {
            io::Error::other(format!(
                "no full package of the installed {version} in {}: no rollback possible, update refused",
                packages.display()
            ))
        })
}

fn verify_package(path: &Path, asset: &VelopackAsset) -> io::Result<()> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() != asset.Size {
        return Err(io::Error::other(format!(
            "{}: size mismatch",
            path.display()
        )));
    }
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    if !loof_update::lower_hex(&digest.finalize()).eq_ignore_ascii_case(&asset.SHA256) {
        return Err(io::Error::other(format!(
            "{}: SHA-256 mismatch",
            path.display()
        )));
    }
    Ok(())
}

/// `--update-apply`: the instance handoff already stopped the session, so only its taskbar is
/// left to restore before [`quiesce`]. The caller exits right after.
fn hand_over(transaction: &mut Transaction, no_launch: bool) -> io::Result<()> {
    crate::taskbar::restore();
    quiesce(transaction, no_launch)
}

/// `quiescing`, then the guardian started, which waits for this core to exit. A failure closes the
/// transaction as aborted: N−1 was never touched and a stuck `prepared` would block every update.
///
/// A session (Settings' *Update and restart*) calls this without restoring the taskbar: the normal
/// shutdown it requests right after does, once the host is stopped, and restoring it earlier would
/// leave the screen without a shell until then.
fn quiesce(transaction: &mut Transaction, no_launch: bool) -> io::Result<()> {
    let root = transaction.install_root.clone();
    if fault::armed(&root, "core.prepared") {
        fault::crash("core.prepared");
    }
    if let Err(error) = transaction.advance(State::Quiescing) {
        let _ = transaction.fail(State::Aborted, format!("quiescing not recorded: {error}"));
        return Err(error);
    }
    if fault::armed(&root, "core.quiescing") {
        fault::crash("core.quiescing");
    }
    if let Err(error) = start_guardian(transaction, no_launch) {
        let _ = transaction.fail(State::Aborted, format!("guardian not started: {error}"));
        return Err(error);
    }
    // K1 `core.linger`: a core that does not exit; the guardian waits for it, then its rescue
    // stops it.
    if fault::armed(&root, "core.linger") {
        eprintln!("[fault] core.linger: not exiting for 120 s");
        std::thread::sleep(Duration::from_secs(120));
    }
    Ok(())
}

/// Copies the running release's `gloof-rescue.exe` to `%TEMP%\gloof-guardian-<id>\` (outside the
/// install root, which `Update.exe` empties of its processes) and starts it, detached. A repair
/// takes its guardian from its verified package instead: the copy in `current\` may be
/// one of the damaged files.
fn start_guardian(transaction: &Transaction, no_launch: bool) -> io::Result<()> {
    let guardian = update::guardian_exe(&transaction.id);
    if let Some(parent) = guardian.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if !(transaction.is_repair() && repair::place_guardian(transaction, &guardian)) {
        let exe = std::env::current_exe()?;
        let source = exe
            .parent()
            .map(|current| current.join(install::RESCUE_EXE))
            .ok_or_else(|| io::Error::other("the core has no folder"))?;
        std::fs::copy(&source, &guardian)?;
    }
    let mut command = Command::new(&guardian);
    command
        .arg("--transaction")
        .arg(update::transaction_file(&transaction.install_root));
    // Never on the public install, where it would leave the user without a shell after an
    // abort or a rollback.
    if no_launch || fault::switch(&transaction.install_root, NO_LAUNCH_ENV) {
        command.arg(NO_LAUNCH);
    }
    command
        .current_dir(std::env::temp_dir())
        .env_remove(update::TRANSACTION_ENV)
        .env_remove(update::FALLBACK_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
        .spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_feed_package_name_must_stay_in_the_packages_folder() {
        assert!(is_package_file_name("gloof-0.5.0-beta-full.nupkg"));
        for name in [
            "",
            "../gloof-full.nupkg",
            "..\\gloof-full.nupkg",
            "C:\\gloof-full.nupkg",
            "C:gloof-full.nupkg",
            "\\\\server\\share\\gloof-full.nupkg",
            "sub/gloof-full.nupkg",
            "gloof-full.nupkg:stream",
            "gloof-full.exe",
            ".nupkg",
        ] {
            assert!(!is_package_file_name(name), "{name}");
        }
        assert!(!is_package_file_name(&format!("{}.nupkg", "a".repeat(300))));
    }

    fn scratch(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("loof-core-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("current")).unwrap();
        root
    }

    #[test]
    fn a_feed_is_a_folder_or_an_https_address_or_a_local_test_server() {
        use std::ffi::OsStr;
        let parse = |text: &str| Feed::parse(OsStr::new(text));
        assert_eq!(parse(""), Ok(None));
        assert_eq!(parse("  "), Ok(None));
        assert_eq!(
            parse("https://gloof.app/updates/"),
            Ok(Some(Feed::Http("https://gloof.app/updates/".into())))
        );
        assert_eq!(
            parse("HTTPS://gloof.app/updates"),
            Ok(Some(Feed::Http("HTTPS://gloof.app/updates".into())))
        );
        for local in [
            "http://127.0.0.1:8123/",
            "http://localhost/feed",
            "http://[::1]:9000",
        ] {
            assert_eq!(parse(local), Ok(Some(Feed::Http(local.into()))), "{local}");
        }
        for remote in ["http://gloof.app/updates/", "http://127.0.0.1.example.com/"] {
            assert!(parse(remote).is_err(), "{remote}");
        }
        assert_eq!(
            parse("C:\\trial\\feed"),
            Ok(Some(Feed::Folder(PathBuf::from("C:\\trial\\feed"))))
        );
    }

    #[test]
    fn only_a_current_folder_next_to_update_exe_is_a_velopack_root() {
        let root = scratch("root");
        let exe = root.join("current").join(install::CORE_EXE);
        assert_eq!(velopack_root(&exe), None);
        std::fs::write(install::update_exe(&root), b"").unwrap();
        assert_eq!(velopack_root(&exe), Some(root.clone()));
        // A development build or the daily installation is not one.
        assert_eq!(
            velopack_root(&root.join("bin").join(install::CORE_EXE)),
            None
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prepare_writes_the_channel_down_before_it_reads_the_feed() {
        let root = channel::tests::Root::new("prepare-freeze").with_package("0.4.2", "stable");
        let missing = Feed::Folder(root.0.join("no-such-feed"));
        assert!(prepare(&root.0, &missing, "0.5.0", false, None).is_err());
        assert_eq!(root.choice().as_deref(), Some("stable"));
        assert!(
            Transaction::load(&root.0).unwrap().is_none(),
            "nothing opened"
        );
        // Without any channel to follow, the update is refused before anything is written.
        let bare = channel::tests::Root::new("prepare-bare");
        let error = prepare(&bare.0, &missing, "0.5.0", false, None).unwrap_err();
        assert!(error.to_string().contains("sq.version"), "{error}");
        assert_eq!(bare.choice(), None);
        assert!(Transaction::load(&bare.0).unwrap().is_none());
    }

    #[test]
    fn the_startup_hands_back_only_what_the_guardian_must_finish() {
        let root = scratch("resume");
        let mut transaction = Transaction::create(&root, "a", "b", None).unwrap();
        let decide = |transaction: &Transaction, probation, fallback| {
            resume_decision(Ok(Some(transaction.clone())), probation, fallback)
        };
        assert!(matches!(
            resume_decision(Ok(None), None, None),
            Resume::Start
        ));
        assert!(matches!(
            decide(&transaction, None, None),
            Resume::HandBack(_)
        ));
        // Q1: an unreadable file starts the shell instead of blocking it.
        let unreadable = io::Error::new(io::ErrorKind::InvalidData, "invalid transaction");
        assert!(matches!(
            resume_decision(Err(unreadable), None, None),
            Resume::Unreadable(error) if error.contains("invalid transaction")
        ));
        transaction.state = State::Probing;
        let id = transaction.id.clone();
        assert!(matches!(
            decide(&transaction, Some(&id), None),
            Resume::Start
        ));
        assert!(matches!(
            decide(&transaction, Some("other"), None),
            Resume::HandBack(_)
        ));
        // Q2: only the release relaunched for this transaction starts its shell, whatever state
        // the guardian could not get past (a full disk while probing, here).
        assert!(matches!(
            decide(&transaction, None, Some(&id)),
            Resume::Fallback(_)
        ));
        transaction.state = State::Quiescing;
        assert!(matches!(
            decide(&transaction, None, Some(&id)),
            Resume::Fallback(_)
        ));
        transaction.state = State::RollingBack;
        assert!(matches!(
            decide(&transaction, None, Some(&id)),
            Resume::Fallback(_)
        ));
        assert!(matches!(
            decide(&transaction, None, Some("other")),
            Resume::HandBack(_)
        ));
        transaction.state = State::RolledBack;
        assert!(matches!(
            decide(&transaction, None, Some(&id)),
            Resume::Start
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_hand_back_that_fails_is_an_error_not_an_exit() {
        let root = scratch("hand-back");
        let mut transaction = Transaction::create(&root, "a", "b", None).unwrap();
        // The guardian cannot be started (full disk, missing gloof-rescue.exe).
        let refused = hand_back(&mut transaction, |_| Err(fault::disk_full()));
        assert_eq!(refused.unwrap_err().raw_os_error(), Some(112));
        assert_eq!(
            Transaction::load(&root).unwrap().unwrap().core_pid,
            Some(std::process::id())
        );
        // The transaction cannot be written: the guardian is not even started.
        let file = update::transaction_file(&root);
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(&file).unwrap();
        let mut started = false;
        assert!(
            hand_back(&mut transaction, |_| {
                started = true;
                Ok(())
            })
            .is_err()
        );
        assert!(!started);
        std::fs::remove_dir_all(&file).unwrap();
        assert!(hand_back(&mut transaction, |_| Ok(())).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_unreadable_transaction_refuses_the_update_untouched() {
        let root = channel::tests::Root::new("prepare-unreadable").with_package("0.4.2", "stable");
        let file = update::transaction_file(&root.0);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{\"format\":1,\"id\":\"1-b7\",\"state\":\"prep").unwrap();
        let missing = Feed::Folder(root.0.join("no-such-feed"));
        let error = prepare(&root.0, &missing, "0.5.0", false, None).unwrap_err();
        assert!(error.to_string().contains("invalid transaction"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\"format\":1,\"id\":\"1-b7\",\"state\":\"prep"
        );
        // Refused before the channel is written down.
        assert_eq!(root.choice(), None);
    }

    #[test]
    fn the_installed_package_is_found_under_both_names() {
        let root = scratch("packages");
        let packages = root.join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        assert!(installed_package(&root, "0.1.0-b1.42").is_err());
        std::fs::write(
            packages.join("gloof.velopack-probe-0.1.0-b1.43-b1-full.nupkg"),
            b"n",
        )
        .unwrap();
        std::fs::write(
            packages.join("gloof.velopack-probe-0.1.0-b1.42-full.nupkg"),
            b"n-1",
        )
        .unwrap();
        assert!(
            installed_package(&root, "0.1.0-b1.42")
                .unwrap()
                .ends_with("gloof.velopack-probe-0.1.0-b1.42-full.nupkg")
        );
        assert!(
            installed_package(&root, "0.1.0-b1.43")
                .unwrap()
                .ends_with("gloof.velopack-probe-0.1.0-b1.43-b1-full.nupkg")
        );
        // A version that only prefixes another one does not match it.
        assert!(installed_package(&root, "0.1.0-b1.4").is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
