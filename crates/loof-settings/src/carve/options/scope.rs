//! Who a change of the page reaches: one scope for the whole page of an object, the
//! configuration and the Theme alike. The model says what applies and what the row says
//! ([`loof_settings_model::object_page::PageScope`]); this file changes the scope of the
//! selection.
//!
//! No page has a selector: the object opened says the scope, and so does the way to a placed
//! module: from the page of the Docks it is the module in all the Docks, from a Dock the
//! module in that Dock, as the title says (`in all docks`, `in main_dock`). No sentence says it under the header any
//! more.

use gpui::Context;
use loof_settings_model::SettingsModel;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::options::Scope;

use crate::app::Shell;

/// The scope the writes of the page of `selection` go to: `Here` only when `This … only` is
/// chosen and there are others of the kind; `All` for anything that has no page of its own.
pub(crate) fn current(model: &SettingsModel, selection: &Selection) -> Scope {
    model
        .page_scope(selection)
        .map_or(Scope::All, |scope| scope.scope)
}

/// The scope the page of `object` writes by what it is: all the Docks for the page of the Docks, this
/// one for the page of a Dock. `None` where the way to the page says it (a placed module) or where
/// there is one scope only (a module type).
pub(crate) fn object_scope(object: &Object) -> Option<Scope> {
    match object {
        Object::Type { .. } => Some(Scope::All),
        Object::Instance { .. } => Some(Scope::Here),
        _ => None,
    }
}

impl Shell {
    /// The page of a Dock or a Bar is the page of all of them or of this one, as the column opens
    /// it: the object says the scope, and the page has no selector. A Dock reached at the
    /// other scope (`Open in…`, the search) takes the scope of its page at once. Nothing is written
    /// about it any more: the page and its marks say it.
    pub(crate) fn opt_sync_scope(&mut self, selection: &Selection, cx: &mut Context<Self>) {
        let Some(wanted) = object_scope(selection.object()) else {
            return;
        };
        if self.carve.selection().scope() != wanted && self.carve.selection_mut().set_scope(wanted)
        {
            self.look.after = None;
            cx.notify();
        }
    }

    /// The page writes for all the objects of the kind or for this one only, configuration and
    /// Theme alike. What the last gesture said belonged to the scope left.
    pub(crate) fn opt_set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        if self.carve.selection().scope() == scope {
            return;
        }
        if self.carve.selection_mut().set_scope(scope) {
            self.look.after = None;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::carve::Object;
    use loof_settings_model::nav::ObjectKind;

    #[test]
    fn a_page_with_nothing_to_choose_writes_all_of_its_kind() {
        let model = SettingsModel::new();
        let dock = Selection::new(Object::instance(ObjectKind::Dock, "main")).designated();
        // No configuration: no other Dock, so this one is all of them.
        assert_eq!(current(&model, &dock), Scope::All);
        assert_eq!(
            current(&model, &Selection::new(Object::Launcher)),
            Scope::All
        );
    }

    #[test]
    fn the_page_of_a_dock_says_its_scope_by_what_it_is() {
        assert_eq!(
            object_scope(&Object::Type {
                kind: ObjectKind::Dock
            }),
            Some(Scope::All)
        );
        assert_eq!(
            object_scope(&Object::instance(ObjectKind::Dock, "main")),
            Some(Scope::Here)
        );
        // The way to a placed module says its scope.
        assert_eq!(object_scope(&Object::Launcher), None);
    }
}
