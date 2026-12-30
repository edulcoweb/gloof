//! The icon modal for the System menu and Start: three purposes of the
//! kit's [`ModuleIconModal`], and the `Actions` group of the System menu's Look page.
//!
//! * **The button** of the System menu, as a module is chosen: the pinned `Foundations`, then
//!   `Suggested for System menu`: the four packs as rows, each showing the `power` role and the five
//!   `system.*` of the menu, then the drawings of gloof, then the obvious icons that no pack row
//!   draws already. A pack is the pack of the whole menu; a free icon leaves the actions on the pack
//!   of Foundations. The right column is the button on the bar, then the menu as it would be.
//! * **An action**: the pinned `System menu` (the role of the menu's pack), then cells only: the
//!   role icon of each pack, then the obvious icons of that action. The right column is the menu
//!   with the edited action raised. Choosing writes `modules.system-menu.action-icon.<id>`.
//! * **Start**: the pinned `Default` (`Windows colored`), then the drawings of gloof and the obvious
//!   icons. No pack draws Start, so there are no pack rows.
//!
//! The data of the columns is built by the pure functions of this file, tested without a window.

use gpui::{AnyElement, Context, Hsla, IntoElement, ParentElement, Styled, div, px};
use loof_gpui_kit::icon_modal::{IconArt, ModalRow, StateCell};
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::module_icon_modal::{ChipArt, MenuItem, ModuleFooter, ModuleRight, Who};
use loof_gpui_kit::tokens::Tokens;
use loof_settings_model::carve::{Face, Selection};
use loof_settings_model::engine::Values;
use loof_settings_model::theme_editor::look::system_icons::{
    self as model, ACTIONS, ActionIcon, StartIcon, action_icon, start_icon,
};
use loof_settings_model::theme_editor::look::{ModuleIcon, module_icon};
use loof_style::IconPack;
use loof_style::icons::IconRole;

use super::icons_modal::{art, pack_name};
use super::inspector::{action, press};
use super::module_icons::{
    ListSpec, RowView, Target, choice_of, free_art_with, free_who, icon_name,
};
use crate::app::Shell;

/// The colours a button is drawn in: the ink of the icons of a pack, and the primary colour of the
/// drawings of gloof. `Icon color` on `auto` leaves the text and the accent; a colour paints both.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Inks {
    pub ink: Hsla,
    pub primary: Hsla,
}

impl Inks {
    /// One colour for both: where the icon has no colour of its own to follow.
    pub(crate) fn one(color: Hsla) -> Self {
        Self {
            ink: color,
            primary: color,
        }
    }

    /// The drawing of a free icon of the catalogues or of gloof, in these inks.
    pub(crate) fn free(self, key: &str) -> Option<IconArt> {
        free_art_with(key, self.ink, self.primary)
    }
}

/// The role of the action `id` (`sign-out`).
pub(crate) fn role_of(id: &str) -> IconRole {
    IconRole::of_action(&id.replace('-', "_")).unwrap_or(IconRole::Shutdown)
}

/// The name of the icon `pack` draws for `role`, as the right column names a free icon: `Gloof
/// power`, `lock-closed`… The role's own key if the table has none.
fn role_icon_name(pack: IconPack, role: IconRole) -> String {
    model::role_icon(pack, role.key()).map_or_else(
        || role.key().to_owned(),
        |key| match key
            .strip_prefix("gloof:")
            .and_then(loof_style::artwork::GloofIcon::parse)
        {
            Some(drawing) => drawing.name().to_owned(),
            None => key.split_once(':').map_or(key, |(_, name)| name).to_owned(),
        },
    )
}

/// The five actions' roles, with the button's, as a pack row shows them.
fn menu_roles() -> Vec<IconRole> {
    let mut roles = vec![IconRole::Power];
    roles.extend(ACTIONS.iter().map(|action| role_of(action.id)));
    roles
}

/// The icon the button of the pack `pack` draws: its `power` role. gloof's is a drawing, which takes
/// the primary colour of the inks.
fn power_art(pack: IconPack, inks: Inks, text: Hsla) -> IconArt {
    if pack == IconPack::Gloof
        && let Some(drawn) = inks.free("gloof:gloof-power")
    {
        return drawn;
    }
    art(pack, IconRole::Power, text)
}

/// The drawing of the System menu's button for `choice`, Foundations drawing `shared`.
pub(crate) fn button_art(choice: &ModuleIcon, shared: IconPack, inks: Inks, text: Hsla) -> IconArt {
    match choice {
        ModuleIcon::Follow => power_art(shared, inks, text),
        ModuleIcon::Pack(pack) => power_art(IconPack::parse(pack).unwrap_or(shared), inks, text),
        ModuleIcon::Free(key) => inks
            .free(key)
            .unwrap_or_else(|| power_art(shared, inks, text)),
    }
}

/// The drawing of the action `id` in `values`, the menu drawing `menu_pack`: its free icon, else its
/// role. The menu keeps the text colour.
pub(crate) fn action_art(values: &Values, id: &str, menu_pack: IconPack, text: Hsla) -> IconArt {
    match action_icon(values, id) {
        ActionIcon::Free(key) => Inks::one(text)
            .free(&key)
            .unwrap_or_else(|| art(menu_pack, role_of(id), text)),
        ActionIcon::Follow => art(menu_pack, role_of(id), text),
    }
}

/// The drawing of Start for `choice`.
pub(crate) fn start_art(choice: &StartIcon, inks: Inks) -> IconArt {
    let key = match choice {
        StartIcon::Default => model::START_DEFAULT_KEY,
        StartIcon::Free(key) => key,
    };
    inks.free(key)
        .or_else(|| inks.free(model::START_DEFAULT_KEY))
        .unwrap_or_else(|| IconArt::new("", "0 0 24 24"))
}

// ── Choices, as ids of the modal ─────────────────────────────────────────────────────────────────

/// The id of the choice of an action: `follow`, or `icon:<pack>:<name>`.
pub(crate) fn action_choice_id(choice: &ActionIcon) -> String {
    match choice {
        ActionIcon::Follow => "follow".to_owned(),
        ActionIcon::Free(key) => format!("icon:{key}"),
    }
}

/// The choice an id stands for.
pub(crate) fn action_choice_of(id: &str) -> ActionIcon {
    id.strip_prefix("icon:")
        .map_or(ActionIcon::Follow, |key| ActionIcon::Free(key.to_owned()))
}

/// The id of Start's choice: `default`, or `icon:<pack>:<name>`.
pub(crate) fn start_choice_id(choice: &StartIcon) -> String {
    match choice {
        StartIcon::Default => "default".to_owned(),
        StartIcon::Free(key) => format!("icon:{key}"),
    }
}

/// The choice an id stands for.
pub(crate) fn start_choice_of(id: &str) -> StartIcon {
    id.strip_prefix("icon:")
        .map_or(StartIcon::Default, |key| StartIcon::Free(key.to_owned()))
}

/// The key a choice writes, in the words of the right column.
pub(crate) fn key_line(target: Target, id: &str) -> String {
    match target {
        Target::Action(action) => {
            let key = model::action_key(action);
            match action_choice_of(id) {
                ActionIcon::Follow => format!("{key}: no key, follows the System menu"),
                ActionIcon::Free(icon) => format!("{key} = \"{icon}\""),
            }
        }
        Target::Start => {
            let key = model::start_key();
            match start_choice_of(id) {
                StartIcon::Default => format!("{key}: no key, Windows colored"),
                StartIcon::Free(icon) => format!("{key} = \"{icon}\""),
            }
        }
        Target::SystemMenu | Target::Module(_) => {
            let key = target.property();
            match choice_of(id) {
                ModuleIcon::Follow => format!("{key}: no key, follows the Theme"),
                ModuleIcon::Pack(pack) => format!("{key}.pack = \"{pack}\""),
                ModuleIcon::Free(icon) => format!("{key} = \"{icon}\""),
            }
        }
    }
}

// ── Title, pinned row and the list ───────────────────────────────────────────────────────────────

/// The title of the modal, and the small word after it.
pub(crate) fn title(target: Target) -> (String, Option<String>) {
    match target {
        Target::Action(id) => (
            format!("Icon for {}", action_name(id)),
            Some("in the System menu".to_owned()),
        ),
        Target::SystemMenu => ("Icons for System menu".to_owned(), None),
        Target::Start => ("Icons for Start".to_owned(), None),
        Target::Module(_) => (String::new(), None),
    }
}

/// The name of the action `id`.
pub(crate) fn action_name(id: &str) -> &'static str {
    model::action_of(id).map_or("Action", |action| action.name)
}

/// The pinned row of the three purposes. `inks` colour the drawing of Start; the pack icons keep
/// the text colour.
pub(crate) fn pinned(
    target: Target,
    draft: &Values,
    shared: IconPack,
    inks: Inks,
    text: Hsla,
) -> ModalRow {
    match target {
        Target::Action(id) => {
            let menu_pack = model::system_menu_pack(draft, shared);
            ModalRow {
                id: "follow".to_owned(),
                glyphs: vec![art(menu_pack, role_of(id), text)],
                name: "System menu".to_owned(),
                hint: Some(pack_name(menu_pack).to_owned()),
            }
        }
        Target::Start => ModalRow {
            id: "default".to_owned(),
            glyphs: vec![start_art(&StartIcon::Default, inks)],
            name: "Default".to_owned(),
            hint: Some(model::START_DEFAULT_NAME.to_owned()),
        },
        Target::SystemMenu | Target::Module(_) => ModalRow {
            id: "follow".to_owned(),
            glyphs: vec![art(shared, IconRole::Power, text)],
            name: "Theme".to_owned(),
            hint: Some(pack_name(shared).to_owned()),
        },
    }
}

/// What the list of the purpose is made of: the pack rows of the button, the drawings of gloof
/// first, the role icons of the packs first for an action.
pub(crate) fn list_spec<'a>(target: Target, keywords: &'a [&'a str]) -> ListSpec<'a> {
    let own = |keys: &[&str]| keys.iter().map(|key| (*key).to_owned()).collect();
    match target {
        Target::SystemMenu => ListSpec {
            name: "System menu",
            keywords,
            pack_rows: IconPack::ALL
                .into_iter()
                .map(|pack| (pack, menu_roles()))
                .collect(),
            first: own(&model::BUTTON_DRAWINGS),
            drawn: model::pack_row_icons()
                .into_iter()
                .map(str::to_owned)
                .collect(),
            icons: true,
        },
        Target::Action(id) => ListSpec {
            name: action_name(id),
            keywords,
            pack_rows: Vec::new(),
            first: model::action_first(id)
                .into_iter()
                .map(str::to_owned)
                .collect(),
            drawn: Default::default(),
            icons: true,
        },
        Target::Start => ListSpec {
            name: "Start",
            keywords,
            pack_rows: Vec::new(),
            first: own(&model::START_DRAWINGS),
            drawn: Default::default(),
            icons: true,
        },
        Target::Module(_) => ListSpec {
            name: "",
            keywords,
            pack_rows: Vec::new(),
            first: Vec::new(),
            drawn: Default::default(),
            icons: true,
        },
    }
}

// ── The right column ─────────────────────────────────────────────────────────────────────────────

const WINDOWS_BLUE: &str = " Windows keeps its blue: Icon color does not apply.";

fn pack_of(pack: &str, fallback: IconPack) -> IconPack {
    IconPack::parse(pack).unwrap_or(fallback)
}

/// What the note under the menu says of the choice made for the button.
pub(crate) fn button_note(choice: &ModuleIcon, shared: IconPack) -> String {
    match choice {
        ModuleIcon::Pack(pack) => format!(
            "The actions follow {} too: one pack for the whole menu.",
            pack_name(pack_of(pack, shared))
        ),
        ModuleIcon::Free(_) => format!(
            "Only the button draws this icon. The actions follow {}, the pack of the Theme.",
            pack_name(shared)
        ),
        ModuleIcon::Follow => format!(
            "The button and the actions follow {}, the pack of the Theme.",
            pack_name(shared)
        ),
    }
}

/// `2 actions keep their own icon.`
fn own_actions(draft: &Values) -> String {
    let own = ACTIONS
        .iter()
        .filter(|action| action_icon(draft, action.id) != ActionIcon::Follow)
        .count();
    match own {
        0 => String::new(),
        1 => " 1 action keeps its own icon.".to_owned(),
        n => format!(" {n} actions keep their own icon."),
    }
}

/// The right column of the System menu's button for the choice `shown`: the button on the bar, what
/// it is, and the menu as it would be. `draft` is the document with the choice not yet written.
pub(crate) fn right_button(
    shown: &str,
    draft: &Values,
    shared: IconPack,
    inks: Inks,
    text: Hsla,
) -> ModuleRight {
    let choice = choice_of(shown);
    let menu_pack = match &choice {
        ModuleIcon::Pack(pack) => pack_of(pack, shared),
        _ => shared,
    };
    let chips = vec![
        ChipArt {
            art: art(shared, IconRole::Wifi3, text),
            focus: false,
        },
        ChipArt {
            art: art(shared, IconRole::Vol, text),
            focus: false,
        },
        ChipArt {
            art: button_art(&choice, shared, inks, text),
            focus: true,
        },
    ];
    let who = match &choice {
        ModuleIcon::Follow => Who {
            name: role_icon_name(shared, IconRole::Power),
            source: format!("{} \u{b7} power role, from the Theme", pack_name(shared)),
            detail: String::new(),
        },
        ModuleIcon::Pack(pack) => Who {
            name: role_icon_name(pack_of(pack, shared), IconRole::Power),
            source: format!("{} \u{b7} power role", pack_name(pack_of(pack, shared))),
            detail: String::new(),
        },
        ModuleIcon::Free(key) => free_who(key),
    };
    let states = ACTIONS
        .iter()
        .map(|action| StateCell {
            art: action_art(draft, action.id, menu_pack, text),
            label: action.name.to_owned(),
            fallback: false,
        })
        .collect();
    let blue = matches!(&choice, ModuleIcon::Free(key) if key == "gloof:windows");
    ModuleRight {
        title: "On the bar".to_owned(),
        dock: false,
        chips,
        menu: Vec::new(),
        who,
        states_title: "In the menu".to_owned(),
        states: Some(states),
        says: Some(format!(
            "{}{}{}",
            button_note(&choice, shared),
            own_actions(draft),
            if blue { WINDOWS_BLUE } else { "" }
        )),
        legend: None,
    }
}

/// The right column of an action for the choice `shown`: the menu, the edited action raised and
/// showing the candidate; what the icon is, and the key.
pub(crate) fn right_action(
    id: &str,
    shown: &str,
    draft: &Values,
    shared: IconPack,
    text: Hsla,
) -> ModuleRight {
    let menu_pack = model::system_menu_pack(draft, shared);
    let choice = action_choice_of(shown);
    let name = action_name(id);
    let menu = ACTIONS
        .iter()
        .map(|action| MenuItem {
            art: if action.id == id {
                match &choice {
                    ActionIcon::Follow => art(menu_pack, role_of(id), text),
                    ActionIcon::Free(key) => Inks::one(text)
                        .free(key)
                        .unwrap_or_else(|| art(menu_pack, role_of(id), text)),
                }
            } else {
                action_art(draft, action.id, menu_pack, text)
            },
            label: action.name.to_owned(),
            focus: action.id == id,
        })
        .collect();
    let line = key_line(Target::Action(action_static(id)), shown);
    let who = match &choice {
        ActionIcon::Follow => Who {
            name: role_icon_name(menu_pack, role_of(id)),
            source: format!(
                "{} \u{b7} {} role, from the System menu",
                pack_name(menu_pack),
                role_of(id).key()
            ),
            detail: line,
        },
        ActionIcon::Free(key) => Who {
            detail: line,
            ..free_who(key)
        },
    };
    let says = match &choice {
        ActionIcon::Follow => model::action_follows(name, pack_name(menu_pack)),
        ActionIcon::Free(_) => {
            format!("Only {name} changes. The button and the other actions keep theirs.")
        }
    };
    ModuleRight {
        title: "In the menu".to_owned(),
        dock: false,
        chips: Vec::new(),
        menu,
        who,
        states_title: String::new(),
        states: None,
        says: Some(says),
        legend: None,
    }
}

/// The `'static` id of an action, which [`Target`] holds.
fn action_static(id: &str) -> &'static str {
    model::action_of(id).map_or("lock", |action| action.id)
}

/// The right column of Start for the choice `shown`: the button on the bar, and what it draws.
pub(crate) fn right_start(shown: &str, shared: IconPack, inks: Inks, text: Hsla) -> ModuleRight {
    let choice = start_choice_of(shown);
    let chips = vec![
        ChipArt {
            art: start_art(&choice, inks),
            focus: true,
        },
        ChipArt {
            art: art(shared, IconRole::Cpu, text),
            focus: false,
        },
        ChipArt {
            art: art(shared, IconRole::Wifi3, text),
            focus: false,
        },
    ];
    let (who, says) = match &choice {
        StartIcon::Default => (
            Who {
                name: model::START_DEFAULT_NAME.to_owned(),
                source: "gloof \u{b7} drawing \u{b7} default".to_owned(),
                detail: String::new(),
            },
            "Without a key, Start draws Windows colored. No pack draws Start: it keeps this drawing when the Theme changes.".to_owned(),
        ),
        StartIcon::Free(key) => (
            free_who(key),
            format!(
                "One drawing for Start, whatever the pack of the Theme.{}",
                if key == "gloof:windows" { WINDOWS_BLUE } else { "" }
            ),
        ),
    };
    ModuleRight {
        title: "On the bar".to_owned(),
        dock: false,
        chips,
        menu: Vec::new(),
        who,
        states_title: String::new(),
        states: None,
        says: Some(says),
        legend: None,
    }
}

// ── The footer ───────────────────────────────────────────────────────────────────────────────────

/// The footer of the three purposes. The value is a sentence: what the choice costs.
pub(crate) fn footer(target: Target, now: &str, draft: &Values, shared: IconPack) -> ModuleFooter {
    let (name, value) = match target {
        Target::Action(id) => {
            let menu_pack = pack_name(model::system_menu_pack(draft, shared));
            (
                format!("System menu \u{b7} {}", action_name(id)),
                match action_choice_of(now) {
                    ActionIcon::Follow => format!("Follows the System menu \u{b7} {menu_pack}"),
                    ActionIcon::Free(_) => {
                        format!("Leaves the System menu \u{b7} other actions keep {menu_pack}")
                    }
                },
            )
        }
        Target::Start => (
            "Every Start \u{b7} Icons".to_owned(),
            match start_choice_of(now) {
                StartIcon::Default => "The default drawing".to_owned(),
                StartIcon::Free(_) => "Replaces Windows colored, the default".to_owned(),
            },
        ),
        Target::SystemMenu | Target::Module(_) => (
            "Every System menu \u{b7} Icons".to_owned(),
            match choice_of(now) {
                ModuleIcon::Follow => format!("Follows the Theme \u{b7} {}", pack_name(shared)),
                ModuleIcon::Pack(pack) => format!(
                    "Leaves the Theme \u{b7} the actions follow {} too",
                    pack_name(pack_of(&pack, shared))
                ),
                ModuleIcon::Free(_) => format!(
                    "Leaves the Theme \u{b7} the actions follow {}",
                    pack_name(shared)
                ),
            },
        ),
    };
    ModuleFooter {
        name,
        value,
        sentence: true,
    }
}

// ── The value a line shows ───────────────────────────────────────────────────────────────────────

/// What the trigger of the System menu's button says: the pack, or the free icon.
pub(crate) fn button_value(choice: &ModuleIcon, shared: IconPack) -> String {
    match choice {
        ModuleIcon::Follow => pack_name(shared).to_owned(),
        ModuleIcon::Pack(pack) => pack_name(pack_of(pack, shared)).to_owned(),
        ModuleIcon::Free(key) => icon_name(key).to_owned(),
    }
}

/// What the trigger of an action says: the pack the menu draws, or its own icon.
pub(crate) fn action_value(choice: &ActionIcon, menu_pack: IconPack) -> String {
    match choice {
        ActionIcon::Follow => pack_name(menu_pack).to_owned(),
        ActionIcon::Free(key) => icon_name(key).to_owned(),
    }
}

/// What the trigger of Start says.
pub(crate) fn start_value(choice: &StartIcon) -> String {
    match choice {
        StartIcon::Default => model::START_DEFAULT_NAME.to_owned(),
        StartIcon::Free(key) => icon_name(key).to_owned(),
    }
}

/// The current choice of the button in `values`, as the line shows it.
pub(crate) fn current_button(values: &Values) -> ModuleIcon {
    module_icon(values, model::SYSTEM_MENU)
}

/// The current choice of Start in `values`.
pub(crate) fn current_start(values: &Values) -> StartIcon {
    start_icon(values)
}

// ── The page ─────────────────────────────────────────────────────────────────────────────────────

impl Shell {
    /// The pack Foundations gives (`icons.pack`).
    pub(crate) fn look_shared_pack(&self) -> IconPack {
        self.settings
            .param_value("icons.pack")
            .ok()
            .and_then(|value| IconPack::parse(&value))
            .unwrap_or_default()
    }

    /// The line `Icons` of Start: never inherited, so its trigger is solid and its window has
    /// nothing to take back.
    pub(crate) fn look_start_row(
        &mut self,
        t: &Tokens,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let seen = self.settings.icons_seen(self.carve.selection());
        let values = &seen;
        let choice = start_icon(values);
        let line = model::start_line(
            values,
            &self.settings.icons_seen_saved(self.carve.selection()),
        );
        let inks = self.look_inks(Target::Start, t);
        let view = RowView {
            target: Target::Start,
            line,
            glyph: start_art(&choice, inks),
            value: start_value(&choice),
            dock: false,
            follows: true,
        };
        self.look_icon_line(t, view, scale, cx)
    }

    /// The icons of the System menu's actions, children of its `Icons` line: what hides the icons in
    /// the menu, then the five lines, in the order of the menu.
    pub(crate) fn look_system_actions(
        &mut self,
        t: &Tokens,
        selection: &Selection,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = t.colors;
        let values = self.settings.icons_seen(selection);
        let lines = model::action_lines(&values, &self.settings.icons_seen_saved(selection));
        let shared = self.look_shared_pack();
        let menu_pack = model::system_menu_pack(&values, shared);
        let mut out = Vec::new();
        // The menu draws no icon while `Show icons` is off: the lines below say what it would draw.
        if self.settings.system_menu_icons_hidden(selection) {
            let options = selection.clone().with_face(Face::Options);
            out.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .py(px(4.))
                    .text_size(px(t.typography.small))
                    .text_color(c.text_muted)
                    .child(icon(Icon::Info, px(12.)).text_color(c.text_muted))
                    .child(model::SHOW_ICONS_OFF)
                    .child(press(
                        action("look-icons-show-icons", model::SHOW_ICONS_LINK, t),
                        t,
                        cx,
                        move |shell, _, cx| shell.look_goto(options.clone(), cx),
                    ))
                    .into_any_element(),
            );
        }
        for line in lines {
            let id = line.id;
            let choice = action_icon(&values, id);
            let view = RowView {
                target: Target::Action(action_static(id)),
                glyph: action_art(&values, id, menu_pack, c.text),
                value: action_value(&choice, menu_pack),
                line,
                dock: false,
                follows: true,
            };
            out.push(self.look_icon_line(t, view, scale, cx));
        }
        out
    }

    /// `Reset to System menu`, from the window of the line: the key of the action leaves the draft, in one step.
    pub(crate) fn look_action_follow_again(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.look_at();
        let property = model::action_key(id);
        if !self.edit_allowed(&property, "", cx) {
            return;
        }
        match super::actions::action_follow_now(&mut self.settings, &mut self.look, id) {
            Ok(()) => {
                self.look_commit(&property, cx);
                self.changed(cx);
            }
            Err(error) => self.toast(loof_gpui_kit::toast::ToastKind::Error, error, cx),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::carve::look::module_icons::{build_lines_for, gloof_hits};
    use gpui::hsla;
    use loof_gpui_kit::module_icon_modal::ModalLine;
    use std::collections::HashSet;

    fn white() -> Hsla {
        hsla(0., 0., 1., 1.)
    }

    fn inks() -> Inks {
        Inks {
            ink: white(),
            primary: hsla(0.8, 0.5, 0.5, 1.),
        }
    }

    fn values(pairs: &[(&str, &str)]) -> Values {
        pairs
            .iter()
            .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
            .collect()
    }

    fn words(target: Target) -> Vec<String> {
        let registry =
            loof_settings_model::registry::Registry::from_value(&loof_registry::Registry.to_json())
                .expect("the compiled registry");
        let words: Vec<&str> = match target {
            Target::SystemMenu => loof_settings_model::theme_editor::look::icon_keywords(
                &registry,
                model::SYSTEM_MENU,
            ),
            Target::Action(id) => model::action_keywords(&registry, id),
            Target::Start => model::start_keywords(&registry),
            Target::Module(kind) => {
                loof_settings_model::theme_editor::look::icon_keywords(&registry, kind)
            }
        };
        words.into_iter().map(str::to_owned).collect()
    }

    fn lines_of(target: Target, query: &str, filter: &str) -> Vec<ModalLine> {
        let owned = words(target);
        let keywords: Vec<&str> = owned.iter().map(String::as_str).collect();
        build_lines_for(&list_spec(target, &keywords), query, filter, white()).0
    }

    fn cell_ids(lines: &[ModalLine]) -> Vec<String> {
        lines
            .iter()
            .flat_map(|line| match line {
                ModalLine::Cells(ids) => ids.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    fn rows(lines: &[ModalLine]) -> Vec<&loof_gpui_kit::icon_modal::ModalRow> {
        lines
            .iter()
            .filter_map(|line| match line {
                ModalLine::Row(row) => Some(row),
                _ => None,
            })
            .collect()
    }

    fn titles(lines: &[ModalLine]) -> Vec<String> {
        lines
            .iter()
            .filter_map(|line| match line {
                ModalLine::Title { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_button_suggests_its_packs_as_rows_then_the_drawings_of_gloof_then_the_obvious_icons() {
        let lines = lines_of(Target::SystemMenu, "", "all");
        assert_eq!(titles(&lines)[0], "Suggested for System menu");
        let packs = rows(&lines);
        let ids: Vec<&str> = packs.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(
            ids,
            ["pack:gloof", "pack:lucide", "pack:fluent", "pack:phosphor"]
        );
        // The power and the five actions of each pack.
        assert!(packs.iter().all(|row| row.glyphs.len() == 6));
        // The four drawings of gloof come first among the cells.
        let cells = cell_ids(&lines);
        assert_eq!(
            &cells[..4],
            [
                "icon:gloof:windows",
                "icon:gloof:windows-colored",
                "icon:gloof:gloofy",
                "icon:gloof:gloof-power"
            ]
        );
        // Then the obvious icons of the keywords, and none that a pack row draws already.
        let drawn: HashSet<String> = model::pack_row_icons()
            .into_iter()
            .map(|key| format!("icon:{key}"))
            .collect();
        let suggested: Vec<&String> = lines
            .iter()
            .take_while(|line| !matches!(line, ModalLine::Title { text, .. } if text != "Suggested for System menu"))
            .flat_map(|line| match line {
                ModalLine::Cells(ids) => ids.iter().collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect();
        assert!(suggested.len() > 4, "{suggested:?}");
        for id in &suggested[4..] {
            assert!(!drawn.contains(*id), "{id} is drawn by a pack row");
            assert!(!id.starts_with("icon:gloof:"), "{id}");
        }
        assert!(
            !suggested
                .iter()
                .any(|id| id.as_str() == "icon:lucide:power")
        );
        // No icon is on the list twice.
        let mut seen = HashSet::new();
        for id in cell_ids(&lines) {
            assert!(seen.insert(id.clone()), "{id} twice");
        }
        // The nine free icons of gloof are on it, and the catalogues.
        assert!(seen.contains("icon:gloof:lock"));
        assert!(seen.contains("icon:lucide:settings"));
    }

    #[test]
    fn an_action_suggests_cells_only_the_role_of_each_pack_first() {
        let lines = lines_of(Target::Action("lock"), "", "all");
        assert!(rows(&lines).is_empty(), "no pack rows");
        assert_eq!(titles(&lines)[0], "Suggested for Lock");
        let cells = cell_ids(&lines);
        assert_eq!(
            &cells[..4],
            [
                "icon:gloof:lock",
                "icon:lucide:lock",
                "icon:fluent:lock-closed",
                "icon:phosphor:lock"
            ]
        );
        // Then the words of the action, never the roles again.
        assert!(cells.len() > 4);
        assert_eq!(
            cells
                .iter()
                .filter(|id| id.as_str() == "icon:lucide:lock")
                .count(),
            1
        );
        // Sign out: its pictogram first, then the others' log-out and sign-out.
        let out = cell_ids(&lines_of(Target::Action("sign-out"), "", "all"));
        assert_eq!(
            &out[..4],
            [
                "icon:gloof:sign-out",
                "icon:lucide:log-out",
                "icon:fluent:sign-out",
                "icon:phosphor:sign-out"
            ]
        );
        // The filter keeps the role icons of its pack only.
        let lucide = cell_ids(&lines_of(Target::Action("sleep"), "", "lucide"));
        assert_eq!(lucide[0], "icon:lucide:moon");
        assert!(lucide.iter().all(|id| id.starts_with("icon:lucide:")));
    }

    #[test]
    fn start_suggests_three_drawings_first_and_no_pack() {
        let lines = lines_of(Target::Start, "", "all");
        assert!(rows(&lines).is_empty());
        assert_eq!(titles(&lines)[0], "Suggested for Start");
        let cells = cell_ids(&lines);
        assert_eq!(
            &cells[..3],
            [
                "icon:gloof:windows",
                "icon:gloof:windows-colored",
                "icon:gloof:gloofy"
            ]
        );
        assert!(cells.len() > 3, "then the obvious icons");
    }

    #[test]
    fn the_free_icons_of_gloof_are_searched_by_name_and_tag_under_all_and_gloof() {
        assert_eq!(gloof_hits("").len(), 9);
        assert_eq!(gloof_hits("windows")[0], "gloof:windows");
        // By tag: `mascot` is a tag of Gloofy, `reboot` of Restart.
        assert_eq!(gloof_hits("mascot"), ["gloof:gloofy"]);
        assert_eq!(gloof_hits("reboot"), ["gloof:restart"]);
        assert!(gloof_hits("qqzzxx").is_empty());
        // In the list: under All and under the gloof filter, never under another.
        for filter in ["all", "gloof"] {
            let lines = lines_of(Target::Start, "mascot", filter);
            assert!(
                cell_ids(&lines).contains(&"icon:gloof:gloofy".to_owned()),
                "{filter}"
            );
        }
        let lucide = lines_of(Target::Start, "mascot", "lucide");
        assert!(!cell_ids(&lucide).iter().any(|id| id.contains("gloof:")));
        // The query narrows the first cells too.
        let narrowed = cell_ids(&lines_of(Target::SystemMenu, "gloofy", "gloof"));
        assert_eq!(narrowed, ["icon:gloof:gloofy", "icon:gloof:gloof-power"]);
    }

    #[test]
    fn the_pinned_rows_say_what_following_is() {
        let draft = values(&[("modules.system-menu.icon.pack", "fluent")]);
        let button = pinned(
            Target::SystemMenu,
            &draft,
            IconPack::Lucide,
            inks(),
            white(),
        );
        assert_eq!(
            (
                button.id.as_str(),
                button.name.as_str(),
                button.hint.as_deref()
            ),
            ("follow", "Theme", Some("Lucide"))
        );
        // An action follows the pack of the System menu, not Foundations'.
        let action = pinned(
            Target::Action("lock"),
            &draft,
            IconPack::Lucide,
            inks(),
            white(),
        );
        assert_eq!(
            (
                action.id.as_str(),
                action.name.as_str(),
                action.hint.as_deref()
            ),
            ("follow", "System menu", Some("Fluent"))
        );
        let start = pinned(Target::Start, &draft, IconPack::Lucide, inks(), white());
        assert_eq!(
            (
                start.id.as_str(),
                start.name.as_str(),
                start.hint.as_deref()
            ),
            ("default", "Default", Some("Windows colored"))
        );
    }

    #[test]
    fn a_role_is_named_by_the_icon_its_pack_draws() {
        assert_eq!(
            role_icon_name(IconPack::Gloof, IconRole::Power),
            "Gloof power"
        );
        assert_eq!(
            role_icon_name(IconPack::Fluent, IconRole::Lock),
            "lock-closed"
        );
        assert_eq!(
            role_icon_name(IconPack::Lucide, IconRole::SignOut),
            "log-out"
        );
        assert_eq!(role_icon_name(IconPack::Gloof, IconRole::Sleep), "sleep");
    }

    #[test]
    fn the_button_note_says_who_the_actions_follow() {
        let lucide = IconPack::Lucide;
        assert_eq!(
            button_note(&ModuleIcon::Pack("fluent".into()), lucide),
            "The actions follow Fluent too: one pack for the whole menu."
        );
        assert_eq!(
            button_note(&ModuleIcon::Free("gloof:gloofy".into()), lucide),
            "Only the button draws this icon. The actions follow Lucide, the pack of the Theme."
        );
        assert_eq!(
            button_note(&ModuleIcon::Follow, lucide),
            "The button and the actions follow Lucide, the pack of the Theme."
        );
        // The right column shows the menu as it would be: a pack carries the actions, a free icon
        // leaves them, and an action with its own icon keeps it.
        let draft = values(&[("modules.system-menu.action-icon.lock", "phosphor:key")]);
        let pack = right_button("pack:fluent", &draft, lucide, inks(), white());
        let states = pack.states.as_ref().unwrap();
        assert_eq!(pack.states_title, "In the menu");
        assert_eq!(states.len(), 5);
        assert_eq!(
            states[1].art,
            art(IconPack::Fluent, IconRole::Sleep, white()),
            "the pack carries the actions"
        );
        assert_ne!(
            states[0].art,
            art(IconPack::Fluent, IconRole::Lock, white()),
            "the lock keeps its own icon"
        );
        assert!(
            pack.says
                .as_deref()
                .unwrap()
                .ends_with("1 action keeps its own icon.")
        );
        let free = right_button("icon:gloof:windows", &draft, lucide, inks(), white());
        assert_eq!(
            free.states.as_ref().unwrap()[1].art,
            art(IconPack::Lucide, IconRole::Sleep, white()),
            "a free icon leaves the actions on the Theme's pack"
        );
        assert!(
            free.says
                .as_deref()
                .unwrap()
                .contains("Windows keeps its blue")
        );
        assert_eq!(free.chips.iter().filter(|chip| chip.focus).count(), 1);
    }

    #[test]
    fn an_action_shows_the_menu_with_the_edited_one_raised_and_the_key() {
        let draft = values(&[("modules.system-menu.icon.pack", "fluent")]);
        let follow = right_action("lock", "follow", &draft, IconPack::Lucide, white());
        assert_eq!(follow.title, "In the menu");
        assert!(follow.chips.is_empty());
        let labels: Vec<&str> = follow.menu.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(
            labels,
            ["Lock", "Sleep", "Sign out", "Restart", "Shut down"]
        );
        assert_eq!(follow.menu.iter().filter(|item| item.focus).count(), 1);
        assert!(follow.menu[0].focus);
        assert_eq!(
            follow.menu[0].art,
            art(IconPack::Fluent, IconRole::Lock, white())
        );
        assert_eq!(
            follow.says.as_deref(),
            Some("Lock follows the System menu, which draws Fluent.")
        );
        assert_eq!(
            follow.who.detail,
            "modules.system-menu.action-icon.lock: no key, follows the System menu"
        );
        // A candidate replaces the glyph of the edited action only.
        let own = right_action("lock", "icon:lucide:key", &draft, IconPack::Lucide, white());
        assert_ne!(own.menu[0].art, follow.menu[0].art);
        assert_eq!(own.menu[1].art, follow.menu[1].art);
        assert_eq!(
            own.says.as_deref(),
            Some("Only Lock changes. The button and the other actions keep theirs.")
        );
        assert_eq!(own.who.name, "key");
        assert_eq!(
            own.who.detail,
            "modules.system-menu.action-icon.lock = \"lucide:key\""
        );
    }

    #[test]
    fn the_footers_say_what_the_choice_leaves() {
        let draft = values(&[]);
        let lucide = IconPack::Lucide;
        let pack = footer(Target::SystemMenu, "pack:fluent", &draft, lucide);
        assert_eq!(pack.name, "Every System menu \u{b7} Icons");
        assert_eq!(
            pack.value,
            "Leaves the Theme \u{b7} the actions follow Fluent too"
        );
        assert_eq!(
            footer(Target::SystemMenu, "icon:gloof:gloofy", &draft, lucide).value,
            "Leaves the Theme \u{b7} the actions follow Lucide"
        );
        assert_eq!(
            footer(Target::SystemMenu, "follow", &draft, lucide).value,
            "Follows the Theme \u{b7} Lucide"
        );
        let lock = footer(Target::Action("lock"), "icon:lucide:key", &draft, lucide);
        assert_eq!(lock.name, "System menu \u{b7} Lock");
        assert_eq!(
            lock.value,
            "Leaves the System menu \u{b7} other actions keep Lucide"
        );
        assert_eq!(
            footer(Target::Action("lock"), "follow", &draft, lucide).value,
            "Follows the System menu \u{b7} Lucide"
        );
        let start = footer(Target::Start, "icon:gloof:gloofy", &draft, lucide);
        assert_eq!(start.name, "Every Start \u{b7} Icons");
        assert_eq!(start.value, "Replaces Windows colored, the default");
        assert_eq!(
            footer(Target::Start, "default", &draft, lucide).value,
            "The default drawing"
        );
    }

    #[test]
    fn start_says_that_no_pack_draws_it_and_windows_keeps_its_blue() {
        let default = right_start("default", IconPack::Lucide, inks(), white());
        assert_eq!(default.who.name, "Windows colored");
        assert_eq!(
            default.says.as_deref(),
            Some(
                "Without a key, Start draws Windows colored. No pack draws Start: it keeps this drawing when the Theme changes."
            )
        );
        let windows = right_start("icon:gloof:windows", IconPack::Lucide, inks(), white());
        assert!(
            windows
                .says
                .as_deref()
                .unwrap()
                .contains("Windows keeps its blue")
        );
        // Windows colored takes the primary colour; Windows does not.
        let colored = start_art(&StartIcon::Default, inks());
        let blue = start_art(&StartIcon::Free("gloof:windows".into()), inks());
        assert_ne!(colored, blue);
        let other = Inks {
            ink: white(),
            primary: hsla(0.3, 0.5, 0.5, 1.),
        };
        assert_ne!(start_art(&StartIcon::Default, other), colored);
        assert_eq!(
            start_art(&StartIcon::Free("gloof:windows".into()), other),
            blue
        );
    }

    #[test]
    fn the_gloof_drawings_and_pictograms_are_drawn_in_their_inks() {
        // A pictogram is a stroke in the ink; a drawing takes the primary colour.
        let lock = inks().free("gloof:lock").unwrap();
        assert!(lock.body.contains("#ffffff"), "{}", lock.body);
        let power = power_art(IconPack::Gloof, inks(), white());
        assert!(!power.body.contains("#ffffff"), "Gloof power is a drawing");
        assert_eq!(
            power_art(IconPack::Lucide, inks(), white()),
            art(IconPack::Lucide, IconRole::Power, white())
        );
    }

    #[test]
    fn a_choice_is_an_id_and_back_for_an_action_and_for_start() {
        for choice in [ActionIcon::Follow, ActionIcon::Free("lucide:key".into())] {
            assert_eq!(action_choice_of(&action_choice_id(&choice)), choice);
        }
        for choice in [StartIcon::Default, StartIcon::Free("gloof:gloofy".into())] {
            assert_eq!(start_choice_of(&start_choice_id(&choice)), choice);
        }
        assert_eq!(action_choice_id(&ActionIcon::Follow), "follow");
        assert_eq!(start_choice_id(&StartIcon::Default), "default");
        // The targets know their ids and their keys.
        assert_eq!(Target::of_id("sign-out"), Some(Target::Action("sign-out")));
        assert_eq!(Target::of_id("system-menu"), Some(Target::SystemMenu));
        assert_eq!(Target::of_id("start"), Some(Target::Start));
        assert_eq!(Target::of_id("net"), Some(Target::Module("net")));
        assert_eq!(Target::of_id("clock"), None);
        assert_eq!(
            Target::Action("restart").property(),
            "modules.system-menu.action-icon.restart"
        );
        assert_eq!(Target::SystemMenu.property(), "modules.system-menu.icon");
        assert_eq!(Target::Start.property(), "modules.start.icon");
    }
}
