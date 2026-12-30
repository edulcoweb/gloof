//! Guardian mode of `gloof-rescue`: drives one update transaction from outside
//! the install root, from its copy in `%TEMP%\gloof-guardian-<id>\`.
//!
//! ```text
//! prepared/quiescing ─► core gone, current\ free, n.nupkg intact? ── no ─► aborted, N−1 relaunched
//!          │ yes: record the publisher of N−1, copy the data root, Update.exe apply n.nupkg
//!          ▼
//!       swapped ─► version and signatures of N ── refused ─► rolling_back
//!          │ accepted: launch N with the transaction id
//!          ▼
//!       probing ─► health proof of N ─► committed (packages and copies removed)
//!          │ N exited first, or the probation ran out
//!          ▼
//! rolling_back ─► stop N, taskbar visible, data root restored, Update.exe apply n-1.nupkg
//!                 ─► rolled_back, one more rollback of N counted, N−1 relaunched
//! ```
//!
//! Every step resumes from the state on disk: a guardian started again on the same transaction
//! (reboot, crash) carries on where the previous one stopped. It reads no configuration.
//!
//! Resumes: N already installed while the state still says `prepared`/`quiescing` goes on to
//! the verification, never to an abort; `probing` without N launched launches it; a commit
//! whose N no longer runs relaunches it, N being told apart from a reused pid by its creation
//! time and its image under `current\`; a rollback counts once. A swap that leaves no readable
//! `sq.version` (`Update.exe` killed at [`APPLY_TIMEOUT`]) goes through the rollback. Any error once
//! the guardian holds the transaction (a rollback that cannot finish, a full disk) relaunches the
//! installed release with [`update::FALLBACK_ENV`], taskbar visible, and leaves the transaction open
//! for the next start. An abort or a rollback puts N−1's package back in `packages\`.
//! The test knobs of [`loof_update::fault`] never apply to the public install.
//!
//! A repair ([`Kind::Repair`]) is the same automaton with the installed version as both
//! N−1 and N: `Update.exe apply` re-applies a package over its own version (trial of 2026-10-26),
//! `n-1.nupkg` is the same verified package, and the publisher is the one the core diagnosed the
//! installation with. Its rollback restores the data root and re-applies the package again, but
//! counts nothing against the version; its commit puts the package back in `packages\` when the
//! damage had taken it from there. Every commit records the SHA-256 of the committed package, which
//! an offline repair needs.

use std::fs::OpenOptions;
use std::io::Write;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use loof_profile::install::{self, update};
use loof_update::health::{DEFAULT_PROBATION, Health, Verdict, probation_verdict};
use loof_update::history::History;
use loof_update::lock::GuardianLock;
use loof_update::transaction::{Kind, State, Transaction};
use loof_update::trust;
use loof_update::{data, fault};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::core::PWSTR;

/// How long the guardian waits for the core that opened the transaction to exit.
const CORE_EXIT_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a file of `current\` may stay held after the core and the rescue are done with it
/// before the swap is aborted: the image of a process that just exited, an antivirus scanning a
/// fresh release (both seen in the fault matrix).
const BUSY_GRACE: Duration = Duration::from_secs(10);
/// How long `Update.exe apply` may take.
const APPLY_TIMEOUT: Duration = Duration::from_secs(180);
const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Velopack's manifest of the installed release, in `current\`.
const SQ_VERSION: &str = "sq.version";
/// N−1's `sq.version`, kept aside in `update\<id>\` before the swap.
const PREVIOUS_MANIFEST: &str = "n-1.sq.version";
/// Left in `update\<id>\` while N−1's `sq.version` was put back by hand and N−1 not re-applied yet.
const MANIFEST_RESTORED: &str = "n-1.sq.version.restored";

/// The executables a release must contain.
const REQUIRED: [&str; 5] = [
    install::CORE_EXE,
    install::GPUI_HOST_EXE,
    install::SETTINGS_EXE,
    install::JUMPLIST_EXE,
    install::RESCUE_EXE,
];

#[derive(Debug, Default)]
pub struct GuardianOptions {
    pub transaction_file: PathBuf,
    /// Test harness: never start a release (N or N−1). The guardian then stops at `swapped` once N
    /// is verified, and still completes an abort or a rollback.
    pub no_launch: bool,
}

/// Where the guardian left the transaction.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// N verified and not launched (`--no-launch`).
    Verified,
    Closed(State),
}

pub fn run(options: &GuardianOptions) -> Result<Outcome, String> {
    let mut transaction = Transaction::load_file(&options.transaction_file)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("no transaction at {}", options.transaction_file.display()))?;
    let root = transaction.install_root.clone();
    // Update.exe stops every process running from under the root before it swaps: a guardian
    // started there would die in the middle of its own transaction.
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    if runs_under(&exe, &root) {
        return Err(format!(
            "the guardian must run from outside {} (copy it to {})",
            root.display(),
            update::guardian_exe(&transaction.id).display()
        ));
    }
    let _lock = GuardianLock::acquire(&root).map_err(|error| error.to_string())?;
    let log = Log::new(transaction.dir().join(update::GUARDIAN_LOG));
    log.line(&match transaction.kind {
        Kind::Update => format!(
            "guardian {} on {:?}: {} -> {}",
            std::process::id(),
            transaction.state,
            transaction.source_version,
            transaction.target_version
        ),
        Kind::Repair => format!(
            "guardian {} on {:?}: repair of {}",
            std::process::id(),
            transaction.state,
            transaction.target_version
        ),
    });
    loop {
        let step = match transaction.state {
            State::Prepared | State::Quiescing => swap(&mut transaction, &log, options),
            State::Swapped => verify_and_launch(&mut transaction, &log, options),
            State::Probing => probe(&mut transaction, &log, options),
            State::RollingBack => roll_back(&mut transaction, &log, options),
            closed => return Ok(Outcome::Closed(closed)),
        };
        match step {
            Ok(Some(outcome)) => {
                log.line(&format!("left at {:?} ({outcome:?})", transaction.state));
                return Ok(outcome);
            }
            Ok(None) => {}
            Err(error) => {
                log.line(&format!("error at {:?}: {error}", transaction.state));
                fall_back(&transaction, &log, options);
                return Err(error);
            }
        }
    }
}

/// `prepared`/`quiescing` → `swapped`, or `aborted` with N−1 untouched.
fn swap(
    transaction: &mut Transaction,
    log: &Log,
    options: &GuardianOptions,
) -> Result<Option<Outcome>, String> {
    let root = transaction.install_root.clone();
    let current = install::current_dir(&root);
    if let Some(pid) = transaction.core_pid {
        let exited = wait_for_exit(pid, CORE_EXIT_TIMEOUT);
        log.line(&format!("core {pid} exited: {exited}"));
    }
    // The bounded kill of whatever still runs from current\, then the taskbar made visible.
    if let Err(error) = crate::rescue(&crate::RescueOptions {
        installation_directory: Some(current.clone()),
        ..Default::default()
    }) {
        log.line(&format!("rescue before the swap: {error}"));
    }
    fault_point(transaction, log, "guardian.start");
    // D1: a guardian killed between `Update.exe apply` and `swapped` (or an orphan Update.exe that
    // finished) left N installed: verify it, never abort with N in place.
    if let Ok((installed, _)) = installed_release(&root)
        && installed == transaction.target_version
        && installed != transaction.source_version
    {
        log.line(&format!(
            "{installed} already applied by an interrupted guardian: on to the verification"
        ));
        transaction
            .advance(State::Swapped)
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }
    if let Some(busy) = busy_after(&current, BUSY_GRACE) {
        let reason = format!("{} still in use: nothing swapped", busy.display());
        return abort(transaction, log, options, reason);
    }
    // Nothing is touched yet: an unreadable N−1 aborts, and the relaunch falls back on the core.
    let (source_version, source_main) = match installed_release(&root) {
        Ok(installed) => installed,
        Err(error) => {
            let reason = format!("installed release unreadable ({error}): nothing swapped");
            return abort(transaction, log, options, reason);
        }
    };
    if source_version != transaction.source_version {
        let reason = format!(
            "installed release is {source_version}, the transaction expected {}",
            transaction.source_version
        );
        return abort(transaction, log, options, reason);
    }
    // Q5: the copy of N in update\<id>\ is not protected; its digest is checked again.
    if let Err(refused) = transaction.verify_target_package() {
        return abort(
            transaction,
            log,
            options,
            format!("{refused}: nothing swapped"),
        );
    }
    // A swap cut short can leave `current\` without `sq.version`, and `Update.exe` refuses to run
    // without one: the rollback puts this copy back before it re-applies N−1.
    if let Err(error) = std::fs::create_dir_all(transaction.dir()).and_then(|()| {
        std::fs::copy(
            current.join(SQ_VERSION),
            transaction.dir().join(PREVIOUS_MANIFEST),
        )
    }) {
        let reason = format!("manifest of N-1 not kept aside ({error}): nothing swapped");
        return abort(transaction, log, options, reason);
    }
    // A repair comes with the publisher the core diagnosed the installation with: the core it would
    // read here may be the damaged file.
    if transaction.publisher.is_none() {
        transaction.publisher = trust::publisher_of(&current.join(&source_main));
    }
    transaction.save().map_err(|error| error.to_string())?;
    log.line(&format!("publisher of N-1: {:?}", transaction.publisher));
    // B4: the data root is copied before the swap. The live root is still N−1's here, so a partial
    // copy left by an interrupted guardian is simply taken again.
    if let Some(data_root) = transaction.data_root.clone() {
        let copy = transaction.data_copy();
        let _ = std::fs::remove_dir_all(&copy);
        let copied = if fault::armed(&root, "guardian.copy_enospc") {
            partial_copy(&data_root, &copy)
        } else {
            data::copy_root(&data_root, &copy)
        };
        match copied {
            Ok(report) => log.line(&format!(
                "data root {} copied: {} files, {} bytes, {} ms",
                data_root.display(),
                report.files,
                report.bytes,
                report.millis
            )),
            Err(error) => {
                let reason = format!("data root not copied ({error}): nothing swapped");
                return abort(transaction, log, options, reason);
            }
        }
    }
    fault_point(transaction, log, "guardian.copied");
    let applied = apply(&root, &transaction.target_package(), log);
    fault_point(transaction, log, "guardian.applied");
    if fault::armed(&root, "guardian.apply_torn") {
        tear_swap(&root, log);
    }
    match after_apply(
        installed_release(&root),
        &transaction.source_version,
        &transaction.target_version,
        &applied,
    ) {
        AfterApply::Swapped => {
            transaction
                .advance(State::Swapped)
                .map_err(|error| error.to_string())?;
            Ok(None)
        }
        AfterApply::Untouched(reason) => abort(transaction, log, options, reason),
        // Neither release: go through the rollback, which re-applies N−1. Swapped first, the only
        // way the automaton reaches `rolling_back`.
        AfterApply::Neither(reason) => {
            log.line(&reason);
            transaction
                .advance(State::Swapped)
                .map_err(|error| error.to_string())?;
            transaction
                .fail(State::RollingBack, reason)
                .map_err(|error| error.to_string())?;
            Ok(None)
        }
    }
}

/// What `Update.exe apply` left in `current\`.
#[derive(Debug, PartialEq, Eq)]
enum AfterApply {
    /// N is installed.
    Swapped,
    /// N−1 is still installed: nothing was swapped.
    Untouched(String),
    /// Another release, or no readable `sq.version` at all: an `Update.exe` killed at
    /// [`APPLY_TIMEOUT`] in the middle of its swap. Only the rollback brings N−1 back.
    Neither(String),
}

fn after_apply(
    installed: Result<(String, String), String>,
    source: &str,
    target: &str,
    applied: &Result<i32, String>,
) -> AfterApply {
    match installed {
        Ok((version, _)) if version == target => AfterApply::Swapped,
        Ok((version, _)) if version == source => AfterApply::Untouched(format!(
            "Update.exe apply did not swap ({applied:?}): N-1 intact"
        )),
        Ok((version, _)) => {
            AfterApply::Neither(format!("unexpected version {version} after the swap"))
        }
        Err(error) => AfterApply::Neither(format!(
            "no installed release readable after the swap ({applied:?}): {error}"
        )),
    }
}

/// K1 `guardian.apply_torn`: removes `current\sq.version`, as a swap cut short leaves it.
fn tear_swap(root: &Path, log: &Log) {
    let manifest = install::current_dir(root).join(SQ_VERSION);
    match std::fs::remove_file(&manifest) {
        Ok(()) => log.line(&format!("fault: {} removed", manifest.display())),
        Err(error) => log.line(&format!("fault: {}: {error}", manifest.display())),
    }
}

/// Closes the transaction as `aborted` (nothing swapped), puts N−1's package back and relaunches
/// N−1.
fn abort(
    transaction: &mut Transaction,
    log: &Log,
    options: &GuardianOptions,
    reason: String,
) -> Result<Option<Outcome>, String> {
    transaction
        .fail(State::Aborted, reason.as_str())
        .map_err(|error| error.to_string())?;
    log.line(&reason);
    put_back_previous_package(transaction, log);
    relaunch(&transaction.install_root, options, log);
    Ok(Some(Outcome::Closed(State::Aborted)))
}

/// K1 `guardian.copy_enospc`: a copy that starts, then meets a full disk.
fn partial_copy(data_root: &Path, copy: &Path) -> std::io::Result<data::CopyReport> {
    std::fs::create_dir_all(copy)?;
    if let Some(first) = std::fs::read_dir(data_root)?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| path.is_file())
    {
        std::fs::copy(&first, copy.join(first.file_name().unwrap_or_default()))?;
    }
    Err(fault::disk_full())
}

/// D8: the download of N deleted N−1's package from `packages\`; a new attempt needs it.
fn put_back_previous_package(transaction: &Transaction, log: &Log) {
    match transaction.put_back_previous_package() {
        Ok(true) => log.line("package of N-1 put back in packages\\"),
        Ok(false) => {}
        Err(error) => log.line(&format!("package of N-1 not put back: {error}")),
    }
}

/// K1: dies at `point` when the harness armed it, after logging it.
fn fault_point(transaction: &Transaction, log: &Log, point: &str) {
    if fault::armed(&transaction.install_root, point) {
        log.line(&format!("fault: crash at {point}"));
        fault::crash(point);
    }
}

/// `swapped` → `probing` with N launched, or `rolling_back`.
fn verify_and_launch(
    transaction: &mut Transaction,
    log: &Log,
    options: &GuardianOptions,
) -> Result<Option<Outcome>, String> {
    fault_point(transaction, log, "guardian.swapped");
    let root = transaction.install_root.clone();
    let current = install::current_dir(&root);
    // An unreadable `sq.version` refuses the release like a wrong version: the rollback re-applies
    // N−1, where an error would leave the user without a shell.
    let required = required_files(transaction);
    let verified = installed_target(installed_release(&root), &transaction.target_version)
        .and_then(|()| {
            trust::verify_release(&current, &required, transaction.publisher.as_deref())
        });
    if let Err(refused) = verified {
        let reason = format!("release refused: {}", refused.join("; "));
        log.line(&reason);
        transaction
            .fail(State::RollingBack, reason)
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }
    log.line("N verified");
    if options.no_launch {
        return Ok(Some(Outcome::Verified));
    }
    // `probing` before N starts: N reads the transaction at its start to know it is on probation.
    transaction
        .advance(State::Probing)
        .map_err(|error| error.to_string())?;
    fault_point(transaction, log, "guardian.probing");
    launch_on_probation(transaction, log)
}

/// What `current\` must hold after the swap: the product executables, and the PEs the applied
/// package lists when the core wrote them in the transaction (a repair).
fn required_files(transaction: &Transaction) -> Vec<&str> {
    let mut required: Vec<&str> = REQUIRED.to_vec();
    for name in &transaction.expected_files {
        if !required
            .iter()
            .any(|known| known.eq_ignore_ascii_case(name))
        {
            required.push(name);
        }
    }
    required
}

/// `Ok` when `installed` (from `sq.version`) is `target`, else why the release is refused.
fn installed_target(
    installed: Result<(String, String), String>,
    target: &str,
) -> Result<(), Vec<String>> {
    match installed {
        Ok((version, _)) if version == target => Ok(()),
        Ok((version, _)) => Err(vec![format!("installed version {version}")]),
        Err(error) => Err(vec![error]),
    }
}

/// Starts N with the transaction id and records its process, or goes to `rolling_back`.
fn launch_on_probation(
    transaction: &mut Transaction,
    log: &Log,
) -> Result<Option<Outcome>, String> {
    match launch(
        &transaction.install_root,
        Launch::Probation(&transaction.id),
        log,
    ) {
        Ok(started) => {
            transaction.probe_pid = Some(started.pid);
            transaction.probe_created = started.created;
            transaction.save().map_err(|error| error.to_string())?;
            fault_point(transaction, log, "guardian.launched");
            Ok(None)
        }
        Err(error) => {
            transaction
                .fail(State::RollingBack, error)
                .map_err(|error| error.to_string())?;
            Ok(None)
        }
    }
}

/// `probing` → `committed` on N's health proof, or `rolling_back` when N exits first or the
/// probation runs out. The deadline counts from the switch to `probing`, so a resumed guardian
/// does not extend it.
fn probe(
    transaction: &mut Transaction,
    log: &Log,
    options: &GuardianOptions,
) -> Result<Option<Outcome>, String> {
    // D5, Q3: a guardian died between `probing` and the launch of N. N never ran: it is launched
    // now and its probation starts over, instead of a rollback of a release that never ran.
    if transaction.probe_pid.is_none() && !options.no_launch {
        log.line("N was never launched: launching it, its probation starts now");
        transaction.updated_unix_ms = loof_update::unix_ms();
        transaction.save().map_err(|error| error.to_string())?;
        launch_on_probation(transaction, log)?;
        if transaction.state != State::Probing {
            return Ok(None);
        }
    }
    let probation = fault::probation(&transaction.install_root, DEFAULT_PROBATION);
    log.line(&format!(
        "probation of {} s for {}{}",
        probation.as_secs(),
        transaction.target_version,
        if transaction.unproven {
            " (applied without proof by explicit choice)"
        } else {
            ""
        }
    ));
    loop {
        let elapsed = Duration::from_millis(
            loof_update::unix_ms().saturating_sub(transaction.updated_unix_ms),
        );
        let alive = transaction.probe_pid.is_none() || probe_alive(transaction);
        let verdict = if transaction.unproven && alive {
            Verdict::Commit
        } else {
            probation_verdict(
                Health::read(&transaction.dir()).as_ref(),
                &transaction.id,
                &transaction.target_version,
                elapsed,
                probation,
                alive,
            )
        };
        match verdict {
            Verdict::Wait => std::thread::sleep(Duration::from_millis(500)),
            Verdict::Commit => {
                transaction
                    .advance(State::Committed)
                    .map_err(|error| error.to_string())?;
                log.line(&format!(
                    "committed {} after {} s",
                    transaction.target_version,
                    elapsed.as_secs()
                ));
                clean_committed(transaction, log);
                // D6: N proved itself, then stopped (a cooperative handover to the core that
                // resumed this guardian, a reboot): nobody else starts a shell.
                if !probe_alive(transaction) {
                    log.line("N no longer runs: relaunching it");
                    relaunch(&transaction.install_root, options, log);
                }
                return Ok(Some(Outcome::Closed(State::Committed)));
            }
            Verdict::RollBack(reason) => {
                log.line(&reason);
                transaction
                    .fail(State::RollingBack, reason)
                    .map_err(|error| error.to_string())?;
                return Ok(None);
            }
        }
    }
}

/// After the commit: N−1, N and the copies go; the guardian's log stays for the diagnostic. The
/// digest of the committed package goes to the history first, and a repair puts the
/// package back in `packages\` when the damage had taken it from there.
fn clean_committed(transaction: &Transaction, log: &Log) {
    record_committed_package(transaction, log);
    if transaction.is_repair() {
        put_back_previous_package(transaction, log);
    }
    let dir = transaction.dir();
    for package in [transaction.previous_package(), transaction.target_package()] {
        let _ = std::fs::remove_file(package);
    }
    for folder in [transaction.data_copy(), transaction.failed_data()] {
        let _ = std::fs::remove_dir_all(folder);
    }
    let _ = std::fs::remove_file(dir.join(update::HEALTH_FILE));
    let _ = std::fs::remove_file(dir.join(PREVIOUS_MANIFEST));
    log.line("packages and data copy removed");
}

/// Records the SHA-256 the feed announced for the committed package: an offline repair re-applies
/// the package of `packages\` only when its digest is this one. Best effort: a history that cannot
/// be written only costs the offline repair of this version.
fn record_committed_package(transaction: &Transaction, log: &Log) {
    let Some(sha256) = transaction.target_sha256.as_deref() else {
        return;
    };
    match History::record_package(
        &transaction.install_root,
        &transaction.target_version,
        sha256,
    ) {
        Ok(()) => log.line(&format!(
            "package of {} recorded: {sha256}",
            transaction.target_version
        )),
        Err(error) => log.line(&format!(
            "package of {} not recorded: {error}",
            transaction.target_version
        )),
    }
}

/// Whether the core of N the guardian launched still runs. A pid alone is not enough: after a
/// reboot it may name any other process, and a commit would then not relaunch N. The process
/// must run from `current\` and, when the transaction recorded it, have been created at the same
/// time.
fn probe_alive(transaction: &Transaction) -> bool {
    transaction.probe_pid.is_some_and(|pid| {
        process_alive(
            pid,
            transaction.probe_created,
            &install::current_dir(&transaction.install_root),
        )
    })
}

fn process_alive(pid: u32, created: Option<u64>, current: &Path) -> bool {
    // SAFETY: handle opened, polled without waiting, queried and closed here.
    let Ok(process) = (unsafe {
        OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    }) else {
        return false;
    };
    // WAIT_TIMEOUT: still running.
    let running = unsafe { WaitForSingleObject(process, 0) }.0 == 0x0000_0102;
    let same = running
        && created.is_none_or(|created| process_created(process) == Some(created))
        && process_image(process).is_some_and(|image| runs_under(&image, current));
    let _ = unsafe { CloseHandle(process) };
    same
}

/// The creation time of `process` (`FILETIME` as one number).
fn process_created(process: HANDLE) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: a handle with PROCESS_QUERY_LIMITED_INFORMATION and four out-parameters.
    unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    let FILETIME {
        dwLowDateTime: low,
        dwHighDateTime: high,
    } = created;
    Some((u64::from(high) << 32) | u64::from(low))
}

/// The full Win32 path of the image of `process`.
fn process_image(process: HANDLE) -> Option<PathBuf> {
    let mut buffer = vec![0_u16; 32_768];
    let mut length = buffer.len() as u32;
    // SAFETY: the buffer and its length in characters, updated on success.
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    buffer.truncate(length as usize);
    Some(PathBuf::from(std::ffi::OsString::from_wide(&buffer)))
}

/// `rolling_back` → `rolled_back` with N−1 re-applied and relaunched.
fn roll_back(
    transaction: &mut Transaction,
    log: &Log,
    options: &GuardianOptions,
) -> Result<Option<Outcome>, String> {
    fault_point(transaction, log, "guardian.rollback");
    let root = transaction.install_root.clone();
    // Stop N and make the taskbar visible, from its marker if N left one.
    if let Err(error) = crate::rescue(&crate::RescueOptions {
        installation_directory: Some(install::current_dir(&root)),
        ..Default::default()
    }) {
        log.line(&format!("rescue before the rollback: {error}"));
    }
    // B4: the data root comes back from its copy, N's own set aside; idempotent if resumed.
    if let Some(data_root) = transaction.data_root.clone() {
        if let Err(error) = data::restore_root(
            &data_root,
            &transaction.data_copy(),
            &transaction.failed_data(),
        ) {
            let reason = format!("data root not restored ({error}): rollback stays open");
            return Err(stuck(log, reason));
        }
        log.line(&format!(
            "data root {} restored, N's kept in {}",
            data_root.display(),
            transaction.failed_data().display()
        ));
    }
    fault_point(transaction, log, "guardian.rollback_data");
    let installed = installed_release(&root).map(|(version, _)| version);
    // A manifest put back by a previous run announces N−1 over a torn `current\`: a resumed
    // rollback re-applies N−1 all the same, and checks it the same way.
    let marker = transaction.dir().join(MANIFEST_RESTORED);
    let restored_before = marker.is_file();
    // A repair's N−1 is its own version: `sq.version` cannot tell whether the package went back,
    // so the package set aside is always re-applied.
    if restored_before
        || transaction.is_repair()
        || installed.as_deref() != Ok(transaction.source_version.as_str())
    {
        let restored = restored_before || installed.is_err();
        if installed.is_err() {
            // The marker first: a guardian that dies after the restore must not trust it next time.
            if let Err(error) = std::fs::write(&marker, b"") {
                let reason = format!(
                    "{} not written ({error}): rollback stays open",
                    marker.display()
                );
                return Err(stuck(log, reason));
            }
            restore_manifest(&root, &transaction.dir().join(PREVIOUS_MANIFEST), log);
        }
        let applied = apply(&root, &transaction.previous_package(), log);
        let version = installed_release(&root).map(|(version, _)| version);
        let current = install::current_dir(&root);
        let required = required_files(transaction);
        let reapplied = n_1_reapplied(
            version,
            &transaction.source_version,
            restored,
            &applied,
            || trust::verify_release(&current, &required, transaction.publisher.as_deref()),
        );
        if let Err(why) = reapplied {
            let reason = format!("N-1 not re-applied ({why}): rollback stays open");
            return Err(stuck(log, reason));
        }
        // Best effort: a marker left behind only costs one more re-apply on a resume.
        if restored && let Err(error) = std::fs::remove_file(&marker) {
            log.line(&format!("{}: {error}", marker.display()));
        }
    }
    fault_point(transaction, log, "guardian.rollback_applied");
    close_rollback(transaction, log, options)
}

/// `Ok` when the re-apply of N−1 left it in `current\`, else why not. `sq.version` announcing N−1
/// is enough when `Update.exe` wrote it; once [`restore_manifest`] put it back by hand it proves
/// nothing (a missing package or a failed apply leaves it as restored over a torn `current\`), so
/// the apply must have succeeded and the release must pass `verify` (files and signatures).
fn n_1_reapplied(
    installed: Result<String, String>,
    source: &str,
    manifest_restored: bool,
    applied: &Result<i32, String>,
    verify: impl FnOnce() -> Result<(), Vec<String>>,
) -> Result<(), String> {
    if installed.as_deref() != Ok(source) {
        return Err(format!("{applied:?}, installed {installed:?}"));
    }
    if !manifest_restored {
        return Ok(());
    }
    if applied != &Ok(0) {
        return Err(format!("{applied:?} over the restored sq.version"));
    }
    verify().map_err(|refused| format!("N-1 refused: {}", refused.join("; ")))
}

/// N−1 is back in `current\`: `rolling_back` → `rolled_back`, counted, N−1 relaunched. A full disk
/// from here on still relaunches it and leaves the rollback to the next start.
fn close_rollback(
    transaction: &mut Transaction,
    log: &Log,
    options: &GuardianOptions,
) -> Result<Option<Outcome>, String> {
    let root = transaction.install_root.clone();
    // D2: counted once per transaction, even when a resumed guardian gets here again. A repair
    // counts nothing: the installed version is no update on offer.
    let recorded = if fault::armed(&root, "guardian.rollback_enospc") {
        Err(fault::disk_full())
    } else if transaction.is_repair() {
        Ok(History::load(&root).rollbacks(&transaction.target_version))
    } else {
        History::record_rollback(&root, &transaction.target_version, &transaction.id)
    };
    let count = match recorded {
        Ok(count) => count,
        Err(error) => {
            let reason = format!("rollback not counted ({error}): rollback stays open");
            return Err(stuck(log, reason));
        }
    };
    fault_point(transaction, log, "guardian.rollback_recorded");
    if let Err(error) = transaction.advance(State::RolledBack) {
        let reason = format!("rolled_back not recorded ({error}): rollback stays open");
        return Err(stuck(log, reason));
    }
    log.line(&format!(
        "rolled back to {} ({count} rollback(s) of {})",
        transaction.source_version, transaction.target_version
    ));
    put_back_previous_package(transaction, log);
    relaunch(&root, options, log);
    Ok(Some(Outcome::Closed(State::RolledBack)))
}

/// Puts N−1's `sq.version`, kept aside before the swap, back in `current\` (created if a torn swap
/// left none), so that `Update.exe` can locate the app and re-apply N−1. Velopack 1.2.161 applies a
/// package over the same version (checked on 2026-10-20, `current\` emptied too).
fn restore_manifest(root: &Path, saved: &Path, log: &Log) {
    let current = install::current_dir(root);
    let restored = std::fs::create_dir_all(&current)
        .and_then(|()| std::fs::copy(saved, current.join(SQ_VERSION)));
    match restored {
        Ok(_) => log.line("sq.version of N-1 put back in current\\ for Update.exe"),
        Err(error) => log.line(&format!("sq.version of N-1 not put back: {error}")),
    }
}

/// Q2, D7: a rollback that cannot finish leaves the transaction open for the next start; [`run`]
/// gives the user a shell meanwhile ([`fall_back`]). Returns the reason, for the error.
fn stuck(log: &Log, reason: String) -> String {
    log.line(&reason);
    reason
}

/// Every error exit of the guardian, once it holds the transaction: the
/// transaction stays open for the next start, and the user gets a shell meanwhile: the installed
/// release, whichever it is, without the transaction id and with the taskbar visible
/// ([`update::FALLBACK_ENV`]). A full disk, a torn swap or a write that fails never leaves the
/// session without a shell.
fn fall_back(transaction: &Transaction, log: &Log, options: &GuardianOptions) {
    if options.no_launch {
        log.line("no fallback launch (--no-launch)");
    } else if let Err(error) = launch(
        &transaction.install_root,
        Launch::Fallback(&transaction.id),
        log,
    ) {
        log.line(&error);
    }
}

/// `Update.exe apply --package <package> --norestart`, bounded. Returns the exit code.
fn apply(root: &Path, package: &Path, log: &Log) -> Result<i32, String> {
    if !package.is_file() {
        return Err(format!("package missing: {}", package.display()));
    }
    let mut child = Command::new(install::update_exe(root))
        .arg("apply")
        .arg("--package")
        .arg(package)
        .arg("--norestart")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| format!("cannot start Update.exe: {error}"))?;
    let deadline = std::time::Instant::now() + APPLY_TIMEOUT;
    let code = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status.code().unwrap_or(-1);
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            break -2;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    log.line(&format!("Update.exe apply {} -> {code}", package.display()));
    Ok(code)
}

/// The installed release: version and main executable, from `current\sq.version`.
fn installed_release(root: &Path) -> Result<(String, String), String> {
    let path = install::current_dir(root).join(SQ_VERSION);
    let body =
        std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    let tag = |name: &str| {
        let open = format!("<{name}>");
        let start = body.find(&open)? + open.len();
        let end = body[start..].find(&format!("</{name}>"))? + start;
        Some(body[start..end].trim().to_owned())
    };
    match (tag("version"), tag("mainExe")) {
        (Some(version), Some(main)) => Ok((version, main)),
        _ => Err(format!("{}: version or mainExe missing", path.display())),
    }
}

/// Whether `exe` lies under `root`, compared the Windows way (case, separators, verbatim prefix).
fn runs_under(exe: &Path, root: &Path) -> bool {
    let normalized = |path: &Path| {
        path.to_string_lossy()
            .replace('/', "\\")
            .trim_start_matches("\\\\?\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let (exe, root) = (normalized(exe), normalized(root));
    exe.starts_with(&format!("{root}\\"))
}

/// The first file of `current\` another process keeps open (a running executable, a loaded DLL).
fn first_busy_file(current: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(current).ok()?;
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .find(|path| {
            OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(0)
                .open(path)
                .is_err()
        })
}

/// [`first_busy_file`] once `grace` has passed without `current\` becoming free.
fn busy_after(current: &Path, grace: Duration) -> Option<PathBuf> {
    let deadline = std::time::Instant::now() + grace;
    loop {
        let busy = first_busy_file(current)?;
        if std::time::Instant::now() >= deadline {
            return Some(busy);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn wait_for_exit(pid: u32, timeout: Duration) -> bool {
    // SAFETY: SYNCHRONIZE handle opened, waited on and closed here.
    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
        Ok(process) => {
            let waited = unsafe { WaitForSingleObject(process, timeout.as_millis() as u32) };
            let _ = unsafe { CloseHandle(process) };
            waited.0 == 0
        }
        // Already gone.
        Err(_) => true,
    }
}

/// How the guardian starts the installed release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Launch<'a> {
    /// N on probation: it receives the transaction id.
    Probation(&'a str),
    /// An ordinary session: N−1 after an abort or a rollback, N after its commit.
    Normal,
    /// After a rollback that could not finish: the shell starts, taskbar visible, and leaves
    /// the open transaction to the next start.
    Fallback(&'a str),
}

/// A release the guardian started.
#[derive(Clone, Copy, Debug)]
struct Started {
    pid: u32,
    /// Its creation time ([`process_created`]), when it could be read.
    created: Option<u64>,
}

/// What to start from `current\`: the `mainExe` of `sq.version`. Outside the probation, an
/// unreadable `sq.version` (a swap cut short) falls back on the core, when `current\` still has
/// one: a shell, even of an unknown release, rather than none.
fn launchable(root: &Path, how: Launch) -> Result<(String, String), String> {
    match installed_release(root) {
        Ok(installed) => Ok(installed),
        Err(error)
            if !matches!(how, Launch::Probation(_))
                && install::current_dir(root).join(install::CORE_EXE).is_file() =>
        {
            Ok((
                format!("an unknown release ({error})"),
                install::CORE_EXE.to_owned(),
            ))
        }
        Err(error) => Err(error),
    }
}

/// Starts the installed release, detached.
fn launch(root: &Path, how: Launch, log: &Log) -> Result<Started, String> {
    let (version, main) = launchable(root, how)?;
    let exe = install::current_dir(root).join(&main);
    let mut command = Command::new(&exe);
    command
        .current_dir(install::current_dir(root))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    for (name, value) in launch_env(how, fault::switch(root, fault::LAUNCH_CANDIDATE_ENV)) {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let child = command
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", exe.display()))?;
    log.line(&format!(
        "started {version} ({main}), pid {}{}",
        child.id(),
        match how {
            Launch::Probation(_) => ", on probation",
            Launch::Normal => "",
            Launch::Fallback(_) => ", as a fallback with the taskbar visible",
        }
    ));
    // The handle of the child keeps its pid from being reused until it is read.
    let created = process_created(HANDLE(child.as_raw_handle()));
    Ok(Started {
        pid: child.id(),
        created,
    })
}

/// The environment of a release the guardian starts: the transaction id on probation only, the
/// fallback marker after a stuck rollback, and K2 `LOOF_CANDIDATE=1` when the harness asks for it
/// off the public install (`candidate`).
fn launch_env(how: Launch, candidate: bool) -> Vec<(&'static str, Option<String>)> {
    let mut env = vec![
        (
            update::TRANSACTION_ENV,
            match how {
                Launch::Probation(id) => Some(id.to_owned()),
                _ => None,
            },
        ),
        (
            update::FALLBACK_ENV,
            match how {
                Launch::Fallback(id) => Some(id.to_owned()),
                _ => None,
            },
        ),
    ];
    if candidate {
        env.push((loof_profile::CANDIDATE_ENV, Some("1".to_owned())));
    }
    env
}

fn relaunch(root: &Path, options: &GuardianOptions, log: &Log) {
    if options.no_launch {
        return;
    }
    if let Err(error) = launch(root, Launch::Normal, log) {
        log.line(&error);
    }
}

/// Appends timestamped lines to `update\<id>\guardian.log`; never fails the guardian.
struct Log(PathBuf);

impl Log {
    fn new(path: PathBuf) -> Self {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Self(path)
    }

    fn line(&self, text: &str) {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&self.0) {
            let _ = writeln!(file, "{seconds} {text}");
        }
        if cfg!(debug_assertions) {
            eprintln!("[gloof-rescue] {text}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_installed_release_comes_from_sq_version() {
        let root = std::env::temp_dir().join(format!("loof-guardian-sq-{}", std::process::id()));
        let current = install::current_dir(&root);
        std::fs::create_dir_all(&current).unwrap();
        std::fs::write(
            current.join("sq.version"),
            "<?xml version=\"1.0\"?><package><metadata><id>gloof</id>\
             <version>0.1.0-alpha.8</version><mainExe>gloof-core.exe</mainExe></metadata></package>",
        )
        .unwrap();
        assert_eq!(
            installed_release(&root).unwrap(),
            ("0.1.0-alpha.8".to_owned(), "gloof-core.exe".to_owned())
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_file_held_open_keeps_current_busy() {
        let current =
            std::env::temp_dir().join(format!("loof-guardian-busy-{}", std::process::id()));
        std::fs::create_dir_all(&current).unwrap();
        let file = current.join("gloof-core.exe");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(first_busy_file(&current), None);
        let held = OpenOptions::new().read(true).open(&file).unwrap();
        assert_eq!(first_busy_file(&current), Some(file.clone()));
        assert_eq!(busy_after(&current, Duration::ZERO), Some(file.clone()));
        // A handle released within the grace does not abort the swap.
        let released = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        assert_eq!(busy_after(&current, Duration::from_secs(5)), None);
        released.join().unwrap();
        assert_eq!(first_busy_file(&current), None);
        std::fs::remove_dir_all(&current).unwrap();
    }

    #[test]
    fn a_guardian_under_the_install_root_is_refused() {
        let root = Path::new(r"C:\Users\u\AppData\Local\gloof");
        for inside in [
            r"C:\Users\u\AppData\Local\gloof\update\guardian\gloof-rescue.exe",
            r"c:\users\U\appdata\local\GLOOF\current\gloof-rescue.exe",
        ] {
            assert!(runs_under(Path::new(inside), root), "{inside}");
        }
        for outside in [
            r"C:\Users\u\AppData\Local\Temp\gloof-guardian-1\gloof-rescue.exe",
            r"C:\Users\u\AppData\Local\gloof-daily\bin\gloof-rescue.exe",
        ] {
            assert!(!runs_under(Path::new(outside), root), "{outside}");
        }
    }

    #[test]
    fn a_release_gets_the_transaction_only_on_probation_and_k2_on_demand() {
        let env = |how, candidate| {
            launch_env(how, candidate)
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let probation = env(Launch::Probation("t1"), false);
        assert_eq!(probation[update::TRANSACTION_ENV].as_deref(), Some("t1"));
        assert_eq!(probation[update::FALLBACK_ENV], None);
        assert!(!probation.contains_key(loof_profile::CANDIDATE_ENV));
        let normal = env(Launch::Normal, false);
        assert_eq!(normal[update::TRANSACTION_ENV], None);
        assert_eq!(normal[update::FALLBACK_ENV], None);
        let fallback = env(Launch::Fallback("t1"), true);
        assert_eq!(fallback[update::TRANSACTION_ENV], None);
        assert_eq!(fallback[update::FALLBACK_ENV].as_deref(), Some("t1"));
        assert_eq!(fallback[loof_profile::CANDIDATE_ENV].as_deref(), Some("1"));
    }

    #[test]
    fn a_full_disk_leaves_a_partial_copy() {
        let base =
            std::env::temp_dir().join(format!("loof-guardian-enospc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let data_root = base.join("data-root");
        std::fs::create_dir_all(&data_root).unwrap();
        std::fs::write(data_root.join("gloof.toml"), "version = 8").unwrap();
        let copy = base.join("copy");
        let error = partial_copy(&data_root, &copy).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(112));
        assert!(copy.join("gloof.toml").is_file());
        std::fs::remove_dir_all(&base).unwrap();
    }

    fn scratch_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("loof-guardian-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(install::current_dir(&root)).unwrap();
        root
    }

    #[test]
    fn a_swap_without_a_readable_version_goes_through_the_rollback() {
        let installed = |version: &str| Ok((version.to_owned(), "gloof-core.exe".to_owned()));
        let applied = Ok(-2);
        assert_eq!(
            after_apply(installed("n"), "n-1", "n", &applied),
            AfterApply::Swapped
        );
        assert!(matches!(
            after_apply(installed("n-1"), "n-1", "n", &applied),
            AfterApply::Untouched(reason) if reason.contains("N-1 intact")
        ));
        assert!(matches!(
            after_apply(installed("9.9.9"), "n-1", "n", &applied),
            AfterApply::Neither(reason) if reason.contains("unexpected version 9.9.9")
        ));
        // Update.exe killed at APPLY_TIMEOUT in the middle of its swap: sq.version is gone.
        let torn = Err("current\\sq.version: not found".to_owned());
        assert!(matches!(
            after_apply(torn.clone(), "n-1", "n", &applied),
            AfterApply::Neither(reason) if reason.contains("sq.version") && reason.contains("-2")
        ));
        // The verification refuses it too, instead of leaving the guardian on an error.
        assert_eq!(installed_target(installed("n"), "n"), Ok(()));
        assert_eq!(
            installed_target(installed("m"), "n"),
            Err(vec!["installed version m".to_owned()])
        );
        assert_eq!(
            installed_target(torn, "n"),
            Err(vec!["current\\sq.version: not found".to_owned()])
        );
    }

    #[test]
    fn a_torn_swap_gets_the_manifest_of_n_1_back_for_update_exe() {
        let root = scratch_root("restore-manifest");
        let saved = root.join(PREVIOUS_MANIFEST);
        std::fs::write(
            &saved,
            "<package><metadata><version>0.1.0-b1.80</version>\
             <mainExe>gloof-core.exe</mainExe></metadata></package>",
        )
        .unwrap();
        // The swap left no current\ at all.
        std::fs::remove_dir_all(install::current_dir(&root)).unwrap();
        let log = Log::new(root.join(update::GUARDIAN_LOG));
        restore_manifest(&root, &saved, &log);
        assert_eq!(
            installed_release(&root).unwrap(),
            ("0.1.0-b1.80".to_owned(), "gloof-core.exe".to_owned())
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_restored_manifest_alone_does_not_prove_n_1_is_back() {
        let n_1 = || Ok("n-1".to_owned());
        let accepted = || Ok(());
        let refused = || Err(vec!["gloof-core.exe: missing".to_owned()]);
        // Update.exe wrote sq.version itself: the version is the proof.
        assert_eq!(n_1_reapplied(n_1(), "n-1", false, &Ok(0), refused), Ok(()));
        assert!(n_1_reapplied(Ok("n".to_owned()), "n-1", false, &Ok(0), accepted).is_err());
        // sq.version put back by hand over a torn current\: the apply and the files decide.
        assert_eq!(n_1_reapplied(n_1(), "n-1", true, &Ok(0), accepted), Ok(()));
        let missing = Err("package missing: n-1.nupkg".to_owned());
        let error = n_1_reapplied(n_1(), "n-1", true, &missing, accepted).unwrap_err();
        assert!(error.contains("package missing"), "{error}");
        let error = n_1_reapplied(n_1(), "n-1", true, &Ok(-2), accepted).unwrap_err();
        assert!(error.contains("-2"), "{error}");
        let error = n_1_reapplied(n_1(), "n-1", true, &Ok(0), refused).unwrap_err();
        assert!(error.contains("gloof-core.exe: missing"), "{error}");
        let torn = Err("current\\sq.version: not found".to_owned());
        assert!(n_1_reapplied(torn, "n-1", true, &Ok(0), accepted).is_err());
    }

    #[test]
    fn without_sq_version_only_a_fallback_or_a_relaunch_starts_the_core() {
        let root = scratch_root("launchable");
        assert!(launchable(&root, Launch::Normal).is_err());
        std::fs::write(install::current_dir(&root).join(install::CORE_EXE), b"x").unwrap();
        for how in [Launch::Normal, Launch::Fallback("t1")] {
            let (version, main) = launchable(&root, how).unwrap();
            assert_eq!(main, install::CORE_EXE);
            assert!(version.contains("unknown release"), "{version}");
        }
        // N on probation is never started without its verified version.
        assert!(launchable(&root, Launch::Probation("t1")).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_reused_pid_is_not_the_core_on_probation() {
        let me = std::process::id();
        let exe = std::env::current_exe().unwrap();
        let folder = exe.parent().unwrap();
        // SAFETY: a query handle on this process, closed here.
        let created = unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, me).unwrap();
            let created = process_created(process);
            let _ = CloseHandle(process);
            created
        };
        assert!(created.is_some());
        assert!(process_alive(me, created, folder));
        // An older transaction file, without the creation time: the image still decides.
        assert!(process_alive(me, None, folder));
        // Another creation time, or an image outside current\: another process on the same pid.
        assert!(!process_alive(me, created.map(|time| time + 1), folder));
        assert!(!process_alive(
            me,
            created,
            Path::new(r"C:\nowhere\current")
        ));
        // A process that exited.
        let mut child = Command::new("cmd.exe")
            .args(["/c", "exit"])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert!(!process_alive(pid, None, Path::new(r"C:\Windows\System32")));
    }

    #[test]
    fn a_full_disk_after_n_1_is_back_leaves_the_rollback_open() {
        let root = scratch_root("rollback-enospc");
        let mut transaction = Transaction::create(&root, "n-1", "n", None).unwrap();
        transaction.advance(State::Swapped).unwrap();
        transaction.fail(State::RollingBack, "no proof").unwrap();
        // history.json cannot be written.
        std::fs::create_dir_all(update::history_file(&root)).unwrap();
        let log = Log::new(transaction.dir().join(update::GUARDIAN_LOG));
        let options = GuardianOptions {
            no_launch: true,
            ..Default::default()
        };
        let error = close_rollback(&mut transaction, &log, &options).unwrap_err();
        assert!(error.contains("rollback stays open"), "{error}");
        assert_eq!(
            Transaction::load(&root).unwrap().unwrap().state,
            State::RollingBack
        );
        // The disk has room again: the next start closes it, counted once.
        std::fs::remove_dir_all(update::history_file(&root)).unwrap();
        let mut resumed = Transaction::load(&root).unwrap().unwrap();
        assert_eq!(
            close_rollback(&mut resumed, &log, &options),
            Ok(Some(Outcome::Closed(State::RolledBack)))
        );
        assert_eq!(History::load(&root).rollbacks("n"), 1);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_repair_applies_over_its_own_version_and_requires_what_its_package_lists() {
        // Update.exe leaves the same version, which is the target.
        let installed = Ok(("v".to_owned(), "gloof-core.exe".to_owned()));
        assert_eq!(
            after_apply(installed, "v", "v", &Ok(0)),
            AfterApply::Swapped
        );
        let root = scratch_root("repair-required");
        let mut repair = Transaction::create_repair(&root, "v", None).unwrap();
        assert_eq!(required_files(&repair), REQUIRED.to_vec());
        repair.expected_files = vec![
            "GLOOF-CORE.EXE".into(),
            "Microsoft.WindowsAppRuntime.Bootstrap.dll".into(),
        ];
        let required = required_files(&repair);
        assert_eq!(required.len(), REQUIRED.len() + 1);
        assert!(required.contains(&"Microsoft.WindowsAppRuntime.Bootstrap.dll"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_repair_rolled_back_counts_nothing_against_the_installed_version() {
        let root = scratch_root("repair-rollback");
        let mut repair = Transaction::create_repair(&root, "v", None).unwrap();
        repair.advance(State::Swapped).unwrap();
        repair.fail(State::RollingBack, "no proof").unwrap();
        let log = Log::new(repair.dir().join(update::GUARDIAN_LOG));
        let options = GuardianOptions {
            no_launch: true,
            ..Default::default()
        };
        assert_eq!(
            close_rollback(&mut repair, &log, &options),
            Ok(Some(Outcome::Closed(State::RolledBack)))
        );
        assert_eq!(History::load(&root).rollbacks("v"), 0);
        assert!(History::load(&root).offers("v"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_commit_records_its_package_and_a_repair_puts_it_back_in_packages() {
        let root = scratch_root("repair-commit");
        let packages = root.join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        // An update: the digest is recorded, packages\ is Velopack's.
        let mut update = Transaction::create(&root, "a", "b", None).unwrap();
        update.target_sha256 = Some("AA".into());
        std::fs::create_dir_all(update.dir()).unwrap();
        std::fs::write(update.target_package(), b"b").unwrap();
        let log = Log::new(update.dir().join(update::GUARDIAN_LOG));
        clean_committed(&update, &log);
        assert_eq!(History::load(&root).package_sha256("b"), Some("aa"));
        assert!(!update.target_package().exists());
        assert_eq!(std::fs::read_dir(&packages).unwrap().count(), 0);
        update
            .fail(State::Aborted, "closed for the next one")
            .unwrap();
        // A repair whose damage took the package from packages\: it goes back under its feed name.
        let mut repair = Transaction::create_repair(&root, "b", None).unwrap();
        repair.target_sha256 = Some("bb".into());
        repair.previous_package_name = Some("gloof-b-beta-full.nupkg".into());
        std::fs::create_dir_all(repair.dir()).unwrap();
        std::fs::write(repair.target_package(), b"b").unwrap();
        std::fs::write(repair.previous_package(), b"b").unwrap();
        clean_committed(&repair, &log);
        assert_eq!(
            std::fs::read(packages.join("gloof-b-beta-full.nupkg")).unwrap(),
            b"b"
        );
        assert_eq!(History::load(&root).package_sha256("b"), Some("bb"));
        assert!(!repair.previous_package().exists() && !repair.target_package().exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn every_product_executable_is_required() {
        assert!(REQUIRED.contains(&install::CORE_EXE));
        assert!(REQUIRED.contains(&install::RESCUE_EXE));
        assert_eq!(REQUIRED.len(), 5);
    }
}
