use std::cell::Cell;
use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::*;
use crate::config::{ModuleDecl, PinnedApp};
use crate::effects::{AssignmentScope, configured_surfaces};

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

fn temp_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "loof-setups-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];

fn jpeg_with_exif() -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x10];
    bytes.extend_from_slice(b"Exif\0\0");
    bytes.extend_from_slice(&[0; 32]);
    bytes
}

fn screen(primary: bool, targets: &[&str], x: i32, width: i32, height: i32) -> MachineScreen {
    MachineScreen {
        primary,
        targets: targets.iter().map(|target| (*target).to_owned()).collect(),
        x,
        y: 0,
        width,
        height,
    }
}

/// A primary screen and two more, the second one to the left of the first.
fn three_screens() -> MachineScreens {
    MachineScreens::new(vec![
        screen(
            true,
            &["edid:PRI:0001:AAAA1111", "\\\\.\\DISPLAY1"],
            0,
            1920,
            1080,
        ),
        screen(
            false,
            &["edid:ACM:3E40:SER12345", "\\\\.\\DISPLAY2"],
            1920,
            2560,
            1440,
        ),
        screen(
            false,
            &["edid:LEN:68C7:LEFTSCREEN", "\\\\.\\DISPLAY3"],
            -1080,
            1080,
            1920,
        ),
    ])
}

/// A machine: libraries in a private folder, a configuration, screens, a wallpaper.
struct Fixture {
    root: PathBuf,
    themes: ThemeLibrary,
    effects: EffectRuntime,
    library: SetupLibrary,
    config: Config,
    registry: Value,
    screens: MachineScreens,
    wallpaper: Option<Vec<u8>>,
    wallpaper_reads: Cell<usize>,
    app_version: String,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = temp_root(label);
        let config = Config::default();
        let themes = ThemeLibrary::open_or_seed(root.join("themes"), BTreeMap::new()).unwrap();
        let effects = EffectRuntime::open_or_create(
            root.join("effects"),
            configured_surfaces(&config.surfaces),
        )
        .unwrap();
        Self {
            library: SetupLibrary::new(root.join("setups")),
            root,
            themes,
            effects,
            config,
            registry: loof_registry::Registry.to_json(),
            screens: MachineScreens::new(vec![screen(true, &["primary-screen"], 0, 1920, 1080)]),
            wallpaper: None,
            wallpaper_reads: Cell::new(0),
            app_version: "0.9.0".to_owned(),
        }
    }

    fn run<R>(&self, run: impl FnOnce(&Env) -> R) -> R {
        let reader = |limit: usize| -> Result<WallpaperFile, WallpaperError> {
            self.wallpaper_reads.set(self.wallpaper_reads.get() + 1);
            let bytes = self.wallpaper.clone().ok_or(WallpaperError::None)?;
            if bytes.len() > limit {
                return Err(WallpaperError::TooLarge { limit });
            }
            let kind = ImageKind::sniff(&bytes).ok_or(WallpaperError::Unsupported)?;
            Ok(WallpaperFile { kind, bytes })
        };
        let user = std::env::var("USERNAME").ok();
        run(&Env {
            library: &self.library,
            config: &self.config,
            registry: &self.registry,
            themes: Some(&self.themes),
            effects: Some(&self.effects),
            screens: &self.screens,
            app_version: &self.app_version,
            wallpaper: &reader,
            user_name: user.as_deref(),
        })
    }

    fn inspect(&self, archive: &str) -> Outcome<InspectResult> {
        self.run(|env| {
            inspect(
                env,
                InspectParams::Archive {
                    filename: "x.gloof-setup".to_owned(),
                    archive_base64: archive.to_owned(),
                },
            )
        })
    }

    fn inspect_library(&self, id: &str) -> Outcome<InspectResult> {
        self.run(|env| inspect(env, InspectParams::Library { id: id.to_owned() }))
    }

    fn export(&self, params: ExportParams) -> Outcome<ExportResult> {
        self.run(|env| export(env, params))
    }

    fn import(&mut self, archive: &str, conflict: Conflict) -> Outcome<ImportResult> {
        let plan = self.run(|env| {
            plan_import(
                env,
                ImportParams {
                    filename: "x.gloof-setup".to_owned(),
                    archive_base64: archive.to_owned(),
                    conflict,
                },
            )
        })?;
        apply_import(
            &self.library,
            Some(&mut self.themes),
            Some(&self.effects),
            plan,
        )
    }

    /// A user Theme (`name`) copied from a shipped one, written to the library.
    fn user_theme(&mut self, source: &str, name: &str) -> String {
        let values = self.themes.resolved_profile_values(source).unwrap();
        let prepared = self
            .themes
            .prepare_duplicate(source, values, name, None)
            .unwrap();
        let id = prepared.id().to_owned();
        self.themes.write_profile(&prepared).unwrap();
        self.themes.publish_profile(prepared);
        id
    }

    fn compose(&mut self, base: &str, layers: &[&str]) {
        let layers: Vec<String> = layers.iter().map(|id| (*id).to_owned()).collect();
        let targets = self.themes.layer_targets().clone();
        if let Some(prepared) = self
            .themes
            .prepare_composition(base, &layers, &targets, &Default::default())
            .unwrap()
        {
            self.themes.write_activation(&prepared).unwrap();
            self.themes.publish_activation(prepared);
        }
    }

    fn assign(&self, effects: &[&str]) {
        let assignments = effects
            .iter()
            .map(|effect| EffectAssignment {
                effect: (*effect).to_owned(),
                enabled: true,
                scope: AssignmentScope::AllDocks,
                parameters: BTreeMap::new(),
                overrides: BTreeMap::new(),
                presentations: BTreeSet::new(),
            })
            .collect();
        self.effects.replace_assignments(assignments).unwrap();
    }

    fn files_under(&self, directory: &str) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.root.join(directory))
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn params(name: &str) -> ExportParams {
    ExportParams {
        id: None,
        name: name.to_owned(),
        author: Some("Mira".to_owned()),
        description: None,
        remix_of: None,
        wallpaper: None,
        include_desktop: true,
        keep: false,
    }
}

fn base64_of(bytes: &[u8]) -> String {
    BASE64_STANDARD.encode(bytes)
}

fn archive_text(manifest: &str, files: &[(&str, &[u8])]) -> String {
    let files: Vec<(String, Vec<u8>)> = files
        .iter()
        .map(|(name, body)| ((*name).to_owned(), body.to_vec()))
        .collect();
    base64_of(&write_archive(manifest, &files).unwrap())
}

fn archive_of(manifest: &Value, files: &[(&str, &[u8])]) -> String {
    let manifest = SetupManifest::from_value(manifest).unwrap();
    archive_text(&manifest_text(&manifest).unwrap(), files)
}

fn tiny() -> Value {
    json!({ "format": 1, "id": "tiny", "name": "Tiny", "version": "1.0.0" })
}

/// Every text an archive holds, by name: the manifest, the Themes, and the manifest of each
/// embedded Effect.
fn text_entries(archive_base64: &str) -> Vec<(String, String)> {
    let bytes = BASE64_STANDARD.decode(archive_base64).unwrap();
    let (manifest, files) = read_archive(&bytes).unwrap();
    let mut texts = vec![("setup.toml".to_owned(), manifest)];
    for (name, body) in files {
        if name.ends_with(EFFECT_SUFFIX) {
            let mut zip = ZipArchive::new(Cursor::new(body)).unwrap();
            let mut entry = zip.by_name("effect.toml").unwrap();
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            texts.push((name, text));
        } else if name.ends_with(THEME_SUFFIX) {
            texts.push((name, String::from_utf8(body).unwrap()));
        }
    }
    texts
}

fn find_dropped(dropped: &[Dropped], kind: DroppedKind) -> Option<&Dropped> {
    dropped.iter().find(|entry| entry.kind == kind)
}

/// The type of a Module as a zone writes it: a name, or a table with a `type`.
fn module_kind(module: &Value) -> &str {
    module
        .as_str()
        .or_else(|| module.get("type").and_then(Value::as_str))
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// The archive
// ---------------------------------------------------------------------------------------------

fn zip_with(build: impl FnOnce(&mut ZipWriter<Cursor<Vec<u8>>>, SimpleFileOptions)) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    build(&mut zip, SimpleFileOptions::default());
    zip.finish().unwrap().into_inner()
}

fn plain_file(
    zip: &mut ZipWriter<Cursor<Vec<u8>>>,
    options: SimpleFileOptions,
    name: &str,
    body: &[u8],
) {
    zip.start_file(name, options).unwrap();
    zip.write_all(body).unwrap();
}

const MINIMAL: &str = "format = 1\nid = \"tiny\"\nname = \"Tiny\"\nversion = \"1.0.0\"\n";

#[test]
fn a_plain_archive_reads_back() {
    let bytes = write_archive(MINIMAL, &[("preview.png".to_owned(), PNG.to_vec())]).unwrap();
    let (manifest, files) = read_archive(&bytes).unwrap();
    assert_eq!(manifest, MINIMAL);
    assert_eq!(files.keys().collect::<Vec<_>>(), ["preview.png"]);
    // Same input, same bytes.
    assert_eq!(
        bytes,
        write_archive(MINIMAL, &[("preview.png".to_owned(), PNG.to_vec())]).unwrap()
    );
}

#[test]
fn an_archive_with_a_trick_is_refused() {
    let big_manifest = "x".repeat(ipc::MAX_MANIFEST_BYTES + 1);
    let big_wallpaper = {
        let mut bytes = PNG.to_vec();
        bytes.resize(ipc::MAX_WALLPAPER_BYTES + 1, 0);
        bytes
    };
    let mut cases: Vec<(&str, Vec<u8>)> = Vec::new();
    for name in [
        "../setup.toml",
        "sub/setup.toml",
        "/setup.toml",
        "..\\setup.toml",
        "C:/setup.toml",
    ] {
        cases.push((
            "an unsafe or nested path",
            zip_with(|zip, options| {
                plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
                plain_file(zip, options, name, b"x");
            }),
        ));
    }
    cases.push((
        "a folder",
        zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
            zip.add_directory("themes/", options).unwrap();
        }),
    ));
    cases.push((
        "a link",
        zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
            zip.add_symlink("preview.png", "C:/Windows/win.ini", options)
                .unwrap();
        }),
    ));
    cases.push(("a file twice", {
        // Two entries with the name of the manifest: the second is written under another name of
        // the same length, then renamed in the bytes.
        let mut bytes = zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
            plain_file(zip, options, "setup.tomX", MINIMAL.as_bytes());
        });
        let from = b"setup.tomX";
        let at: Vec<usize> = bytes
            .windows(from.len())
            .enumerate()
            .filter(|(_, window)| window == from)
            .map(|(at, _)| at)
            .collect();
        assert_eq!(at.len(), 2, "a local header and a central one");
        for at in at {
            bytes[at + from.len() - 1] = b'l';
        }
        bytes
    }));
    cases.push(("an encrypted file", {
        // The flag of encryption set in both headers: the reader looks at it first.
        let mut bytes = zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
        });
        for (signature, flags) in [(b"PK\x03\x04", 6), (b"PK\x01\x02", 8)] {
            let at = bytes
                .windows(4)
                .position(|window| window == signature)
                .unwrap();
            bytes[at + flags] |= 1;
        }
        bytes
    }));
    cases.push((
        "a manifest that is too large",
        zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, big_manifest.as_bytes());
        }),
    ));
    cases.push((
        "a wallpaper that is too large",
        zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
            plain_file(zip, options, "wallpaper.png", &big_wallpaper);
        }),
    ));
    for name in [
        "evil.exe",
        "Setup.toml",
        "readme.txt",
        "bad_id.gloof-theme",
        "A.gloof-effect",
        "wallpaper.gif",
    ] {
        cases.push((
            "a file that is not on the list",
            zip_with(|zip, options| {
                plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
                plain_file(zip, options, name, b"x");
            }),
        ));
    }
    cases.push((
        "an image that is not the one its name says",
        zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
            plain_file(zip, options, "wallpaper.jpg", PNG);
        }),
    ));
    cases.push((
        "a preview that is not a PNG",
        zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
            plain_file(zip, options, "preview.png", b"<svg/>");
        }),
    ));
    cases.push((
        "no manifest",
        zip_with(|zip, options| plain_file(zip, options, "preview.png", PNG)),
    ));
    cases.push(("an empty archive", zip_with(|_, _| {})));
    cases.push(("not an archive", b"PK-not-a-zip".to_vec()));
    cases.push((
        "too many files",
        zip_with(|zip, options| {
            plain_file(zip, options, ipc::MANIFEST_FILE, MINIMAL.as_bytes());
            for index in 0..=MAX_ENTRIES {
                plain_file(zip, options, &format!("t{index}.gloof-theme"), b"x");
            }
        }),
    ));
    for (what, bytes) in cases {
        let outcome = read_archive(&bytes);
        assert!(
            matches!(outcome, Err(Failure::Setup(_))),
            "{what} must be refused: {outcome:?}"
        );
    }
}

#[test]
fn an_archive_that_lies_about_its_size_is_cut_short() {
    // The declared size is a lie the reader does not trust: it stops at the limit.
    let mut bytes = zip_with(|zip, options| {
        plain_file(
            zip,
            options,
            ipc::MANIFEST_FILE,
            &vec![b'#'; ipc::MAX_MANIFEST_BYTES + 100],
        );
    });
    for (signature, field) in [(b"PK\x03\x04", 22), (b"PK\x01\x02", 24)] {
        let at = bytes
            .windows(4)
            .position(|window| window == signature)
            .unwrap();
        bytes[at + field..at + field + 4].copy_from_slice(&10u32.to_le_bytes());
    }
    assert!(read_archive(&bytes).is_err());
}

#[test]
fn what_arrives_from_settings_is_checked_before_it_is_read() {
    for filename in [
        "..\\x.gloof-setup",
        "a/b.gloof-setup",
        "x.zip",
        "x.gloof-effect",
        "",
        "C:\\x.gloof-setup",
    ] {
        let outcome = decode_archive(filename, "AAAA");
        assert!(matches!(outcome, Err(Failure::Params(_))), "{filename}");
    }
    assert!(matches!(
        decode_archive("x.GLOOF-SETUP", "not base64!"),
        Err(Failure::Params(_))
    ));
    let long = "A".repeat(ipc::MAX_ARCHIVE_BASE64_LEN + 4);
    assert!(matches!(
        decode_archive("x.gloof-setup", &long),
        Err(Failure::Setup(_))
    ));
    assert_eq!(decode_archive("x.gloof-setup", "AAAA").unwrap(), [0, 0, 0]);
}

// ---------------------------------------------------------------------------------------------
// Formats
// ---------------------------------------------------------------------------------------------

#[test]
fn an_unknown_or_newer_format_is_refused_and_nothing_is_written() {
    let mut fixture = Fixture::new("format");
    let before = (
        fixture.files_under("setups"),
        fixture.files_under("themes"),
        fixture.files_under("effects"),
    );
    let texts = [
        // A newer gloof: its shape is not looked at.
        "format = 2\nid = \"tiny\"\nname = \"Tiny\"\nversion = \"1.0.0\"\nfuture = { a = 1 }\n",
        "format = 0\nid = \"tiny\"\nname = \"Tiny\"\nversion = \"1.0.0\"\n",
        // The right format and a field this build does not know.
        "format = 1\nid = \"tiny\"\nname = \"Tiny\"\nversion = \"1.0.0\"\nmystery = true\n",
        // No format at all, a format that is no number, a manifest that is not TOML.
        "id = \"tiny\"\nname = \"Tiny\"\nversion = \"1.0.0\"\n",
        "format = \"1\"\nid = \"tiny\"\nname = \"Tiny\"\nversion = \"1.0.0\"\n",
        "format = [",
        // An embedded Theme does not make a refused Setup half-installed.
        "format = 9\nid = \"tiny\"\nname = \"Tiny\"\nversion = \"1\"\n[theme]\nbase = { id = \"x\", embedded = true }\n",
    ];
    for text in texts {
        let archive = archive_text(text, &[("x.gloof-theme", b"id = 'x'")]);
        let inspected = fixture.inspect(&archive);
        assert!(
            matches!(inspected, Err(Failure::Setup(_))),
            "{text}: {inspected:?}"
        );
        let imported = fixture.import(&archive, Conflict::Ask);
        assert!(matches!(imported, Err(Failure::Setup(_))), "{text}");
    }
    let newer = fixture.inspect(&archive_text(
        "format = 4\nid = \"tiny\"\nname = \"Tiny\"\nversion = \"1\"\n",
        &[],
    ));
    let Err(Failure::Setup(message)) = newer else {
        panic!("a newer format is refused");
    };
    assert!(message.contains("update gloof"), "{message}");
    let after = (
        fixture.files_under("setups"),
        fixture.files_under("themes"),
        fixture.files_under("effects"),
    );
    assert_eq!(before, after, "nothing was written");
    assert!(!fixture.root.join("setups").exists());
}

#[test]
fn files_the_manifest_does_not_name_are_not_accepted_and_those_it_names_must_be_there() {
    let fixture = Fixture::new("files");
    let with_theme = json!({
        "format": 1, "id": "tiny", "name": "Tiny", "version": "1.0.0",
        "theme": { "layers": [{ "id": "glass-x", "embedded": true }] }
    });
    // Named and absent.
    assert!(fixture.inspect(&archive_of(&with_theme, &[])).is_err());
    // Present and not named.
    assert!(
        fixture
            .inspect(&archive_of(&tiny(), &[("glass-x.gloof-theme", b"x")]))
            .is_err()
    );
    assert!(
        fixture
            .inspect(&archive_of(&tiny(), &[("wallpaper.png", PNG)]))
            .is_err()
    );
    // A preview needs no word in the manifest.
    let inspected = fixture
        .inspect(&archive_of(&tiny(), &[("preview.png", PNG)]))
        .unwrap();
    assert!(inspected.analysis.has_preview);
    assert_eq!(inspected.status, "valid");
    assert!(inspected.analysis.packages.is_empty());
    assert!(inspected.analysis.dropped.is_empty());
}

#[test]
fn a_newer_schema_or_a_newer_gloof_is_told_and_cannot_be_imported() {
    let mut fixture = Fixture::new("compat");
    let desktop = json!({ "surfaces": [{ "type": "bar", "name": "top" }] });
    let newer_schema = archive_of(
        &json!({ "format": 1, "id": "future", "name": "Future", "version": "1",
                 "requires": { "config": CURRENT_CONFIG_VERSION + 1 }, "desktop": desktop }),
        &[],
    );
    let inspected = fixture.inspect(&newer_schema).unwrap();
    let compatibility = &inspected.analysis.compatibility;
    assert!(!compatibility.importable() && compatibility.gloof_ok);
    assert!(
        inspected
            .analysis
            .warnings
            .iter()
            .any(|w| w.contains("newer gloof"))
    );
    // Left as it is: no guess about a schema this build does not know.
    assert_eq!(
        inspected.analysis.manifest.requires.config,
        Some(CURRENT_CONFIG_VERSION + 1)
    );
    assert!(matches!(
        fixture.import(&newer_schema, Conflict::Ask),
        Err(Failure::Setup(_))
    ));

    let newer_gloof = archive_of(
        &json!({ "format": 1, "id": "future", "name": "Future", "version": "1",
                 "requires": { "gloof": "99.0.0" } }),
        &[],
    );
    assert!(
        !fixture
            .inspect(&newer_gloof)
            .unwrap()
            .analysis
            .compatibility
            .gloof_ok
    );
    assert!(matches!(
        fixture.import(&newer_gloof, Conflict::Ask),
        Err(Failure::Setup(_))
    ));
    assert!(!fixture.root.join("setups").exists(), "nothing was written");
}

// ---------------------------------------------------------------------------------------------
// The layout
// ---------------------------------------------------------------------------------------------

#[test]
fn a_layout_from_an_older_schema_goes_through_the_migrator() {
    let fixture = Fixture::new("migrate");
    // Schema 8: `height`, `left` and `right`.
    let archive = archive_of(
        &json!({
            "format": 1, "id": "old", "name": "Old", "version": "1.0.0",
            "requires": { "config": 8 },
            "desktop": {
                "surfaces": [
                    { "type": "bar", "name": "top", "screen": "main", "height": 40,
                      "left": ["brand"], "right": ["cpu", "datetime"] },
                    { "type": "dock", "name": "main" }
                ],
                "defaults": { "bar": { "height": 36 } }
            },
            "screens": [{ "id": "main", "role": "primary" }]
        }),
        &[],
    );
    let analysis = fixture.inspect(&archive).unwrap().analysis;
    assert!(analysis.compatibility.migrates());
    assert_eq!(analysis.compatibility.config_version, Some(8));
    assert_eq!(
        analysis.manifest.requires.config,
        Some(CURRENT_CONFIG_VERSION)
    );
    let desktop = analysis.manifest.desktop.clone().unwrap();
    let top = &desktop.surfaces[0];
    assert_eq!(top["thickness"], json!(40.0));
    assert_eq!(top["start"], json!(["brand"]));
    assert_eq!(top["end"], json!(["cpu", "datetime"]));
    for old in ["height", "left", "right"] {
        assert!(!top.contains_key(old), "{old} is migrated");
    }
    assert_eq!(top["screen"], json!("main"), "the screen travels through");
    assert_eq!(desktop.defaults["bar"]["thickness"], json!(36.0));
    assert_eq!(desktop.surfaces[1]["type"], json!("dock"));
    // A migrated layout is valid for this build.
    analysis.manifest.validate().unwrap();
}

#[test]
fn a_value_the_configuration_rejects_is_set_aside_alone() {
    let fixture = Fixture::new("aside");
    let archive = archive_of(
        &json!({
            "format": 1, "id": "partial", "name": "Partial", "version": "1.0.0",
            "requires": { "config": CURRENT_CONFIG_VERSION },
            "desktop": { "surfaces": [
                { "type": "bar", "name": "top", "thickness": "very thick", "edge": "top" },
                { "type": "bar", "name": "bottom", "thickness": 32 }
            ] },
        }),
        &[],
    );
    let analysis = fixture.inspect(&archive).unwrap().analysis;
    let invalid = find_dropped(&analysis.dropped, DroppedKind::InvalidValues).unwrap();
    assert_eq!(invalid.count, 1);
    let surfaces = analysis.manifest.desktop.unwrap().surfaces;
    assert_eq!(surfaces.len(), 2, "the rest of the layout applies");
    assert!(!surfaces[0].contains_key("thickness"));
    assert_eq!(surfaces[1]["thickness"], json!(32.0));
    // Two Surfaces of one name are not a layout.
    let twice = archive_of(
        &json!({
            "format": 1, "id": "twice", "name": "Twice", "version": "1",
            "requires": { "config": CURRENT_CONFIG_VERSION },
            "desktop": { "surfaces": [{ "type": "bar", "name": "Top" }, { "type": "bar", "name": "top" }] },
        }),
        &[],
    );
    assert!(fixture.inspect(&twice).is_err());
}

#[test]
fn modules_that_are_not_built_in_and_pinned_items_do_not_come_in() {
    let fixture = Fixture::new("modules");
    let archive = archive_of(
        &json!({
            "format": 1, "id": "borrowed", "name": "Borrowed", "version": "1.0.0",
            "requires": { "config": CURRENT_CONFIG_VERSION },
            "desktop": {
                "surfaces": [{
                    "type": "bar", "name": "top",
                    "start": ["brand", "stocks", { "type": "notes", "color": "red" }],
                    "end": [{ "type": "systray", "pinned": ["a", "b", "c"] }, "cpu"]
                }, {
                    "type": "dock", "name": "main", "pinned": ["x"]
                }],
                "defaults": { "modules": { "stocks": { "units": "c" }, "cpu": { "pinned": ["z"] } } }
            },
            "screens": [{ "id": "main", "role": "primary" }]
        }),
        &[],
    );
    let analysis = fixture.inspect(&archive).unwrap().analysis;
    let third_party = find_dropped(&analysis.dropped, DroppedKind::ThirdPartyModules).unwrap();
    assert_eq!(
        third_party.count, 3,
        "stocks and notes in the zone, stocks in the defaults"
    );
    assert_eq!(third_party.names, ["stocks", "notes"]);
    let pinned = find_dropped(&analysis.dropped, DroppedKind::PinnedItems).unwrap();
    assert_eq!(pinned.count, 3 + 1 + 1);
    let desktop = analysis.manifest.desktop.unwrap();
    let start = desktop.surfaces[0]["start"].as_array().unwrap();
    assert_eq!(start.iter().map(module_kind).collect::<Vec<_>>(), ["brand"]);
    let end = desktop.surfaces[0]["end"].as_array().unwrap();
    assert_eq!(
        end.iter().map(module_kind).collect::<Vec<_>>(),
        ["systray", "cpu"]
    );
    assert!(!serde_json::to_string(&desktop).unwrap().contains("pinned"));
    assert!(
        desktop
            .defaults
            .get("modules")
            .is_none_or(|modules| modules.get("stocks").is_none())
    );
}

#[test]
fn a_manifest_that_names_a_path_or_a_screen_of_a_machine_is_refused() {
    let fixture = Fixture::new("paths");
    for leak in [
        "C:\\Users\\mira\\icon.png",
        "\\\\server\\share",
        "%APPDATA%\\x",
        "edid:ACM:1:2",
    ] {
        let manifest = json!({
            "format": 1, "id": "leaky", "name": "Leaky", "version": "1",
            "requires": { "config": CURRENT_CONFIG_VERSION },
            "desktop": { "surfaces": [{ "type": "bar", "name": "top", "start": [{ "type": "cpu", "icon": leak }] }] },
        });
        // The manifest itself cannot say it: the strict reader stops it before the core does.
        assert!(SetupManifest::from_value(&manifest).is_err(), "{leak}");
        let text = format!(
            "format = 1\nid = \"leaky\"\nname = \"Leaky\"\nversion = \"1\"\n[requires]\nconfig = {CURRENT_CONFIG_VERSION}\n[[desktop.surfaces]]\ntype = \"bar\"\nname = \"top\"\nnote = {leak:?}\n"
        );
        assert!(
            fixture.inspect(&archive_text(&text, &[])).is_err(),
            "{leak}"
        );
    }
}

#[test]
fn screens_are_matched_by_role_on_this_machine() {
    let mut fixture = Fixture::new("screens");
    fixture.screens = three_screens();
    let archive = archive_of(
        &json!({
            "format": 1, "id": "multi", "name": "Multi", "version": "1.0.0",
            "requires": { "config": CURRENT_CONFIG_VERSION },
            "desktop": { "surfaces": [
                { "type": "bar", "name": "top", "screen": "main" },
                { "type": "dock", "name": "dock-b", "screen": "side" },
                { "type": "dock", "name": "dock-c", "screen": "third" },
                { "type": "dock", "name": "dock-d", "screen": "fourth" },
                { "type": "bar", "name": "loose" }
            ] },
            "screens": [
                { "id": "main", "role": "primary" },
                { "id": "side", "role": "ordinal", "index": 1 },
                { "id": "third", "role": "ordinal", "index": 2 },
                { "id": "fourth", "role": "ordinal", "index": 3 }
            ]
        }),
        &[],
    );
    let analysis = fixture.inspect(&archive).unwrap().analysis;
    let matches: Vec<_> = analysis
        .screens
        .iter()
        .map(|found| {
            (
                found.screen.as_str(),
                found.monitor.as_deref(),
                found.surfaces.clone(),
            )
        })
        .collect();
    assert_eq!(
        matches,
        [
            (
                "main",
                Some("primary"),
                vec!["top".to_owned(), "loose".to_owned()]
            ),
            // The screen to the left comes first among the others.
            (
                "side",
                Some("edid:LEN:68C7:LEFTSCREEN"),
                vec!["dock-b".to_owned()]
            ),
            (
                "third",
                Some("edid:ACM:3E40:SER12345"),
                vec!["dock-c".to_owned()]
            ),
            ("fourth", None, vec!["dock-d".to_owned()]),
        ]
    );
    assert!(
        analysis
            .warnings
            .iter()
            .any(|w| w.contains("`fourth`") && w.contains("primary screen"))
    );
    // The analysis offers a counterpart; it never names a screen in the manifest.
    let text = serde_json::to_string(&analysis.manifest).unwrap();
    assert!(!text.contains("edid:"), "{text}");
}

// ---------------------------------------------------------------------------------------------
// Packages
// ---------------------------------------------------------------------------------------------

#[test]
fn packages_are_found_where_they_are_and_a_missing_one_is_a_fallback() {
    let fixture = Fixture::new("packages");
    let archive = archive_of(
        &json!({
            "format": 1, "id": "refs", "name": "Refs", "version": "1.0.0",
            "theme": {
                "base": { "id": "nord", "version": "0.5.0" },
                "layers": [{ "id": "frosted-dock" }, { "id": "gone-layer" }]
            },
            "effects": [
                { "id": "gloof-dock-organic-motion", "scope": { "kind": "all_docks" } },
                { "id": "gone-effect", "scope": { "kind": "all_docks" } },
                { "id": "broken", "scope": { "kind": "nowhere" } }
            ]
        }),
        &[],
    );
    let analysis = fixture.inspect(&archive).unwrap().analysis;
    let status = |id: &str| {
        analysis
            .packages
            .iter()
            .find(|package| package.id == id)
            .unwrap()
    };
    assert_eq!(status("nord").source, PackageSource::Bundled);
    assert_eq!(
        status("nord").installed_version.as_deref(),
        Some("1.0.0"),
        "a different version is no failure"
    );
    assert_eq!(status("frosted-dock").kind, PackageKind::Layer);
    assert_eq!(status("frosted-dock").source, PackageSource::Bundled);
    assert_eq!(status("gone-layer").source, PackageSource::Missing);
    assert_eq!(
        status("gloof-dock-organic-motion").source,
        PackageSource::Bundled
    );
    assert_eq!(status("gone-effect").source, PackageSource::Missing);
    assert_eq!(analysis.missing().count(), 2);
    // An Effect the library would not read is set aside alone; one it does not have is told.
    assert!(
        analysis
            .packages
            .iter()
            .all(|package| package.id != "broken")
    );
    assert_eq!(
        find_dropped(&analysis.dropped, DroppedKind::InvalidValues)
            .unwrap()
            .names,
        ["broken"]
    );
    assert_eq!(
        find_dropped(&analysis.dropped, DroppedKind::MissingEffects)
            .unwrap()
            .names,
        ["gone-effect"]
    );
    assert!(analysis.warnings.iter().any(|w| w.contains("gone-layer")));
    assert_eq!(analysis.manifest.effects.len(), 2);
}

#[test]
fn a_missing_base_theme_follows_its_fallback() {
    let mut fixture = Fixture::new("fallback");
    let archive = archive_of(
        &json!({
            "format": 1, "id": "lost", "name": "Lost", "version": "1",
            "theme": { "base": { "id": "never-heard-of", "fallback": "bundled" } }
        }),
        &[],
    );
    let analysis = fixture.inspect(&archive).unwrap().analysis;
    assert!(
        analysis
            .warnings
            .iter()
            .any(|w| w.contains("never-heard-of") && w.contains("gloof ships"))
    );
    assert_eq!(analysis.missing().count(), 1);
    // Importing is not blocked by it.
    let imported = fixture.import(&archive, Conflict::Ask).unwrap();
    assert_eq!(imported.setup_id, "lost");
    assert!(imported.installed.is_empty());
}

#[test]
fn an_embedded_package_that_is_not_valid_stops_the_import_whole() {
    let mut fixture = Fixture::new("badpackage");
    let good_theme = {
        let id = fixture.user_theme("daylight", "Fine Theme");
        fixture
            .themes
            .export_profile(&id, fixture.themes.resolved_profile_values(&id).unwrap())
            .unwrap()
            .1
    };
    let manifest = json!({
        "format": 1, "id": "bad", "name": "Bad", "version": "1",
        "theme": { "base": { "id": "fresh-theme", "embedded": true } },
        "effects": [{ "id": "fresh-effect", "embedded": true, "scope": { "kind": "all_docks" } }]
    });
    let renamed = good_theme.replace("fine-theme", "fresh-theme");
    for (theme, effect) in [
        // The effect is garbage.
        (renamed.as_bytes().to_vec(), b"not a zip".to_vec()),
        // The Theme says another id than the manifest.
        (good_theme.as_bytes().to_vec(), b"not a zip".to_vec()),
        // The Theme is not a Theme.
        (b"id = ".to_vec(), b"not a zip".to_vec()),
    ] {
        let archive = archive_of(
            &manifest,
            &[
                ("fresh-theme.gloof-theme", &theme),
                ("fresh-effect.gloof-effect", &effect),
            ],
        );
        assert!(fixture.import(&archive, Conflict::Ask).is_err());
    }
    assert!(!fixture.themes.contains("fresh-theme"));
    assert!(fixture.files_under("setups").is_empty());
    assert!(
        !fixture
            .files_under("themes")
            .iter()
            .any(|name| name.contains("fresh"))
    );
}

// ---------------------------------------------------------------------------------------------
// Export, round trip, import
// ---------------------------------------------------------------------------------------------

/// The desktop of a person: their Theme and layer, their Effect, a Bar and a Dock on two screens.
fn authored(fixture: &mut Fixture) -> (String, String, String) {
    let theme = fixture.user_theme("daylight", "Harbor Dusk");
    let layer = fixture.user_theme("frosted-dock", "Soft Glass");
    fixture.compose(&theme, &[&layer, "wide-dock"]);
    let effect = fixture
        .effects
        .duplicate("gloof-dock-organic-motion", "Big Zoom")
        .unwrap();
    fixture.assign(&["gloof-dock-app-response", &effect]);
    fixture.screens = three_screens();
    fixture.config.surfaces[0].monitor = Some("edid:ACM:3E40:SER12345".to_owned());
    fixture.config.surfaces[1].monitor = Some("\\\\.\\DISPLAY1".to_owned());
    (theme, layer, effect)
}

#[test]
fn an_export_reads_back_as_the_same_setup() {
    let mut author = Fixture::new("round-author");
    let (theme, layer, effect) = authored(&mut author);
    let exported = author.export(params("Harbor Dusk")).unwrap();
    assert_eq!(exported.status, "exported");
    assert_eq!(exported.filename, "harbor-dusk.gloof-setup");
    assert!(exported.left_out.is_empty(), "{:?}", exported.left_out);

    // On the author's PC, everything is installed already.
    let here = author.inspect(&exported.archive_base64).unwrap().analysis;
    let source_of = |id: &str| {
        here.packages
            .iter()
            .find(|package| package.id == id)
            .unwrap()
            .source
    };
    assert_eq!(source_of(&theme), PackageSource::Installed);
    assert_eq!(source_of(&layer), PackageSource::Installed);
    assert_eq!(source_of(&effect), PackageSource::Installed);
    assert_eq!(source_of("wide-dock"), PackageSource::Bundled);
    // A bundled Effect the Theme carries is no package of the Setup.
    assert!(
        here.packages
            .iter()
            .all(|package| package.id != "gloof-dock-app-response")
    );

    // What the manifest says.
    let manifest = &here.manifest;
    assert_eq!(
        (manifest.id.as_str(), manifest.name.as_str()),
        ("harbor-dusk", "Harbor Dusk")
    );
    assert_eq!(manifest.author.as_deref(), Some("Mira"));
    assert_eq!(manifest.requires.config, Some(CURRENT_CONFIG_VERSION));
    let base = manifest.theme.base.as_ref().unwrap();
    assert!(base.embedded && base.id == theme);
    assert_eq!(
        manifest
            .theme
            .layers
            .iter()
            .map(|l| (l.id.as_str(), l.embedded))
            .collect::<Vec<_>>(),
        [(layer.as_str(), true), ("wide-dock", false)]
    );
    // The bundled Effect travels in the Theme: only the embedded one has an entry.
    assert_eq!(manifest.effects.len(), 1);
    assert!(
        manifest
            .effects
            .iter()
            .any(|e| e.id == effect && e.embedded)
    );
    assert!(
        manifest
            .effects
            .iter()
            .all(|e| e.id != "gloof-dock-app-response")
    );
    // Screens became roles: the Bar on the second of the other screens, the Dock on the primary.
    assert_eq!(
        manifest
            .screens
            .iter()
            .map(|s| (s.id.as_str(), s.role, s.index))
            .collect::<Vec<_>>(),
        [
            ("main", ScreenRole::Primary, None),
            ("side-2", ScreenRole::Ordinal, Some(2))
        ]
    );
    let desktop = manifest.desktop.as_ref().unwrap();
    assert_eq!(desktop.surfaces.len(), 2);
    assert_eq!(desktop.surfaces[0]["screen"], json!("side-2"));
    assert_eq!(desktop.surfaces[1]["screen"], json!("main"));
    for surface in &desktop.surfaces {
        assert!(!surface.contains_key("monitor"));
    }
    manifest.validate().unwrap();

    // Another PC: the author's own packages come in the file, the shipped ones are named.
    let mut friend = Fixture::new("round-friend");
    friend.screens = three_screens();
    let there = friend.inspect(&exported.archive_base64).unwrap().analysis;
    let source_there = |id: &str| {
        there
            .packages
            .iter()
            .find(|package| package.id == id)
            .unwrap()
            .source
    };
    assert_eq!(source_there(&theme), PackageSource::Embedded);
    assert_eq!(source_there(&layer), PackageSource::Embedded);
    assert_eq!(source_there(&effect), PackageSource::Embedded);
    assert_eq!(source_there("wide-dock"), PackageSource::Bundled);
    assert!(
        there.dropped.is_empty() && there.warnings.is_empty(),
        "{:?} {:?}",
        there.dropped,
        there.warnings
    );
    assert_eq!(
        there.manifest, here.manifest,
        "the same Setup, whoever reads it"
    );
    // Inspecting wrote nothing.
    assert!(!friend.themes.contains(&theme));
    assert!(!friend.root.join("setups").exists());

    // Importing installs the packages, labelled, and keeps the Setup.
    let imported = friend
        .import(&exported.archive_base64, Conflict::Ask)
        .unwrap();
    assert_eq!(imported.status, "imported");
    assert_eq!(imported.setup_id, "harbor-dusk");
    let installed: Vec<_> = imported
        .installed
        .iter()
        .map(|p| (p.kind, p.id.clone()))
        .collect();
    assert_eq!(installed.len(), 3, "{installed:?}");
    assert!(installed.contains(&(PackageKind::Theme, theme.clone())));
    assert!(installed.contains(&(PackageKind::Layer, layer.clone())));
    assert!(installed.contains(&(PackageKind::Effect, effect.clone())));
    for id in [&theme, &layer] {
        let provenance = friend
            .themes
            .profile(id)
            .unwrap()
            .provenance
            .clone()
            .unwrap();
        assert_eq!(provenance.source, "import");
        assert_eq!(provenance.item.as_deref(), Some("setup:harbor-dusk"));
    }
    let snapshot = friend.effects.snapshot().unwrap();
    let entry = snapshot
        .effects
        .iter()
        .find(|e| e.manifest.id == effect)
        .unwrap();
    assert_eq!(
        entry.manifest.provenance.as_ref().unwrap().item.as_deref(),
        Some("setup:harbor-dusk")
    );
    assert!(!entry.protected);
    assert!(
        snapshot.assignments.iter().all(|a| a.effect != effect),
        "nothing is assigned by an import"
    );
    assert_eq!(
        friend.themes.active_id(),
        "gloof",
        "the desktop did not change"
    );
    assert!(
        imported
            .setups
            .iter()
            .any(|s| s.id == "harbor-dusk" && !s.bundled && s.has_desktop)
    );
    assert_eq!(friend.files_under("setups"), ["harbor-dusk"]);
    assert_eq!(friend.files_under("setups/harbor-dusk"), ["setup.toml"]);

    // Read from the library, it is the same Setup, its packages installed.
    let again = friend.inspect_library("harbor-dusk").unwrap().analysis;
    assert!(
        again
            .packages
            .iter()
            .all(|p| { p.source != PackageSource::Missing && p.source != PackageSource::Embedded })
    );
    assert_eq!(again.manifest, here.manifest);

    // The same file again: nothing to do. A changed one: the user chooses.
    let twice = friend
        .import(&exported.archive_base64, Conflict::Ask)
        .unwrap();
    assert!(twice.installed.is_empty());
    let mut newer = here.manifest.clone();
    newer.version = "1.1.0".to_owned();
    let newer_archive = {
        let bytes = BASE64_STANDARD.decode(&exported.archive_base64).unwrap();
        let (_, files) = read_archive(&bytes).unwrap();
        base64_of(
            &write_archive(
                &manifest_text(&newer).unwrap(),
                &files.into_iter().collect::<Vec<_>>(),
            )
            .unwrap(),
        )
    };
    let Err(Failure::Setup(message)) = friend.import(&newer_archive, Conflict::Ask) else {
        panic!("a Setup already in the library asks first");
    };
    assert!(message.contains("already in your library"), "{message}");
    friend.import(&newer_archive, Conflict::Update).unwrap();
    assert_eq!(
        friend.library.find("harbor-dusk").unwrap().manifest.version,
        "1.1.0"
    );
    assert_eq!(
        friend.library.snapshots().len(),
        1,
        "the previous version is kept"
    );
    let copy = friend
        .import(&exported.archive_base64, Conflict::Copy)
        .unwrap();
    assert_eq!(copy.setup_id, "harbor-dusk-2");
    assert_eq!(
        friend.library.find("harbor-dusk-2").unwrap().manifest.id,
        "harbor-dusk-2"
    );

    // Deleting removes the Setup and leaves its Themes and Effects.
    let deleted = delete(
        &friend.library,
        DeleteParams {
            id: "harbor-dusk".to_owned(),
        },
    )
    .unwrap();
    assert!(deleted.setups.iter().all(|s| s.id != "harbor-dusk"));
    assert!(friend.themes.contains(&theme));
    assert!(matches!(
        delete(
            &friend.library,
            DeleteParams {
                id: "harbor-dusk".to_owned()
            }
        ),
        Err(Failure::Setup(_))
    ));
}

#[test]
fn nothing_private_travels_in_a_setup() {
    let mut fixture = Fixture::new("private");
    authored(&mut fixture);
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "someone".to_owned());
    let home = format!("C:\\Users\\{user}\\Pictures\\logo.png");
    // The layout holds everything that must stay on the PC.
    let surface = &mut fixture.config.surfaces[0];
    surface.start = vec![
        ModuleDecl::from("brand"),
        ModuleDecl::from("stocks"),
        ModuleDecl::Detailed {
            kind: "cpu".to_owned(),
            options: json!({ "icon": home, "label": "Mine", "folder": "%APPDATA%\\gloof",
                              "share": "\\\\nas\\media", "monitor": "edid:ACM:3E40:SER12345" })
            .as_object()
            .unwrap()
            .clone(),
        },
    ];
    surface.end = vec![ModuleDecl::Detailed {
        kind: "systray".to_owned(),
        options: json!({ "pinned": ["one", "two"] })
            .as_object()
            .unwrap()
            .clone(),
    }];
    fixture.config.surfaces[1].pinned = vec![PinnedApp::Path(home.clone())];
    fixture.config.hide_taskbar = true;
    fixture.config.fullscreen_saving = Some("standby".to_owned());

    let exported = fixture.export(params("Private")).unwrap();
    let texts = text_entries(&exported.archive_base64);
    assert!(
        texts.len() >= 4,
        "the manifest, two Themes, an Effect: {}",
        texts.len()
    );
    let forbidden = [
        "C:\\",
        "C:/",
        "c:\\",
        "Users\\",
        "\\\\",
        "%APPDATA%",
        "edid:",
        "EDID",
        "DISPLAY",
        "file:",
        "hide_taskbar",
        "fullscreen_saving",
        "developer_mode",
        "stocks",
        "SER12345",
        "LEFTSCREEN",
        "pinned",
        "logo.png",
    ];
    for (name, text) in &texts {
        for word in forbidden {
            assert!(!text.contains(word), "`{word}` is in {name}:\n{text}");
        }
        assert!(
            !text.to_lowercase().contains(&user.to_lowercase()),
            "the user name is in {name}"
        );
    }
    // What was left out is told.
    let kinds: Vec<_> = exported
        .left_out
        .iter()
        .map(|d| (d.kind, d.count))
        .collect();
    assert!(
        kinds.contains(&(DroppedKind::ThirdPartyModules, 1)),
        "{kinds:?}"
    );
    assert!(kinds.contains(&(DroppedKind::PinnedItems, 3)), "{kinds:?}");
    let paths = find_dropped(&exported.left_out, DroppedKind::LocalPaths).unwrap();
    assert!(paths.count >= 4, "{paths:?}");
    assert!(
        exported
            .left_out
            .iter()
            .flat_map(|d| &d.names)
            .all(|name| !name.contains('\\') && !name.contains(':')),
        "no name says a path"
    );
    // The rest of the Module stays.
    let manifest = text_entries(&exported.archive_base64).remove(0).1;
    assert!(manifest.contains("Mine"), "{manifest}");
    // The result reads back.
    fixture.inspect(&exported.archive_base64).unwrap();
}

#[test]
fn the_saved_desktop_is_what_is_shared() {
    let fixture = {
        let mut fixture = Fixture::new("saved");
        fixture.config.surfaces[0].thickness = Some(51.0);
        fixture
    };
    let exported = fixture.export(params("Saved")).unwrap();
    let bar = fixture
        .inspect(&exported.archive_base64)
        .unwrap()
        .analysis
        .manifest
        .desktop
        .unwrap()
        .surfaces[0]
        .clone();
    assert_eq!(bar["thickness"], json!(51.0));
    // Without the layout, a Setup changes the look only.
    let mut look = params("Look only");
    look.include_desktop = false;
    let look = fixture.export(look).unwrap();
    let manifest = fixture
        .inspect(&look.archive_base64)
        .unwrap()
        .analysis
        .manifest;
    assert!(
        manifest.desktop.is_none()
            && manifest.screens.is_empty()
            && manifest.requires.config.is_none()
    );
}

#[test]
fn a_screen_that_is_not_connected_still_has_a_role() {
    let mut fixture = Fixture::new("absent");
    fixture.screens = three_screens();
    fixture.config.surfaces[0].monitor = Some("edid:GONE:0000:UNPLUGGED".to_owned());
    fixture.config.surfaces[1].monitor = Some("edid:LEN:68C7:LEFTSCREEN".to_owned());
    let exported = fixture.export(params("Absent")).unwrap();
    assert!(
        exported
            .warnings
            .iter()
            .any(|w| w.contains("not connected")),
        "{:?}",
        exported.warnings
    );
    let manifest = fixture
        .inspect(&exported.archive_base64)
        .unwrap()
        .analysis
        .manifest;
    let roles: Vec<_> = manifest
        .screens
        .iter()
        .map(|s| (s.id.clone(), s.index))
        .collect();
    // The left screen is the first other one; the unplugged one comes after the present ones.
    assert_eq!(
        roles,
        [("side".to_owned(), Some(1)), ("side-3".to_owned(), Some(3))]
    );
    assert!(
        manifest
            .screens
            .iter()
            .find(|s| s.index == Some(3))
            .unwrap()
            .hint
            .is_none()
    );
    let text = text_entries(&exported.archive_base64).remove(0).1;
    assert!(
        !text.contains("UNPLUGGED") && !text.contains("GONE"),
        "{text}"
    );
}

#[test]
fn the_wallpaper_file_is_read_only_when_it_is_asked_for() {
    let mut fixture = Fixture::new("wallpaper");
    fixture.wallpaper = Some(jpeg_with_exif());
    let share = |embed: bool| {
        let mut shared = params("Wall");
        shared.wallpaper = Some(ipc::WallpaperShare {
            title: Some("Harbor at dusk".to_owned()),
            credit: Some("Photo by Sam".to_owned()),
            url: Some("https://example.com/harbor.jpg".to_owned()),
            embed,
        });
        shared
    };
    // The default: the typed reference alone, the file untouched.
    let referenced = fixture.export(share(false)).unwrap();
    assert_eq!(
        fixture.wallpaper_reads.get(),
        0,
        "the file was not even read"
    );
    let analysis = fixture
        .inspect(&referenced.archive_base64)
        .unwrap()
        .analysis;
    let wallpaper = analysis.manifest.wallpaper.unwrap();
    assert_eq!(wallpaper.title.as_deref(), Some("Harbor at dusk"));
    assert_eq!(
        wallpaper.url.as_deref(),
        Some("https://example.com/harbor.jpg")
    );
    assert!(wallpaper.embedded_file.is_none() && analysis.embedded_wallpaper.is_none());
    let bytes = BASE64_STANDARD.decode(&referenced.archive_base64).unwrap();
    assert!(
        read_archive(&bytes)
            .unwrap()
            .1
            .keys()
            .all(|name| !name.starts_with("wallpaper"))
    );
    // No share at all: nothing about a wallpaper.
    let none = fixture.export(params("Plain")).unwrap();
    assert_eq!(fixture.wallpaper_reads.get(), 0);
    assert!(
        fixture
            .inspect(&none.archive_base64)
            .unwrap()
            .analysis
            .manifest
            .wallpaper
            .is_none()
    );

    // Asked for: read once, embedded, and its metadata is told.
    let embedded = fixture.export(share(true)).unwrap();
    assert_eq!(fixture.wallpaper_reads.get(), 1);
    assert!(
        embedded.warnings.iter().any(|w| w.contains("metadata")),
        "{:?}",
        embedded.warnings
    );
    let analysis = fixture.inspect(&embedded.archive_base64).unwrap().analysis;
    assert_eq!(
        analysis
            .manifest
            .wallpaper
            .as_ref()
            .unwrap()
            .embedded_file
            .as_deref(),
        Some("wallpaper.jpg")
    );
    assert_eq!(analysis.embedded_wallpaper.unwrap().file, "wallpaper.jpg");

    // Importing keeps the file next to the Setup; a Setup without one keeps none.
    let mut friend = Fixture::new("wallpaper-friend");
    friend
        .import(&embedded.archive_base64, Conflict::Ask)
        .unwrap();
    assert_eq!(
        friend.files_under("setups/wall"),
        ["setup.toml", "wallpaper.jpg"]
    );
    friend
        .import(&referenced.archive_base64, Conflict::Copy)
        .unwrap();
    assert_eq!(friend.files_under("setups/wall-2"), ["setup.toml"]);

    // A file that cannot be embedded is told, not fatal.
    fixture.wallpaper = Some(b"BM-a-bitmap".to_vec());
    let bitmap = fixture.export(share(true)).unwrap();
    assert!(
        bitmap.warnings.iter().any(|w| w.contains("not embedded")),
        "{:?}",
        bitmap.warnings
    );
    assert!(
        fixture
            .inspect(&bitmap.archive_base64)
            .unwrap()
            .analysis
            .embedded_wallpaper
            .is_none()
    );
    fixture.wallpaper = None;
    let nothing = fixture.export(share(true)).unwrap();
    assert!(
        nothing
            .warnings
            .iter()
            .any(|w| w.contains("could not be read"))
    );
}

#[test]
fn an_export_refuses_what_a_setup_cannot_say() {
    let fixture = Fixture::new("refuse");
    assert!(matches!(fixture.export(params("")), Err(Failure::Setup(_))));
    assert!(matches!(
        fixture.export(params("two\nlines")),
        Err(Failure::Setup(_))
    ));
    let mut bad_id = params("Fine");
    bad_id.id = Some("Not An Id".to_owned());
    assert!(matches!(fixture.export(bad_id), Err(Failure::Params(_))));
    let mut bad_url = params("Fine");
    bad_url.wallpaper = Some(ipc::WallpaperShare {
        url: Some("file:///C:/x.jpg".to_owned()),
        ..ipc::WallpaperShare::default()
    });
    assert!(matches!(fixture.export(bad_url), Err(Failure::Setup(_))));
    assert_eq!(slug("  Daylight  Studio! "), "daylight-studio");
    assert_eq!(slug("42 things"), "setup-42-things");
    assert_eq!(slug("???"), "setup");
    assert!(ipc::is_valid_id(&slug(&"long name ".repeat(20))));
}

#[test]
fn keeping_an_export_adds_it_to_the_library_with_a_free_id() {
    let fixture = Fixture::new("keep");
    let mut keep = params("My Desktop");
    keep.keep = true;
    let first = fixture.export(keep.clone()).unwrap();
    let kept = first.setups.unwrap();
    assert!(kept.iter().any(|s| s.id == "my-desktop" && !s.bundled));
    let second = fixture.export(keep.clone()).unwrap();
    assert_eq!(second.filename, "my-desktop-2.gloof-setup");
    assert!(
        second
            .setups
            .unwrap()
            .iter()
            .any(|s| s.id == "my-desktop-2")
    );
    // An id the user typed is theirs: taken means refused.
    keep.id = Some("my-desktop".to_owned());
    assert!(matches!(
        fixture.export(keep.clone()),
        Err(Failure::Setup(_))
    ));
    // Ids of the Setups gloof ships are taken too.
    keep.id = Some(bundled()[0].manifest.id.clone());
    assert!(matches!(fixture.export(keep), Err(Failure::Setup(_))));
    // What was kept is what the file says.
    let read = fixture.inspect_library("my-desktop").unwrap().analysis;
    assert_eq!(read.manifest.name, "My Desktop");
    // Not asked for: not kept.
    let plain = fixture.export(params("One shot")).unwrap();
    assert!(plain.setups.is_none());
    assert!(fixture.inspect_library("one-shot").is_err());
}

#[test]
fn a_remix_remembers_where_it_comes_from() {
    let mut fixture = Fixture::new("remix");
    let mut remix = params("Harbor Remix");
    remix.remix_of = Some(ipc::RemixOf {
        id: "harbor".to_owned(),
        name: "Harbor".to_owned(),
        author: Some("Joe".to_owned()),
    });
    let exported = fixture.export(remix).unwrap();
    let manifest = fixture
        .inspect(&exported.archive_base64)
        .unwrap()
        .analysis
        .manifest;
    assert_eq!(
        manifest.remix_of.as_ref().unwrap().author.as_deref(),
        Some("Joe")
    );
    let imported = fixture
        .import(&exported.archive_base64, Conflict::Ask)
        .unwrap();
    let entry = imported
        .setups
        .iter()
        .find(|s| s.id == "harbor-remix")
        .unwrap();
    assert_eq!(entry.remix_of.as_ref().unwrap().name, "Harbor");
}

// ---------------------------------------------------------------------------------------------
// The Setups gloof ships
// ---------------------------------------------------------------------------------------------

#[test]
fn the_setups_gloof_ships_inspect_clean() {
    let mut fixture = Fixture::new("bundled");
    let entries = fixture.library.entries();
    let shipped: Vec<_> = entries.iter().filter(|entry| entry.bundled).collect();
    assert_eq!(
        shipped.len(),
        BUNDLED_ARCHIVES.len(),
        "every bundled archive reads"
    );
    assert!(shipped.len() >= 2);
    for entry in shipped {
        assert!(
            entry.has_desktop && entry.author.as_deref() == Some("gloof"),
            "{entry:?}"
        );
        let analysis = fixture.inspect_library(&entry.id).unwrap().analysis;
        assert!(
            analysis.dropped.is_empty(),
            "{}: {:?}",
            entry.id,
            analysis.dropped
        );
        assert!(
            analysis.warnings.is_empty(),
            "{}: {:?}",
            entry.id,
            analysis.warnings
        );
        assert!(analysis.compatibility.importable() && !analysis.compatibility.migrates());
        assert!(
            analysis
                .packages
                .iter()
                .all(|package| package.source == PackageSource::Bundled),
            "{}: {:?}",
            entry.id,
            analysis.packages
        );
        assert!(!analysis.packages.is_empty());
        let desktop = analysis.manifest.desktop.as_ref().unwrap();
        assert!(!desktop.surfaces.is_empty());
        analysis.manifest.validate().unwrap();
        assert_eq!(
            analysis
                .screens
                .iter()
                .map(|s| s.monitor.as_deref())
                .collect::<Vec<_>>(),
            [Some("primary")]
        );
        // The file of the Setup, imported on a clean PC, comes in whole.
        let bytes = BUNDLED_ARCHIVES
            .iter()
            .find(|bytes| {
                let (text, _) = read_archive(bytes).unwrap();
                parse_manifest(&text).unwrap().id == entry.id
            })
            .unwrap();
        let id = entry.id.clone();
        let outcome = fixture.import(&base64_of(bytes), Conflict::Ask);
        assert!(
            matches!(outcome, Err(Failure::Setup(ref message)) if message.contains("already")),
            "{id}: {outcome:?}"
        );
        let copy = fixture.import(&base64_of(bytes), Conflict::Copy).unwrap();
        assert_eq!(copy.setup_id, format!("{id}-2"));
        let update = fixture.import(&base64_of(bytes), Conflict::Update);
        assert!(
            matches!(update, Err(Failure::Setup(ref message)) if message.contains("ships with gloof"))
        );
        // A Setup of gloof's cannot be deleted.
        assert!(matches!(
            delete(&fixture.library, DeleteParams { id: id.clone() }),
            Err(Failure::Setup(_))
        ));
    }
}

/// Writes the Setups gloof ships (`assets/setups`) from the shipped Themes and Effects and the
/// factory layout, through the real export. Run it when a shipped Theme, Effect or the factory
/// layout changes:
/// `LOOF_WRITE_BUNDLED_SETUPS=1 cargo test -p loof-core write_the_bundled_setups -- --ignored`
#[test]
#[ignore = "writes assets/setups"]
fn write_the_bundled_setups() {
    if std::env::var_os("LOOF_WRITE_BUNDLED_SETUPS").is_none() {
        return;
    }
    let target = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("assets")
        .join("setups");

    // Daylight Studio: a light Bar on top, a frosted Dock that swells under the cursor.
    let mut studio = Fixture::new("write-studio");
    studio.app_version = "0.1.0-dev".to_owned();
    studio.compose("daylight", &["frosted-dock"]);
    // The wave alone: Dock organic motion drags nothing organically (its Drag is none), as the Setup
    // assigned Dock magnification alone before the two were merged.
    studio
        .effects
        .replace_assignments(vec![EffectAssignment {
            effect: "gloof-dock-organic-motion".to_owned(),
            enabled: true,
            scope: AssignmentScope::AllDocks,
            parameters: BTreeMap::from([(
                "drag".to_owned(),
                crate::effects::ParameterValue::Text("none".to_owned()),
            )]),
            overrides: BTreeMap::new(),
            presentations: std::collections::BTreeSet::new(),
        }])
        .unwrap();
    let mut params_studio = params("Daylight Studio");
    params_studio.author = Some("gloof".to_owned());
    params_studio.description = Some(
        "A light, airy desktop: a bare Bar on top and a frosted Dock that swells under the cursor."
            .to_owned(),
    );
    let exported = studio.export(params_studio).unwrap();
    fs::write(
        target.join("daylight-studio.gloof-setup"),
        BASE64_STANDARD.decode(exported.archive_base64).unwrap(),
    )
    .unwrap();

    // Nord Compact: a calm dark desktop, a lean Bar and a compact Dock whose focus ring glides.
    let mut compact = Fixture::new("write-compact");
    compact.app_version = "0.1.0-dev".to_owned();
    compact.compose("nord", &["compact-dock"]);
    // Only the focus ring moves: Dock app response answers nothing else (its situations are none),
    // as Dock focus follow, which it took over, did alone.
    compact
        .effects
        .replace_assignments(vec![EffectAssignment {
            effect: "gloof-dock-app-response".to_owned(),
            enabled: true,
            scope: AssignmentScope::AllDocks,
            parameters: ["launch", "focus", "close", "unpin", "ungroup", "attention"]
                .iter()
                .map(|name| {
                    (
                        (*name).to_owned(),
                        crate::effects::ParameterValue::Text("none".to_owned()),
                    )
                })
                .collect(),
            overrides: BTreeMap::new(),
            presentations: std::collections::BTreeSet::new(),
        }])
        .unwrap();
    compact.config.surfaces[0].end = ["cpu", "ram", "vol", "notifications", "systray"]
        .iter()
        .map(|kind| ModuleDecl::from(*kind))
        .collect();
    compact.config.surfaces[1].thickness = Some(96.0);
    let mut params_compact = params("Nord Compact");
    params_compact.author = Some("gloof".to_owned());
    params_compact.description = Some(
        "A calm, north-bluish desktop: a lean Bar and a compact Dock whose focus ring glides."
            .to_owned(),
    );
    let exported = compact.export(params_compact).unwrap();
    fs::write(
        target.join("nord-compact.gloof-setup"),
        BASE64_STANDARD.decode(exported.archive_base64).unwrap(),
    )
    .unwrap();
}

// ---------------------------------------------------------------------------------------------
// The safety net before a Keep
// ---------------------------------------------------------------------------------------------

#[test]
fn a_snapshot_is_taken_before_a_keep_once_per_state_and_the_last_ten_are_kept() {
    let fixture = Fixture::new("snapshots");
    let state = fixture.root.join("gloof.toml");
    let sources = [
        ("gloof.toml", state.clone()),
        (
            "themes.toml",
            fixture.root.join("themes").join("library.toml"),
        ),
        (
            "effects.toml",
            fixture.root.join("effects").join("library.toml"),
        ),
        ("absent.toml", fixture.root.join("nothing-here.toml")),
    ];
    fs::write(&state, "version = 12\n").unwrap();
    assert!(fixture.library.snapshot_state(&sources).unwrap());
    let first = fixture.library.snapshots();
    assert_eq!(first.len(), 1);
    assert_eq!(
        fs::read_to_string(first[0].join("gloof.toml")).unwrap(),
        "version = 12\n"
    );
    assert!(first[0].join("themes.toml").is_file() && !first[0].join("absent.toml").exists());
    // The same state again is not a new snapshot.
    assert!(!fixture.library.snapshot_state(&sources).unwrap());
    assert_eq!(fixture.library.snapshots().len(), 1);
    for version in 0..15 {
        fs::write(&state, format!("version = 12\nrevision = {version}\n")).unwrap();
        assert!(fixture.library.snapshot_state(&sources).unwrap());
    }
    let kept = fixture.library.snapshots();
    assert_eq!(kept.len(), MAX_SNAPSHOTS);
    // The newest stay.
    let newest = kept.last().unwrap();
    assert_eq!(
        fs::read_to_string(newest.join("gloof.toml")).unwrap(),
        "version = 12\nrevision = 14\n"
    );
    // A library that has no state to copy takes no snapshot.
    assert!(
        !fixture
            .library
            .snapshot_state(&[("none.toml", fixture.root.join("none.toml"))])
            .unwrap()
    );
}

// ---------------------------------------------------------------------------------------------
// The library on disk
// ---------------------------------------------------------------------------------------------

#[test]
fn the_library_lists_the_setups_of_the_user_then_the_ones_gloof_ships() {
    let mut fixture = Fixture::new("listing");
    for (id, name) in [("zeta", "Zeta"), ("alpha", "alpha")] {
        let archive = archive_of(
            &json!({ "format": 1, "id": id, "name": name, "version": "1" }),
            &[("preview.png", PNG)],
        );
        fixture.import(&archive, Conflict::Ask).unwrap();
    }
    // Things in the folder that are not Setups are left alone and not listed.
    let setups = fixture.root.join("setups");
    fs::create_dir_all(setups.join("Not An Id")).unwrap();
    fs::create_dir_all(setups.join("broken")).unwrap();
    fs::write(setups.join("broken").join("setup.toml"), "format = 9").unwrap();
    fs::create_dir_all(setups.join("mismatch")).unwrap();
    fs::write(setups.join("mismatch").join("setup.toml"), MINIMAL).unwrap();
    let entries = fixture.library.entries();
    let ids: Vec<_> = entries
        .iter()
        .map(|entry| (entry.id.as_str(), entry.bundled))
        .collect();
    assert_eq!(&ids[..2], [("alpha", false), ("zeta", false)]);
    assert!(ids[2..].iter().all(|(_, bundled)| *bundled) && ids.len() >= 4);
    assert!(entries[0].has_preview && !entries[0].has_desktop && !entries[0].has_wallpaper);
    assert!(fixture.inspect_library("broken").is_err());
    assert!(fixture.inspect_library("mismatch").is_err());
    assert!(fixture.inspect_library("../alpha").is_err());
    assert!(fixture.inspect_library("missing").is_err());
    assert!(
        fixture
            .inspect_library("alpha")
            .unwrap()
            .analysis
            .has_preview
    );
    // A projection the snapshot can carry as is.
    serde_json::to_value(&entries).unwrap();
}
