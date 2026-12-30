//! Damaged inputs: every reader of a profile file or of an imported package is fed broken
//! bytes — empty, truncated, not UTF-8, a BOM, wrong types, values out of range or not finite, a
//! newer format, very large or deeply nested documents, and, for an archive, paths that leave the
//! folder. Each case must return the reader's fallback without a panic, and a file the reader could
//! not understand must still hold what the user wrote.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::config::{self, Config};
use crate::effects::{self, EffectRuntime};
use crate::modules::{self, ModuleLibrary};
use crate::setups;
use crate::state_store::StateStore;
use crate::themes::ThemeLibrary;

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_root(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "loof-damaged-{label}-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

/// A deterministic generator (xorshift64*), so that a failing mutation replays identically.
struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

/// The damage every text format gets, from a valid document: absence of content, cuts, encodings,
/// line ends, size.
fn generic_damage(valid: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut cases = vec![
        ("empty".to_owned(), Vec::new()),
        ("only whitespace".to_owned(), b" \r\n\t\n".to_vec()),
        ("half".to_owned(), valid[..valid.len() / 2].to_vec()),
        (
            "one byte short".to_owned(),
            valid[..valid.len() - 1].to_vec(),
        ),
        ("NUL bytes".to_owned(), vec![0; 64]),
        (
            "not UTF-8".to_owned(),
            [valid, &[0xff, 0xfe, 0xc3, 0x28]].concat(),
        ),
        ("UTF-16 LE".to_owned(), {
            let text = String::from_utf8_lossy(valid);
            let mut bytes = vec![0xff, 0xfe];
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes
        }),
        (
            "BOM".to_owned(),
            [b"\xef\xbb\xbf".as_slice(), valid].concat(),
        ),
        ("CRLF".to_owned(), {
            let text = String::from_utf8_lossy(valid).replace('\n', "\r\n");
            text.into_bytes()
        }),
        ("mixed line ends".to_owned(), {
            let mut flip = false;
            String::from_utf8_lossy(valid)
                .split('\n')
                .map(|line| {
                    flip = !flip;
                    if flip {
                        format!("{line}\r\n")
                    } else {
                        format!("{line}\n")
                    }
                })
                .collect::<String>()
                .into_bytes()
        }),
        ("lone CR".to_owned(), {
            String::from_utf8_lossy(valid)
                .replace('\n', "\r")
                .into_bytes()
        }),
        ("garbage".to_owned(), b"]]]{{{=\"\x01".to_vec()),
    ];
    // Truncations at sixteen points, then single-byte mutations with a fixed seed.
    for cut in 1..16 {
        let at = valid.len() * cut / 16;
        cases.push((format!("cut at {at}"), valid[..at].to_vec()));
    }
    let mut random = Seeded(0x5EED_0716);
    for index in 0..48 {
        let mut bytes = valid.to_vec();
        let at = random.below(bytes.len());
        bytes[at] = match random.below(4) {
            0 => bytes[at] ^ (1 << random.below(8)),
            1 => b"\"[]{}=,.\n#"[random.below(10)],
            2 => random.below(256) as u8,
            _ => b'9',
        };
        cases.push((format!("mutation {index} at {at}"), bytes));
    }
    cases
}

/// Runs `check` for `case`, naming the case when it panics.
fn no_panic(case: &str, check: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(check)).is_err() {
        panic!("the reader panicked on the case `{case}`");
    }
}

/// Every file under `root`, with its bytes.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.insert(path.clone(), fs::read(&path).unwrap_or_default());
            }
        }
    }
    files
}

// ---------------------------------------------------------------------------------------------
// gloof.toml
// ---------------------------------------------------------------------------------------------

const CONFIG: &str = r#"version = 12
hide_taskbar = true

[defaults.bar]
edge = "top"

[[surface]]
type = "bar"
name = "main"
thickness = 36
reserved = 36
start = ["datetime", "cpu"]
end = [{ type = "volume", options = { step = 5 } }]

[[surface]]
type = "dock"
name = "dock"
thickness = 72
auto_hide = false
"#;

/// What the host is started with must be finite numbers: `serde_json` writes `nan` and `inf` as
/// `null`, and the host refuses a `null` thickness before showing any surface.
fn assert_host_ready(case: &str, cfg: &Config) {
    let surfaces = cfg
        .effective_surfaces()
        .unwrap_or_else(|error| panic!("{case}: surfaces rejected: {error}"));
    for surface in &surfaces {
        assert!(
            surface.thickness_or_default().is_finite(),
            "{case}: thickness of {} is {}",
            surface.name,
            surface.thickness_or_default()
        );
        assert!(
            surface.reserved_or_default().is_finite(),
            "{case}: band of {} is {}",
            surface.name,
            surface.reserved_or_default()
        );
    }
}

fn config_cases() -> Vec<(String, Vec<u8>)> {
    let mut cases = generic_damage(CONFIG.as_bytes());
    let replace = |from: &str, to: &str| CONFIG.replacen(from, to, 1).into_bytes();
    for (name, bytes) in [
        (
            "wrong type",
            replace("hide_taskbar = true", "hide_taskbar = \"yes\""),
        ),
        (
            "unknown key",
            replace("hide_taskbar = true", "hide_taskbar = true\nfuture = 1"),
        ),
        (
            "thickness nan",
            replace("thickness = 36", "thickness = nan"),
        ),
        (
            "thickness inf",
            replace("thickness = 36", "thickness = inf"),
        ),
        (
            "thickness -inf",
            replace("thickness = 72", "thickness = -inf"),
        ),
        ("band nan", replace("reserved = 36", "reserved = nan")),
        ("module option nan", replace("step = 5", "step = nan")),
        (
            "thickness huge",
            replace("thickness = 36", "thickness = 1e300"),
        ),
        (
            "thickness negative",
            replace("thickness = 36", "thickness = -50"),
        ),
        (
            "integer overflow",
            replace("thickness = 36", "thickness = 99999999999999999999"),
        ),
        ("newer version", replace("version = 12", "version = 99")),
        ("older version", replace("version = 12", "version = 3")),
        (
            "version not finite",
            replace("version = 12", "version = nan"),
        ),
        (
            "version string",
            replace("version = 12", "version = \"12\""),
        ),
        (
            "duplicate surface name",
            replace("name = \"dock\"", "name = \"main\""),
        ),
        (
            "duplicate key",
            replace(
                "hide_taskbar = true",
                "hide_taskbar = true\nhide_taskbar = false",
            ),
        ),
        (
            "reserved surface name",
            replace("name = \"dock\"", "name = \"con\""),
        ),
        (
            "surface name traversal",
            replace("name = \"dock\"", "name = \"..\\\\x\""),
        ),
    ] {
        cases.push((name.to_owned(), bytes));
    }
    cases.push((
        "string of 1 MiB".to_owned(),
        replace(
            "name = \"main\"",
            &format!("name = \"{}\"", "m".repeat(1 << 20)),
        ),
    ));
    cases.push((
        "100 000 modules".to_owned(),
        replace(
            "start = [\"datetime\", \"cpu\"]",
            &format!("start = [{}\"cpu\"]", "\"cpu\", ".repeat(100_000)),
        ),
    ));
    cases.push((
        "nested 2 000 deep".to_owned(),
        format!(
            "{CONFIG}\n[defaults.dock]\nextra = {}1{}\n",
            "[".repeat(2_000),
            "]".repeat(2_000)
        )
        .into_bytes(),
    ));
    cases
}

#[test]
fn a_damaged_configuration_falls_back_without_panic_or_overwrite() {
    let root = temp_root("config");
    let path = root.join("gloof.toml");
    for (case, bytes) in config_cases() {
        fs::write(&path, &bytes).unwrap();
        // Migration backups of an older version are allowed; nothing else may appear.
        let _ = fs::remove_dir_all(root.join("bak"));
        no_panic(&case, || {
            let loaded = config::load_outcome(&path);
            assert_host_ready(&case, &loaded.config);
            if loaded.preserves_file() {
                assert_eq!(
                    fs::read(&path).unwrap(),
                    bytes,
                    "{case}: a file it could not fully read was rewritten"
                );
            }
        });
        for entry in fs::read_dir(&root).unwrap().flatten() {
            if entry.file_name() != "gloof.toml" {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    // A folder where the file should be: the safe defaults, the folder left alone.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    let loaded = config::load_outcome(&path);
    assert!(loaded.fallback.is_some());
    assert!(path.is_dir());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_number_that_is_not_finite_is_set_aside_and_the_rest_applies() {
    let root = temp_root("config-nan");
    let path = root.join("gloof.toml");
    let source = CONFIG
        .replacen("thickness = 36", "thickness = nan", 1)
        .replacen("thickness = 72", "thickness = inf", 1);
    fs::write(&path, &source).unwrap();
    let loaded = config::load_outcome(&path);
    assert!(loaded.fallback.is_none(), "{:?}", loaded.fallback);
    let set_aside = loaded.set_aside.join("\n");
    assert!(set_aside.contains("surface[0].thickness"), "{set_aside}");
    assert!(set_aside.contains("surface[1].thickness"), "{set_aside}");
    assert!(loaded.config.hide_taskbar, "the rest of the file applies");
    assert_host_ready("nan", &loaded.config);
    assert_eq!(fs::read_to_string(&path).unwrap(), source, "file kept");
    // A BOM and CRLF line ends, as Notepad may write them, read like the plain file.
    fs::write(&path, format!("\u{feff}{}", CONFIG.replace('\n', "\r\n"))).unwrap();
    let loaded = config::load_outcome(&path);
    assert!(loaded.fallback.is_none(), "{:?}", loaded.fallback);
    assert!(loaded.set_aside.is_empty(), "{:?}", loaded.set_aside);
    // An unreadable `version` still makes the whole document unreadable.
    fs::write(&path, CONFIG.replacen("version = 12", "version = nan", 1)).unwrap();
    assert!(config::load_outcome(&path).fallback.is_some());
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------------------------
// themes\*.toml and themes\library.toml
// ---------------------------------------------------------------------------------------------

fn seeded_themes(label: &str) -> PathBuf {
    let root = temp_root(label).join("themes");
    drop(ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).unwrap());
    root
}

#[test]
fn a_damaged_theme_library_is_refused_without_panic_or_overwrite() {
    let pristine = seeded_themes("themes-pristine");
    let state = fs::read(pristine.join("library.toml")).unwrap();
    let base = fs::read(pristine.join("gloof.toml")).unwrap();
    let mut cases: Vec<(String, &str, Vec<u8>)> = Vec::new();
    for (case, bytes) in generic_damage(&state) {
        cases.push((format!("library.toml {case}"), "library.toml", bytes));
    }
    for (case, bytes) in generic_damage(&base) {
        cases.push((format!("gloof.toml {case}"), "gloof.toml", bytes));
    }
    let state_text = String::from_utf8(state.clone()).unwrap();
    let base_text = String::from_utf8(base.clone()).unwrap();
    let format_line = |text: &str| {
        text.lines()
            .find(|line| line.starts_with("format"))
            .unwrap()
            .to_owned()
    };
    for (case, file, text) in [
        (
            "library newer format",
            "library.toml",
            state_text.replacen(&format_line(&state_text), "format = 99", 1),
        ),
        (
            "library missing active Theme",
            "library.toml",
            state_text.replacen("\"gloof\"", "\"missing\"", 1),
        ),
        (
            "library format not finite",
            "library.toml",
            state_text.replacen(&format_line(&state_text), "format = nan", 1),
        ),
        (
            "Theme newer format",
            "gloof.toml",
            base_text.replacen(&format_line(&base_text), "format = 99", 1),
        ),
        (
            "Theme id of another file",
            "gloof.toml",
            base_text.replacen("id = \"gloof\"", "id = \"other\"", 1),
        ),
        (
            "Theme unknown key",
            "gloof.toml",
            format!("future = 1\n{base_text}"),
        ),
        (
            "Theme value of 1 MiB",
            "gloof.toml",
            format!(
                "{base_text}\n[values]\n\"bar.background\" = \"{}\"\n",
                "a".repeat(1 << 20)
            ),
        ),
        (
            "unreadable extra Theme",
            "zz-extra.toml",
            "format = 19\nid = \"zz-extra\"\nname =".to_owned(),
        ),
    ] {
        cases.push((case.to_owned(), file, text.into_bytes()));
    }

    let root = temp_root("themes-damaged").join("themes");
    for (case, file, bytes) in cases {
        let _ = fs::remove_dir_all(&root);
        copy_tree(&pristine, &root);
        fs::write(root.join(file), &bytes).unwrap();
        let before = snapshot(&root);
        no_panic(&case, || {
            if ThemeLibrary::open_or_seed(root.clone(), BTreeMap::new()).is_err() {
                assert_eq!(
                    snapshot(&root),
                    before,
                    "{case}: a refused library was written"
                );
            } else {
                // Accepted: the damaged file is either as written or kept in a backup.
                let kept = fs::read(root.join(file)).is_ok_and(|now| now == bytes)
                    || snapshot(&root).iter().any(|(path, body)| {
                        path.to_string_lossy().ends_with(".bak") && *body == bytes
                    });
                assert!(kept, "{case}: the file was replaced without a copy");
            }
        });
    }
    let _ = fs::remove_dir_all(root.parent().unwrap());
    let _ = fs::remove_dir_all(pristine.parent().unwrap());
}

// ---------------------------------------------------------------------------------------------
// effects\library.toml and effects\<id>\effect.toml
// ---------------------------------------------------------------------------------------------

#[test]
fn a_damaged_effect_library_is_refused_or_set_aside_without_panic() {
    let surfaces = || effects::configured_surfaces(&Config::default().surfaces);
    let pristine = temp_root("effects-pristine").join("effects");
    drop(EffectRuntime::open_or_create(pristine.clone(), surfaces()).unwrap());
    let state = fs::read(pristine.join("library.toml")).unwrap();
    let manifest = fs::read(
        pristine
            .join("gloof-dock-organic-motion")
            .join("effect.toml"),
    )
    .unwrap();
    let mut cases: Vec<(String, PathBuf, Vec<u8>)> = Vec::new();
    for (case, bytes) in generic_damage(&state) {
        cases.push((format!("library.toml {case}"), "library.toml".into(), bytes));
    }
    for (case, bytes) in generic_damage(&manifest) {
        cases.push((
            format!("effect.toml {case}"),
            Path::new("gloof-dock-organic-motion").join("effect.toml"),
            bytes,
        ));
    }
    let root = temp_root("effects-damaged").join("effects");
    for (case, file, bytes) in cases {
        let _ = fs::remove_dir_all(&root);
        copy_tree(&pristine, &root);
        fs::write(root.join(&file), &bytes).unwrap();
        no_panic(&case, || {
            let before = snapshot(&root);
            if EffectRuntime::open_or_create(root.clone(), surfaces()).is_err() {
                assert_eq!(
                    snapshot(&root),
                    before,
                    "{case}: a refused library was written"
                );
            }
        });
    }
    let _ = fs::remove_dir_all(root.parent().unwrap());
    let _ = fs::remove_dir_all(pristine.parent().unwrap());
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Imported archives: Effects, Modules, Setups
// ---------------------------------------------------------------------------------------------

/// An archive of `entries`, each written under the name given, whatever it holds.
fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in entries {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Names that leave the destination folder, or that Windows treats apart: refused.
const HOSTILE_NAMES: [&str; 6] = [
    "../effect.toml",
    "..\\effect.toml",
    "sub/../../effect.toml",
    "con",
    "effect.toml:stream",
    "effect.toml\0.txt",
];

/// Absolute names, which the ZIP reader brings back to the same name at the root of the folder:
/// read as that name, never outside. No importer writes an entry under its own name anyway: each
/// reads the archive into memory, by the names it expects.
const ROOTED_NAMES: [&str; 4] = [
    "/effect.toml",
    "C:\\effect.toml",
    "C:effect.toml",
    "\\\\server\\share\\effect.toml",
];

#[test]
fn an_archive_that_leaves_its_folder_is_refused_by_every_importer() {
    let manifest = include_bytes!("../assets/effects/gloof-dock-organic-motion/effect.toml");
    for name in ROOTED_NAMES {
        let bytes = archive(&[(name, manifest)]);
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert_eq!(
            zip.by_index(0).unwrap().enclosed_name(),
            Some(PathBuf::from("effect.toml")),
            "{name}"
        );
    }
    for name in HOSTILE_NAMES {
        let bytes = archive(&[(name, manifest)]);
        no_panic(name, || {
            assert!(effects::archive_verdict(&bytes).is_err(), "Effect `{name}`");
            assert!(modules::read_archive(&bytes).is_err(), "Module `{name}`");
            assert!(setups::read_archive(&bytes).is_err(), "Setup `{name}`");
        });
        // Beside a valid file too.
        let bytes = archive(&[("module.toml", b"x"), (name, b"x")]);
        no_panic(name, || {
            assert!(modules::read_archive(&bytes).is_err(), "Module `{name}`");
        });
    }
    // A directory or a link entry.
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.add_directory("effect.toml", SimpleFileOptions::default())
        .unwrap();
    let directory = zip.finish().unwrap().into_inner();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.add_symlink(
        "effect.toml",
        "C:\\Windows\\win.ini",
        SimpleFileOptions::default(),
    )
    .unwrap();
    let link = zip.finish().unwrap().into_inner();
    for (case, bytes) in [("directory", directory), ("link", link)] {
        no_panic(case, || {
            assert!(effects::archive_verdict(&bytes).is_err(), "{case}");
            assert!(modules::read_archive(&bytes).is_err(), "{case}");
            assert!(setups::read_archive(&bytes).is_err(), "{case}");
        });
    }
}

#[test]
fn an_archive_that_unpacks_huge_is_refused_before_it_is_read_whole() {
    // 64 MiB of zeros deflate to a few dozen KiB.
    let zeros = vec![0_u8; 64 << 20];
    let bytes = archive(&[("effect.toml", &zeros)]);
    assert!(bytes.len() < 1 << 20);
    assert!(effects::archive_verdict(&bytes).is_err());
    let bytes = archive(&[("module.toml", b"x"), ("view.js", &zeros)]);
    assert!(modules::read_archive(&bytes).is_err());
    let bytes = archive(&[("setup.toml", &zeros)]);
    assert!(setups::read_archive(&bytes).is_err());
}

#[test]
fn a_damaged_archive_is_refused_without_panic() {
    let manifest = include_bytes!("../assets/effects/gloof-dock-organic-motion/effect.toml");
    let effect = archive(&[("effect.toml", manifest)]);
    assert!(effects::archive_verdict(&effect).is_ok());
    let module =
        include_bytes!("../../../mods/system-health-compact/system-health-compact.gloof-module");
    assert!(modules::read_archive(module).is_ok());
    let setup = include_bytes!("../assets/setups/nord-compact.gloof-setup");
    assert!(setups::read_archive(setup).is_ok());
    for (label, valid) in [
        ("Effect", effect.as_slice()),
        ("Module", module.as_slice()),
        ("Setup", setup.as_slice()),
    ] {
        for (case, bytes) in generic_damage(valid) {
            let case = format!("{label} {case}");
            no_panic(&case, || {
                let _ = effects::archive_verdict(&bytes);
                let _ = modules::read_archive(&bytes);
                let _ = setups::read_archive(&bytes);
            });
        }
    }
}

#[test]
fn a_damaged_module_library_is_refused_or_set_aside_without_panic() {
    let pristine = temp_root("modules-pristine").join("modules");
    let library = ModuleLibrary::open_or_create(pristine.clone(), ["cpu".to_owned()]).unwrap();
    library
        .import(
            &modules::ModuleArchiveImport {
                filename: "system-health-compact.gloof-module".to_owned(),
                archive_base64: base64::Engine::encode(
                    &base64::engine::general_purpose::STANDARD,
                    include_bytes!(
                        "../../../mods/system-health-compact/system-health-compact.gloof-module"
                    ),
                ),
            },
            &Config::default(),
        )
        .unwrap();
    drop(library);
    let files: Vec<PathBuf> = snapshot(&pristine)
        .into_keys()
        .map(|path| path.strip_prefix(&pristine).unwrap().to_path_buf())
        .collect();
    let root = temp_root("modules-damaged").join("modules");
    for file in &files {
        let valid = fs::read(pristine.join(file)).unwrap();
        if valid.is_empty() {
            continue;
        }
        for (case, bytes) in generic_damage(&valid).into_iter().take(20) {
            let case = format!("{} {case}", file.display());
            let _ = fs::remove_dir_all(&root);
            copy_tree(&pristine, &root);
            fs::write(root.join(file), &bytes).unwrap();
            no_panic(&case, || {
                let before = snapshot(&root);
                if ModuleLibrary::open_or_create(root.clone(), ["cpu".to_owned()]).is_err() {
                    assert_eq!(snapshot(&root), before, "{case}: written although refused");
                }
            });
        }
    }
    let _ = fs::remove_dir_all(root.parent().unwrap());
    let _ = fs::remove_dir_all(pristine.parent().unwrap());
}

// ---------------------------------------------------------------------------------------------
// JSON state files (`<surface>-taskbar.json`, `launcher.json`, `timer-state.json`, ...)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
struct Pins {
    pinned: Vec<String>,
    order: Vec<String>,
}

#[test]
fn a_damaged_state_file_is_refused_and_kept_and_a_bom_is_read() {
    let root = temp_root("state");
    let path = root.join("dock-taskbar.json");
    let valid = br#"{ "pinned": ["a", "b"], "order": ["b", "a"] }"#;
    for (case, bytes) in generic_damage(valid) {
        fs::write(&path, &bytes).unwrap();
        no_panic(&case, || {
            if StateStore::<Pins>::open(path.clone()).is_err() {
                assert_eq!(fs::read(&path).unwrap(), bytes, "{case}: overwritten");
            }
        });
    }
    // A BOM, as an older Notepad writes it, is not a damage.
    fs::write(&path, [b"\xef\xbb\xbf".as_slice(), valid].concat()).unwrap();
    let store = StateStore::<Pins>::open(path.clone()).expect("a BOM is read");
    assert_eq!(store.snapshot().unwrap().pinned, ["a", "b"]);
    // Nested 10 000 deep: refused by the JSON reader's own limit, not a stack overflow.
    fs::write(
        &path,
        format!("{}{}", "[".repeat(10_000), "]".repeat(10_000)),
    )
    .unwrap();
    assert!(StateStore::<Pins>::open(path.clone()).is_err());
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------------------------
// Deep nesting in TOML: the parser must refuse it, not overflow the stack of the core's main thread
// ---------------------------------------------------------------------------------------------

#[test]
fn a_deeply_nested_toml_does_not_overflow_a_main_thread_stack() {
    // The core reads its configuration on its main thread, 1 MiB of stack on Windows.
    let reader = std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(|| {
            for depth in [1_000, 10_000, 100_000] {
                let arrays = format!("a = {}1{}\n", "[".repeat(depth), "]".repeat(depth));
                let _ = config::read_tolerant(&arrays);
                let tables = format!("a = {}1{}\n", "{ b = ".repeat(depth), " }".repeat(depth));
                let _ = config::read_tolerant(&tables);
                let _ = toml::from_str::<toml::Table>(&arrays);
            }
        })
        .unwrap();
    assert!(reader.join().is_ok());
}
