//! The shell at the keyboard: the wordmark is the first stop and returns to Home,
//! each entry of the column is reached in the sidebar (Tab to its entry, Enter or Space; a section
//! title is one stop, its `+`), Ctrl+B folds the sidebar, the Ctrl K palette opens a page by
//! keyboard, the focus goes around the window and comes back (Shift+Tab reverses), then each page
//! is swept.

use loof_settings_model::column::{Line, Target};
use loof_settings_model::route::{Element, LibraryTab, Route};

use super::Run;

/// The wordmark is the first stop; Enter there returns to Home. Then each root is reached in the
/// sidebar: the wordmark, then the roots in order, so the entry of rank `n` is the `n + 2`th stop;
/// Enter or Space opens it.
pub(crate) async fn navigation(run: &mut Run<'_>) {
    run.reset(Route::new(Element::Advanced)).await;
    run.key("tab").await;
    run.key("enter").await;
    let home = run.with(|shell, _, _| {
        matches!(
            shell.settings.router().current().element(),
            Element::Overview
        )
    });
    run.check(
        "wordmark: the first Tab stop, Enter opens Home",
        home,
        format!("Home reached {home}"),
    );

    // Each line of the column is one stop, and the heading of a section two: itself, then its `+`.
    let lines = run.with(|shell, _, _| shell.column_lines());
    let mut failures = Vec::new();
    let mut additions = 0;
    for (index, line) in lines.iter().enumerate() {
        let position = index + additions + 2;
        if matches!(line, Line::Section { .. }) {
            additions += 1;
        }
        let Some(target) = line.target() else {
            continue;
        };
        for key in ["enter", "space"] {
            // From a page that is not the target, so that arriving is a visible change.
            let away = match &target {
                Target::Page(route) if matches!(route.element(), Element::Advanced) => {
                    Route::new(Element::Overview)
                }
                _ => Route::new(Element::Advanced),
            };
            run.reset(away).await;
            run.keys("tab", position).await;
            run.key(key).await;
            let reached = run.with(|shell, _, _| match &target {
                Target::Page(route) => {
                    !shell.on_carve_page()
                        && route.element().root()
                            == shell.settings.router().current().element().root()
                }
                // `Layers` is a screen over the root of the editor.
                Target::Editor(loof_settings_model::carve::Object::Composition) => {
                    shell.on_carve_page() && shell.look.all.open.is_some()
                }
                Target::Editor(object) => {
                    shell.on_carve_page()
                        && shell.look.all.open.is_none()
                        && shell.carve.selection().object() == object
                }
                Target::Popup(key) => {
                    shell.on_carve_page()
                        && shell.carve.selection().object()
                            == &loof_settings_model::carve::Object::Popups
                        && *shell.carve.selection().reach()
                            == loof_settings_model::carve::Reach::narrow(key.clone())
                }
            });
            if !reached {
                failures.push(format!("{} with {key}", line.id()));
            }
        }
    }
    let entries = lines
        .iter()
        .filter(|line| !matches!(line, Line::Section { .. }))
        .count();
    run.check(
        "sidebar: every entry of the column is reached with Tab, then Enter or Space",
        failures.is_empty(),
        format!("{entries} entries, failures: {failures:?}"),
    );

    // Ctrl+B folds the sidebar and unfolds it, anywhere in the window.
    run.reset(Route::new(Element::Overview)).await;
    let before = run.with(|shell, _, _| shell.sidebar_collapsed);
    run.key("ctrl-b").await;
    let folded = run.with(|shell, _, _| shell.sidebar_collapsed);
    run.key("ctrl-b").await;
    let unfolded = run.with(|shell, _, _| !shell.sidebar_collapsed);
    run.check(
        "sidebar: Ctrl+B folds it and unfolds it",
        !before && folded && unfolded,
        format!("before {before}, folded {folded}, unfolded again {unfolded}"),
    );

    // Ctrl K opens the palette; with no text it lists the pages, Home first: ↓ Enter opens the
    // second (Library), Esc closes it without navigating.
    run.reset(Route::new(Element::Overview)).await;
    run.key("ctrl-k").await;
    let open = run.with(|shell, _, _| shell.goto.is_some());
    run.key("down").await;
    run.key("enter").await;
    let (closed, route) = run.with(|shell, _, _| {
        (
            shell.goto.is_none(),
            shell.settings.router().current().clone(),
        )
    });
    run.key("ctrl-k").await;
    run.key("escape").await;
    let (dismissed, stayed) = run.with(|shell, _, _| {
        (
            shell.goto.is_none(),
            shell.settings.router().current().clone(),
        )
    });
    let target = Route::new(Element::Library {
        tab: LibraryTab::Themes,
        item: None,
    });
    run.check(
        "palette: Ctrl K opens it, arrows and Enter open a page, Escape closes it",
        open && closed && route == target && dismissed && stayed == target,
        format!("opened {open}, chose {route:?}, escaped {dismissed} on {stayed:?}"),
    );

    // The focus goes around the whole shell and comes back (no trap), Shift+Tab reverses: at
    // least the wordmark, the lines of the column, the fold button and the Go to… field.
    run.reset(Route::new(Element::Overview)).await;
    let (_, total, looped) = run.walk_stops().await;
    let chrome_minimum = 1 + lines.len() + 1 + 1;
    run.check(
        "window: the focus ring covers the sidebar, the header and the page and loops",
        looped && total >= chrome_minimum,
        format!("{total} stops (at least {chrome_minimum}), looped {looped}"),
    );
}
