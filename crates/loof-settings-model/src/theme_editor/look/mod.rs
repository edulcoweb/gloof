//! The Look face of Carve, as data: how a Theme document reads.
//!
//! This is the model half of the Look face. The funnel, the recipe, `Applies to` (the levels), Why and the
//! gestures build on it; the GPUI row view draws a [`RowModel`]. Nothing here knows GPUI.
//!
//! | Module      | Content                                                                           |
//! | ----------- | --------------------------------------------------------------------------------- |
//! | [`source`]  | [`LookInput`] (the edited document in its composition) and [`provenance`]: who wrote a line |
//! | [`reading`] | [`read_value`]: a value in words, `Raised at 23%`, `Pill`, never raw CSS    |
//! | [`tiers`]   | [`Tier`] and [`tiers_of`]: `Small · Default · Large · Pill`                  |
//! | [`dead`]    | [`dead_lever`]: a setting with no effect here, and why            |
//! | [`row`]     | [`RowModel`] and [`build_row`]: one line of a short list or of Every value |
//! | [`reach`]   | [`ReachIndex`]: who refers to whom, composite expressions included                |
//! | [`recipe`]  | [`Recipe`]: the four decisions with their exceptions, and the objects             |
//! | [`scope`]   | [`ScopeView`]: the steps wider that keep a value, for `Move to …` in Why             |
//! | [`why`]     | [`Why`]: the answer, the chain and the one action of `Why this value`             |
//! | [`level`]   | the level a page writes (`Applies to`): the popups, and the layer mode of an object |
//! | [`draft`]   | [`SettingsModel::look_doc`]: the document a key is written in, the Theme or a layer |
//! | [`note`]    | [`InstanceNote`]: what a change of Theme says about the objects that keep a layer of their own |
//! | [`gesture`] | [`GestureLog`]: one property is one step, the sentence after a gesture, Undo      |
//! | [`every`]   | [`every_rows`]: `Every value`, every key of the selection with its source         |
//! | [`veil`]    | [`build_veil_row`]: the one line `Veil` for the three settings of the veil |
//!
//! # Performance
//!
//! [`LookInput`] is built once per change of the draft, the composition or the library (the view
//! caches it by draft version): its constructor merges the documents into the stacked values, one
//! pass over a few hundred keys. Every function after that works on one line and never resolves the
//! whole document; the cost of each is documented where it is defined. A view builds at most eight
//! rows per frame ([`build_rows`]) and caches them.

pub mod accent;
pub mod dead;
pub mod draft;
pub mod every;
pub mod gesture;
pub mod icon_treatment;
pub mod level;
pub mod module_icons;
pub mod note;
pub mod reach;
pub mod reading;
pub mod recipe;
pub mod row;
pub mod scope;
pub mod source;
pub mod system_icons;
pub mod tiers;
pub mod veil;
pub mod why;

pub use accent::{
    ACCENT, PLANES, STATUS, STEPS, TEXTS, accent_gives, contrast_alert, follows_accent, hand_steps,
    palette_sentence, same_color, status_match, status_writes, step_number,
};
pub use dead::{DeadReason, dead_lever, parent_of};
pub use draft::DocKey;
pub use every::{
    EveryChips, EveryItem, EveryRow, EveryView, FOUNDATIONS_ROOTS, FROM_THE_ACCENT,
    NOTHING_MATCHES, every_rows, every_rows_at, every_rows_in, every_rows_of_foundations,
    every_tree,
};
pub use gesture::{GestureLog, Place, Sentence, Touch, Undo};
pub use level::{
    Keeper, NarrowOf, ReachLevel, builtin_own_parent, feeds, keepers, level_key, level_of,
    links_to_parent, names_of, narrow_of, owned_at, popup_only, reach_levels, read_by,
};
pub use module_icons::{
    ICON_COLOR_REST, ICON_MODULES, ICON_ONLY, KeyWrite, ModuleIcon, PACK_ONLY,
    WINDOWS_KEEPS_ITS_BLUE, apply_writes, follow_foundations_again, has_icons_line, icon_color_key,
    icon_color_of, icon_keywords, is_icon_color, module_icon, module_icon_ops, module_icon_writes,
    page_writes, windows_keeps_its_blue,
};
pub use note::{InstanceNote, NoteKeeper};
pub use reach::{ReachIndex, references_in};
pub use reading::{AUTO, Reading, hex_of, read_value, reference_name};
pub use recipe::{
    Decision, DecisionKind, EXCEPTIONS_SHOWN, Exception, FRAME_BORDER_PARAMS, GlassGroup,
    LayerOnTop, Lever, OBJECTS, ObjectEntry, Recipe, TEXT_SIZE_PARAM, THEME_LEVERS, accent_writes,
    affected_places, density_writes, glass_groups, glass_rows, glass_writes, icons_writes,
    node_label, object_label, only_phrase, only_words, roundness_writes,
};
pub use row::{
    MetaSource, RowMark, RowMeta, RowModel, build_row, build_rows, row_label, unique_labels,
};
pub use scope::{ScopeRung, ScopeView, scope_of};
pub use source::{
    AliasSource, Author, LayerFacts, LookInput, Provenance, provenance, source_label,
};
pub use tiers::{Tier, TierOption, TierSet, has_tiers, tier_of, tiers_of};
pub use veil::{Veil, build_veil_row, veil_keys, veil_node_of, veil_under};
pub use why::{
    AS_IT_SHIPS, BrokenLink, RESET_TO_THE_THEME, RESET_TO_THE_THEME_DONE, Why, WhyAction, WhyCase,
    WhyLine, apply_move_to_parent, apply_why_action, link_of, theme_reset_of, why_of,
};

pub mod funnel;
pub use funnel::{
    Chips, ComposeBlock, DIFFERENT_ON_SOME, DOCK_WEARS_ITEMS, EffectLine, EveryScope, Funnel,
    FunnelCrumb, FunnelRow, FunnelView, HiddenNote, IN_A_DOCK, IN_A_STATUS_BAR, LayerBand, Lead,
    LevelSegment, LevelsView, MAX_ROWS, MODULE_SLOTS, OPEN_ITEMS, PartChip, SAME_EVERYWHERE,
    STATUS_BAR_ONLY, StateChip, WRITES_ALL_MODULES, counter_style_without, effects_footer,
    equal_writes, part_label, subtree_ids, written_in_theme,
};

use crate::carve::Selection;
use crate::state::SettingsModel;

impl SettingsModel {
    /// The document the page of `selection` reads: the Theme, as
    /// [`Self::look_input`] builds it, and in layer mode the layer of the object the page is in (the
    /// object, a module placed in it, or one of their parts). The draft is then the layer's document,
    /// the Theme below it and the layers that precede it.
    pub fn look_input_at(&self, selection: &Selection) -> LookInput<'_> {
        let host = crate::layer_mode::host_of(selection);
        let theme = self.look_input_reaching(
            selection.object().kind().map(|kind| kind.type_key()),
            host.as_ref().map(|host| host.instance.as_str()),
        );
        let Some(mode) = self.layer_mode(selection) else {
            return theme;
        };
        let facts = LayerFacts {
            id: mode.id.clone(),
            name: self.layer_name(&mode.id),
            kind: mode.host.kind,
            instance: mode.host.instance.clone(),
            own: self.layer_values(&mode.id).keys().cloned().collect(),
        };
        LookInput::for_layer(
            theme,
            self.layer_values(&mode.id),
            self.layer_saved_values(&mode.id),
            facts,
            &self.active_layers(),
        )
    }

    /// The edited Theme document, ready for the Look face: the draft, its saved baseline, the Theme
    /// it is a copy of, and the layers of the draft composition that sit above it.
    ///
    /// Cheap to call but not free (it merges the documents into the stacked values, see the module
    /// documentation): build it once per change and keep what is derived from it.
    ///
    /// It sees the layers that apply everywhere only: a layer aimed at some instances or a type is
    /// not the author of a value on a page that is not theirs ([`Self::look_input_at`]).
    pub fn look_input(&self) -> LookInput<'_> {
        self.look_input_reaching(None, None)
    }

    /// [`Self::look_input`] for the surface of type `kind` (`bar`, `dock`) and instance `instance`
    /// the page is on: the layers that reach it are the ones that can have written a value.
    fn look_input_reaching(&self, kind: Option<&str>, instance: Option<&str>) -> LookInput<'_> {
        let theme = self.theme();
        LookInput::new(self.registry(), theme.values(), theme.baseline_values())
            .with_document(
                self.library(),
                self.edited_document().map(|document| document.entry),
                theme.name(),
                &self.active_layers(),
                Some(self.layers()),
            )
            .with_reach(&self.layer_targets_table(), kind, instance)
    }
}
