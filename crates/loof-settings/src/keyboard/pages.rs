//! The sweep of each section and what is expected of it. The Objects pages (Status bars, Docks,
//! Module defaults) are gone with 4G1, and the Theme, Composition and Effects pages with 4G2: what
//! they edited is Carve's, which the run sheet keeps inert (it is the window's other mode,
//! `carve/options/selftest.rs` and `carve/look/selftest.rs` play its gestures).
//!
//! The expectations (`Expect`) look, among the page's Tab stops, for one whose activation produces the described effect: "<gesture> |
//! <effects>" (see `probe::Expect` and `Sig::effects`), the gesture being the one that made the
//! stop react (Enter, Space, `number` = the digit 9 then Enter; `list` = Down, Down, Enter;
//! `right`; `cards` = Right, Enter; `up`; `open+arrow` = Enter, wait, Right; `letter`).

use loof_settings_model::route::{Element, LibraryTab, Route};

use super::Run;
use super::probe::Expect;

pub(crate) async fn run(run: &mut Run<'_>) {
    // `LOOF_SETTINGS_GPUI_KEYBOARD_PAGE=advanced` sweeps only that page (tuning).
    let only = std::env::var("LOOF_SETTINGS_GPUI_KEYBOARD_PAGE").unwrap_or_default();
    let wants = |name: &str| only.is_empty() || only.split(',').any(|part| part.trim() == name);
    if wants("overview") {
        overview(run).await;
    }
    if wants("library") {
        library(run).await;
    }
    if wants("updates") {
        updates(run).await;
    }
    if wants("advanced") {
        advanced(run).await;
    }
}

/// Home is read-only: its controls only lead elsewhere. The two rows of the status
/// are Tab stops like the objects of the map: `gloof` opens Updates, `Windows` System, and so
/// are the four cards under the plan, which open the page `Theme`, `Layers` or the Library, `In use`. The
/// `Open System` of the banner, when the desktop is down, leads to System too.
async fn overview(run: &mut Run<'_>) {
    run.probe_page(
        "Home",
        Route::new(Element::Overview),
        &[
            Expect::new("the gloof row opens Updates", &["route -> Updates"]),
            Expect::new("the Windows row opens System", &["route -> Advanced"]),
            Expect::new(
                "the Theme card opens the Theme page",
                &["route -> editor Root"],
            ),
            // The card of the layers opens the `Layers` page through the Library, which stays inert
            // in the run sheet: not expected here. The next two open the Library, `In use`.
            Expect::new(
                "the Effects card opens the Effects in use",
                &["route -> Library { tab: Effects, item: None } [in-use]"],
            ),
            Expect::new(
                "the Modules card opens the Modules in use",
                &["route -> Library { tab: Modules, item: None } [in-use]"],
            ),
        ],
    )
    .await;
}

async fn library(run: &mut Run<'_>) {
    run.probe_page(
        "Library",
        Route::new(Element::Library {
            tab: LibraryTab::Themes,
            item: None,
        }),
        &[
            Expect::new("a tab opens its list", &["route -> Library { tab: Effects"]),
            Expect::new("a card opens its sheet", &["item: Some"]),
            // Customize opens Carve, which the run sheet keeps inert: no expectation.
        ],
    )
    .await;
    run.probe_page(
        "Library sheet",
        Route::new(Element::Library {
            tab: LibraryTab::Themes,
            item: Some("everforest".to_owned()),
        }),
        &[
            Expect::new(
                "the sheet's primary action answers",
                &["route -> Theme", "+toast"],
            ),
            Expect::new(
                "Delete arms with the first press",
                &["+library-delete-armed"],
            ),
        ],
    )
    .await;
}

/// Updates holds no setting: without a core in the offline session it shows no status, so the sweep
/// only looks for a keyboard trap.
async fn updates(run: &mut Run<'_>) {
    run.probe_page("Updates", Route::new(Element::Updates), &[])
        .await;
}

/// System shows one part at a time: the sweep goes through the first opening, with
/// Troubleshooting open, then through Windows, which holds the switch and the segment.
async fn advanced(run: &mut Run<'_>) {
    run.probe_page("System", Route::new(Element::Advanced), &[])
        .await;
    run.prepare = Some(|shell, cx| shell.pick_advanced_section("windows", None, cx));
    run.probe_page(
        "System Windows",
        Route::new(Element::Advanced),
        &[
            Expect::new(
                "a switch edits a setting",
                &["enter | pending  -> Advanced"],
            ),
            // A segment is one Tab stop that Right moves to the next choice (Enter and Space only
            // choose the one it is on): `right`, the gesture that made the stop react.
            Expect::new(
                "a segment edits a setting",
                &["right | pending  -> Advanced"],
            ),
        ],
    )
    .await;
    run.prepare = None;
}
