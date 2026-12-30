//! Temporary entry point; not the Settings updater or the durable B3-B5 transaction.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

use serde_json::json;
use sha2::{Digest, Sha256};
use velopack::{UpdateCheck, UpdateManager, UpdateOptions, VelopackAsset, sources::FileSource};

const FLAG: &str = "--velopack-b1-probe";
const PACKAGE_ID: &str = "gloof.velopack-probe";

pub fn run_if_requested() -> io::Result<bool> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_none_or(|arg| arg != FLAG) {
        return Ok(false);
    }
    if args.len() != 5 {
        return Err(io::Error::other(
            "usage: --velopack-b1-probe check|download|apply FEED EXPECTED_VERSION NEW_REPORT.json",
        ));
    }
    let action = args[1].to_str().unwrap_or_default();
    if !matches!(action, "check" | "download" | "apply") {
        return Err(io::Error::other("unknown probe action"));
    }
    // Create exclusively: a failed run cannot be confused with an earlier successful report.
    let mut report = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&args[4])?;
    let result = run(
        action,
        Path::new(&args[2]),
        args[3].to_str().unwrap_or_default(),
    );
    let value = match &result {
        Ok(value) => value.clone(),
        Err(error) => json!({"status": "error", "error": error.to_string()}),
    };
    serde_json::to_writer_pretty(&mut report, &value)?;
    report.write_all(b"\n")?;
    report.sync_all()?;
    result.map(|_| true)
}

fn run(action: &str, feed: &Path, expected: &str) -> io::Result<serde_json::Value> {
    let feed = fs::canonicalize(feed)?;
    let manager = UpdateManager::new(
        FileSource::new(&feed),
        Some(UpdateOptions {
            AllowVersionDowngrade: false,
            ExplicitChannel: None,
            MaximumDeltasBeforeFallback: -1,
        }),
        None,
    )
    .map_err(io::Error::other)?;
    if manager.get_app_id() != PACKAGE_ID || manager.get_is_portable() {
        return Err(io::Error::other(
            "B1 probe requires the installed disposable package",
        ));
    }
    let current = manager.get_current_version_as_string();
    let update = match manager.check_for_updates().map_err(io::Error::other)? {
        UpdateCheck::UpdateAvailable(update) => update,
        UpdateCheck::RemoteIsEmpty | UpdateCheck::NoUpdateAvailable => {
            return Err(io::Error::other("no update available in the feed"));
        }
    };
    let asset = &update.TargetFullRelease;
    validate_asset(asset, expected)?;
    let mut status = "available";
    if action != "check" {
        manager
            .download_updates(&update, None)
            .map_err(io::Error::other)?;
        // SDK 1.2.0 returns early when a cached package already exists. Verify it ourselves too,
        // so a stale/corrupt cache cannot turn this probe into a false positive.
        let executable = std::env::current_exe()?;
        let root = executable
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| io::Error::other("installed core has no installation root"))?;
        verify_package(&root.join("packages").join(&asset.FileName), asset)?;
        status = "downloaded";
    }
    if action == "apply" {
        // Do not call apply_updates_and_exit: process::exit would skip Rust destructors. Returning
        // from main releases this executable; the fast callback then quiesces any resident shell.
        // No restart until the VM harness has independently verified the completed swap.
        manager
            .wait_exit_then_apply_updates(&*update, true, false, Vec::<OsString>::new())
            .map_err(io::Error::other)?;
        status = "scheduled";
    }
    Ok(json!({
        "status": status, "source_version": current, "target_version": asset.Version,
        "package": asset.FileName, "sha256": asset.SHA256, "pid": std::process::id(),
        "auto_apply_on_startup": false, "restart": false,
    }))
}

fn validate_asset(asset: &VelopackAsset, expected: &str) -> io::Result<()> {
    let name = &asset.FileName;
    if asset.PackageId != PACKAGE_ID
        || asset.Version != expected
        || !asset.Type.eq_ignore_ascii_case("Full")
        || name.contains(['/', '\\', ':'])
        || !name.ends_with("-full.nupkg")
        || asset.SHA256.len() != 64
        || !asset.SHA256.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(io::Error::other(
            "unexpected package identity, version, path or SHA-256",
        ));
    }
    Ok(())
}

fn verify_package(path: &Path, asset: &VelopackAsset) -> io::Result<()> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() != asset.Size {
        return Err(io::Error::other("cached package size mismatch"));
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
        return Err(io::Error::other("cached package SHA-256 mismatch"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset() -> VelopackAsset {
        VelopackAsset {
            PackageId: PACKAGE_ID.into(),
            Version: "0.1.0-b1.27".into(),
            Type: "Full".into(),
            FileName: "gloof.velopack-probe-0.1.0-b1.27-full.nupkg".into(),
            SHA256: loof_update::lower_hex(&Sha256::digest(b"valid")),
            Size: 5,
            ..Default::default()
        }
    }

    #[test]
    fn refuses_foreign_identity_version_and_escaping_paths() {
        let original = asset();
        assert!(validate_asset(&original, &original.Version).is_ok());
        assert!(validate_asset(&original, "0.1.0-b1.28").is_err());
        let mut foreign = original.clone();
        foreign.PackageId = "gloof".into();
        assert!(validate_asset(&foreign, &original.Version).is_err());
        for name in [
            "../other-full.nupkg",
            "..\\other-full.nupkg",
            "C:other-full.nupkg",
        ] {
            let mut unsafe_asset = original.clone();
            unsafe_asset.FileName = name.into();
            assert!(validate_asset(&unsafe_asset, &original.Version).is_err());
        }
    }

    #[test]
    fn refuses_corrupt_cached_package_even_when_size_matches() {
        let path = std::env::temp_dir().join(format!("loof-b1-cache-test-{}", std::process::id()));
        fs::write(&path, b"valid").unwrap();
        assert!(verify_package(&path, &asset()).is_ok());
        fs::write(&path, b"wrong").unwrap();
        assert!(verify_package(&path, &asset()).is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn filesource_discovers_copies_and_rejects_bad_hash_without_running_updater() {
        let mut nonce = [0_u8; 8];
        getrandom::fill(&mut nonce).unwrap();
        let root =
            std::env::temp_dir().join(format!("loof-b1-sdk-test-{:x}", u64::from_le_bytes(nonce)));
        fs::create_dir(&root).unwrap();
        let feed = root.join("feed");
        let packages = root.join("packages");
        fs::create_dir(&feed).unwrap();
        fs::create_dir(&packages).unwrap();
        let manifest = root.join("sq.version");
        fs::write(&manifest, format!(
            "<package><metadata><id>{PACKAGE_ID}</id><version>0.1.0-b1.26</version><channel>b1</channel><mainExe>gloof-core.exe</mainExe></metadata></package>"
        )).unwrap();
        // A placeholder only: this test must never launch a real updater or installer callback.
        let updater = root.join("Update.exe");
        fs::write(&updater, b"not executable").unwrap();
        let manager = UpdateManager::new(
            FileSource::new(&feed),
            Some(UpdateOptions {
                MaximumDeltasBeforeFallback: -1,
                ..Default::default()
            }),
            Some(velopack::locator::VelopackLocatorConfig {
                RootAppDir: root.clone(),
                UpdateExePath: updater,
                PackagesDir: packages.clone(),
                ManifestPath: manifest,
                CurrentBinaryDir: root.clone(),
                IsPortable: false,
            }),
        )
        .unwrap();
        assert!(manager.check_for_updates().is_err()); // missing feed
        let asset = asset();
        fs::write(
            feed.join("releases.b1.json"),
            serde_json::to_vec(&json!({"Assets": [asset]})).unwrap(),
        )
        .unwrap();
        let UpdateCheck::UpdateAvailable(update) = manager.check_for_updates().unwrap() else {
            panic!("FileSource must discover the next full package");
        };
        assert_eq!(update.TargetFullRelease.Version, asset.Version);
        assert!(update.DeltasToTarget.is_empty());
        assert!(manager.download_updates(&update, None).is_err()); // missing package
        fs::write(feed.join(&asset.FileName), b"wrong").unwrap();
        assert!(manager.download_updates(&update, None).is_err()); // bad SHA-256
        assert!(!packages.join(&asset.FileName).exists());
        fs::write(feed.join(&asset.FileName), b"valid").unwrap();
        manager.download_updates(&update, None).unwrap();
        verify_package(&packages.join(&asset.FileName), &asset).unwrap();
        assert_eq!(manager.get_current_version_as_string(), "0.1.0-b1.26");
        // Capture the upstream cache short-circuit and our complementary refusal in one test.
        fs::write(packages.join(&asset.FileName), b"wrong").unwrap();
        manager.download_updates(&update, None).unwrap();
        assert!(verify_package(&packages.join(&asset.FileName), &asset).is_err());
        drop(manager);
        fs::remove_dir_all(root).unwrap();
    }
}
