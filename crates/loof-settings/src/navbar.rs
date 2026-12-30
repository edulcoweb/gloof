//! The pieces of the old navigation header that other views still draw with. The
//! breadcrumb and the top bar are gone: the pages are in the sidebar (`chrome`), the header is a
//! title (`header`).
//!
//! What stays: the icon of each page, the neighbours the model reads from the shell ([`NavSource`]
//! for the Go to… palette) and the demonstration states of the palette.

use gpui::{Context, Window};
use loof_gpui_kit::icons::Icon;
use loof_settings_model::nav::{self, NavSource, ObjectKind};

use crate::app::{Labels, Shell};

/// The icon of a page, from its identifier.
pub fn nav_icon(id: &str) -> Option<Icon> {
    Some(match id {
        "overview" => Icon::NavOverview,
        // The editor and its composition: the nib of Carve, the layers of the composition.
        "carve" => Icon::Carve,
        "composition" | "layers" => Icon::Layers,
        "library" => Icon::NavLibrary,
        "status-bars" => Icon::NavStatusBars,
        "docks" => Icon::NavDocks,
        "launcher" => Icon::NavLauncher,
        "switcher" => Icon::NavSwitcher,
        "island" => Icon::NavIsland,
        "module-defaults" => Icon::NavModuleDefaults,
        "theme" => Icon::NavTheme,
        // The entries of the column that are pages of the editor.
        "modules" => Icon::NavPackage,
        "popups" => Icon::NavPopups,
        "effects" => Icon::NavEffects,
        "updates" => Icon::Download,
        "advanced" => Icon::NavAdvanced,
        _ => return None,
    })
}

/// The instances and Module types that the Go to… palette lists, from the Settings model.
impl NavSource for Labels<'_> {
    fn instances(&self, kind: ObjectKind) -> Vec<String> {
        nav::object_instances(self.0.config().draft(), kind)
    }

    fn instance_title(&self, kind: ObjectKind, name: &str) -> String {
        loof_settings_model::objects::instance_title_on(
            self.0.registry(),
            self.0.config().draft(),
            kind,
            name,
            self.1,
        )
    }

    fn module_types(&self) -> Vec<(String, String)> {
        self.0
            .config_schema()
            .modules
            .iter()
            .map(|module| (module.type_name.clone(), module.label.clone()))
            .collect()
    }
}

/// The palette demonstration states (`LOOF_SETTINGS_GPUI_SHELL_DEMO`, see `offline`): `goto`
/// (palette open) and `goto:<text>` (palette with this text).
pub fn apply_demo(shell: &mut Shell, name: &str, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(query) = name
        .strip_prefix("goto:")
        .or_else(|| (name == "goto").then_some(""))
    else {
        return;
    };
    shell.open_goto(window, cx);
    if let Some(goto) = &shell.goto
        && !query.is_empty()
    {
        goto.set_query(query, cx);
    }
}
