//! Esc in the layers: what opens by keyboard closes by keyboard, and the key closes the most recent
//! layer (the sheet of the Library; System has no drop-down list left to open a menu).

use loof_settings_model::route::{Element, LibraryTab, Route};

use super::{Run, Sig};

pub(crate) async fn run(run: &mut Run<'_>) {
    library_sheet(run).await;
}

impl Run<'_> {
    /// Activates the `position` stop of the `route` page (Enter), notes that `opened` is true,
    /// presses Esc and notes that `closed` is true. `refocus_body` simulates a click in an area
    /// without a control between the two (the focus falls on the page body).
    async fn escape_closes(
        &mut self,
        name: &str,
        route: Route,
        position: usize,
        opened: impl Fn(&Sig) -> bool,
        closed: impl Fn(&Sig) -> bool,
        refocus_body: bool,
    ) {
        self.reset(route).await;
        self.goto_stop(position).await;
        self.key("enter").await;
        let open = self.sig();
        if refocus_body {
            self.with(|shell, window, _| window.focus(&shell.body_focus));
            self.sleep(super::SETTLE).await;
        }
        self.key("escape").await;
        let after = self.sig();
        self.check(
            name,
            opened(&open) && closed(&after),
            format!(
                "opened {} ({:?}), after Escape closed {} ({:?})",
                opened(&open),
                open.flags,
                closed(&after),
                after.flags
            ),
        );
    }
}

async fn library_sheet(run: &mut Run<'_>) {
    let route = Route::new(Element::Library {
        tab: LibraryTab::Themes,
        item: None,
    });
    let Some(position) = run
        .find_stop(route.clone(), |_, effects| {
            effects.iter().any(|e| e.contains("item: Some"))
        })
        .await
    else {
        run.check(
            "Library sheet: a card opens with Enter",
            false,
            "no stop opens a sheet",
        );
        return;
    };
    let open = |sig: &Sig| sig.route.contains("item: Some");
    run.escape_closes(
        "Library sheet: Escape closes it",
        route.clone(),
        position,
        open,
        |sig| !open(sig),
        false,
    )
    .await;
    run.escape_closes(
        "Library sheet: Escape closes it even when the focus fell on the page body",
        route,
        position,
        open,
        |sig| !open(sig),
        true,
    )
    .await;
}
