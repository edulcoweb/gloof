//! The edit of a control of a Theme value: Carve's Look writes it, any other caller (the list
//! editors of an Effect) goes through the parameter edit.

use crate::app::Shell;
use gpui::Context;

impl Shell {
    /// A control of a value changed: Carve's Look writes it as a gesture, otherwise it is a
    /// parameter of the Effect being edited.
    pub(crate) fn theme_edit_control(&mut self, id: &str, raw: &str, cx: &mut Context<Self>) {
        if self.look_active() {
            return self.look_write(id, raw, cx);
        }
        self.edit_param(id, raw, cx);
    }
}
