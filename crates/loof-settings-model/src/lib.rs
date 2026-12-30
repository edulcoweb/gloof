//! Settings model without GPUI.
//!
//! The crate carries everything Settings knows how to do without displaying it: it produces
//! requests and consumes responses, with no view or network, and is tested with `cargo test`. The
//! cases of the JavaScript tests of the old Settings, since removed, served as the
//! parity oracle: the Rust tests take them over and are now the reference.
//!
//! Layers, bottom to top, with the JS file of the old Settings whose behavior they take over:
//!
//! | Module            | Role                                                             | JS reference |
//! | ----------------- | ---------------------------------------------------------------- | ------------ |
//! | [`registry`]      | the canonical registry received from the core, in owned and indexed types | `registry` of `settings.js` |
//! | [`engine`]        | generic engine: tree, resolution, inheritance, `when`, widgets by `kind`, macros, advanced editor, Compare | `theme-engine.js` |
//! | [`config_schema`] | configuration schema rebuilt from the registry                   | `configSchemaFromRegistry` |
//! | [`library`]       | installed Themes, active composition, cascade stack              | `themeLibrary`, `themeCascadeLayers` |
//! | [`drafts`]        | the three drafts (configuration, Theme, Effects) and the composition, with baseline, revision, conflict | `draft`, `appearanceDraft`, `effectsDraft` |
//! | [`layer_drafts`]  | the layers being edited, by identifier: a draft per layer written to, one started in the draft, none that is empty | — (new) |
//! | [`layer_mode`]    | the mode of an object: the layer its pages write, the generic for the session, start / put / rename / remove a layer | — (new) |
//! | [`effects`]       | Effects catalog, assignments, scope, parameters, overrides, validation, zone conflicts | Effects editor of `settings.js` |
//! | [`effect_tokens`] | Theme tokens an Effect parameter can reference, Custom or token source, validation | `effectThemeTokenEntries`, `effectThemeCustomValue` |
//! | [`cost`]          | cost of a change and sidebar entries (307)              | `pendingChanges()` |
//! | [`change_lines`]  | the before → after detail of pending changes (changes panel)     | `pendingChanges()` (labels) |
//! | [`chrome_tokens`] | palette and radii the active Theme overrides, for the Settings tokens | `applySavedAppearance` |
//! | [`config_diff`]   | comparison of the configuration with its baseline, per-entry restoration | `discardDraft` |
//! | [`save`]          | `settings.save` requests (full, live only) and responses         | `saveDraft` |
//! | [`route`]         | route (root, item, node), the current route, the old paths | `navigate`, `currentPage` |
//! | [`history`]       | the one history of the window, pages and steps of Carve, and the rules of `Previous`, `Next`, `Esc` and `‹` | — (new) |
//! | [`param_values`] | read and write a registry parameter in the draft that carries it, row state (produced default, modified) | `getValue`, `setValue` of the pages |
//! | [`validation`]   | deferred configuration validation (`settings.validate`, 220 ms, stale responses ignored) | `markDraftChanged`, `validateDraft` |
//! | [`modules_list`]  | the list of the modules: the catalog types by where they stand on the desktop, the siblings of a placed module | — (new) |
//! | [`nav`]           | the pages of Settings, badges, object instances     | `settings.html` (sidebar) |
//! | [`column`]        | the column of the full window: Home, Theme, the Bars, the Docks, Modules, Popups, Launcher, Library, System, Updates | — (new) |
//! | [`datetime`]      | date blocks of the date-time Module: free text, full format `%YYYY-%MM…`, preview | `shared/datetime.js` |
//! | [`objects`]       | Objects: instances, type defaults, composition, Module options, per-instance Effects | Status bars, Docks, Modules pages |
//! | [`options`]       | Carve's `Options` face and `Add`: scope, write target, the plan of rows, what can be added | — (new) |
//! | [`overview`]      | Overview: map of screens and placed objects, summary of the Theme, Effects and changes | Overview page |
//! | [`state`]         | [`SettingsModel`], which brings it all together                  | global state of `settings.js` |
//! | [`update`]        | the words, sizes and dates of the in-app update           | — (new) |
//! | [`release_notes`] | the release notes: their Markdown subset into blocks and spans, the folded preview | — (new) |
//! | [`theme_editor`]  | display data of the Theme editor: rail, simple flow, advanced list, Compare, palette | `themeTreeWorkspaceHtml`… |
//! | [`composition`]   | the composition of the desktop (the Theme and its layers), "Use as base" | — (new) |
//! | [`all_settings`]  | `All settings`: the places, the rows of a place, `Why this value`, the `Layers` view, `Your changes` by layer | — (new) |
//! | [`about`]         | which gloof is running: version and provenance of the Overview Updates card, Advanced › About rows | — (new) |
//! | [`perf_recipe`]  | the performance recipe of developer mode: phases, budgets, footprint maths, journal and summary | — (new) |
//! | [`recap`]        | the recap of the single Save: every pending change as a sentence with its scope, each uncheckable, and the partial save of the checked ones | — (new) |
//! | [`carve`]        | Carve's selection: object › part › state, the `Look` / `Options` face, its route and breadcrumb, the session that survives a compact ↔ full switch | — (new) |
//! | [`carve_pick`]   | Pick in Carve: the funnel levels of a desktop chain, what the shell outlines, `Tab` across objects, the drop of a module | — (new) |
//! | [`row_window`]    | the window of a row: blocks (one per subject) with their sentence, values and actions, for every ladder | — (new) |
//! | [`setup`]         | Setups: the sketch of a layout, the plan of a Try on (live part, layout offer), what Go back restores | — (new) |
//! | [`catalog`]       | the Library: cards, sheets, filters and immediate package actions | Themes, Effects, Modules catalogs of `settings.js` |
//!
//! The edited Theme and the active composition are two distinct states (compatibility guide R2):
//! [`drafts::ThemeDraft`] covers one document at a time, [`drafts::CompositionDraft`] carries the
//! base and the layers. The `composition` field of `settings.save` is added to the core by batch
//! B5; [`save::CompositionParams`] models it without depending on the core.

pub mod about;
pub mod activity;
pub mod all_settings;
pub mod carve;
pub mod carve_pick;
pub mod catalog;
pub mod change_lines;
pub mod chrome_tokens;
pub mod column;
pub mod composition;
pub mod config_diff;
pub mod config_load;
pub mod config_schema;
pub mod cost;
pub mod datetime;
pub mod drafts;
pub mod effect_tokens;
pub mod effects;
pub mod engine;
pub mod goto;
pub mod history;
pub mod inherit_mark;
pub mod layer_drafts;
pub mod layer_mode;
pub mod library;
pub mod licenses;
pub mod material_support;
pub mod module_desktop;
pub mod module_picker;
pub mod modules_list;
pub mod nav;
pub mod object_page;
pub mod objects;
pub mod options;
pub mod overview;
pub mod param_values;
pub mod perf_recipe;
pub mod recap;
pub mod registry;
pub mod release_notes;
pub mod repair;
pub mod route;
pub mod row_window;
pub mod save;
pub mod setup;
pub mod setup_contents;
pub mod state;
pub mod theme_editor;
pub mod theme_effects;
pub mod update;
pub mod updates;
pub mod validation;
pub mod your_changes;

pub use carve::{CarveSession, Face, Object, Reach, Selection};
pub use cost::{Cost, Entry, PendingChange, SaveLabel};
pub use engine::{EngineError, EngineResult, Values};
pub use param_values::{ConfigParamState, ParamError};
pub use recap::{Cluster, GroupState, Kept, Recap, RecapId, RecapItem, Row, SaveView};
pub use registry::Registry;
pub use route::{Element, Root, Route, Router};
pub use save::{EffectsPreviewParams, SaveOutcome, SaveRequest, SaveScope};
pub use state::{SettingsModel, Snapshot};
pub use validation::ConfigValidation;
