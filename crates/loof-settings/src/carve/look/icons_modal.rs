//! The `Icons` decision of Foundations and its modal, pack purpose.
//!
//! Carve's root shows `Icons  ▣ ◔ ✉ Lucide ›`: three glyphs of the pack before its name. Activating
//! the row opens the icon modal of the kit (`loof_gpui_kit::icon_modal`): the four packs on the
//! left, then the `Exceptions` (the modules whose own pack overrides Foundations), and on the right
//! the pack shown on the eight modules in all their states, a role the pack lacks drawn by gloof and
//! circled in dots.
//!
//! **Nothing is written before OK.** Choosing a row writes `icons.pack` into the draft as a gesture
//! left open ([`DecisionWrite::Icons`](super::DecisionWrite)): the desktop previews it like any
//! other write of the draft, and nothing reaches the file before Save. OK ends the gesture (one
//! step of the history, or none when the choice is the one the modal opened with); Cancel, Escape and
//! a click outside give the draft back.
//!
//! The pack glyphs are the SVGs the host draws the Bar with (`loof_style::icons`), recoloured with
//! the text colour; gloof's own drawings are `loof_style::icons::gloof`.
//!
//! The data of the columns is built by the pure functions of this file, tested without a window.

use gpui::{AnyElement, Context, Hsla, IntoElement, Rgba, Window};
use loof_gpui_kit::icon_modal::{
    Closed, IconArt, IconModal, IconPurpose, IconSession, ModalFooter, ModalGroup, ModalNote,
    ModalRow, Rendering, StateCell, StateRow,
};
use loof_gpui_kit::tokens::tokens;
use loof_settings_model::theme_editor::look::{DecisionKind, Recipe};
use loof_style::IconPack;
use loof_style::icons::{self, IconRole, gloof};

use super::DecisionWrite;
use crate::app::Shell;

/// The key the modal's choice is written under.
const PARAM: &str = "icons.pack";

/// What the `Icons` line of a module offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    /// A pack of its own or one free icon in every state; Foundations' pack by default.
    PacksAndIcons,
    /// A pack only: the glyphs are several controls or conditions, never one icon.
    Packs,
    /// One optional icon and no pack: `None` by default, nothing to follow.
    Icon,
}

/// A module the packs draw: the states its glyph shows, and the one the Bar strip stands it for.
pub(crate) struct ModuleIcons {
    /// The module type (`modules.<kind>`).
    pub kind: &'static str,
    pub name: &'static str,
    /// The state the strip, the exception rows and the footer show.
    pub strip: IconRole,
    /// Its states, in the order of the right column.
    pub states: &'static [(IconRole, &'static str)],
    pub offer: Offer,
}

/// Date & time: one optional icon before its text, which no pack draws. Its `strip` and
/// `states` are never drawn: it has no glyph of its own.
pub(crate) const DATETIME: ModuleIcons = ModuleIcons {
    kind: "datetime",
    name: "Date & time",
    strip: IconRole::Cpu,
    states: &[],
    offer: Offer::Icon,
};

/// The modules the packs draw, in the order of the Bar.
pub(crate) const MODULES: [ModuleIcons; 8] = [
    ModuleIcons {
        kind: "cpu",
        name: "CPU",
        strip: IconRole::Cpu,
        states: &[(IconRole::Cpu, "Load")],
        offer: Offer::PacksAndIcons,
    },
    ModuleIcons {
        kind: "ram",
        name: "Memory",
        strip: IconRole::Ram,
        states: &[(IconRole::Ram, "Use")],
        offer: Offer::PacksAndIcons,
    },
    ModuleIcons {
        kind: "disk",
        name: "Disk",
        strip: IconRole::Disk,
        states: &[(IconRole::Disk, "Use")],
        offer: Offer::PacksAndIcons,
    },
    ModuleIcons {
        kind: "net",
        name: "Network",
        strip: IconRole::Wifi3,
        offer: Offer::PacksAndIcons,
        states: &[
            (IconRole::Wifi3, "Wi-Fi"),
            (IconRole::Wifi2, "Wi-Fi, 2 of 3"),
            (IconRole::Wifi1, "Weak Wi-Fi"),
            (IconRole::Wifi0, "No signal"),
            (IconRole::Ethernet, "Ethernet"),
            (IconRole::WifiOff, "No Wi-Fi"),
            (IconRole::Offline, "Offline"),
            (IconRole::Airplane, "Airplane mode"),
        ],
    },
    ModuleIcons {
        kind: "vol",
        name: "Volume",
        strip: IconRole::Vol,
        states: &[
            (IconRole::Vol, "Volume"),
            (IconRole::VolLow, "Low volume"),
            (IconRole::VolMuted, "Muted"),
        ],
        offer: Offer::PacksAndIcons,
    },
    ModuleIcons {
        kind: "notifications",
        name: "Notifications",
        strip: IconRole::BellUnread,
        states: &[(IconRole::Bell, "Read"), (IconRole::BellUnread, "Unread")],
        offer: Offer::PacksAndIcons,
    },
    ModuleIcons {
        kind: "media",
        name: "Media",
        strip: IconRole::Play,
        states: &[
            (IconRole::Previous, "Previous"),
            (IconRole::Play, "Play"),
            (IconRole::Pause, "Pause"),
            (IconRole::Next, "Next"),
        ],
        offer: Offer::Packs,
    },
    ModuleIcons {
        kind: "weather",
        name: "Weather",
        strip: IconRole::Partly,
        states: &[
            (IconRole::Sun, "Clear"),
            (IconRole::Moon, "Clear night"),
            (IconRole::Partly, "Partly cloudy"),
            (IconRole::PartlyNight, "Partly cloudy night"),
            (IconRole::Cloud, "Cloudy"),
            (IconRole::Rain, "Rain"),
            (IconRole::Snow, "Snow"),
            (IconRole::Fog, "Fog"),
            (IconRole::Storm, "Storm"),
        ],
        offer: Offer::Packs,
    },
];

/// The System menu's button, which draws the `power` role of its pack or one free icon.
pub(crate) static SYSTEM_MENU: ModuleIcons = ModuleIcons {
    kind: "system-menu",
    name: "System menu",
    strip: IconRole::Power,
    states: &[(IconRole::Power, "Button")],
    offer: Offer::PacksAndIcons,
};

/// The three roles the decision row and the pack rows show before a pack's name: a resource, the
/// network and the notifications.
pub(crate) const SAMPLE: [IconRole; 3] = [IconRole::Cpu, IconRole::Wifi3, IconRole::Bell];

/// The pack as its row names it.
pub(crate) fn pack_name(pack: IconPack) -> &'static str {
    match pack {
        IconPack::Gloof => "gloof",
        IconPack::Lucide => "Lucide",
        IconPack::Fluent => "Fluent",
        IconPack::Phosphor => "Phosphor",
    }
}

/// What a missing icon is called when the legend and the hints say it.
fn role_name(role: IconRole) -> &'static str {
    match role {
        IconRole::Ethernet => "Ethernet",
        IconRole::Airplane => "Airplane mode",
        IconRole::Offline => "Offline",
        IconRole::WifiOff => "No Wi-Fi",
        IconRole::VolLow => "Low volume",
        IconRole::VolMuted => "Muted",
        IconRole::BellUnread => "Unread",
        IconRole::Play => "Play",
        IconRole::Pause => "Pause",
        IconRole::Previous => "Previous",
        IconRole::Next => "Next",
        IconRole::Sun => "Clear",
        IconRole::Moon => "Clear night",
        IconRole::Partly => "Partly cloudy",
        IconRole::PartlyNight => "Partly cloudy night",
        IconRole::Cloud => "Cloudy",
        IconRole::Rain => "Rain",
        IconRole::Snow => "Snow",
        IconRole::Fog => "Fog",
        IconRole::Storm => "Storm",
        other => other.key(),
    }
}

/// `#rrggbb` and the opacity of a color: what the SVG sources are recoloured with.
pub(crate) fn ink(color: Hsla) -> (String, f32) {
    let rgba = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    (
        format!(
            "#{:02x}{:02x}{:02x}",
            channel(rgba.r),
            channel(rgba.g),
            channel(rgba.b)
        ),
        rgba.a.clamp(0., 1.),
    )
}

/// The drawing of `role` in `pack`, in the 24-unit box the Bar's glyphs share, in `color`: the pack's
/// own SVG, or gloof's when the pack does not draw it.
pub(crate) fn art(pack: IconPack, role: IconRole, color: Hsla) -> IconArt {
    let (hex, opacity) = ink(color);
    let body = icons::glyph(pack, role, &hex, opacity)
        .map(|glyph| glyph.in_24_box())
        .unwrap_or_else(|| gloof::body(role, &hex, opacity));
    IconArt::new(body, "0 0 24 24")
}

/// `role` is drawn by gloof in `pack`'s place: the pack has no icon for it. Never for gloof itself.
pub(crate) fn is_stand_in(pack: IconPack, role: IconRole) -> bool {
    pack != IconPack::Gloof && !icons::draws(pack, role)
}

/// The roles of the modules that gloof draws for `pack`.
pub(crate) fn stand_ins(pack: IconPack) -> Vec<IconRole> {
    MODULES
        .iter()
        .flat_map(|module| module.states.iter().map(|(role, _)| *role))
        .filter(|role| is_stand_in(pack, *role))
        .collect()
}

fn role_names(roles: &[IconRole]) -> String {
    roles
        .iter()
        .map(|role| role_name(*role))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The three glyphs of the decision row: the current pack's cpu, Wi-Fi and bell.
pub(crate) fn decision_glyphs(pack: IconPack, color: Hsla) -> Vec<IconArt> {
    SAMPLE.iter().map(|role| art(pack, *role, color)).collect()
}

/// The four packs, as rows: three glyphs, the name, and what gloof draws in their place.
pub(crate) fn pack_rows(color: Hsla) -> Vec<ModalRow> {
    IconPack::ALL
        .iter()
        .map(|pack| {
            let missing = stand_ins(*pack);
            ModalRow {
                id: pack.key().to_owned(),
                glyphs: decision_glyphs(*pack, color),
                name: pack_name(*pack).to_owned(),
                hint: if *pack == IconPack::Gloof {
                    Some("Default".to_owned())
                } else if missing.is_empty() {
                    None
                } else {
                    Some(format!("{} by gloof", role_names(&missing)))
                },
            }
        })
        .collect()
}

/// A module whose own pack overrides Foundations (`modules.<kind>.icon.pack`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Own {
    pub kind: String,
    pub pack: IconPack,
    /// The module has one free icon (`modules.<kind>.icon`), drawn in every state: the exception
    /// shows its name, not the pack's.
    pub free: Option<String>,
}

/// The modules that keep their own pack, from the keys of `Icons`' exceptions and the pack each
/// resolves to, in the order of the Bar. A key that is not a module's pack, or a pack that is not
/// one, is not an exception of this modal.
pub(crate) fn own_packs(exceptions: &[(String, String)]) -> Vec<Own> {
    let mut own: Vec<Own> = exceptions
        .iter()
        .filter_map(|(id, value)| {
            let rest = id.strip_prefix("modules.")?;
            // The pack of a module, or its one free icon (`"<pack>:<name>"`).
            let (kind, pack, free) = match rest.strip_suffix(".icon.pack") {
                Some(kind) => (kind.to_owned(), IconPack::parse(value)?, None),
                None => {
                    let kind = rest.strip_suffix(".icon")?.to_owned();
                    let key = value.trim().trim_matches('"');
                    let (pack, _) = key.split_once(':')?;
                    // An icon the catalogues do not hold is ignored, as the Bar ignores it.
                    loof_icons::svg_by_key(key)?;
                    (kind, IconPack::parse(pack)?, Some(key.to_owned()))
                }
            };
            MODULES.iter().find(|module| module.kind == kind)?;
            Some(Own { kind, pack, free })
        })
        .collect();
    own.sort_by_key(|own| {
        MODULES
            .iter()
            .position(|module| module.kind == own.kind)
            .unwrap_or(MODULES.len())
    });
    own
}

/// The `Exceptions` group: each module that keeps its own pack, with its glyph and the pack's name.
pub(crate) fn exceptions_group(own: &[Own], color: Hsla) -> Option<ModalGroup> {
    if own.is_empty() {
        return None;
    }
    let notes = own
        .iter()
        .filter_map(|own| {
            let module = MODULES.iter().find(|module| module.kind == own.kind)?;
            Some(ModalNote {
                glyph: match &own.free {
                    Some(key) => super::module_icons::free_art(key, color)
                        .unwrap_or_else(|| art(own.pack, module.strip, color)),
                    None => art(own.pack, module.strip, color),
                },
                name: module.name.to_owned(),
                value: match &own.free {
                    Some(key) => key
                        .split_once(':')
                        .map_or(key.as_str(), |(_, name)| name)
                        .to_owned(),
                    None => pack_name(own.pack).to_owned(),
                },
                goto: Some(own.kind.clone()),
            })
        })
        .collect();
    Some(ModalGroup {
        title: "Exceptions".to_owned(),
        notes,
    })
}

/// The right column for `pack`: the modules in a strip, then the network, the volume and the
/// notifications in every state. A module with its own pack keeps it, and says so; a role the pack
/// lacks is circled.
pub(crate) fn rendering(pack: IconPack, own: &[Own], color: Hsla) -> Rendering {
    let pack_of = |kind: &str| {
        own.iter()
            .find(|own| own.kind == kind)
            .map(|own| own.pack)
            .unwrap_or(pack)
    };
    // A module with a free icon draws it in every state, whatever the pack shown.
    let draw = |kind: &str, role: IconRole| {
        let free = own
            .iter()
            .find(|own| own.kind == kind)
            .and_then(|own| own.free.as_deref())
            .and_then(|key| super::module_icons::free_art(key, color));
        free.unwrap_or_else(|| art(pack_of(kind), role, color))
    };
    let strip = MODULES
        .iter()
        .map(|module| draw(module.kind, module.strip))
        .collect();
    let states = MODULES
        .iter()
        .filter(|module| module.states.len() > 1)
        .map(|module| {
            let keeps = own.iter().any(|own| own.kind == module.kind);
            StateRow {
                title: if keeps {
                    format!("{} \u{b7} keeps its own", module.name)
                } else {
                    module.name.to_owned()
                },
                cells: module
                    .states
                    .iter()
                    .map(|(role, label)| StateCell {
                        art: draw(module.kind, *role),
                        label: (*label).to_owned(),
                        fallback: !keeps && is_stand_in(pack, *role),
                    })
                    .collect(),
            }
        })
        .collect();
    let missing = stand_ins(pack);
    Rendering {
        title: format!("{} on your modules", pack_name(pack)),
        note: "every state".to_owned(),
        strip,
        states,
        legend: (!missing.is_empty()).then(|| {
            format!(
                "Drawn by gloof: {} has no {}",
                pack_name(pack),
                role_names(&missing)
            )
        }),
    }
}

/// The footer: the decision and the pack chosen.
pub(crate) fn footer(now: IconPack) -> ModalFooter {
    ModalFooter {
        name: "Theme \u{b7} Icons".to_owned(),
        value: now.key().to_owned(),
    }
}

/// The modal while it is open.
#[derive(Debug)]
pub(crate) struct IconsModal {
    pub session: IconSession,
    /// The modules that keep their own pack when the modal opened: the exceptions do not move while
    /// the choice previews (they are the modules' keys, which the choice does not write).
    pub own: Vec<Own>,
}

impl Shell {
    /// The row `Icons` was activated: the modal opens on the pack of Foundations.
    pub(crate) fn look_icons_open(&mut self, cx: &mut Context<Self>) {
        if self.look.icons.is_some() {
            return;
        }
        self.look_at();
        let current = self
            .settings
            .param_value(PARAM)
            .ok()
            .and_then(|value| IconPack::parse(&value))
            .unwrap_or_default();
        let registry = self.settings.registry();
        let reach = self.look.cache.reach(registry);
        let recipe = Recipe::build(&self.settings.look_input(), &reach);
        let decision = recipe.decision(DecisionKind::Icons);
        let exceptions: Vec<(String, String)> = decision
            .exceptions
            .iter()
            .chain(&decision.more_list)
            .filter_map(|exception| {
                let value = self.settings.param_value(&exception.id).ok()?;
                Some((exception.id.clone(), value))
            })
            .collect();
        self.look.icons = Some(IconsModal {
            session: IconSession::open(current.key()),
            own: own_packs(&exceptions),
        });
        cx.notify();
    }

    /// A pack is chosen: the draft shows it, and so does the desktop. Nothing is final before OK.
    pub(crate) fn look_icons_pick(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(modal) = self.look.icons.as_mut() else {
            return;
        };
        if modal.session.choose(id) {
            self.look_decide(DecisionWrite::Icons(id.to_owned()), false, cx);
        }
        cx.notify();
    }

    /// The pointer enters or leaves a row of the list: the right column shows the row under it.
    pub(crate) fn look_icons_hover(&mut self, id: &str, on: bool, cx: &mut Context<Self>) {
        if let Some(modal) = self.look.icons.as_mut() {
            modal.session.hover(id, on);
            cx.notify();
        }
    }

    /// OK: the choice is a step of the history; the choice the modal opened with leaves none.
    pub(crate) fn look_icons_ok(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.look.icons.take() else {
            return;
        };
        match modal.session.ok() {
            Closed::Chosen(_) => self.look_commit(PARAM, cx),
            Closed::Unchanged => {
                self.look_cancel_gesture(cx);
            }
        }
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// An exception was clicked: the modal closes as Cancel does (the draft is as it was found), and
    /// the page of the module opens, the window of its `Icons` line open (the mockup's `data-goto`).
    pub(crate) fn look_icons_goto(
        &mut self,
        kind: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = loof_settings_model::theme_editor::look::ICON_MODULES
            .iter()
            .find(|own| **own == kind)
        else {
            return;
        };
        self.look_icons_cancel(window, cx);
        self.look_goto(
            loof_settings_model::carve::Selection::new(
                loof_settings_model::carve::Object::module_type(*kind),
            ),
            cx,
        );
        self.row_window_follow(format!("rw-icons-{kind}").into());
        cx.notify();
    }

    /// Cancel, Escape, a click outside: the draft is as the modal found it.
    pub(crate) fn look_icons_cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(modal) = self.look.icons.take() else {
            return;
        };
        // A preview is on the desktop, or a choice was made and made back: either way the gesture is
        // still open on the draft, and giving it back leaves the draft as the modal found it.
        let _previewing = modal.session.cancel();
        self.look_cancel_gesture(cx);
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// The modal, over the window, while it is open.
    pub(crate) fn look_icons_modal(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.look.icons.as_ref()?;
        let t = tokens(cx);
        let color = t.colors.text;
        let pack_of = |key: &str| IconPack::parse(key).unwrap_or_default();
        let session = &modal.session;
        let (selected, shown) = (pack_of(session.selected()), pack_of(session.shown()));
        let element = IconModal::new(
            "icons-modal",
            IconPurpose::Pack,
            session.selected(),
            rendering(shown, &modal.own, color),
            footer(selected),
        )
        .anchored_to(self.look.icons_trigger.get())
        .rows(pack_rows(color))
        .groups(exceptions_group(&modal.own, color).into_iter().collect());
        let (pick, hover, ok, cancel, goto) = (
            cx.entity(),
            cx.entity(),
            cx.entity(),
            cx.entity(),
            cx.entity(),
        );
        Some(
            element
                .on_goto(move |kind, window, cx| {
                    let kind = kind.to_owned();
                    goto.update(cx, |shell, cx| shell.look_icons_goto(&kind, window, cx));
                })
                .on_pick(move |id, _, cx| {
                    let id = id.to_owned();
                    pick.update(cx, |shell, cx| shell.look_icons_pick(&id, cx));
                })
                .on_hover(move |id, on, _, cx| {
                    hover.update(cx, |shell, cx| shell.look_icons_hover(id, on, cx));
                })
                .on_ok(move |window, cx| {
                    ok.update(cx, |shell, cx| shell.look_icons_ok(window, cx));
                })
                .on_cancel(move |window, cx| {
                    cancel.update(cx, |shell, cx| shell.look_icons_cancel(window, cx));
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white() -> Hsla {
        gpui::hsla(0., 0., 1., 1.)
    }

    #[test]
    fn the_decision_row_shows_three_glyphs_of_the_pack() {
        let lucide = decision_glyphs(IconPack::Lucide, white());
        let gloof = decision_glyphs(IconPack::Gloof, white());
        assert_eq!(lucide.len(), 3);
        assert_eq!(gloof.len(), 3);
        assert_ne!(lucide, gloof, "another pack, other drawings");
        // The text colour is the ink: no default ink is left.
        for glyph in &lucide {
            assert!(glyph.body.contains("#ffffff"), "{}", glyph.body);
        }
        // A cpu, the network and a bell.
        assert_eq!(SAMPLE, [IconRole::Cpu, IconRole::Wifi3, IconRole::Bell]);
    }

    #[test]
    fn the_four_packs_are_rows_in_the_order_of_the_catalogue() {
        let rows = pack_rows(white());
        let ids: Vec<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["gloof", "lucide", "fluent", "phosphor"]);
        assert_eq!(rows[0].hint.as_deref(), Some("Default"));
        assert_eq!(rows[1].hint, None, "Lucide draws every state");
        assert_eq!(
            rows[2].hint, None,
            "Fluent draws every state, Ethernet with its plug"
        );
        assert!(rows.iter().all(|row| row.glyphs.len() == 3));
    }

    #[test]
    fn no_pack_needs_gloof_to_stand_in_today() {
        // Fluent's Ethernet is its plug; an unread bell is the bell of the pack, not gloof's.
        assert!(!is_stand_in(IconPack::Fluent, IconRole::Ethernet));
        assert!(!is_stand_in(IconPack::Phosphor, IconRole::BellUnread));
        assert!(!is_stand_in(IconPack::Gloof, IconRole::Ethernet));
        // The circling and the legend stay for the roles to come that a pack may lack.
        for pack in IconPack::ALL {
            assert!(stand_ins(pack).is_empty(), "{pack:?}");
            let shown = rendering(pack, &[], white());
            assert!(shown.legend.is_none(), "{pack:?}");
            assert!(
                shown
                    .states
                    .iter()
                    .all(|row| row.cells.iter().all(|cell| !cell.fallback)),
                "{pack:?}"
            );
        }
    }

    #[test]
    fn the_right_column_shows_the_eight_modules_and_every_state() {
        let shown = rendering(IconPack::Lucide, &[], white());
        assert_eq!(shown.title, "Lucide on your modules");
        // Media and Weather too; Date & time has no glyph a pack draws.
        assert_eq!(shown.strip.len(), 8);
        let titles: Vec<&str> = shown.states.iter().map(|row| row.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Network", "Volume", "Notifications", "Media", "Weather"]
        );
        let counts: Vec<usize> = shown.states.iter().map(|row| row.cells.len()).collect();
        assert_eq!(counts, [8, 3, 2, 4, 9]);
        assert!(shown.legend.is_none(), "every pack draws every state");
    }

    #[test]
    fn the_exceptions_are_the_modules_that_keep_their_own_pack() {
        let own = own_packs(&[
            ("modules.net.icon.pack".to_owned(), "fluent".to_owned()),
            ("modules.cpu.icon.pack".to_owned(), "phosphor".to_owned()),
            // Not a module's pack, not a pack, not a module a pack draws: left out.
            ("modules.cpu.icon.size".to_owned(), "lucide".to_owned()),
            (
                "modules.disk.icon.pack".to_owned(),
                "{icons.pack}".to_owned(),
            ),
            ("modules.clock.icon.pack".to_owned(), "lucide".to_owned()),
        ]);
        assert_eq!(
            own,
            [
                Own {
                    kind: "cpu".to_owned(),
                    pack: IconPack::Phosphor,
                    free: None
                },
                Own {
                    kind: "net".to_owned(),
                    pack: IconPack::Fluent,
                    free: None
                },
            ],
            "in the order of the Bar"
        );
        assert!(exceptions_group(&[], white()).is_none());
        let group = exceptions_group(&own, white()).expect("a group");
        assert_eq!(group.title, "Exceptions");
        let rows: Vec<(&str, &str)> = group
            .notes
            .iter()
            .map(|note| (note.name.as_str(), note.value.as_str()))
            .collect();
        assert_eq!(rows, [("CPU", "Phosphor"), ("Network", "Fluent")]);

        // A module that keeps its own is drawn in it whatever the pack shown, and says so.
        let shown = rendering(IconPack::Lucide, &own, white());
        let net = &shown.states[0];
        assert_eq!(net.title, "Network \u{b7} keeps its own");
        assert!(net.cells.iter().all(|cell| !cell.fallback));
        assert_eq!(
            net.cells[0].art,
            art(IconPack::Fluent, IconRole::Wifi3, white())
        );
    }

    #[test]
    fn an_exception_with_a_free_icon_shows_its_name_and_leads_to_the_module() {
        let own = own_packs(&[
            (
                "modules.net.icon".to_owned(),
                "phosphor:wifi-high".to_owned(),
            ),
            ("modules.cpu.icon.pack".to_owned(), "fluent".to_owned()),
            // No catalogue holds it: not an exception.
            (
                "modules.vol.icon".to_owned(),
                "lucide:no-such-icon-at-all".to_owned(),
            ),
        ]);
        assert_eq!(own.len(), 2);
        assert_eq!(own[1].free.as_deref(), Some("phosphor:wifi-high"));
        let group = exceptions_group(&own, white()).expect("a group");
        let rows: Vec<(&str, &str, Option<&str>)> = group
            .notes
            .iter()
            .map(|note| {
                (
                    note.name.as_str(),
                    note.value.as_str(),
                    note.goto.as_deref(),
                )
            })
            .collect();
        // Each row leads to its module's page.
        assert_eq!(
            rows,
            [
                ("CPU", "Fluent", Some("cpu")),
                ("Network", "wifi-high", Some("net"))
            ]
        );
        // The module draws its free icon in every state, circled nowhere.
        let shown = rendering(IconPack::Lucide, &own, white());
        let net = &shown.states[0];
        assert!(net.cells.iter().all(|cell| !cell.fallback));
        assert!(net.cells.iter().all(|cell| cell.art == net.cells[0].art));
    }

    #[test]
    fn the_footer_names_the_decision_and_the_pack() {
        let footer = footer(IconPack::Phosphor);
        assert_eq!(footer.value, "phosphor");
        assert_eq!(footer.name, "Theme \u{b7} Icons");
    }
}
