//! Icon treatment on the single ladder of an object and its modules.
//!
//! ```text
//! Dock › Appearance › Icon treatment      the rows of the object: `dock.app-icons.*`, for all its modules
//! Tray › Appearance › Icon treatment      the rows of the module in that object: `bar.modules.tray.icons.*`,
//!                                         which show the object's value until the module has its own
//! ```
//!
//! Nothing here is special: the rows are ordinary rows, the part is an ordinary part, and the mark is
//! the one of every row ([`crate::inherit_mark`]). The registry says how they relate: the default of
//! the variation of a module (`bar.modules.tray.icons.tint`) is the setting of its object
//! (`{bar.app-icons.tint}`), so the module follows its object until it holds a value, and the row of
//! the object wears the ring naming the modules that hold one
//! ([`crate::state::SettingsModel::module_keepers`]).
//!
//! Active window, a module of the Bar alone, has no variation: its root (`modules.active-window.icons.*`)
//! is the key the Bar reads, and its default is the Bar's setting. Its placed page edits it under the
//! Bar's scope like any other row.
//!
//! The page of a module type (`Defaults`) has no Icon treatment: a treatment belongs to the object a
//! module is placed in. This file only says which parts and keys are that treatment.

use crate::nav::ObjectKind;

/// The modules whose app icons a treatment recolors: their registry segment.
pub const MODULES: [&str; 3] = ["applications", "tray", "active-window"];

/// The two objects.
const OBJECTS: [ObjectKind; 2] = [ObjectKind::StatusBar, ObjectKind::Dock];

/// The id prefix of an object's Theme keys.
fn prefix(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Dock => "dock",
        _ => "bar",
    }
}

/// The part of a module's page that is its icon treatment: `modules.tray.icons` and
/// `modules.tray.adaptive-icon-contrast` are the Tray's.
pub fn is_treatment_part(node: &str) -> bool {
    MODULES.into_iter().any(|segment| {
        node == format!("modules.{segment}.icons")
            || node == format!("modules.{segment}.adaptive-icon-contrast")
    })
}

/// A key of an icon treatment, of an object or of a module: the page shows it in its part, never in
/// the short list above the parts. The idle opacity of Applications is not one.
pub fn is_treatment_key(id: &str) -> bool {
    if id.ends_with(".idle-opacity") {
        return false;
    }
    let object = OBJECTS.into_iter().any(|kind| {
        let object = prefix(kind);
        id.starts_with(&format!("{object}.app-icons."))
            || id.starts_with(&format!("{object}.adaptive-icon-contrast."))
    });
    object
        || MODULES.into_iter().any(|segment| {
            let own = [
                format!("modules.{segment}.icons."),
                format!("modules.{segment}.adaptive-icon-contrast."),
            ];
            own.iter().any(|prefix| id.starts_with(prefix.as_str()))
                || OBJECTS.into_iter().any(|kind| {
                    own.iter()
                        .any(|rest| id.starts_with(&format!("{}.{rest}", prefix(kind))))
                })
        })
}
