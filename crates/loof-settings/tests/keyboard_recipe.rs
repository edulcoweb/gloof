//! Automated keyboard run sheet: launches `loof-settings` without a core
//! on its demonstration snapshot, in a dedicated profile, with
//! `LOOF_SETTINGS_GPUI_KEYBOARD_SELFTEST`. The process goes through each section by keyboard alone
//! and writes a JSON report (see `src/keyboard/mod.rs`); the test fails if a step fails or if the
//! report is not complete.
//!
//! The test opens the Settings window on the desktop for a few minutes (the keys are sent inside
//! the process: no mouse, no system keystrokes). It is therefore `#[ignore]`: outside the usual
//! `cargo test`, and runs only on request: `cargo test -p
//! loof-settings --test keyboard_recipe -- --ignored`.
//!
//! By default it replays the quick part of the run sheet (the breadcrumb and the palette, the menus
//! and their Esc, Overview, the object lists and the Properties page of a Dock: enough to catch a
//! keyboard regression in a few minutes in debug). `LOOF_KEYBOARD_RECIPE=full` replays all the
//! sections (a few minutes in release).
#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(3_600);

#[test]
#[ignore = "opens the Settings window for minutes: on request only (--ignored)"]
fn every_rubric_is_reachable_and_operable_with_the_keyboard_alone() {
    let report: PathBuf =
        std::env::temp_dir().join(format!("loof-keyboard-recipe-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&report);
    let full = std::env::var("LOOF_KEYBOARD_RECIPE").is_ok_and(|value| value == "full");
    let mut command = Command::new(env!("CARGO_BIN_EXE_gloof-settings"));
    command
        .env("LOOF_PROFILE", "b13-keyboard-test")
        .env("LOOF_SETTINGS_GPUI_OFFLINE", "1")
        .env("LOOF_SETTINGS_GPUI_KEYBOARD_SELFTEST", &report);
    if !full {
        command
            .env("LOOF_SETTINGS_GPUI_KEYBOARD_ONLY", "chrome,menus,pages")
            .env(
                "LOOF_SETTINGS_GPUI_KEYBOARD_PAGE",
                "overview,lists,dock-properties",
            );
    }
    let mut child = command.spawn().expect("loof-settings starts");
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the keyboard recipe did not finish within {TIMEOUT:?}");
        }
        std::thread::sleep(Duration::from_millis(500));
    };
    let text = std::fs::read_to_string(&report).expect("the recipe wrote its report");
    let _ = std::fs::remove_file(&report);
    let json: serde_json::Value = serde_json::from_str(&text).expect("report is JSON");
    let failing: Vec<String> = json["steps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|step| step["ok"] != true)
        .map(|step| format!("{}: {}", step["name"], step["detail"]))
        .collect();
    assert_eq!(json["state"], "done", "the recipe did not complete");
    assert!(
        failing.is_empty(),
        "keyboard recipe failures:\n{}",
        failing.join("\n")
    );
    assert!(status.success(), "exit status {status}");
}
