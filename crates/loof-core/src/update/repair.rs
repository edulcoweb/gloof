//! *Repair gloof…* on the core's side: the diagnostic of `current\`, then the
//! repair of the installed version, handed to the guardian like an update.
//!
//! - [`diagnose`] reads `current\` and nothing else: the PEs the installed package lists (from its
//!   full package in `packages\` when there is one, else the product executables), checked for
//!   presence, signature and publisher ([`loof_update::repair`]).
//! - [`prepare`] opens a [`Kind::Repair`](loof_update::transaction::Kind) transaction after the
//!   diagnostic found damage. The package of the installed version comes from the feed first, the
//!   exact version, its SHA-256 checked against the feed's entry, whatever channel lists it. When
//!   the feed cannot be read, or lists no such version, the full package `packages\` keeps for it
//!   is taken, but only when its SHA-256 is the one `update\history.json` recorded: at the commit
//!   of the transaction that installed it, or, for a version the setup installed, the first time
//!   the core reached the feed ([`record_installed_digest`]). Otherwise the repair is
//!   refused, and Settings offers the setup.
//! - The guardian of a repair is extracted from that verified package: the copy in `current\` may
//!   be the damaged file. [`super::quiesce`] then hands over as for an update.
//!
//! The command line has `gloof-core --repair-diagnose` (the diagnostic as JSON on the standard
//! output) and `gloof-core --repair-apply [FEED] [--no-launch]` (the repair, without a FEED from the
//! local package only), the way the test harness drives the update.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::Path;
use std::sync::mpsc;

use loof_ipc::maintenance::{RepairDiagnosis, RepairFinding, RepairProblem};
use loof_profile::Profile;
use loof_profile::install;
use loof_update::history::{Announced, History, InstalledPackage};
use loof_update::repair::{self, Diagnosis, Problem};
use loof_update::transaction::{State, Transaction, sha256_of};
use velopack::VelopackAsset;
use velopack::sources::UpdateSource;

use super::{Feed, Progress, Step, channel, feed_source, installed_package, verify_package};

const DIAGNOSE_FLAG: &str = "--repair-diagnose";
const APPLY_FLAG: &str = "--repair-apply";
const NO_LAUNCH: &str = "--no-launch";
/// Where a package lists the files it installs in `current\`.
const APP_FOLDER: &str = "lib/app/";

/// Why a repair does not start.
#[derive(Debug)]
pub enum Refused {
    /// `current\` is intact: nothing to re-apply.
    NothingToRepair,
    /// No package can be trusted: the feed is out of reach or lacks the version, and no local
    /// package has a recorded SHA-256. Only the setup can help.
    NoTrustedPackage(String),
    Failed(io::Error),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NothingToRepair => {
                f.write_str("the installed files are intact: nothing to repair")
            }
            Self::NoTrustedPackage(why) => write!(
                f,
                "no trusted package of the installed version ({why}): connect to the Internet, or reinstall gloof with its setup"
            ),
            Self::Failed(error) => write!(f, "{error}"),
        }
    }
}

impl Refused {
    /// The sentence Settings shows, without the details the log keeps. `cause` shapes an error.
    pub fn for_user(&self, cause: impl Fn(&io::Error) -> String) -> String {
        match self {
            Self::NothingToRepair => "The program files are intact: nothing to repair".to_owned(),
            Self::NoTrustedPackage(_) => "No trusted copy of this version could be found. Connect to the Internet and try again, or reinstall gloof with its setup".to_owned(),
            Self::Failed(error) => cause(error),
        }
    }
}

impl From<io::Error> for Refused {
    fn from(error: io::Error) -> Self {
        Self::Failed(error)
    }
}

/// The installed version, from `current\sq.version`.
pub(super) fn installed_version(root: &Path) -> io::Result<String> {
    let path = install::current_dir(root).join("sq.version");
    let text = std::fs::read_to_string(&path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
    let manifest = velopack::bundle::read_manifest_from_string(&text)
        .map_err(|error| io::Error::other(format!("{}: {error}", path.display())))?;
    Ok(manifest.version.to_string())
}

/// The file names a full package installs in `current\`, PEs or not.
fn package_files(package: &Path) -> io::Result<Vec<String>> {
    let archive = zip::ZipArchive::new(File::open(package)?).map_err(io::Error::other)?;
    let mut files = Vec::new();
    // A name that does not decode fails the repair rather than leaving its file out of it.
    for name in archive.file_names() {
        let name = name.map_err(io::Error::other)?;
        if let Some(name) = name.strip_prefix(APP_FOLDER)
            && !name.is_empty()
            && !name.contains('/')
        {
            files.push(name.to_owned());
        }
    }
    Ok(files)
}

/// Extracts `name` from the application folder of `package` to `destination`.
fn extract(package: &Path, name: &str, destination: &Path) -> io::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(package)?).map_err(io::Error::other)?;
    let mut entry = archive
        .by_name(&format!("{APP_FOLDER}{name}"))
        .map_err(|error| {
            io::Error::other(format!("{name} not in {}: {error}", package.display()))
        })?;
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = File::create(destination)?;
    io::copy(&mut entry, &mut file)?;
    file.sync_all()
}

/// The guardian of a repair, from its verified package (the copy in `current\` may be the damaged
/// file); `false` when the package no longer holds one, the caller then copies `current\`'s.
pub(super) fn place_guardian(transaction: &Transaction, guardian: &Path) -> bool {
    match extract(&transaction.target_package(), install::RESCUE_EXE, guardian) {
        Ok(()) => true,
        Err(error) => {
            eprintln!("[loof-core] guardian not taken from the repair package: {error}");
            false
        }
    }
}

/// The diagnostic of the installation of `root`, with no effect.
pub fn diagnose(root: &Path) -> io::Result<(String, Diagnosis)> {
    let version = installed_version(root)?;
    let listed = installed_package(root, &version)
        .and_then(|package| package_files(&package))
        .unwrap_or_default();
    let expected = repair::expected_pes(listed.iter().map(String::as_str));
    // The publisher the last transaction recorded, for an installation whose core lost its own
    // signature.
    let recorded = Transaction::load(root)
        .ok()
        .flatten()
        .and_then(|transaction| transaction.publisher);
    let current = install::current_dir(root);
    let publisher = repair::installation_publisher(&current, recorded.as_deref());
    Ok((
        version,
        repair::diagnose(&current, &expected, publisher.as_deref()),
    ))
}

/// The diagnostic as Settings shows it.
pub fn for_settings(version: String, diagnosis: Diagnosis) -> RepairDiagnosis {
    RepairDiagnosis {
        unavailable: None,
        version,
        publisher: diagnosis.publisher,
        checked: diagnosis.checked,
        findings: diagnosis
            .findings
            .into_iter()
            .map(|finding| RepairFinding {
                file: finding.file,
                problem: match finding.problem {
                    Problem::Missing => RepairProblem::Missing,
                    Problem::InvalidSignature(status) => RepairProblem::InvalidSignature { status },
                    Problem::OtherPublisher { found, expected } => {
                        RepairProblem::OtherPublisher { found, expected }
                    }
                },
            })
            .collect(),
    }
}

/// The verified package of the installed version, set aside in the transaction.
struct Package {
    sha256: String,
    /// Its file name, which a commit gives it back in `packages\`.
    name: String,
}

/// Opens the repair of `root`: the diagnostic again, then the package from `feed` (else the local
/// one), checked and set aside as both N and N−1, `prepared` written. A failure after the opening
/// closes the transaction as aborted: nothing was touched.
pub(super) fn prepare(
    root: &Path,
    feed: Option<&Feed>,
    progress: Progress,
) -> Result<Transaction, Refused> {
    Transaction::ensure_none_open(root)?;
    let (version, diagnosis) = diagnose(root)?;
    if diagnosis.is_intact() {
        return Err(Refused::NothingToRepair);
    }
    for finding in &diagnosis.findings {
        eprintln!(
            "[loof-core] repair of {version}: {} {}",
            finding.file,
            finding.problem.describe()
        );
    }
    let mut transaction = Transaction::create_repair(root, &version, Some(std::process::id()))?;
    let opened = (|| -> Result<(), Refused> {
        transaction.data_root = Profile::current().map_err(io::Error::other)?.roaming_dir();
        transaction.publisher = diagnosis.publisher.clone();
        transaction.save()?;
        std::fs::create_dir_all(transaction.dir())?;
        let target = transaction.target_package();
        let package = fetch(root, feed, &version, &target, progress)?;
        if let Some(report) = progress {
            report(Step::Verifying);
        }
        let listed = package_files(&target)?;
        transaction.expected_files = repair::expected_pes(listed.iter().map(String::as_str));
        // N−1 of a repair is the same package: the rollback re-applies it.
        std::fs::copy(&target, transaction.previous_package())?;
        transaction.target_sha256 = Some(package.sha256);
        transaction.previous_package_name = Some(package.name);
        transaction.save()?;
        Ok(())
    })();
    if let Err(refused) = opened {
        let _ = transaction.fail(State::Aborted, format!("preparation failed: {refused}"));
        return Err(refused);
    }
    Ok(transaction)
}

/// The package of `version` written to `target`: from the feed, else from `packages\`.
fn fetch(
    root: &Path,
    feed: Option<&Feed>,
    version: &str,
    target: &Path,
    progress: Progress,
) -> Result<Package, Refused> {
    let from_feed = match feed {
        Some(feed) => match download(root, feed, version, target, progress) {
            Ok(package) => return Ok(package),
            Err(error) => error.to_string(),
        },
        None => "no update source".to_owned(),
    };
    eprintln!("[loof-core] repair package not from the feed ({from_feed}): trying packages\\");
    local(root, version, target).map_err(|local| {
        Refused::NoTrustedPackage(format!("feed: {from_feed}; packages\\: {local}"))
    })
}

/// The feed's entry for `version` downloaded to `target` and checked against its size and SHA-256.
fn download(
    root: &Path,
    feed: &Feed,
    version: &str,
    target: &Path,
    progress: Progress,
) -> io::Result<Package> {
    let (source, name) = feed_source(feed)?;
    let asset = find_asset(&source, &channels(root), version)?
        .ok_or_else(|| io::Error::other(format!("{name} lists no full package of {version}")))?;
    eprintln!(
        "[loof-core] repair package {} from {name} ({} bytes)",
        asset.FileName, asset.Size
    );
    let downloaded = match progress {
        None => source.download_release_entry(&asset, target, None),
        Some(report) => {
            let (sender, receiver) = mpsc::channel::<i16>();
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    for percent in receiver {
                        report(Step::Downloading(percent.clamp(0, 100) as u8));
                    }
                });
                source.download_release_entry(&asset, target, Some(sender))
            })
        }
    };
    downloaded.map_err(io::Error::other)?;
    verify_package(target, &asset)?;
    Ok(Package {
        sha256: asset.SHA256.to_ascii_lowercase(),
        name: asset.FileName.clone(),
    })
}

/// The channels whose manifest may list the installed version, the followed one first: a version
/// promoted from `beta` to `stable` is listed in both, and a user who chose a more stable channel
/// stays on a version only the less stable one lists.
fn channels(root: &Path) -> Vec<String> {
    let mut channels: Vec<String> = Vec::new();
    let candidates = [channel::followed(root).ok(), channel::inscribed(root).ok()]
        .into_iter()
        .flatten()
        .chain(
            loof_ipc::update::Channel::ALL
                .into_iter()
                .map(|channel| channel.as_str().to_owned()),
        );
    for candidate in candidates {
        if !channels.contains(&candidate) {
            channels.push(candidate);
        }
    }
    channels
}

/// The full package of exactly `version` in the first of `channels` that lists it. A manifest
/// that cannot be read is an error only when no other channel answers.
fn find_asset(
    source: &impl UpdateSource,
    channels: &[String],
    version: &str,
) -> io::Result<Option<VelopackAsset>> {
    let mut failure = None;
    for channel in channels {
        match source.get_release_feed(channel, &velopack::bundle::Manifest::default(), "") {
            Ok(feed) => {
                if let Some(asset) = feed.Assets.into_iter().find(|asset| {
                    asset.Type.eq_ignore_ascii_case("Full") && asset.Version == version
                }) {
                    return Ok(Some(asset));
                }
            }
            Err(error) => failure = Some(format!("channel {channel}: {error}")),
        }
    }
    match failure {
        Some(error) => Err(io::Error::other(error)),
        None => Ok(None),
    }
}

/// The package `packages\` keeps for `version`, copied to `target` when its SHA-256 is the one a
/// committed transaction recorded.
fn local(root: &Path, version: &str, target: &Path) -> Result<Package, String> {
    let package = installed_package(root, version).map_err(|error| error.to_string())?;
    let name = package
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .unwrap_or_default();
    let known = History::load(root)
        .package_sha256(version)
        .map(str::to_owned)
        .ok_or_else(|| {
            format!("{name} has no SHA-256 recorded: the feed was never reached since the install")
        })?;
    let actual = sha256_of(&package).map_err(|error| format!("{name}: {error}"))?;
    if !actual.eq_ignore_ascii_case(&known) {
        return Err(format!(
            "{name}: SHA-256 mismatch ({actual}, recorded {known})"
        ));
    }
    std::fs::copy(&package, target).map_err(|error| format!("{name}: {error}"))?;
    // Copied while nobody holds it: checked again, the copy is what the guardian applies.
    let copied = sha256_of(target).map_err(|error| error.to_string())?;
    if !copied.eq_ignore_ascii_case(&known) {
        return Err(format!("{name}: the copy does not match its SHA-256"));
    }
    eprintln!("[loof-core] repair package {name} from packages\\ (SHA-256 recorded)");
    Ok(Package {
        sha256: known,
        name,
    })
}

/// Records the SHA-256 of the installed version's full package in `packages\` when none is known: a
/// version the setup installed has had no transaction to record it. The package is
/// recorded only when it matches the feed's entry for exactly the installed version, found as the
/// repair finds it ([`find_asset`], the followed channel first); `feed` is read only while no
/// digest is known. The caller runs this off the start path, after a successful check of the
/// feed: hashing the package takes a moment.
pub(super) fn record_installed_digest(root: &Path, feed: &Feed) -> io::Result<InstalledPackage> {
    let version = installed_version(root)?;
    if History::load(root).package_sha256(&version).is_some() {
        return Ok(InstalledPackage::Known);
    }
    let (source, name) = feed_source(feed)?;
    let Some(asset) = find_asset(&source, &channels(root), &version)? else {
        return Ok(InstalledPackage::Unavailable(format!(
            "{name} lists no full package of {version}"
        )));
    };
    let Ok(package) = installed_package(root, &version) else {
        return Ok(InstalledPackage::Unavailable(format!(
            "no full package of {version} in packages\\"
        )));
    };
    History::record_installed_package(
        root,
        &version,
        &package,
        Announced {
            version: &asset.Version,
            sha256: &asset.SHA256,
            size: asset.Size,
        },
    )
}

/// `--repair-diagnose` and `--repair-apply`. `Ok(false)` when neither is asked: the core starts
/// normally. The diagnostic runs before the instance guard (it changes nothing); the repair after
/// it, which takes the instance from the running session first, as `--update-apply` does.
pub fn diagnose_if_requested() -> io::Result<bool> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_none_or(|arg| arg != DIAGNOSE_FLAG) {
        return Ok(false);
    }
    let root = super::updatable_root()?;
    let (version, diagnosis) = diagnose(&root)?;
    let report = serde_json::to_string_pretty(&for_settings(version, diagnosis))
        .map_err(io::Error::other)?;
    println!("{report}");
    Ok(true)
}

/// Is this launch a `--repair-apply`? Read before the instance is taken.
pub fn apply_requested() -> bool {
    std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == APPLY_FLAG)
}

/// `--repair-apply [FEED] [--no-launch]`; see [`diagnose_if_requested`].
pub fn apply_if_requested() -> io::Result<bool> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_none_or(|arg| arg != APPLY_FLAG) {
        return Ok(false);
    }
    let (feed, no_launch) = parse_apply(&args[1..])?;
    let root = super::updatable_root()?;
    let mut transaction = prepare(&root, feed.as_ref(), None)
        .map_err(|refused| io::Error::other(refused.to_string()))?;
    super::hand_over(&mut transaction, no_launch)?;
    eprintln!(
        "[loof-core] repair of {} handed to the guardian",
        transaction.target_version
    );
    Ok(true)
}

fn parse_apply(args: &[OsString]) -> io::Result<(Option<Feed>, bool)> {
    let usage = || io::Error::other(format!("usage: {APPLY_FLAG} [FEED] [{NO_LAUNCH}]"));
    let (mut feed, mut no_launch) = (None, false);
    for arg in args {
        if arg == NO_LAUNCH {
            no_launch = true;
        } else if feed.is_none() && !arg.to_string_lossy().starts_with("--") {
            feed = Feed::parse(arg).map_err(io::Error::other)?;
        } else {
            return Err(usage());
        }
    }
    Ok((feed, no_launch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "loof-core-repair-{name}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(install::current_dir(&path)).unwrap();
            std::fs::write(install::update_exe(&path), b"").unwrap();
            Self(path)
        }

        fn root(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const VERSION: &str = "0.1.0-b1.90";

    /// A full package as `vpk pack` lays it out, holding `files` in its application folder.
    fn package(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("gloof.nuspec", options).unwrap();
        zip.write_all(b"<package/>").unwrap();
        for (name, body) in files {
            zip.start_file(format!("{APP_FOLDER}{name}"), options)
                .unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
    }

    /// An installation of `VERSION` on the test channel `b1`, with the real (unsigned) test binary
    /// as every product executable.
    fn install(scratch: &Scratch) -> Vec<u8> {
        let current = install::current_dir(scratch.root());
        std::fs::write(
            current.join("sq.version"),
            format!(
                "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<package><metadata><id>gloof.velopack-probe</id>\
                 <version>{VERSION}</version><title>probe</title><mainExe>gloof-core.exe</mainExe>\
                 <channel>b1</channel></metadata></package>"
            ),
        )
        .unwrap();
        let exe = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        for name in repair::PRODUCT_EXES {
            std::fs::write(current.join(name), &exe).unwrap();
        }
        exe
    }

    fn feed_with(folder: &Path, package_path: &Path, version: &str, sha256: &str) {
        let size = std::fs::metadata(package_path).unwrap().len();
        let name = package_path.file_name().unwrap().to_str().unwrap();
        std::fs::write(
            folder.join("releases.b1.json"),
            format!(
                r#"{{"Assets":[{{"PackageId":"gloof.velopack-probe","Version":"{version}","Type":"Full","FileName":"{name}","SHA1":"","SHA256":"{sha256}","Size":{size},"NotesMarkdown":"","NotesHtml":""}}]}}"#
            ),
        )
        .unwrap();
    }

    #[test]
    fn an_intact_installation_has_nothing_to_repair() {
        let scratch = Scratch::new("intact");
        install(&scratch);
        let (version, diagnosis) = diagnose(scratch.root()).unwrap();
        assert_eq!(version, VERSION);
        assert!(diagnosis.is_intact(), "{diagnosis:?}");
        assert_eq!(diagnosis.checked.len(), repair::PRODUCT_EXES.len());
        assert!(matches!(
            prepare(scratch.root(), None, None),
            Err(Refused::NothingToRepair)
        ));
        assert!(
            Transaction::load(scratch.root()).unwrap().is_none(),
            "nothing opened"
        );
    }

    #[test]
    fn the_diagnostic_reads_the_local_package_for_what_current_must_hold() {
        let scratch = Scratch::new("listed");
        install(&scratch);
        let packages = scratch.root().join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        package(
            &packages.join(format!("gloof.velopack-probe-{VERSION}-full.nupkg")),
            &[
                ("gloof-core.exe", b"x"),
                ("Microsoft.WindowsAppRuntime.Bootstrap.dll", b"x"),
                ("probe_ExecutionStub.exe", b"x"),
                ("sq.version", b"x"),
            ],
        );
        std::fs::remove_file(install::current_dir(scratch.root()).join("gloof-settings.exe"))
            .unwrap();
        let (_, diagnosis) = diagnose(scratch.root()).unwrap();
        let shown = for_settings(VERSION.into(), diagnosis);
        assert!(
            shown
                .checked
                .contains(&"Microsoft.WindowsAppRuntime.Bootstrap.dll".to_owned())
        );
        assert!(
            !shown
                .checked
                .iter()
                .any(|name| name.contains("ExecutionStub"))
        );
        let findings: Vec<_> = shown
            .findings
            .iter()
            .map(|finding| (finding.file.as_str(), &finding.problem))
            .collect();
        assert_eq!(
            findings,
            [
                ("gloof-settings.exe", &RepairProblem::Missing),
                (
                    "Microsoft.WindowsAppRuntime.Bootstrap.dll",
                    &RepairProblem::Missing
                ),
            ]
        );
        assert!(shown.repairable());
    }

    #[test]
    fn the_repair_takes_the_exact_version_from_the_feed_and_checks_its_digest() {
        let scratch = Scratch::new("feed");
        let exe = install(&scratch);
        let feed = scratch.root().join("feed");
        std::fs::create_dir_all(&feed).unwrap();
        let full = feed.join(format!("gloof.velopack-probe-{VERSION}-b1-full.nupkg"));
        package(
            &full,
            &[("gloof-rescue.exe", &exe), ("gloof-core.exe", &exe)],
        );
        let sha = sha256_of(&full).unwrap();
        // A wrong digest in the feed: refused, nothing set aside, the transaction aborted.
        feed_with(&feed, &full, VERSION, &"0".repeat(64));
        std::fs::remove_file(install::current_dir(scratch.root()).join("gloof-jumplist.exe"))
            .unwrap();
        let refused = prepare(scratch.root(), Some(&Feed::Folder(feed.clone())), None).unwrap_err();
        assert!(matches!(refused, Refused::NoTrustedPackage(_)), "{refused}");
        assert!(
            refused.to_string().contains("SHA-256 mismatch"),
            "{refused}"
        );
        let aborted = Transaction::load(scratch.root()).unwrap().unwrap();
        assert_eq!(aborted.state, State::Aborted);
        assert!(aborted.is_repair());
        // Another version only: refused the same way.
        feed_with(&feed, &full, "0.1.0-b1.91", &sha);
        let refused = prepare(scratch.root(), Some(&Feed::Folder(feed.clone())), None).unwrap_err();
        assert!(
            refused.to_string().contains("lists no full package"),
            "{refused}"
        );
        // The right entry: the package is set aside as N and N-1, with what current\ must hold.
        feed_with(&feed, &full, VERSION, &sha.to_ascii_uppercase());
        let opened = prepare(scratch.root(), Some(&Feed::Folder(feed.clone())), None).unwrap();
        assert!(opened.is_repair());
        assert_eq!(opened.state, State::Prepared);
        assert_eq!(opened.source_version, VERSION);
        assert_eq!(opened.target_version, VERSION);
        assert_eq!(opened.target_sha256.as_deref(), Some(sha.as_str()));
        assert_eq!(opened.verify_target_package(), Ok(()));
        assert_eq!(sha256_of(&opened.previous_package()).unwrap(), sha);
        assert!(
            opened
                .expected_files
                .contains(&"gloof-rescue.exe".to_owned())
        );
        assert_eq!(
            opened.previous_package_name.as_deref(),
            full.file_name().and_then(|name| name.to_str())
        );
        // The guardian comes from the verified package, not from current\.
        let guardian = scratch.root().join("guardian").join(install::RESCUE_EXE);
        assert!(place_guardian(&opened, &guardian));
        assert_eq!(std::fs::read(&guardian).unwrap(), exe);
        // A second repair waits for this one.
        assert!(prepare(scratch.root(), Some(&Feed::Folder(feed)), None).is_err());
    }

    #[test]
    fn offline_only_a_local_package_with_a_recorded_digest_is_trusted() {
        let scratch = Scratch::new("offline");
        let exe = install(&scratch);
        std::fs::remove_file(install::current_dir(scratch.root()).join("gloof-gpui-host.exe"))
            .unwrap();
        let unreachable = Feed::Folder(scratch.root().join("no-such-feed"));
        // No package at all: only the setup can help.
        let refused = prepare(scratch.root(), Some(&unreachable), None).unwrap_err();
        assert!(matches!(refused, Refused::NoTrustedPackage(_)), "{refused}");
        assert!(refused.to_string().contains("setup"), "{refused}");
        // A package without a recorded digest (a setup installed it): refused too.
        let packages = scratch.root().join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        let local_package = packages.join(format!("gloof.velopack-probe-{VERSION}-full.nupkg"));
        package(&local_package, &[("gloof-rescue.exe", &exe)]);
        let refused = prepare(scratch.root(), None, None).unwrap_err();
        assert!(
            refused.to_string().contains("no SHA-256 recorded"),
            "{refused}"
        );
        // A digest recorded at the commit, but the package altered since: refused.
        History::record_package(scratch.root(), VERSION, &"1".repeat(64)).unwrap();
        let refused = prepare(scratch.root(), Some(&unreachable), None).unwrap_err();
        assert!(
            refused.to_string().contains("SHA-256 mismatch"),
            "{refused}"
        );
        // The digest the commit recorded: the local package is taken.
        let sha = sha256_of(&local_package).unwrap();
        History::record_package(scratch.root(), VERSION, &sha).unwrap();
        let opened = prepare(scratch.root(), Some(&unreachable), None).unwrap();
        assert_eq!(opened.target_sha256.as_deref(), Some(sha.as_str()));
        assert_eq!(opened.verify_target_package(), Ok(()));
        assert_eq!(
            opened.previous_package_name.as_deref(),
            local_package.file_name().and_then(|name| name.to_str())
        );
    }

    #[test]
    fn a_setup_installation_reaching_the_feed_once_is_then_repaired_offline() {
        let scratch = Scratch::new("setup-offline");
        let exe = install(&scratch);
        let root = scratch.root();
        // The package the setup leaves in packages\ (`<id>-<version>-full.nupkg`), byte for byte
        // the one the feed publishes under its own name.
        let packages = root.join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        let local_package = packages.join(format!("gloof.velopack-probe-{VERSION}-full.nupkg"));
        package(
            &local_package,
            &[("gloof-rescue.exe", &exe), ("gloof-core.exe", &exe)],
        );
        let sha = sha256_of(&local_package).unwrap();
        let feed = root.join("feed");
        std::fs::create_dir_all(&feed).unwrap();
        let published = feed.join(format!("gloof.velopack-probe-{VERSION}-b1-full.nupkg"));
        std::fs::copy(&local_package, &published).unwrap();
        let recorded = || {
            History::load(root)
                .package_sha256(VERSION)
                .map(str::to_owned)
        };

        // No feed: an error, nothing recorded.
        let absent = Feed::Folder(root.join("no-such-feed"));
        assert!(record_installed_digest(root, &absent).is_err());
        // A feed that lists another version only: nothing recorded.
        feed_with(&feed, &published, "0.1.0-b1.91", &sha);
        let folder = Feed::Folder(feed.clone());
        assert!(matches!(
            record_installed_digest(root, &folder).unwrap(),
            InstalledPackage::Unavailable(why) if why.contains("lists no full package")
        ));
        // The feed's entry for the installed version, but packages\ holds another version only.
        feed_with(&feed, &published, VERSION, &sha);
        let elsewhere = packages.join("gloof.velopack-probe-0.1.0-b1.89-full.nupkg");
        std::fs::rename(&local_package, &elsewhere).unwrap();
        assert!(matches!(
            record_installed_digest(root, &folder).unwrap(),
            InstalledPackage::Unavailable(why) if why.contains("packages")
        ));
        // Another build under the installed version's name: refused.
        package(&local_package, &[("gloof-rescue.exe", b"another build")]);
        assert!(matches!(
            record_installed_digest(root, &folder).unwrap(),
            InstalledPackage::Mismatch(_)
        ));
        assert_eq!(recorded(), None);
        // The authenticated package: recorded once, then known without reading anything.
        std::fs::remove_file(&local_package).unwrap();
        std::fs::rename(&elsewhere, &local_package).unwrap();
        assert_eq!(
            record_installed_digest(root, &folder).unwrap(),
            InstalledPackage::Recorded(sha.clone())
        );
        assert_eq!(recorded().as_deref(), Some(sha.as_str()));
        assert_eq!(
            record_installed_digest(root, &absent).unwrap(),
            InstalledPackage::Known,
            "a known digest needs no feed"
        );

        // Offline, a damaged current\: the local package is now trusted.
        std::fs::remove_file(install::current_dir(root).join("gloof-gpui-host.exe")).unwrap();
        // Altered since it was recorded: refused, the transaction aborted.
        let original = std::fs::read(&local_package).unwrap();
        let mut altered = original.clone();
        let middle = altered.len() / 2;
        altered[middle] ^= 0x01;
        std::fs::write(&local_package, &altered).unwrap();
        let refused = prepare(root, Some(&absent), None).unwrap_err();
        assert!(matches!(refused, Refused::NoTrustedPackage(_)), "{refused}");
        assert!(
            refused.to_string().contains("SHA-256 mismatch"),
            "{refused}"
        );
        assert_eq!(
            Transaction::load(root).unwrap().unwrap().state,
            State::Aborted
        );
        // As recorded: the repair opens from packages\.
        std::fs::write(&local_package, &original).unwrap();
        let opened = prepare(root, Some(&absent), None).unwrap();
        assert!(opened.is_repair());
        assert_eq!(opened.state, State::Prepared);
        assert_eq!(opened.target_sha256.as_deref(), Some(sha.as_str()));
        assert_eq!(opened.verify_target_package(), Ok(()));
        assert_eq!(
            opened.previous_package_name.as_deref(),
            local_package.file_name().and_then(|name| name.to_str())
        );
    }

    #[test]
    fn the_command_line_takes_an_optional_feed() {
        let parse =
            |args: &[&str]| parse_apply(&args.iter().map(OsString::from).collect::<Vec<_>>());
        assert_eq!(parse(&[]).unwrap(), (None, false));
        assert_eq!(parse(&["--no-launch"]).unwrap(), (None, true));
        assert_eq!(
            parse(&["C:\\feed", "--no-launch"]).unwrap(),
            (Some(Feed::Folder(PathBuf::from("C:\\feed"))), true)
        );
        assert!(parse(&["--other"]).is_err());
        assert!(parse(&["a", "b"]).is_err());
        assert!(parse(&["http://example.com/feed"]).is_err());
    }
}
