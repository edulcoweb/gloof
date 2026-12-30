//! Where Velopack reads the feed and downloads the packages.
//!
//! Velopack's own `HttpSource` asks for `releases.<channel>.json?localVersion=…&id=…&stagingId=…`,
//! where `stagingId` is a random identifier created once per installation (`packages\.betaId`). It
//! only serves staged rollouts on a dynamic server, which gloof.app is not, and it would let the
//! site's access logs follow one installation from check to check. [`FeedSource`] therefore asks
//! for the bare `releases.<channel>.json`, with no query at all; the packages are downloaded by
//! Velopack's sources unchanged (their address carries no query either).
//!
//! A channel that has no manifest yet (`releases.stable.json` before the first stable release) is
//! an empty feed, not a failure: nothing is offered.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use velopack::bundle::Manifest;
use velopack::download::download_url_as_string;
use velopack::sources::{FileSource, HttpSource, UpdateSource};
use velopack::{HttpHeader, HttpOptions, NetworkError, VelopackAsset, VelopackAssetFeed};

/// What this module reads itself in a manifest entry, next to Velopack's own fields.
#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SignedEntry {
    version: String,
    /// The signer of the package's executables, written when the release is published.
    #[serde(default)]
    publisher: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SignedFeed {
    assets: Vec<SignedEntry>,
}

/// How long reading a manifest may take; a package download has no limit.
const FEED_TIMEOUT_MS: u64 = 60_000;

pub(super) struct FeedSource(Kind);

enum Kind {
    Folder { folder: PathBuf, files: FileSource },
    Http { base: String, files: HttpSource },
}

impl FeedSource {
    pub(super) fn folder(folder: &Path) -> Self {
        Self(Kind::Folder {
            folder: folder.to_path_buf(),
            files: FileSource::new(folder),
        })
    }

    pub(super) fn http(base: &str) -> Self {
        Self(Kind::Http {
            base: base.to_owned(),
            files: HttpSource::new(base),
        })
    }

    /// The publisher the manifest of `channel` gives for `version`; `None` when it names none.
    pub(super) fn publisher_of(
        &self,
        channel: &str,
        version: &str,
    ) -> Result<Option<String>, velopack::Error> {
        let json = match &self.0 {
            Kind::Folder { folder, .. } => {
                std::fs::read_to_string(folder.join(manifest_name(channel)))?
            }
            Kind::Http { base, .. } => {
                download_url_as_string(&manifest_url(base, channel), Some(&feed_options()))?
            }
        };
        let feed: SignedFeed = serde_json::from_str(&json)?;
        Ok(feed
            .assets
            .into_iter()
            .find(|entry| entry.version == version)
            .and_then(|entry| entry.publisher)
            .filter(|publisher| !publisher.is_empty()))
    }
}

fn manifest_name(channel: &str) -> String {
    format!("releases.{channel}.json")
}

/// The manifest's address: `base` with exactly one `/` before the name, and no query.
fn manifest_url(base: &str, channel: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), manifest_name(channel))
}

fn empty() -> VelopackAssetFeed {
    VelopackAssetFeed { Assets: Vec::new() }
}

/// The server answered 404: the channel has no manifest yet.
fn is_not_found(error: &velopack::Error) -> bool {
    matches!(
        error,
        velopack::Error::Network(network)
            if matches!(**network, NetworkError::Http(ureq::Error::StatusCode(404)))
    )
}

/// The manifest is read fresh, never from a cache on the way, and gives up after a minute.
fn feed_options() -> HttpOptions {
    HttpOptions {
        Headers: vec![HttpHeader {
            Name: "Cache-Control".into(),
            Value: "no-cache".into(),
        }],
        TimeoutMilliseconds: FEED_TIMEOUT_MS,
    }
}

impl UpdateSource for FeedSource {
    fn get_release_feed(
        &self,
        channel: &str,
        app: &Manifest,
        staged_user_id: &str,
    ) -> Result<VelopackAssetFeed, velopack::Error> {
        match &self.0 {
            Kind::Folder { folder, files } => {
                if !folder.join(manifest_name(channel)).is_file() {
                    return Ok(empty());
                }
                // A folder sends nothing anywhere: Velopack's own source reads it.
                files.get_release_feed(channel, app, staged_user_id)
            }
            Kind::Http { base, .. } => {
                match download_url_as_string(&manifest_url(base, channel), Some(&feed_options())) {
                    Ok(json) => Ok(serde_json::from_str(&json)?),
                    Err(error) if is_not_found(&error) => Ok(empty()),
                    Err(error) => Err(error),
                }
            }
        }
    }

    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress_sender: Option<Sender<i16>>,
    ) -> Result<(), velopack::Error> {
        match &self.0 {
            Kind::Folder { files, .. } => {
                files.download_release_entry(asset, local_file, progress_sender)
            }
            Kind::Http { files, .. } => {
                files.download_release_entry(asset, local_file, progress_sender)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_is_asked_for_without_any_query() {
        for base in [
            "https://gloof.app/updates",
            "https://gloof.app/updates/",
            "https://gloof.app/updates//",
        ] {
            assert_eq!(
                manifest_url(base, "stable"),
                "https://gloof.app/updates/releases.stable.json"
            );
        }
        assert_eq!(
            manifest_url("http://localhost:18417/good/", "b1"),
            "http://localhost:18417/good/releases.b1.json"
        );
    }

    #[test]
    fn only_a_404_is_an_empty_channel() {
        let http = |error| velopack::Error::Network(Box::new(NetworkError::Http(error)));
        assert!(is_not_found(&http(ureq::Error::StatusCode(404))));
        assert!(!is_not_found(&http(ureq::Error::StatusCode(500))));
        assert!(!is_not_found(&http(ureq::Error::StatusCode(403))));
        assert!(!is_not_found(&velopack::Error::Other("404".into())));
        let options = feed_options();
        assert_eq!(options.TimeoutMilliseconds, FEED_TIMEOUT_MS);
        assert_eq!(options.Headers[0].Name, "Cache-Control");
    }

    #[test]
    fn a_folder_without_the_channel_manifest_is_an_empty_feed() {
        let folder = std::env::temp_dir().join(format!(
            "loof-core-feed-source-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("releases.beta.json"),
            r#"{"Assets":[{"PackageId":"gloof","Version":"0.5.0","Type":"Full","FileName":"gloof-0.5.0-beta-full.nupkg","SHA1":"","SHA256":"ab","Size":3,"NotesMarkdown":"","NotesHtml":""}]}"#,
        )
        .unwrap();
        let source = FeedSource::folder(&folder);
        let app = Manifest::default();
        let beta = source.get_release_feed("beta", &app, "").unwrap();
        assert_eq!(beta.Assets.len(), 1);
        assert_eq!(beta.Assets[0].Version, "0.5.0");
        assert!(
            source
                .get_release_feed("stable", &app, "")
                .unwrap()
                .Assets
                .is_empty()
        );
        // A damaged manifest is still a failure.
        std::fs::write(folder.join("releases.alpha.json"), "{ not json").unwrap();
        assert!(source.get_release_feed("alpha", &app, "").is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
