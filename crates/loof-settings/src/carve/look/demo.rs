//! The Look face for the in-process captures (`LOOF_SETTINGS_GPUI_SHELL_DEMO=carve-look…`, with
//! `LOOF_SETTINGS_GPUI_OFFLINE=1`, `LOOF_SETTINGS_GPUI_OFFSCREEN=1` and
//! `LOOF_SETTINGS_GPUI_CAPTURE=<png>`), never active without them.
//!
//! The scenarios open Carve's compact window (`carve::demo`) on the Look face. The exceptions of the
//! recipe come from a Theme that writes values of its own: run them with
//! `LOOF_SETTINGS_GPUI_OFFLINE_THEME=crates/loof-core/tests/fixtures/bundled-themes/daylight.json`.
//!
//! | Scenario | What it shows |
//! | --- | --- |
//! | `carve-look` | the recipe, every decision closed |
//! | `carve-look-theme-modal` | `Change Theme` open over the recipe in the compact form: no desktop beside the cards, two columns of whole cards, the words of the Theme shown under them |
//! | `carve-look-no-bar` | the root of a desktop with no Status bar: `Status bars` and its `All` stay |
//! | `carve-look-no-bar-all` | `All Status bars` of that desktop, on the Look face (`carve-options-no-bar`: the Options face) |
//! | `carve-look-accent` | Accent open: `Picker`, `Custom`, the palette, `Status colors` with its switch, its exceptions |
//! | `carve-look-accent-wallpaper` | Accent open, the wallpaper having given three colors: they start the line of choice, before `Picker` and `Custom` |
//! | `carve-look-palette-hand` / `-why` | Palette open, an accent chosen and `300` set by hand: the `Unlink` glyph before its number, the disc; then Why on it, `Follow the accent again` |
//! | `carve-look-palette-accent` | the same, then another accent: the whole scale regenerated, `300 regenerated too · Undo` |
//! | `carve-look-palette-plane` / `-plane-why` | Surface lighter: the alert `Muted text reads at 3.7:1 on Surface, under 4.5:1`; then Why on Surface, `Use the default` |
//! | `carve-look-palette-all` | `All settings` at the root: Foundations' keys, `⛓ the accent` in From |
//! | `carve-look-glass-why-surface` | Material open, its `Background color` at Accent 700: the hint `Surface`, Why with `Follow Surface again` |
//! | `carve-look-frame` / `-density` / `-glass` | the other three controls |
//! | `carve-look-glass-why` | Material open, `Why this value` on its `Background color`: hung under the line, the page does not move |
//! | `carve-look-glass-custom` / `-glass-neon` / `-glass-lens` | Material on Custom Glass: its plain lines, `Lens` and `Grain` folded, `Neon contours` and `Chromatic motion` off; then Neon contours on with its settings; then `Lens` unfolded |
//! | `carve-look-glass-motion` / `-glass-motion-three` | Material on Custom Glass with `Chromatic motion` on: its `Motion patterns` chips with one pattern chosen, then three (`Orbit`, `Flow`, `Depth`) |
//! | `carve-look-icons` / `-icons-modal` / `-icons-modal-fluent` | `Icons` on Lucide, Network and CPU keeping their own pack (Phosphor, Fluent); then the icon modal open on it, pack purpose, with its `Exceptions` |
//! | `carve-look-module-icons` / `-module-icons-modal` / `-module-icons-modal-free` | the Network's page with its `Icons` line on Foundations' Lucide; then the module's icon modal searching `wifi`; then a free Phosphor icon chosen, the footer saying the price |
//! | `carve-look-system-menu-icons` / `-own` / `-hidden` | the System menu's page on Lucide: `Icons`, `Icon color`, the `Actions` group; with a Fluent button and a free icon for Lock, the window of the line of Lock open; with `Show icons` off |
//! | `carve-look-system-menu-icons-modal` / `-modal-free` | the button's modal: the pinned `Foundations`, the four packs as rows, the drawings of gloof; then `Gloofy` chosen, the note saying the actions stay on Lucide |
//! | `carve-look-system-menu-action-modal` / `-modal-free` | the modal of Lock: the role of each pack first, the menu on the right; then a free Lucide key chosen |
//! | `carve-look-start-icons` / `-start-icons-modal` / `-modal-free` | Start's page, never inherited; its modal with the three drawings first; then `Windows` chosen |
//! | `carve-look-datetime-icons` / `-modal` / `-modal-clock` | Date & time's `Icons` line on `None`; its modal, `None` first then the suggestions; a Lucide clock chosen |
//! | `carve-look-media-icons-modal` / `carve-look-weather-icons-modal-dock` | Media's modal, its packs only, Phosphor chosen; Weather's shown in a Dock, Fluent chosen |
//! | `carve-look-dock` | the inspector of the Dock, the strip of its modules at the head |
//! | `carve-look-picker` | the colour picker of the Dock's Background tint, open |
//! | `carve-look-veil` / `-veil-glass` | the line `Veil` with its picker open, `Strength` and `Depth` in place of the alpha: on the Dock's Background, and in the Material of the recipe (the Shared background). The Theme is put on Acrylic when its material has no veil |
//! | `carve-look-dock-effects` | the same, with the list of the Effects open over the footer |
//! | `carve-look-popups-apart` | Liquid off on the Flyouts alone: the ring of its line, its bubble with `Open in Flyouts` |
//! | `carve-look-effect-edit` / `-effect-edit-all` / `-popups-effect-edit` | `Edit` on an Effect: its page, arriving on `Enabled` for main-dock alone, for every Dock, from the Popups |
//! | `carve-look-popups-effects` / `-flyout-effects` | the Popups, then the Flyout's page, with the list of the Effects open over the footer |
//! | `carve-look-instance-effects` / `-off` | a given Dock: the list of the Effects with a switch each; one off here |
//! | `carve-look-items` | Dock › Items, with its States |
//! | `carve-look-attention` | the state Attention |
//! | `carve-look-flyout` | Popups › Flyout, which goes down a second time |
//! | `carve-look-move` | `Why` with its `Move to …` action |
//! | `carve-look-why` | the window of a row that was set by hand |
//! | `carve-look-theme-reset-why` / `-shipped` / `-after` | the Theme of the demonstration shipped with the Flyout's glass grain at 50%: Why on the user's saved 82% with `Reset to the Theme`; Why on 50%, without it; the page after the action, 50% and one unsaved change |
//! | `carve-look-after` | a row just after its gesture: the sentence and its Undo |
//! | `carve-look-during` | a gesture in progress: the status line of the footer |
//! | `carve-look-every` / `-every-filtered` / `-every-empty` | `Every value`, filtered, nothing found |
//! | `carve-look-all-config` | `All settings` on the main Dock, its `Minimum thickness` selected: `Why this value` holds the hint of the setting |
//! | `carve-look-jump` | a jump to a setting no object holds: the root, `Every value`, filtered, the line marked |
//! | `carve-look-instance` | a Dock with no layer: `Only main-dock` in the fixed line, nothing written |
//! | `carve-look-instance-after` | a gesture at the parent: its sentence and `Undo` |
//! | `carve-look-instance-own` | the Dock in its layer with a value of its own: the band `Layer main-dock`, the tab, the disc and the hint `All Docks` |
//! | `carve-look-instance-why` | `Why` in the layer: `Follow All Docks` and `Move to All Docks` |
//! | `carve-look-instance-review` | a change of Theme with a Dock that has a layer: the band and `Review` |
//! | `carve-look-instance-changed` | what `Review` opens: the layer, `All`, filtered on `Changed` |
//! | `carve-look-layer-sheet` | the sheet `Layer`: its name, where it applies, how much it holds, `Remove from composition` |
//! | `carve-look-layer-armed` | the same, after the first press of `Remove from composition` on a started layer: `Discard it?` |
//! | `carve-look-layers` / `-layers-open` / `-layers-armed` / `-layers-why` | `All settings › Layers`: the Theme, a layer, the own look of the Dock; the look unfolded; its `Delete` asked once; `Why this value` on its value |
//! | `carve-look-layer-keeps` | a Dock with a layer, its page on `All docks`: the page writes the Theme, the Dock keeps its layer |
//! | `carve-look-layer-module` | `Applications` of that Dock, for this Dock only: the lines written in the layer carry the hint `All Docks` |
//! | `carve-look-flyout-after` | the Flyout after a gesture at `All popups` (the page on `All popups`, which offers no `Flyout instead` any more) |
//! | `carve-look-geometry` | a setting set on each popup: `Geometry is set on each popup` |
//! | `carve-look-chip` / `-chip-bat` / `-chip-applications` | `Shared by all modules` (its `Radius`, `Padding` and `Hover color`, the part `Chip` `In a Bar` with its switch in its title, folded while off, `On a Dock, a module wears the tile of Items.` · `Open Items`, and the note on `Only`), the chip of the Battery (the phrase says `Status bar only`), and the chip part of Applications (its fold does) |
//! | `carve-look-slots` | a Status bar with `Module slots` unfolded: `Writes All modules.`, then `Text size`, `Radius`, `Padding`, `Hover color`, then the part `Chip` with its switch in its title |
//! | `carve-look-items-open` | a Dock with `Items` unfolded: its first lines, `Hover color` among them |
//! | `carve-look-sides-split` / `-sides-modal` | the Bar's `Border width` with one side at 1 px: the shared control off and reading `0 · 0 · 1 · 0 px`, the button `Set each side` lit in `info`; then its modal, a line per side, `Make all sides equal` on the left and `Done` |
//! | `carve-look-radius-segments` / `-corners-modal` | a Dock with a `Radius` on a step and the Items' on `Custom`, the strip of drawn corners then the pencil of `Custom` on the line, with the slider and its field always after the strip, off on the Dock's step and on on the Items' `Custom` (under the strip when the line is narrow); then the Bar's `Radius` modal, a line per corner with its own strip |
//! | `carve-look-broken` / `-broken-why` | the Daylight Bar (run with Daylight): `Material` and `Background color` carry the `Unlink` hint at rest, the phrase says `glass doesn't follow Shared background`; then Why on `Material`, the focus on `Follow Shared background again` |
//! | `carve-look-popups-overlay-all` / `-popups-overlay-own` | the Overlay, whose radius default differs from All popups: `All popups` with the window on the radius (a Kept block offering `Make Overlay use this value`), then the Overlay level with the same row Own (`Reset to All popups`) |
//! | `carve-look-popups-overlay-reset` / `-popups-all-reset` | the Overlay given back the value of `All popups` and saved: the window of the Overlay radius, then that of `All popups`, with no mark, no Own block and no Kept block |
//! | `carve-look-popups-flyout-own` / `-popups-all-kept` | Popups at the `Flyout` level with its radius written, the row window open on it (Own, Unsaved); then `All popups` with the window on the radius the Flyout keeps (a Kept block) |
//! | `carve-look-tip-rest` | `All docks › Background` with every state of a row: `Material` set here and saved, `Veil` set here and not saved after its gesture, `Grain opacity` kept by `main-dock`, the other rows following `Shared background`; no window open |
//! | `carve-look-tip-linked` / `-tip-own` / `-tip-own-linked` / `-tip-unsaved` / `-tip-ring` | the same page with the window of one row open in the pane (the scenarios keep their `tip` names for the scripts): `Tint color` (follows only, the Linked block), `Material` (set here, the Own block), `Veil` saved (Own, the rest Linked), `Veil` not saved after its gesture (Own with no action, the Unsaved block and its `Undo`), `Grain opacity` (the Kept block, kept by `main-dock`) |
//! | `carve-look-tip-theme` / `-tip-theme-changed` | the page of the Theme, Material open, with the same states: the window of `Veil`, whose Kept sign says all the Docks keep their own; then `Background color` written and not saved: the Unsaved block and its `Undo` |
//! | `carve-look-tip-popups` / `-tip-popups-rest` | Popups › Background with the material of all the popups written and not saved: the window of `Material` open (the Unlinked block with no action, the Unsaved block and its `Undo`), `Background color` on its Linked sign; then the page with no window |
//!
//! The open Material (`carve-look-glass`) is the other page of the instance work. Light and dark are the Theme the shell is run with:
//! `LOOF_SETTINGS_GPUI_OFFLINE_THEME=crates/loof-core/tests/fixtures/bundled-themes/daylight.json`
//! or `…/gloof.json`.

use gpui::{Context, Window};
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::layer_mode::Host;
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::theme_editor::look::{DecisionKind, WhyAction};
use serde_json::{Value, json};

use crate::app::Shell;

/// The setting `Reset to the Theme` is shown on: the Flyout's glass grain, on the page of the
/// Popups, whose rows open `Why this value` (the pages of an object and of the Theme have the mark
/// instead).
pub(crate) const RESET_KEY: &str = "surfaces.flyout.background.grain.opacity";
/// What the Theme of the demonstration ships for it once [`ship_theme`] made it a shipped Theme.
pub(crate) const SHIPPED_OPACITY: &str = "0.5";

/// The page `Reset to the Theme` is shown on: Popups › Flyout › Background.
pub(crate) fn reset_page() -> Selection {
    let mut selection = Selection::new(Object::Popups);
    selection.descend_part("surfaces.flyout.background");
    selection
}

/// The active Theme of the demonstration as gloof would ship it: `provenance: bundled`, its
/// values with `shipped` written in them as its original, and with `saved` (else `shipped`) as its
/// saved document, so that `Reset to the Theme` has something to compare with. The Theme draft is
/// loaded again from it; nothing is saved.
pub(crate) fn ship_theme(shell: &mut Shell, shipped: &[(&str, &str)], saved: &[(&str, &str)]) {
    let Some(library) = shell.settings.library().cloned() else {
        return;
    };
    let Some(active) = library.active_theme.clone() else {
        return;
    };
    let themes: Vec<Value> = library
        .themes
        .iter()
        .map(|entry| {
            let mut values = entry.values.clone();
            let mut document = json!({
                "id": entry.id,
                "name": entry.name,
                "kind": entry.kind,
                "revision": entry.revision,
            });
            if entry.id == active {
                for (key, value) in shipped {
                    values.insert((*key).to_owned(), (*value).to_owned());
                }
                document["provenance"] = json!({ "source": "bundled" });
                document["original"] = json!({ "name": entry.name, "values": values });
                for (key, value) in saved {
                    values.insert((*key).to_owned(), (*value).to_owned());
                }
            }
            document["values"] = json!(values);
            document
        })
        .collect();
    let appearance = json!({
        "available": true,
        "revision": "offline-demo",
        "values": {},
        "material_support": crate::offline::demo_material_support(),
        "library": {
            "active_theme": active,
            "active_layers": library.active_layers,
            "layer_targets": library.layer_targets,
            "themes": themes,
            "stack": [],
            "composed_values": {}
        }
    });
    if let Err(error) = shell.settings.adopt_appearance(&appearance, Some(&active)) {
        eprintln!("[settings] demo: the shipped Theme was not adopted: {error}");
    }
}

const OPACITY: &str = "dock.background.grain.opacity";
const TRAY_GAP: &str = "dock.modules.tray.gap";
const MAIN: &str = "main-dock";
const COMMON_OPACITY: &str = "surfaces.common.background.grain.opacity";
const MATERIAL: &str = "shell.background.material";
/// The first line the open Material draws.
const GLASS_COLOR: &str = "shell.background.color";
/// The material of the Status bar, which Daylight writes `off`.
const BAR_MATERIAL: &str = "bar.background.material";

/// The accent the palette scenarios choose.
const PALETTE_ACCENT: &str = "#e78b84";
const STEP_300: &str = "palette.primary.300";
const SURFACE: &str = "palette.plane.surface";

/// An accent chosen as a wallpaper swatch chooses it: the scale and, when they match, the statuses.
fn choose_accent(shell: &mut Shell, anchor: &str, cx: &mut Context<Shell>) {
    let with_status = shell.look_status_match();
    shell.look_decide(
        super::DecisionWrite::Accent {
            anchor: anchor.to_owned(),
            with_status,
        },
        true,
        cx,
    );
}

/// `main-dock`: in its layer when it has one.
fn main_dock() -> Selection {
    Selection::new(Object::instance(ObjectKind::Dock, MAIN))
}

/// The layer of `main-dock`, started in the draft and holding one value: nothing is saved.
fn start_main_layer(shell: &mut Shell, cx: &mut Context<Shell>) {
    let host = Host::new(ObjectKind::Dock, MAIN);
    if shell.settings.object_layer(&host).is_none() {
        shell.settings.start_layer(&host);
    }
    // The layer is written for this Dock only.
    shell.carve.select(main_dock().designated());
    shell.look_write(OPACITY, "0.7", cx);
    shell.look_commit(OPACITY, cx);
    shell.look.after = None;
}

/// The color of the Dock's veil: the row `Veil` stands for it and its two numbers.
const VEIL_COLOR: &str = "dock.background.veil.color";

/// `All docks`, its `Background` unfolded.
fn all_docks_background() -> Selection {
    let mut selection = Selection::new(Object::Type {
        kind: ObjectKind::Dock,
    });
    selection.descend_part("dock.background");
    selection
}

/// The draft of the Theme as a document: what a Save would write.
pub(crate) fn theme_document(shell: &Shell) -> loof_settings_model::drafts::ThemeDocument {
    let draft = shell.settings.theme();
    loof_settings_model::drafts::ThemeDocument {
        id: draft.document_id().map(str::to_owned),
        revision: draft.revision().map(str::to_owned),
        values: draft.values().clone(),
        name: draft.name().to_owned(),
        description: draft.description().to_owned(),
    }
}

/// `document` becomes the Theme, saved: nothing of it is a change.
pub(crate) fn load_theme(shell: &mut Shell, document: loof_settings_model::drafts::ThemeDocument) {
    *shell.settings.theme_mut() = loof_settings_model::drafts::ThemeDraft::load(document);
}

/// The draft of the Theme becomes its saved state: what a Save leaves.
pub(crate) fn settle_theme(shell: &mut Shell) {
    let document = theme_document(shell);
    load_theme(shell, document);
}

/// The states of the rows of `All docks › Background`: the Theme on Acrylic and the Dock on
/// Thin (`Material` set here, saved), `main-dock` keeping its own grain (`Grain opacity` kept), then
/// the veil's color written after its gesture (`Veil` set here, saved when `settle`, else not saved
/// and with its `Undo`).
fn tip_states(shell: &mut Shell, settle: bool, cx: &mut Context<Shell>) {
    let page = shell.carve.selection().clone();
    shell.look_write(MATERIAL, "acrylic", cx);
    shell.look_commit(MATERIAL, cx);
    shell.look_write("dock.background.material", "thin", cx);
    shell.look_commit("dock.background.material", cx);
    start_main_layer(shell, cx);
    shell.carve.select(page);
    settle_theme(shell);
    shell.look_write(VEIL_COLOR, "#3a2a40", cx);
    shell.look_commit(VEIL_COLOR, cx);
    if settle {
        settle_theme(shell);
        shell.look.after = None;
    }
}

/// The Dock, as the recipe opens it.
fn dock(shell: &Shell) -> Selection {
    shell.look_object_selection("dock")
}

/// Puts the shell on the scenario `name`. `true` if `name` is one of the Look face's.
pub fn apply(shell: &mut Shell, name: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
    let Some(scenario) = name
        .strip_prefix("carve-look")
        .filter(|rest| rest.is_empty() || rest.starts_with('-'))
    else {
        return false;
    };
    let scenario = scenario.trim_start_matches('-');
    crate::carve::demo::apply(shell, "carve", window, cx);
    tall_if_requested(shell, cx);
    linked_soon(shell, cx);
    let selection = match scenario {
        "dock" | "dock-effects" | "after" | "during" | "every" | "every-filtered"
        | "every-empty" => dock(shell),
        "instance-effects"
        | "instance-effects-off"
        | "effect-edit"
        | "effect-edit-all"
        | "effect-edit-own"
        | "effect-edit-kept" => Selection::new(Object::instance(ObjectKind::Dock, "main-dock")),
        // The popovers hang from a row, which has to be in view: those of the Background, and the
        // Tray's (a part of the module, `Size` in a Dock).
        "theme-reset-why" | "theme-reset-shipped" | "theme-reset-after" => reset_page(),
        "scope" | "why" | "picker" | "veil" | "focus-mark" | "focus-why" => {
            if matches!(scenario, "why" | "focus-mark" | "focus-why") {
                let mut selection = Selection::new(Object::module_type("systray"));
                selection.descend_part("dock.modules.tray");
                selection
            } else {
                let mut selection = dock(shell);
                selection.descend_part("dock.background");
                selection
            }
        }
        "items" | "attention" => {
            let mut selection = dock(shell);
            selection.descend_part("dock.items");
            if scenario == "attention" {
                selection.descend_state("attention");
            }
            selection
        }
        // The pages of the Popups and of a Status bar, side by side for their ink.
        // The page `Effects` of the column, its rows as the Library shows them.
        "effects-root" => Selection::new(Object::Effects),
        "popups" | "popups-effects" | "popups-effect-edit" | "popups-apart" | "popups-review" => {
            Selection::new(Object::Popups)
        }
        // The line `Flyout` of the sidebar: the Popups at the level of the Flyouts.
        "popups-flyout" | "popups-flyout-apart" | "popups-flyout-geometry" => {
            Selection::new(Object::Popups)
                .with_reach(loof_settings_model::carve::Reach::narrow("flyout"))
        }
        // The Flyout's own page, its Effects list open.
        "flyout-effects" => {
            let mut selection = Selection::new(Object::Popups);
            selection.descend_part("surfaces.flyout");
            selection
        }
        "bar" => shell.look_object_selection("bar"),
        "flyout" => {
            let mut selection = Selection::new(Object::Popups);
            selection.descend_part("surfaces.flyout");
            selection
        }
        "flyout-after" => {
            let mut selection = Selection::new(Object::Popups);
            selection.descend_part("surfaces.flyout.background");
            selection
        }
        "geometry" => {
            let mut selection = Selection::new(Object::Popups);
            selection.descend_part("surfaces.flyout.geometry");
            selection
        }
        "instance-after" => {
            let mut selection = main_dock();
            selection.descend_part("dock.background");
            selection
        }
        "layer-module" => Selection::new(Object::module(
            ObjectKind::Dock,
            MAIN,
            loof_settings_model::objects::Zone::Center,
            0,
            "applications",
        )),
        "launcher" | "launcher-after" => Selection::new(Object::Launcher),
        "launcher-items" | "launcher-hover" => {
            let mut selection = Selection::new(Object::Launcher);
            selection.descend_part("launcher.items");
            if scenario == "launcher-hover" {
                selection.descend_state("hover");
            }
            selection
        }
        "no-bar-all" => Selection::new(Object::Type {
            kind: ObjectKind::StatusBar,
        }),
        "chip" => Selection::new(Object::AllModules),
        // A Status bar and a Dock, with one part unfolded (the parts open are read once, below).
        "slots" | "broken" | "broken-why" => shell.look_object_selection("bar"),
        "items-open" | "radius-segments" => dock(shell),
        // The Bar's `Frame`, where `Border width` and `Radius` are blocks of four members.
        "sides-split" | "sides-modal" | "corners-modal" => {
            let mut selection = shell.look_object_selection("bar");
            selection.descend_part("bar.frame");
            selection
        }
        "chip-bat" => Selection::new(Object::module_type("bat")),
        // The Network's page, with its `Icons` line.
        "module-icons" | "module-icons-modal" | "module-icons-modal-free" | "module-icons-why" => {
            Selection::new(Object::module_type("net"))
        }
        // The System menu's page and its modals, and Start's.
        "system-menu-icons"
        | "system-menu-icons-own"
        | "system-menu-icons-hidden"
        | "system-menu-icons-modal"
        | "system-menu-icons-modal-free"
        | "system-menu-action-modal"
        | "system-menu-action-modal-free" => Selection::new(Object::module_type("system_menu")),
        "start-icons" | "start-icons-modal" | "start-icons-modal-free" => {
            Selection::new(Object::module_type("start"))
        }
        // Date & time, Media and Weather with their `Icons` line.
        "datetime-icons" | "datetime-icons-modal" | "datetime-icons-modal-clock" => {
            Selection::new(Object::module_type("datetime"))
        }
        "media-icons-modal" => Selection::new(Object::module_type("media")),
        "weather-icons-modal-dock" => Selection::new(Object::module_type("weather")),
        "chip-applications" => Selection::new(Object::module_type("applications")),
        // The Icons part of Applications: `Opacity when not open`.
        "applications-icons" => {
            let mut selection = Selection::new(Object::module_type("applications"));
            selection.descend_part("modules.applications.icons");
            selection
        }
        "focus-word" => {
            let mut selection = main_dock();
            selection.descend_part("dock.background");
            selection
        }
        "instance" | "instance-review" | "instance-own" | "instance-why" | "instance-changed"
        | "layer-sheet" | "layer-armed" | "layer-keeps" => main_dock(),
        "tip-rest" | "tip-linked" | "tip-own" | "tip-own-linked" | "tip-unsaved" | "tip-ring" => {
            all_docks_background()
        }
        "tip-popups" | "tip-popups-rest" => reset_page(),
        "popups-flyout-own"
        | "popups-all-kept"
        | "popups-overlay-all"
        | "popups-overlay-own"
        | "popups-overlay-reset"
        | "popups-all-reset" => Selection::new(Object::Popups),
        _ => Selection::root(),
    };
    shell.carve.select(selection);
    // The part unfolded in the object, as the preference would have kept it.
    if let Some(parts) = match scenario {
        "slots" => Some(vec!["modules.common"]),
        "items-open" => Some(vec!["dock.items"]),
        "radius-segments" => Some(vec!["dock.frame", "dock.items"]),
        _ => None,
    } {
        shell.look.parts_loaded = true;
        shell.look.open_parts = parts.into_iter().map(str::to_owned).collect();
    }
    match scenario {
        "accent" => shell.look.open = Some(DecisionKind::Accent),
        // Accent open with the three colors of a wallpaper found, before `Picker` and `Custom`.
        "accent-wallpaper" => {
            shell.look.open = Some(DecisionKind::Accent);
            shell.look.wallpaper =
                super::wallpaper::WallpaperColors::with_colors(&["#1f9da6", "#e87a1e", "#5b4bd6"]);
        }
        // Palette: an accent chosen, its 300 set by hand; Why; another accent; a plane;
        // All settings.
        "palette-hand" | "palette-why" | "palette-accent" | "palette-all" => {
            shell.look.open = Some(DecisionKind::Accent);
            choose_accent(shell, PALETTE_ACCENT, cx);
            shell.look_write(STEP_300, "#ffc46b", cx);
            shell.look_commit(STEP_300, cx);
            shell.look.after = None;
            match scenario {
                "palette-why" => {
                    shell.row_window_follow(crate::carve::row_window::real::look_row_id(STEP_300));
                }
                "palette-accent" => choose_accent(shell, "#6fb3a3", cx),
                "palette-all" => shell.look_set_all(true, cx),
                _ => {}
            }
        }
        "palette-plane" | "palette-plane-why" => {
            shell.look.open = Some(DecisionKind::Accent);
            shell.look_write(SURFACE, "#323642", cx);
            shell.look_commit(SURFACE, cx);
            shell.look.after = None;
            if scenario == "palette-plane-why" {
                shell.row_window_follow(crate::carve::row_window::real::look_row_id(SURFACE));
            }
        }
        // The shared background color at Accent 700: Surface is set in Foundations now.
        "glass-why-surface" => {
            shell.look.open = Some(DecisionKind::Material);
            shell.look_write(
                GLASS_COLOR,
                "color-mix(in srgb, {palette.primary.700} calc({material.opacity} * 100%), transparent)",
                cx,
            );
            shell.look_commit(GLASS_COLOR, cx);
            shell.look.after = None;
            shell.row_window_follow(crate::carve::row_window::real::look_row_id(GLASS_COLOR));
        }
        "frame" => shell.look.open = Some(DecisionKind::Frame),
        "density" => shell.look.open = Some(DecisionKind::Density),
        "glass" => shell.look.open = Some(DecisionKind::Material),
        // Why on a line of the open Material: hung under its line, nothing moves above it.
        "glass-why" => {
            shell.look.open = Some(DecisionKind::Material);
            shell.row_window_follow(crate::carve::row_window::real::look_row_id(GLASS_COLOR));
        }
        // Custom Glass: its plain lines, `Lens` and `Grain` folded, the stages off; then Neon
        // contours on, its settings under its switch; then `Lens` unfolded.
        "glass-custom" | "glass-neon" | "glass-lens" => {
            for (id, value) in std::iter::once((MATERIAL, "custom-glass"))
                .chain((scenario == "glass-neon").then_some(("shell.neon.enabled", "1")))
            {
                shell.look_write(id, value, cx);
                shell.look_commit(id, cx);
            }
            shell.look.after = None;
            shell.look.open = Some(DecisionKind::Material);
            if scenario == "glass-lens" {
                shell
                    .look
                    .glass_open
                    .insert("shell.background.custom-glass");
            }
        }
        // Chromatic motion on, its `Motion patterns` chips: one pattern, then three.
        "glass-motion" | "glass-motion-three" => {
            let three = (scenario == "glass-motion-three")
                .then_some(("shell.chromatic-motion.pattern", "orbit,flow,depth"));
            for (id, value) in [
                (MATERIAL, "custom-glass"),
                ("shell.chromatic-motion.enabled", "1"),
            ]
            .into_iter()
            .chain(three)
            {
                shell.look_write(id, value, cx);
                shell.look_commit(id, cx);
            }
            shell.look.after = None;
            shell.look.open = Some(DecisionKind::Material);
        }
        // The Icons decision on Lucide, two modules with a pack of their own; then its modal.
        "icons" | "icons-modal" | "icons-modal-fluent" => {
            // The Fluent capture leaves the Network on Foundations, so that its stand-in shows.
            let net =
                (scenario != "icons-modal-fluent").then_some(("modules.net.icon.pack", "phosphor"));
            for (id, value) in [
                ("icons.pack", "lucide"),
                ("modules.cpu.icon.pack", "fluent"),
            ]
            .into_iter()
            .chain(net)
            {
                shell.look_write(id, value, cx);
                shell.look_commit(id, cx);
            }
            shell.look.after = None;
            if scenario != "icons" {
                shell.look_icons_open(cx);
            }
            // Fluent chosen in the modal: its every state, Ethernet drawn with its plug.
            if scenario == "icons-modal-fluent" {
                shell.look_icons_pick("fluent", cx);
            }
        }
        // The Network's `Icons` line on Foundations' Lucide; then its modal, searching `wifi`; then a
        // free Phosphor icon chosen, so that the footer says the price of leaving Foundations.
        "module-icons" | "module-icons-modal" | "module-icons-modal-free" | "module-icons-why" => {
            shell.look_write("icons.pack", "lucide", cx);
            shell.look_commit("icons.pack", cx);
            shell.look.after = None;
            // The window of the line, on a Network that has its own icon: `Reset to Theme`.
            if scenario == "module-icons-why" {
                shell.look_write("modules.net.icon", "phosphor:wifi-high", cx);
                shell.look_commit("modules.net.icon", cx);
                shell.look.after = None;
                shell.row_window_follow("rw-icons-net".into());
            }
            if !matches!(scenario, "module-icons" | "module-icons-why") {
                shell.look_module_icons_open("net", false, window, cx);
                if let Some(modal) = shell.look.module_icons.as_ref() {
                    modal
                        .search
                        .clone()
                        .update(cx, |input, cx| input.set_value("wifi", cx));
                }
            }
            if scenario == "module-icons-modal-free" {
                shell.look_module_icons_pick("icon:phosphor:wifi-high", cx);
            }
        }
        // The System menu's page on Lucide: the button, `Icon color`, the five actions. `-own`:
        // a Fluent pack for the button and a free icon for Lock, the window of its line open; `-hidden`: `Show
        // icons` off. Then the button's modal, the Lock's, and Start's, each with a free icon chosen
        // in the `-free` one.
        "system-menu-icons"
        | "system-menu-icons-own"
        | "system-menu-icons-hidden"
        | "system-menu-icons-modal"
        | "system-menu-icons-modal-free"
        | "system-menu-action-modal"
        | "system-menu-action-modal-free"
        | "start-icons"
        | "start-icons-modal"
        | "start-icons-modal-free" => {
            use super::module_icons::Target;
            shell.look_write("icons.pack", "lucide", cx);
            shell.look_commit("icons.pack", cx);
            shell.look.after = None;
            if scenario == "system-menu-icons-own" {
                for (id, value) in [
                    ("modules.system-menu.icon.pack", "fluent"),
                    ("modules.system-menu.action-icon.lock", "lucide:key"),
                ] {
                    shell.look_write(id, value, cx);
                    shell.look_commit(id, cx);
                }
                shell.look.after = None;
                shell.row_window_follow("rw-icons-lock".into());
            }
            if scenario == "system-menu-icons-hidden" {
                shell.obj_write_field(
                    &loof_settings_model::options::Target::ModuleDefaults("system_menu".to_owned()),
                    "icons",
                    Some(serde_json::json!(false)),
                    cx,
                );
            }
            let target = match scenario {
                s if s.starts_with("system-menu-icons-modal") => Some(Target::SystemMenu),
                s if s.starts_with("system-menu-action-modal") => Some(Target::Action("lock")),
                s if s.starts_with("start-icons-modal") => Some(Target::Start),
                _ => None,
            };
            if let Some(target) = target {
                shell.look_icons_open_target(target, false, window, cx);
                let chosen = match scenario {
                    "system-menu-icons-modal-free" => Some("icon:gloof:gloofy"),
                    "system-menu-action-modal-free" => Some("icon:lucide:key"),
                    "start-icons-modal-free" => Some("icon:gloof:windows"),
                    _ => None,
                };
                if let Some(id) = chosen {
                    shell.look_module_icons_pick(id, cx);
                }
            }
        }
        // Date & time: its `Icons` line on `None`; its modal, `None` first then the suggestions; a
        // clock chosen.
        "datetime-icons" | "datetime-icons-modal" | "datetime-icons-modal-clock" => {
            if scenario != "datetime-icons" {
                shell.look_module_icons_open("datetime", false, window, cx);
            }
            if scenario == "datetime-icons-modal-clock" {
                shell.look_module_icons_pick("icon:lucide:clock", cx);
            }
        }
        // Media's modal, its packs only, Phosphor chosen; Weather's, shown in a Dock, Fluent chosen.
        "media-icons-modal" | "weather-icons-modal-dock" => {
            let (kind, dock, pack) = if scenario == "media-icons-modal" {
                ("media", false, "pack:phosphor")
            } else {
                ("weather", true, "pack:fluent")
            };
            shell.look_module_icons_open(kind, dock, window, cx);
            shell.look_module_icons_pick(pack, cx);
        }
        "picker" => shell.theme_ui.demo_open_picker = Some("dock.background.color".to_owned()),
        // The veil only shows with Acrylic or Thin: the Theme gets one when it has neither.
        "veil" | "veil-glass" => {
            let material = shell.settings.look_input().effective(MATERIAL);
            if !matches!(material.as_deref(), Some("acrylic" | "thin")) {
                shell.look_write(MATERIAL, "acrylic", cx);
                shell.look_commit(MATERIAL, cx);
                shell.look.after = None;
            }
            let object = if scenario == "veil" {
                "dock"
            } else {
                shell.look.open = Some(DecisionKind::Material);
                "shell"
            };
            shell.theme_ui.demo_open_picker = Some(format!("{object}.background.veil.color"));
        }
        "move" => {
            shell.look_write(OPACITY, "0.82", cx);
            shell.look_commit(OPACITY, cx);
            shell.look.after = None;
            shell.row_window_follow(crate::carve::row_window::real::look_row_id(OPACITY));
        }
        // `Reset to the Theme`: the Theme of the demonstration as gloof would ship it, the
        // Flyout's glass grain at 50%, saved by the user at 82% (Why offers the action) or left at
        // 50% (it does not); then the action pressed: 50% again, one unsaved change, `Undo` on the
        // row.
        "theme-reset-why" | "theme-reset-shipped" | "theme-reset-after" => {
            let saved: &[(&str, &str)] = if scenario == "theme-reset-shipped" {
                &[]
            } else {
                &[(RESET_KEY, "0.82")]
            };
            ship_theme(shell, &[(RESET_KEY, SHIPPED_OPACITY)], saved);
            if scenario == "theme-reset-after" {
                let action = shell
                    .settings
                    .why_at(&reset_page(), RESET_KEY)
                    .and_then(|why| {
                        why.actions
                            .into_iter()
                            .find(|action| matches!(action, WhyAction::ResetToTheme { .. }))
                    });
                if let Some(action) = action {
                    shell.look_why_action(RESET_KEY, &action, cx);
                }
            } else {
                // The window is the row's: the page is the Flyout's own, where the row stands.
                let mut at_flyout = reset_page();
                at_flyout.set_reach(loof_settings_model::carve::Reach::narrow("flyout"));
                shell.carve.select(at_flyout);
                shell.row_window_follow(crate::carve::row_window::real::look_row_id(RESET_KEY));
            }
        }
        "why" => {
            shell.look_write(TRAY_GAP, "5px", cx);
            shell.look_commit(TRAY_GAP, cx);
            shell.look.after = None;
            shell.row_window_follow(crate::carve::row_window::real::look_row_id(TRAY_GAP));
        }
        // The keyboard on a written row: the focus walks by `Tab` to the mark (`focus-mark`),
        // then to the word that acts (`focus-word`); `focus-why` is `Enter` on the mark.
        "focus-mark" | "focus-why" => {
            shell.look_write(TRAY_GAP, "5px", cx);
            shell.look_commit(TRAY_GAP, cx);
            shell.look.after = None;
            if scenario == "focus-why" {
                shell.row_window_follow(crate::carve::row_window::real::look_row_id(TRAY_GAP));
            } else {
                tab_to_mark(shell, TRAY_GAP, false, cx);
            }
        }
        // A row of the layer of `main-dock`, which follows its parent again from Why: the
        // stop after its name.
        "focus-word" => {
            let page = shell.carve.selection().clone();
            start_main_layer(shell, cx);
            shell.carve.select(page.designated());
            tab_to_mark(shell, OPACITY, true, cx);
        }
        // The Daylight Bar: Why on the material, as a click on its hint opens it.
        "broken-why" => {
            shell.row_window_follow(crate::carve::row_window::real::look_row_id(BAR_MATERIAL));
        }
        // A block whose sides differ: one side has a border. Its modal open, or the page.
        "sides-split" | "sides-modal" => {
            for (id, value) in [
                ("bar.frame.border.width.top", "0px"),
                ("bar.frame.border.width.right", "0px"),
                ("bar.frame.border.width.bottom", "1px"),
                ("bar.frame.border.width.left", "0px"),
            ] {
                shell.look_write(id, value, cx);
                shell.look_commit(id, cx);
            }
            shell.look.after = None;
            if scenario == "sides-modal" {
                let opener = cx.focus_handle();
                shell.look_sides_open("bar.frame.border.width.top".to_owned(), opener, cx);
            }
        }
        // The strip of a `Radius`: the Items' on a free length, the Dock's on the step it follows.
        "radius-segments" => {
            shell.look_write("dock.items.radius", "6px", cx);
            shell.look_commit("dock.items.radius", cx);
            shell.look.after = None;
        }
        // The corners of the Bar: the first on a step, the others free; each line has its strip.
        "corners-modal" => {
            let first = "bar.frame.radius.top-left";
            shell.look_write(first, "{shape.radius-lg}", cx);
            shell.look_commit(first, cx);
            shell.look.after = None;
            let opener = cx.focus_handle();
            shell.look_sides_open(first.to_owned(), opener, cx);
        }
        "dock-effects" | "instance-effects" | "popups-effects" | "flyout-effects"
        | "popups-flyout" => {
            shell.look.open_parts = crate::carve::look::load_open_parts();
            shell.look.parts_loaded = true;
            shell.look.open_parts.insert("effects".to_owned());
        }
        // What only the Flyouts have, on their page.
        "popups-flyout-geometry" => {
            shell.look.open_parts = crate::carve::look::load_open_parts();
            shell.look.parts_loaded = true;
            shell
                .look
                .open_parts
                .insert("surfaces.flyout.geometry".to_owned());
        }
        // `Edit` on an Effect of the page: the page of the Effect, `Enabled` arriving.
        "effect-edit" => {
            shell.look_edit_effect("gloof-dock-app-response", cx);
        }
        // The same page at the level of every Dock: the Theme, said as such.
        "effect-edit-all" => {
            shell.look_edit_effect("gloof-dock-app-response", cx);
            shell.carve.place.effect_only = false;
        }
        // Launch set to Pulse for main-dock alone: the row wears the dot on the page at the
        // level of main-dock, and the ring at the level of every Dock.
        "effect-edit-own" | "effect-edit-kept" => {
            shell.look_edit_effect("gloof-dock-app-response", cx);
            shell.edit_effects(cx, |edit| {
                edit.set_override("gloof-dock-app-response", "main-dock", true);
                edit.set_parameter(
                    "gloof-dock-app-response",
                    Some("main-dock"),
                    "launch",
                    serde_json::json!("pulse"),
                );
            });
            if scenario == "effect-edit-kept" {
                shell.carve.place.effect_only = false;
            }
        }
        // Liquid on every popup but the Flyouts: the line of all the popups wears the ring.
        // No band says so.
        "popups-apart" | "popups-flyout-apart" | "popups-review" => {
            use loof_settings_model::theme_effects::SwitchPlace;
            use loof_style::popup_motion::PresentationKind;
            shell.look.open_parts = crate::carve::look::load_open_parts();
            shell.look.parts_loaded = true;
            shell.look.open_parts.insert("effects".to_owned());
            shell.edit_effects(cx, |edit| {
                edit.set_effect_enabled("gloof-liquid", true);
                edit.switch_here("gloof-liquid", SwitchPlace::Popups(None), true);
                edit.switch_here(
                    "gloof-liquid",
                    SwitchPlace::Popups(Some(PresentationKind::Flyout)),
                    false,
                );
            });
            // `Open in Flyouts` of the bubble: the page of the Flyouts, the line of Liquid arriving.
            if scenario == "popups-review" {
                shell.look_open_popup(PresentationKind::Flyout, "gloof-liquid", cx);
            }
        }
        // Liquid edited from the page of the Popups: the Theme's settings, said as such.
        "popups-effect-edit" => {
            shell.look_edit_effect("gloof-liquid", cx);
        }
        // The magnification switched off for this Dock only (its row says so, the switch is off).
        "instance-effects-off" => {
            shell.look.open_parts = crate::carve::look::load_open_parts();
            shell.look.parts_loaded = true;
            shell.look.open_parts.insert("effects".to_owned());
            shell.look_set_effect_here(
                ObjectKind::Dock,
                "main-dock",
                "gloof-dock-organic-motion",
                false,
                cx,
            );
        }
        "after" => {
            shell.look_write(OPACITY, "0.82", cx);
            shell.look_commit(OPACITY, cx);
        }
        "during" => shell.look_write(OPACITY, "0.82", cx),
        "instance-after" => {
            shell.look_write(OPACITY, "0.82", cx);
            shell.look_commit(OPACITY, cx);
        }
        "instance-own" | "instance-why" | "instance-review" | "instance-changed" => {
            // The layer of the object, as a draft: nothing is saved.
            let page = shell.carve.selection().clone();
            start_main_layer(shell, cx);
            shell.carve.select(page.designated());
            match scenario {
                "instance-why" => {
                    shell.row_window_follow(crate::carve::row_window::real::look_row_id(OPACITY))
                }
                "instance-review" => {
                    // A layer of the demonstration: a change of composition.
                    shell.settings.composition_mut().add_layer("wide-dock");
                }
                // What `Review` opens: the object in its layer, `All`, `Changed`.
                "instance-changed" => shell.look_review_instance(main_dock().designated(), cx),
                _ => {}
            }
        }
        "layer-sheet" | "layer-armed" => {
            start_main_layer(shell, cx);
            let layer = shell
                .settings
                .object_layer(&Host::new(ObjectKind::Dock, MAIN))
                .unwrap_or_default();
            shell.look_open_sheet(&layer, cx);
            if scenario == "layer-armed" {
                shell.look_sheet_remove(cx);
            }
        }
        "layer-keeps" => {
            start_main_layer(shell, cx);
            shell.look_use_generic(cx);
        }
        // `All settings › Layers`: the Theme, a layer of the Library and the own look of the
        // Dock; with the look unfolded, its `Delete` asked once, or `Why this value` on its value.
        "layers" | "layers-open" | "layers-armed" | "layers-why" => {
            start_main_layer(shell, cx);
            shell.settings.composition_mut().add_layer("wide-dock");
            let own = shell
                .settings
                .object_layer(&Host::new(ObjectKind::Dock, MAIN))
                .unwrap_or_default();
            shell.all_open_layers((scenario != "layers").then(|| own.clone()), cx);
            match scenario {
                "layers-armed" => shell.all_delete_layer(&own, cx),
                "layers-why" => shell.all_focus_layer_value(Some(own), OPACITY, cx),
                _ => {}
            }
        }
        "layer-module" => {
            let page = shell.carve.selection().clone();
            start_main_layer(shell, cx);
            shell.carve.select(page.designated());
        }
        // The Launcher set apart from the Flyout it borrows: its corners, its tint, its selection.
        "launcher-after" => {
            for (id, value) in [
                ("launcher.frame.radius", "6px"),
                ("launcher.background.color", "#14161c"),
                ("launcher.items.selected-background", "#3a2a40"),
            ] {
                shell.look_write(id, value, cx);
                shell.look_commit(id, cx);
            }
            shell.look.after = None;
        }
        "flyout-after" => {
            shell.look_write(COMMON_OPACITY, "0.4", cx);
            shell.look_commit(COMMON_OPACITY, cx);
        }
        // No Status bar left in the draft: the root still has its section, and `All` to edit.
        "no-bar" | "no-bar-all" => shell.obj_edit_config(
            |config, _| {
                if let Some(surfaces) = config
                    .get_mut("surface")
                    .and_then(serde_json::Value::as_array_mut)
                {
                    surfaces.retain(|surface| surface["type"] != "bar");
                }
            },
            cx,
        ),
        // `All settings` on the main Dock with its `Minimum thickness` selected: the row of the
        // configuration, and the hint of the setting in `Why this value`.
        "all-config" => {
            shell.carve.select(main_dock().designated());
            let place =
                loof_settings_model::all_settings::Place::of_selection(shell.carve.selection());
            shell.all_open(place, Some("dock.thickness".to_owned()), cx);
        }
        // Every state a row of `All docks` can be in, and the bubble of one of them pinned.
        "tip-rest" | "tip-linked" | "tip-own" | "tip-own-linked" | "tip-unsaved" | "tip-ring" => {
            tip_states(shell, scenario == "tip-own-linked", cx);
            let row = match scenario {
                "tip-linked" => Some("dock.background.color"),
                "tip-own" => Some("dock.background.material"),
                "tip-own-linked" | "tip-unsaved" => Some(VEIL_COLOR),
                "tip-ring" => Some(OPACITY),
                _ => None,
            };
            if let Some(row) = row {
                shell.row_window_follow(crate::carve::row_window::real::look_row_id(row));
            }
        }
        // The page of the Theme: the same states, Material open; its `Background
        // color` follows another setting, then is written and not saved.
        "tip-theme" | "tip-theme-changed" => {
            tip_states(shell, true, cx);
            shell.carve.select(Selection::root());
            shell.look.open = Some(DecisionKind::Material);
            // At rest the ring of `Veil` (all the Docks keep their own veil color); changed, the
            // open link of `Background color`.
            let row = if scenario == "tip-theme-changed" {
                shell.look_write(GLASS_COLOR, "#20242c", cx);
                shell.look_commit(GLASS_COLOR, cx);
                GLASS_COLOR
            } else {
                "shell.background.veil.color"
            };
            shell.row_window_follow(crate::carve::row_window::real::look_row_id(row));
        }
        // Popups: the material of all the popups written and not saved, its bubble
        // pinned; `Background color` still follows Shared background.
        "tip-popups" | "tip-popups-rest" => {
            let material = "surfaces.common.background.material";
            shell.look_write(material, "thin", cx);
            shell.look_commit(material, cx);
            if scenario == "tip-popups" {
                shell.row_window_follow(crate::carve::row_window::real::look_row_id(material));
            }
        }
        // The Popups ladder: the Flyout writes its own radius (saved first, then changed
        // again, so the row is Own and Unsaved at the Flyout); `All popups` then shows the Flyout
        // keeping its value, one Kept block.
        "popups-flyout-own" | "popups-all-kept" => {
            const FLYOUT_RADIUS: &str = "surfaces.flyout.frame.radius";
            const COMMON_RADIUS: &str = "surfaces.common.frame.radius";
            let mut at_flyout = Selection::new(Object::Popups);
            at_flyout.set_reach(loof_settings_model::carve::Reach::narrow("flyout"));
            at_flyout.descend_part("surfaces.flyout.frame");
            shell.carve.select(at_flyout);
            shell.look_write(FLYOUT_RADIUS, "8px", cx);
            shell.look_commit(FLYOUT_RADIUS, cx);
            if scenario == "popups-all-kept" {
                let mut at_parent = Selection::new(Object::Popups);
                at_parent.descend_part("surfaces.flyout.frame");
                shell.carve.select(at_parent);
                shell.row_window_follow(crate::carve::row_window::real::look_row_id(COMMON_RADIUS));
            } else {
                shell.row_window_follow(crate::carve::row_window::real::look_row_id(FLYOUT_RADIUS));
            }
        }
        // The Overlay has a default of its own for the radius: `All popups` offers `Make
        // Overlay use this value`, and the Overlay tab says Own with `Reset to All popups`.
        "popups-overlay-all" | "popups-overlay-own" => {
            const COMMON_RADIUS: &str = "surfaces.common.frame.radius";
            const OVERLAY_RADIUS: &str = "surfaces.overlay.frame.radius";
            let mut at = Selection::new(Object::Popups);
            at.descend_part("surfaces.overlay.frame");
            if scenario == "popups-overlay-own" {
                at.set_reach(loof_settings_model::carve::Reach::narrow("overlay"));
            }
            shell.carve.select(at);
            let row = if scenario == "popups-overlay-own" {
                OVERLAY_RADIUS
            } else {
                COMMON_RADIUS
            };
            shell.row_window_follow(crate::carve::row_window::real::look_row_id(row));
        }
        // The Overlay given back the value of `All popups`, saved: the Theme as saved writes
        // the pure link, so the Overlay follows and nothing is kept or unsaved anywhere.
        "popups-overlay-reset" | "popups-all-reset" => {
            const COMMON_RADIUS: &str = "surfaces.common.frame.radius";
            const OVERLAY_RADIUS: &str = "surfaces.overlay.frame.radius";
            ship_theme(
                shell,
                &[],
                &[(OVERLAY_RADIUS, "{surfaces.common.frame.radius}")],
            );
            let mut at = Selection::new(Object::Popups);
            at.descend_part("surfaces.overlay.frame");
            let row = if scenario == "popups-overlay-reset" {
                at.set_reach(loof_settings_model::carve::Reach::narrow("overlay"));
                OVERLAY_RADIUS
            } else {
                COMMON_RADIUS
            };
            shell.carve.select(at);
            shell.row_window_follow(crate::carve::row_window::real::look_row_id(row));
        }
        // `Change Theme` over the recipe: in the compact form the desktop is left out.
        "theme-modal" => shell.look_theme_modal_open(None, cx),
        "every" => shell.look.every.open = Some(shell.carve.selection().clone()),
        // A jump from `Go to…` to a setting no object holds: the root, the whole Theme filtered on
        // the label, the line marked (it stays marked: no timer here).
        "jump" => {
            shell.look_open_every("Background color", None, cx);
            shell.look.every.flash = Some(super::EveryFlash {
                key: "shell.background.color".to_owned(),
                since: std::time::Instant::now(),
                reveal: true,
            });
        }
        "every-filtered" | "every-empty" => {
            shell.look.every.open = Some(shell.carve.selection().clone());
            let filter = shell.look_filter_field(cx);
            let text = if scenario == "every-empty" {
                "zzz"
            } else {
                "opacity"
            };
            filter.update(cx, |input, cx| input.set_value_at_start(text, cx));
        }
        _ => {}
    }
    cx.notify();
    true
}

/// `LOOF_SETTINGS_GPUI_CARVE_LOOK_HEIGHT=<px>`: the capture window is made taller than Carve's 560 px
/// once it has taken its compact size, so that a whole face shows without scrolling (the width
/// stays 400 px).
fn tall_if_requested(shell: &Shell, cx: &mut Context<Shell>) {
    let Some(height) = std::env::var("LOOF_SETTINGS_GPUI_CARVE_LOOK_HEIGHT")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
    else {
        return;
    };
    let handle = shell.window;
    cx.spawn(async move |_, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1_600))
            .await;
        let Some(handle) = handle.downcast::<Shell>() else {
            return;
        };
        let Ok((hwnd, scale)) = handle.update(cx, |shell, window, _| {
            (shell.frame.hwnd(), window.scale_factor())
        }) else {
            return;
        };
        // `LOOF_SETTINGS_GPUI_CARVE_OPTIONS_WIDTH=<px>` narrows the column (its minimum is 480).
        let width = std::env::var("LOOF_SETTINGS_GPUI_CARVE_OPTIONS_WIDTH")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(crate::frame::COMPACT_SIZE.0);
        crate::frame::resize_client(hwnd, (width, height), scale);
    })
    .detach();
}

/// There is no core offline, and the shell says so in a banner that takes a fifth of the window: the
/// scenarios draw the face as it is with the link up (the same trick as `carve-recap`), after the
/// window has taken its own size.
fn linked_soon(shell: &Shell, cx: &mut Context<Shell>) {
    let handle = shell.window;
    cx.spawn(async move |_, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(1_000))
            .await;
        let Some(handle) = handle.downcast::<Shell>() else {
            return;
        };
        let _ = handle.update(cx, |shell, _, cx| {
            shell.conn.link = crate::model::Link::Connected;
            cx.notify();
        });
    })
    .detach();
}

/// `Tab` from the window until the row of the Tray's gap holds the focus, then once more for its
/// action word: what the keyboard does, played where the capture can see the ring.
fn tab_to_mark(shell: &Shell, row: &'static str, one_more: bool, cx: &mut Context<Shell>) {
    let handle = shell.window;
    cx.spawn(async move |_, cx| {
        let step = std::time::Duration::from_millis(150);
        cx.background_executor()
            .timer(std::time::Duration::from_millis(700))
            .await;
        let Some(handle) = handle.downcast::<Shell>() else {
            return;
        };
        let _ = handle.update(cx, |shell, window, _| window.focus(&shell.root_focus));
        for _ in 0..60 {
            let _ = handle.update(cx, |_, window, _| window.focus_next());
            cx.background_executor().timer(step).await;
            let reached = handle
                .update(cx, |shell, _, _| {
                    shell.look.focused_row.as_deref() == Some(row)
                })
                .unwrap_or(false);
            if reached {
                if one_more {
                    cx.background_executor().timer(step * 4).await;
                    let _ = handle.update(cx, |_, window, _| window.focus_next());
                }
                return;
            }
        }
    })
    .detach();
}
