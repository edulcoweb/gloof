//! What the Theme editor leaves to Carve's Look, to the Library and to the page of an Effect: the
//! controls of a setting, the color picker and the composition gestures. The page of the Theme
//! itself is gone: Look edits the values (`carve/look`), the Library composes the desktop.
//!
//! The edited document is the model's Theme draft ([`SettingsModel`](loof_settings_model)): each
//! edit goes through the engine functions, changes the draft, and the live preview goes out through
//! `previews.rs` (coalesced).
//!
//! | File               | Role                                                                  |
//! | ------------------ | --------------------------------------------------------------------- |
//! | `mod.rs`           | [`ThemeUi`]: the UI state of the controls and of the picker           |
//! | `controls.rs`      | a setting's widget, chosen by the engine's descriptor                 |
//! | `picker.rs`        | the color picker of a setting: token, alpha, session of the draft     |
//! | `actions.rs`       | the edit of a control: Look writes it, an Effect takes it as a parameter |
//! | `composition.rs`   | the composition gestures, the rows and menus the Library shares      |
//! | `chips.rs`         | the activation of a chip, a link or a glyph button                    |

pub(crate) mod actions;
pub(crate) mod composition;
mod controls;
mod picker;

use std::collections::HashMap;
use std::rc::Rc;

use loof_gpui_kit::color_picker::PaletteColor;

// What Carve's Look rows reuse of the editor's controls (`carve::look::glue`).
pub(crate) use controls::{Control, decimals_for, switch_value, unit_of};
pub(crate) use picker::{TokenColour, read_token_alpha, stored_text};

/// The UI state of the controls: everything the model does not carry.
pub struct ThemeUi {
    /// The last "locked" state given to each field: it is rewritten only on change.
    pub locked_inputs: HashMap<String, bool>,
    /// The 19 Theme colors that the picker's list offers (`reference = true`), refreshed with the
    /// Look page (`look_refresh_colours`).
    pub colors: Rc<Vec<(String, PaletteColor)>>,
    /// Demonstrations and captures: this setting's picker opens at the first paint.
    pub demo_open_picker: Option<String>,
}

impl ThemeUi {
    pub fn new() -> Self {
        Self {
            locked_inputs: HashMap::new(),
            colors: Rc::new(Vec::new()),
            demo_open_picker: None,
        }
    }
}

impl Default for ThemeUi {
    fn default() -> Self {
        Self::new()
    }
}
