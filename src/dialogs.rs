//! Dialogs that have to be answered before the program goes on with its window (xdg-dialog).
//! Such a window hears nothing, so whoever wants to type into it types into the dialog.

use std::collections::BTreeMap;

use smithay::wayland::shell::xdg::ToplevelSurface;
use smithay::wayland::shell::xdg::dialog::XdgDialogHandler;

use crate::state::{Aura, with_role};

impl Aura {
    /// Has to be called when there is another dialog, or the same one belongs to another
    /// window.
    pub fn check_dialogs(&mut self) {
        let holds_up = |toplevel: &ToplevelSurface| {
            let parent = toplevel.parent().filter(|_| is_modal(toplevel))?;
            self.window_of(&parent)
        };
        let dialogs: BTreeMap<_, _> = (self.apps.iter())
            .filter_map(|(id, app)| Some((holds_up(app.toplevel()?)?, *id)))
            .collect();
        self.shell.set_dialogs(dialogs);
    }
}

/// Whether the program waits for an answer.
fn is_modal(toplevel: &ToplevelSurface) -> bool {
    with_role(toplevel, |role| role.modal).unwrap_or_default()
}

impl XdgDialogHandler for Aura {
    fn modal_changed(&mut self, _toplevel: ToplevelSurface, _is_modal: bool) {
        self.check_dialogs();
    }
}

smithay::delegate_xdg_dialog!(Aura);
