//! Minimizing Carve without leaving it ([`Shell::hide_editor`]). No key and no button asks for it any
//! more: the `-` of the column gave way to the button that attaches it to the edge, and `H`
//! was unbound at the owner's review, since a column minimized by a key is as hard to call
//! back as one minimized by `-`. The action stays for the self-tests that play the minimized column.

use gpui::{Context, Window, actions};

use crate::app::Shell;

actions!(loof_settings, [HideEditor]);

/// The key context of Carve's root.
pub(crate) const CONTEXT: &str = "LoofCarve";

/// The listener of the action on Carve's root.
pub(crate) fn on_hide(shell: &mut Shell, _: &HideEditor, _: &mut Window, cx: &mut Context<Shell>) {
    // A modal dialog or the Add popup over the column has the keyboard: the editor is not hidden then.
    if shell.objects.manage.is_none() && shell.carve.options.add.is_none() {
        shell.hide_editor(cx);
    }
}
