//! IPC vocabulary for global Windows shell actions.

use serde_json::{Value, json};

/// UI-to-core command methods.
pub mod method {
    /// Opens the native Start menu.
    pub const START_MENU: &str = "system.start_menu";
    /// Opens the first-party Settings application, optionally on a page and in a presentation:
    /// `{ route?, action?, presentation?, anchor?, avoid? }` (see
    /// [`OpenSettings`](super::OpenSettings)). Without params, Settings opens as it always did.
    pub const OPEN_SETTINGS: &str = "system.open_settings";
    /// Opens the native Windows Quick Settings panel.
    pub const QUICK_SETTINGS: &str = "system.quick_settings";
    /// Raises the default render endpoint volume by one Windows step.
    pub const VOLUME_UP: &str = "system.volume_up";
    /// Lowers the default render endpoint volume by one Windows step.
    pub const VOLUME_DOWN: &str = "system.volume_down";
    /// Opens Task Manager or Resource Monitor from a closed `manager` vocabulary.
    pub const TASK_MANAGER: &str = "system.task_manager";
    /// Opens the Windows Storage settings page.
    pub const STORAGE_SETTINGS: &str = "system.storage_settings";
    /// Opens the Windows Battery saver/energy settings page.
    pub const BATTERY_SETTINGS: &str = "system.battery_settings";
    /// Opens the Windows privacy page that grants access to notifications.
    pub const NOTIFICATIONS_SETTINGS: &str = "system.notifications_settings";
    /// What a Bar module's Flyout shows beyond its chip: `{ module }` answers the struct of
    /// [`crate::module_detail`] for that module. Read only, and only while a Flyout asks.
    pub const MODULE_DETAIL: &str = "system.module_detail";
    /// Opens the Windows Network & internet settings page.
    pub const NETWORK_SETTINGS: &str = "system.network_settings";
    /// Opens the Windows list of available networks (the NET Flyout offline).
    pub const AVAILABLE_NETWORKS: &str = "system.available_networks";
    /// Opens the Windows Sound settings page.
    pub const SOUND_SETTINGS: &str = "system.sound_settings";
    /// Opens the Windows volume mixer settings page.
    pub const VOLUME_MIXER: &str = "system.volume_mixer";
    /// Opens the Windows Date & time settings page (the calendar of the date and time module).
    pub const DATETIME_SETTINGS: &str = "system.datetime_settings";
    /// Opens a local drive in Explorer: `{ root }`, exactly a drive root such as `D:\`.
    pub const OPEN_DRIVE: &str = "system.open_drive";
    /// Sets the default output volume: `{ pct }`, 0–100, without the Windows volume OSD.
    pub const SET_VOLUME: &str = "system.set_volume";
    /// Mutes or unmutes the default output: `{ muted }`.
    pub const SET_MUTE: &str = "system.set_mute";
    /// Makes an active output the default one: `{ id }`, an id of
    /// [`AudioDetail`](crate::module_detail::AudioDetail).
    pub const SET_OUTPUT: &str = "system.set_output";
    /// Locks the interactive Windows session.
    pub const LOCK: &str = "system.lock";
    /// Suspends the computer to sleep.
    pub const SLEEP: &str = "system.sleep";
    /// Signs out the interactive user.
    pub const SIGN_OUT: &str = "system.sign_out";
    /// Restarts Windows.
    pub const RESTART: &str = "system.restart";
    /// Shuts down and powers off Windows.
    pub const SHUTDOWN: &str = "system.shutdown";
}

/// Topic of the event the core sends to a running Settings when `system.open_settings` carries a
/// page. The event is delivered to the Settings connection without a subscription (like the
/// Scratchpad event to the Popup), so no role needs the topic in its subscription allow-list. Its
/// payload is [`OpenSettings::payload`].
pub const OPEN_SETTINGS_TOPIC: &str = "open_settings";

/// Longest route text accepted, in bytes. The deepest real route (a Theme document, an Effect or
/// a Library item under a tab) stays far below it.
pub const MAX_ROUTE_LEN: usize = 160;

/// Command-line prefix of the route handed to a Settings that is not running yet. The value is
/// glued to the flag so the route is one argument, never split or reinterpreted.
pub const ROUTE_ARGUMENT_PREFIX: &str = "--route=";

/// Command-line prefix of the action handed to a Settings that is not running yet.
pub const ACTION_ARGUMENT_PREFIX: &str = "--action=";

/// Command-line argument of a Settings that opens in Carve, the compact editor. It is the
/// [`Presentation::Carve`] flag; `loof_profile::install::SETTINGS_CARVE_ARG` is the same text (a
/// test of the core keeps them equal).
pub const CARVE_ARGUMENT: &str = "--carve";

/// Command-line argument of a Settings that opens on its tour: the core passes it when the
/// user has not seen [`TOUR_EDITION`] yet. Settings shows the steps the user has not seen.
pub const TOUR_ARGUMENT: &str = "--tour";

/// The edition of the tour of Settings. An update whose novelties deserve a tour adds its steps to
/// the tour, marks them with the next edition and raises this number: a new installation sees every
/// step, an update only the steps of the editions it has not seen. Edition 1 is the tour of the
/// 0.2, shown in full once to everyone, new installations and updates alike.
pub const TOUR_EDITION: u32 = 1;

/// Command-line prefix of the anchor handed to a Settings that is not running yet: `--anchor=x,y`.
pub const ANCHOR_ARGUMENT_PREFIX: &str = "--anchor=";

/// Command-line prefix of the rectangle to keep clear, handed to a Settings that is not running
/// yet: `--avoid=left,top,right,bottom`.
pub const AVOID_ARGUMENT_PREFIX: &str = "--avoid=";

/// Largest absolute value of a screen coordinate accepted in an [`Anchor`] or an [`Avoid`]
/// rectangle, in physical pixels. The virtual desktop of Windows stays well inside it; a value
/// beyond is a mistake or an attack, never a place.
pub const MAX_COORDINATE: i32 = 100_000;

/// How the Settings window shows itself. The vocabulary is closed: a presentation is a name, and
/// an unknown name is ignored. No presentation is full Settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presentation {
    /// The compact editor, placed next to the object it edits ([`OpenSettings::anchor`]).
    Carve,
}

impl Presentation {
    pub const ALL: [Presentation; 1] = [Self::Carve];

    /// The name of the presentation on the wire.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Carve => "carve",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|known| known.slug() == slug)
    }
}

/// The point the compact editor opens next to, in physical pixels of the virtual desktop: the
/// right-click of a Dock or a Bar, the tray icon. It picks the monitor and the side; it is never
/// a size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub x: i32,
    pub y: i32,
}

/// A rectangle the editor must not cover, `[left, top, right, bottom]` in physical pixels of the
/// virtual desktop: the window of the Dock or the Bar being edited.
pub type Avoid = [i32; 4];

fn in_range(value: i32) -> bool {
    (-MAX_COORDINATE..=MAX_COORDINATE).contains(&value)
}

impl Anchor {
    /// Whether both coordinates are within [`MAX_COORDINATE`].
    pub fn is_valid(self) -> bool {
        in_range(self.x) && in_range(self.y)
    }

    /// Reads `x,y` (the `--anchor=` value): two whole numbers, nothing else.
    pub fn from_text(text: &str) -> Option<Self> {
        let [x, y] = parse_integers::<2>(text)?;
        Some(Self { x, y }).filter(|anchor| anchor.is_valid())
    }

    /// The `--anchor=` value.
    pub fn to_text(self) -> String {
        format!("{},{}", self.x, self.y)
    }

    /// Reads `{ x, y }`, whole numbers only.
    pub fn from_json(value: &Value) -> Option<Self> {
        let object = value.as_object()?;
        if object.len() != 2 {
            return None;
        }
        let coordinate = |key: &str| i32::try_from(object.get(key)?.as_i64()?).ok();
        Some(Self {
            x: coordinate("x")?,
            y: coordinate("y")?,
        })
        .filter(|anchor| anchor.is_valid())
    }
}

/// Whether `avoid` is a non-empty rectangle within [`MAX_COORDINATE`].
pub fn is_valid_avoid(avoid: &Avoid) -> bool {
    avoid.iter().all(|value| in_range(*value)) && avoid[2] > avoid[0] && avoid[3] > avoid[1]
}

/// Reads `left,top,right,bottom` (the `--avoid=` value).
pub fn avoid_from_text(text: &str) -> Option<Avoid> {
    parse_integers::<4>(text).filter(is_valid_avoid)
}

/// The `--avoid=` value.
pub fn avoid_to_text(avoid: &Avoid) -> String {
    format!("{},{},{},{}", avoid[0], avoid[1], avoid[2], avoid[3])
}

/// Reads `[left, top, right, bottom]`, whole numbers only.
pub fn avoid_from_json(value: &Value) -> Option<Avoid> {
    let items = value.as_array()?;
    if items.len() != 4 {
        return None;
    }
    let mut avoid = [0; 4];
    for (slot, item) in avoid.iter_mut().zip(items) {
        *slot = i32::try_from(item.as_i64()?).ok()?;
    }
    Some(avoid).filter(is_valid_avoid)
}

/// `N` comma-separated whole numbers, each an optional `-` and ASCII digits (no `+`, no spaces),
/// at most 7 characters long: bounded before any parsing.
fn parse_integers<const N: usize>(text: &str) -> Option<[i32; N]> {
    let mut values = [0; N];
    let mut parts = text.split(',');
    for slot in &mut values {
        let part = parts.next()?;
        let digits = part.strip_prefix('-').unwrap_or(part);
        if digits.is_empty() || part.len() > 7 || !digits.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        *slot = part.parse().ok()?;
    }
    parts.next().is_none().then_some(values)
}

/// What Settings does once it is on the requested page. The vocabulary is closed: an action is a
/// name, never a command, and an unknown name is ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    /// Opens the "Manage applications" dialog of a Dock's `applications` Module. Honoured only on
    /// a Dock page whose composition holds that Module.
    ManageApplications,
    /// Removes the module the route names ([`module_route_node`]) from its Bar or Dock, as the
    /// editor's own `Remove` does (`Remove Clock` of the right-click menu). Honoured only on
    /// the page of an object whose composition holds that module.
    RemoveModule,
    /// Opens the `Add a module` sheet of the Bar or the Dock the route names (`Add a module` of the
    /// right-click menu).
    AddModule,
}

impl SettingsAction {
    pub const ALL: [SettingsAction; 3] = [
        Self::ManageApplications,
        Self::RemoveModule,
        Self::AddModule,
    ];

    /// The name of the action on the wire and on the command line.
    pub fn slug(self) -> &'static str {
        match self {
            Self::ManageApplications => "manage-applications",
            Self::RemoveModule => "remove-module",
            Self::AddModule => "add-module",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|action| action.slug() == slug)
    }
}

/// The zones of a Bar or a Dock, as a module's place names them in a route node.
const MODULE_ZONES: [&str; 3] = ["start", "center", "end"];

/// The node of a route that names one module where it stands: `modules.<type>.<zone>.<index>`
/// (`modules.datetime.end.2`), `type` being the registry segment of the module (`active-window`).
/// The page of the object opens on that module, and [`SettingsAction::RemoveModule`] removes it.
/// `None` when a part would not be one segment of the route alphabet.
pub fn module_route_node(segment: &str, zone: &str, index: usize) -> Option<String> {
    let segment_ok = !segment.is_empty()
        && segment.len() <= 40
        && segment.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte)
        });
    (segment_ok && MODULE_ZONES.contains(&zone))
        .then(|| format!("modules.{segment}.{zone}.{index}"))
}

/// What a route node that names a module says: its type and, when given, its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModuleNode<'a> {
    /// The registry segment of the module type (`datetime`).
    pub segment: &'a str,
    /// Its zone (`start`, `center`, `end`) and its index in it.
    pub place: Option<(&'a str, usize)>,
}

/// Reads a node of the form [`module_route_node`] writes, or the older `modules.<type>` (anything
/// after the type that is not a place, a part such as `modules.cpu.chip`, is no place). `None` for
/// a node that names no module.
pub fn parse_module_route_node(node: &str) -> Option<ModuleNode<'_>> {
    let rest = node.strip_prefix("modules.")?;
    let mut parts = rest.split('.');
    let segment = parts.next().filter(|segment| !segment.is_empty())?;
    let place = match (parts.next(), parts.next(), parts.next()) {
        (Some(zone), Some(index), None) if MODULE_ZONES.contains(&zone) => {
            index.parse().ok().map(|index| (zone, index))
        }
        _ => None,
    };
    Some(ModuleNode { segment, place })
}

/// Whether `route` has the shape of the path form of a Settings route (`Route::to_path`):
/// non-empty, at most [`MAX_ROUTE_LEN`] bytes, a lowercase letter first (so it never reads as a
/// flag), then ASCII letters, digits and `- _ . / # *` only. Whether it names a page is for
/// Settings to say (`Route::from_path`).
pub fn is_valid_route_text(route: &str) -> bool {
    route.len() <= MAX_ROUTE_LEN
        && route.starts_with(|first: char| first.is_ascii_lowercase())
        && route.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || matches!(character, '-' | '_' | '.' | '/' | '#' | '*')
        })
}

/// The parameters of `system.open_settings`: the page Settings opens on, what it does there, and
/// how the window shows itself.
///
/// All of it is data, not a command line: the route is bounded and restricted to a small alphabet
/// ([`is_valid_route_text`]), the action and the presentation come from closed vocabularies
/// ([`SettingsAction`], [`Presentation`]), the anchor and the rectangle to avoid are bounded whole
/// numbers, and whatever fails is dropped with a reason rather than refused. An empty request is
/// today's behaviour: open Settings, or bring it forward.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenSettings {
    /// The path form of a Settings route, such as `objects/docks/main-dock/modules`.
    pub route: Option<String>,
    /// Needs a route: an action alone has no page to act on.
    pub action: Option<SettingsAction>,
    /// `None` is full Settings. A Carve request reaches a running Settings through its command
    /// line only (the second instance forwards it), never as an [`OPEN_SETTINGS_TOPIC`] event.
    pub presentation: Option<Presentation>,
    /// Where the compact editor opens. Needs a presentation: full Settings has no place to keep.
    /// Without it the window opens next to the pointer.
    pub anchor: Option<Anchor>,
    /// A rectangle the compact editor must not cover. Needs a presentation.
    pub avoid: Option<Avoid>,
}

/// The parts of a request as read from a wire form, before the rules that tie them together.
#[derive(Default)]
struct Parts<'a> {
    route: Option<&'a str>,
    action: Option<&'a str>,
    presentation: Option<Presentation>,
    anchor: Option<Anchor>,
    avoid: Option<Avoid>,
}

impl OpenSettings {
    /// The request as the route and the action a caller gave. Returns it with one line per part
    /// that was ignored.
    pub fn from_texts(route: Option<&str>, action: Option<&str>) -> (Self, Vec<String>) {
        Self::assemble(
            Parts {
                route,
                action,
                ..Parts::default()
            },
            Vec::new(),
        )
    }

    /// Applies the rules that tie the parts together, whatever form they came from.
    fn assemble(parts: Parts<'_>, mut ignored: Vec<String>) -> (Self, Vec<String>) {
        let route = parts.route.and_then(|text| {
            if is_valid_route_text(text) {
                Some(text.to_owned())
            } else {
                ignored.push(format!(
                    "route ignored: it must be 1 to {MAX_ROUTE_LEN} characters, start with a \
                     lowercase letter and use only letters, digits and - _ . / # * ({} given)",
                    text.chars().count()
                ));
                None
            }
        });
        let action = parts.action.and_then(|text| {
            let known = SettingsAction::from_slug(text);
            if known.is_none() {
                ignored.push(format!(
                    "action ignored: unknown action ({} characters)",
                    text.chars().count().min(MAX_ROUTE_LEN)
                ));
            }
            known
        });
        let action = if route.is_none() && action.is_some() {
            ignored.push("action ignored: it needs a valid route".to_owned());
            None
        } else {
            action
        };
        let (anchor, avoid) = if parts.presentation.is_none() {
            if parts.anchor.is_some() {
                ignored.push("anchor ignored: it needs the carve presentation".to_owned());
            }
            if parts.avoid.is_some() {
                ignored.push("avoid ignored: it needs the carve presentation".to_owned());
            }
            (None, None)
        } else {
            (parts.anchor, parts.avoid)
        };
        let request = Self {
            route,
            action,
            presentation: parts.presentation,
            anchor,
            avoid,
        };
        (request, ignored)
    }

    /// Reads `{ route?, action?, presentation?, anchor?, avoid? }`. `null`, a missing field or a
    /// non-object means "nothing requested"; a field of the wrong type is ignored like an invalid
    /// one.
    pub fn from_params(params: &Value) -> (Self, Vec<String>) {
        let mut ignored = Vec::new();
        let mut text = |key: &str| match params.get(key) {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.as_str()),
            Some(_) => {
                ignored.push(format!("{key} ignored: it must be a string"));
                None
            }
        };
        let (route, action, presentation) = (text("route"), text("action"), text("presentation"));
        let presentation = presentation.and_then(|text| {
            let known = Presentation::from_slug(text);
            if known.is_none() {
                ignored.push(format!(
                    "presentation ignored: unknown presentation ({} characters)",
                    text.chars().count().min(MAX_ROUTE_LEN)
                ));
            }
            known
        });
        let anchor = params
            .get("anchor")
            .filter(|value| !value.is_null())
            .and_then(|value| {
                let read = Anchor::from_json(value);
                if read.is_none() {
                    ignored.push(
                        "anchor ignored: it must be { x, y } in whole physical pixels within the \
                         virtual desktop"
                            .to_owned(),
                    );
                }
                read
            });
        let avoid = params
            .get("avoid")
            .filter(|value| !value.is_null())
            .and_then(|value| {
                let read = avoid_from_json(value);
                if read.is_none() {
                    ignored.push(
                        "avoid ignored: it must be [left, top, right, bottom] in whole physical \
                         pixels, non-empty"
                            .to_owned(),
                    );
                }
                read
            });
        Self::assemble(
            Parts {
                route,
                action,
                presentation,
                anchor,
                avoid,
            },
            ignored,
        )
    }

    /// Reads the command line of a Settings started by the core (`--carve`, `--route=<route>`,
    /// `--action=<action>`, `--anchor=<x,y>`, `--avoid=<l,t,r,b>`); every other argument belongs
    /// to someone else and is left alone. A flag given twice keeps its first value.
    pub fn from_arguments<'a>(arguments: impl IntoIterator<Item = &'a str>) -> (Self, Vec<String>) {
        let (mut route, mut action, mut anchor, mut avoid) = (None, None, None, None);
        let mut carve = false;
        let mut ignored = Vec::new();
        for argument in arguments {
            if argument == CARVE_ARGUMENT {
                if carve {
                    ignored.push("a repeated argument was ignored".to_owned());
                }
                carve = true;
                continue;
            }
            let (slot, value) = if let Some(value) = argument.strip_prefix(ROUTE_ARGUMENT_PREFIX) {
                (&mut route, value)
            } else if let Some(value) = argument.strip_prefix(ACTION_ARGUMENT_PREFIX) {
                (&mut action, value)
            } else if let Some(value) = argument.strip_prefix(ANCHOR_ARGUMENT_PREFIX) {
                (&mut anchor, value)
            } else if let Some(value) = argument.strip_prefix(AVOID_ARGUMENT_PREFIX) {
                (&mut avoid, value)
            } else {
                continue;
            };
            if slot.is_some() {
                ignored.push("a repeated argument was ignored".to_owned());
            } else {
                *slot = Some(value);
            }
        }
        let anchor = anchor.and_then(|text| {
            let read = Anchor::from_text(text);
            if read.is_none() {
                ignored.push("anchor ignored: it must be x,y in whole physical pixels".to_owned());
            }
            read
        });
        let avoid = avoid.and_then(|text| {
            let read = avoid_from_text(text);
            if read.is_none() {
                ignored.push(
                    "avoid ignored: it must be left,top,right,bottom in whole physical pixels, \
                     non-empty"
                        .to_owned(),
                );
            }
            read
        });
        Self::assemble(
            Parts {
                route,
                action,
                presentation: carve.then_some(Presentation::Carve),
                anchor,
                avoid,
            },
            ignored,
        )
    }

    /// Nothing was requested.
    pub fn is_empty(&self) -> bool {
        self.route.is_none() && self.presentation.is_none()
    }

    /// The command-line arguments that start a Settings on this request: none for an empty one;
    /// otherwise `--carve` for the compact editor, `--route=<route>` and, with an action,
    /// `--action=<action>`, then `--anchor=<x,y>` and `--avoid=<l,t,r,b>` when given. One argument
    /// per part, so the route is never split.
    pub fn arguments(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        if self.presentation == Some(Presentation::Carve) {
            arguments.push(CARVE_ARGUMENT.to_owned());
        }
        if let Some(route) = &self.route {
            arguments.push(format!("{ROUTE_ARGUMENT_PREFIX}{route}"));
            if let Some(action) = self.action {
                arguments.push(format!("{ACTION_ARGUMENT_PREFIX}{}", action.slug()));
            }
        }
        if let Some(anchor) = self.anchor {
            arguments.push(format!("{ANCHOR_ARGUMENT_PREFIX}{}", anchor.to_text()));
        }
        if let Some(avoid) = &self.avoid {
            arguments.push(format!("{AVOID_ARGUMENT_PREFIX}{}", avoid_to_text(avoid)));
        }
        arguments
    }

    /// The payload of the [`OPEN_SETTINGS_TOPIC`] event, readable by [`Self::from_params`].
    pub fn payload(&self) -> Value {
        let mut payload = json!({});
        if let Some(route) = &self.route {
            payload["route"] = json!(route);
            if let Some(action) = self.action {
                payload["action"] = json!(action.slug());
            }
        }
        if let Some(presentation) = self.presentation {
            payload["presentation"] = json!(presentation.slug());
            if let Some(anchor) = self.anchor {
                payload["anchor"] = json!({ "x": anchor.x, "y": anchor.y });
            }
            if let Some(avoid) = &self.avoid {
                payload["avoid"] = json!(avoid);
            }
        }
        payload
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        Anchor, CARVE_ARGUMENT, MAX_COORDINATE, MAX_ROUTE_LEN, OpenSettings, Presentation,
        SettingsAction, avoid_from_text, is_valid_route_text, method,
    };

    #[test]
    fn methods_keep_the_system_namespace() {
        for method in [
            method::START_MENU,
            method::OPEN_SETTINGS,
            method::QUICK_SETTINGS,
            method::VOLUME_UP,
            method::VOLUME_DOWN,
            method::TASK_MANAGER,
            method::STORAGE_SETTINGS,
            method::BATTERY_SETTINGS,
            method::NOTIFICATIONS_SETTINGS,
            method::MODULE_DETAIL,
            method::NETWORK_SETTINGS,
            method::AVAILABLE_NETWORKS,
            method::SOUND_SETTINGS,
            method::VOLUME_MIXER,
            method::DATETIME_SETTINGS,
            method::OPEN_DRIVE,
            method::SET_VOLUME,
            method::SET_MUTE,
            method::SET_OUTPUT,
            method::LOCK,
            method::SLEEP,
            method::SIGN_OUT,
            method::RESTART,
            method::SHUTDOWN,
        ] {
            assert!(method.starts_with("system."));
        }
    }

    const ROUTE: &str = "objects/docks/main-dock/modules";

    #[test]
    fn no_params_open_settings_as_before() {
        for params in [json!(null), json!({}), json!([]), json!("route")] {
            let (request, ignored) = OpenSettings::from_params(&params);
            assert_eq!(request, OpenSettings::default());
            assert!(request.is_empty());
            assert!(request.arguments().is_empty());
            assert_eq!(request.payload(), json!({}));
            assert!(ignored.is_empty(), "{params}: {ignored:?}");
        }
    }

    #[test]
    fn a_route_and_an_action_are_read_and_written_back() {
        let params = json!({ "route": ROUTE, "action": "manage-applications" });
        let (request, ignored) = OpenSettings::from_params(&params);
        assert!(ignored.is_empty());
        assert_eq!(request.route.as_deref(), Some(ROUTE));
        assert_eq!(request.action, Some(SettingsAction::ManageApplications));
        // One argument per part: the route is never split.
        assert_eq!(
            request.arguments(),
            vec![
                format!("--route={ROUTE}"),
                "--action=manage-applications".to_owned()
            ]
        );
        assert_eq!(request.payload(), params);
        // The command line and the event read back to the same request.
        let arguments = request.arguments();
        let (from_line, ignored) =
            OpenSettings::from_arguments(arguments.iter().map(String::as_str));
        assert!(ignored.is_empty());
        assert_eq!(from_line, request);
        assert_eq!(OpenSettings::from_params(&request.payload()).0, request);
    }

    #[test]
    fn a_route_alone_navigates() {
        let (request, ignored) = OpenSettings::from_params(&json!({ "route": "advanced" }));
        assert!(ignored.is_empty());
        assert_eq!(request.arguments(), vec!["--route=advanced".to_owned()]);
        assert_eq!(request.action, None);
    }

    #[test]
    fn a_route_must_be_short_and_made_of_the_route_alphabet() {
        assert!(is_valid_route_text("overview"));
        assert!(is_valid_route_text("objects/docks/*"));
        assert!(is_valid_route_text(
            "appearance/theme/my_theme.v2#dock.items"
        ));
        assert!(is_valid_route_text(&"a".repeat(MAX_ROUTE_LEN)));
        for refused in [
            "",
            "-rf",
            "--route=x",
            "/overview",
            "Overview",
            "objects docks",
            "objects/docks\n",
            "objects\\docks",
            "a\"b",
            "a'b",
            "a&b",
            "a|b",
            "a;b",
            "a%20b",
            "a$(b)",
            "é",
        ] {
            assert!(!is_valid_route_text(refused), "{refused:?}");
        }
        assert!(!is_valid_route_text(&"a".repeat(MAX_ROUTE_LEN + 1)));
    }

    #[test]
    fn what_fails_is_dropped_with_a_reason_and_never_refused() {
        // A bad route takes its action with it.
        let (request, ignored) = OpenSettings::from_params(
            &json!({ "route": "overview; calc.exe", "action": "manage-applications" }),
        );
        assert!(request.is_empty());
        assert_eq!(request.action, None);
        assert_eq!(ignored.len(), 2, "{ignored:?}");
        // An unknown action keeps the page.
        let (request, ignored) =
            OpenSettings::from_params(&json!({ "route": ROUTE, "action": "format-disk" }));
        assert_eq!(request.route.as_deref(), Some(ROUTE));
        assert_eq!(request.action, None);
        assert_eq!(ignored.len(), 1);
        // An action alone has no page.
        let (request, ignored) =
            OpenSettings::from_params(&json!({ "action": "manage-applications" }));
        assert!(request.is_empty() && request.action.is_none());
        assert_eq!(ignored.len(), 1);
        // Wrong types.
        let (request, ignored) = OpenSettings::from_params(&json!({ "route": 4, "action": [] }));
        assert!(request.is_empty());
        assert_eq!(ignored.len(), 2);
        // No dropped part echoes what the caller sent.
        let (_, ignored) = OpenSettings::from_params(&json!({ "route": "x y", "action": "boom" }));
        assert!(ignored.iter().all(|line| !line.contains("boom")));
    }

    #[test]
    fn the_command_line_is_read_leniently() {
        let line = [
            "--route=advanced",
            "--uninstall",
            "--action=manage-applications",
        ];
        let (request, ignored) = OpenSettings::from_arguments(line);
        assert!(ignored.is_empty());
        assert_eq!(request.route.as_deref(), Some("advanced"));
        assert_eq!(request.action, Some(SettingsAction::ManageApplications));
        // The first value of a repeated flag wins.
        let (request, ignored) =
            OpenSettings::from_arguments(["--route=advanced", "--route=overview"]);
        assert_eq!(request.route.as_deref(), Some("advanced"));
        assert_eq!(ignored.len(), 1);
        // A space-separated value is not the glued form: nothing is read from it.
        let (request, _) = OpenSettings::from_arguments(["--route", "advanced"]);
        assert!(request.is_empty());
        let (request, _) = OpenSettings::from_arguments(std::iter::empty());
        assert!(request.is_empty());
    }

    #[test]
    fn action_names_are_a_closed_vocabulary() {
        for action in SettingsAction::ALL {
            assert_eq!(SettingsAction::from_slug(action.slug()), Some(action));
        }
        assert_eq!(SettingsAction::from_slug("Manage-Applications"), None);
        assert_eq!(SettingsAction::from_slug(""), None);
        assert_eq!(SettingsAction::ALL.len(), 3);
    }

    #[test]
    fn a_module_route_node_names_the_module_where_it_stands() {
        use super::{ModuleNode, module_route_node, parse_module_route_node};
        let node = module_route_node("datetime", "end", 2).expect("a node");
        assert_eq!(node, "modules.datetime.end.2");
        assert_eq!(
            parse_module_route_node(&node),
            Some(ModuleNode {
                segment: "datetime",
                place: Some(("end", 2)),
            })
        );
        // The old form (`Set location` of the Weather Flyout): the type alone.
        assert_eq!(
            parse_module_route_node("modules.weather"),
            Some(ModuleNode {
                segment: "weather",
                place: None,
            })
        );
        // A part of a module is no place: the type alone.
        assert_eq!(
            parse_module_route_node("modules.cpu.chip").map(|node| node.place),
            Some(None)
        );
        // Only the three zones, a short type of the route alphabet.
        assert_eq!(module_route_node("cpu", "middle", 0), None);
        assert_eq!(module_route_node("a b", "end", 0), None);
        assert_eq!(module_route_node("", "end", 0), None);
        assert_eq!(parse_module_route_node("shell.background"), None);
        // What the shell sends is a route the core keeps.
        let route = format!("objects/status-bars/bar/modules#{node}");
        assert!(is_valid_route_text(&route));
    }

    fn carve_params() -> serde_json::Value {
        json!({
            "route": "objects/docks/main-dock/appearance",
            "presentation": "carve",
            "anchor": { "x": 1250, "y": -40 },
            "avoid": [-1920, 1000, 0, 1080],
        })
    }

    #[test]
    fn a_carve_request_round_trips_through_the_params_the_payload_and_the_command_line() {
        let params = carve_params();
        let (request, ignored) = OpenSettings::from_params(&params);
        assert!(ignored.is_empty(), "{ignored:?}");
        assert_eq!(request.presentation, Some(Presentation::Carve));
        assert_eq!(request.anchor, Some(Anchor { x: 1250, y: -40 }));
        assert_eq!(request.avoid, Some([-1920, 1000, 0, 1080]));
        assert!(!request.is_empty());
        assert_eq!(request.payload(), params);
        assert_eq!(
            request.arguments(),
            vec![
                "--carve".to_owned(),
                "--route=objects/docks/main-dock/appearance".to_owned(),
                "--anchor=1250,-40".to_owned(),
                "--avoid=-1920,1000,0,1080".to_owned(),
            ]
        );
        let arguments = request.arguments();
        let (from_line, ignored) =
            OpenSettings::from_arguments(arguments.iter().map(String::as_str));
        assert!(ignored.is_empty(), "{ignored:?}");
        assert_eq!(from_line, request);
        assert_eq!(OpenSettings::from_params(&request.payload()).0, request);
    }

    #[test]
    fn carve_alone_is_a_request_and_needs_no_place() {
        // The notification-area icon and the Launcher: no object, no anchor.
        let (request, ignored) = OpenSettings::from_params(&json!({ "presentation": "carve" }));
        assert!(ignored.is_empty());
        assert!(!request.is_empty());
        assert_eq!(request.route, None);
        assert_eq!(request.arguments(), vec![CARVE_ARGUMENT.to_owned()]);
        assert_eq!(
            OpenSettings::from_arguments([CARVE_ARGUMENT]).0,
            request,
            "the flag alone reads back"
        );
        // Older requests are untouched: no presentation, nothing new on the line.
        let (request, ignored) = OpenSettings::from_params(&json!({ "route": "advanced" }));
        assert!(ignored.is_empty());
        assert_eq!(request.presentation, None);
        assert_eq!(request.anchor, None);
        assert_eq!(request.payload(), json!({ "route": "advanced" }));
    }

    #[test]
    fn an_anchor_and_an_avoid_need_the_carve_presentation() {
        let (request, ignored) = OpenSettings::from_params(&json!({
            "route": "advanced",
            "anchor": { "x": 1, "y": 2 },
            "avoid": [0, 0, 10, 10],
        }));
        assert_eq!(request.route.as_deref(), Some("advanced"));
        assert_eq!((request.anchor, request.avoid), (None, None));
        assert_eq!(ignored.len(), 2, "{ignored:?}");
        let (request, ignored) = OpenSettings::from_arguments(["--anchor=1,2", "--avoid=0,0,9,9"]);
        assert!(request.is_empty());
        assert_eq!(ignored.len(), 2);
    }

    #[test]
    fn an_anchor_and_an_avoid_are_bounded_whole_numbers() {
        let read = |anchor: serde_json::Value, avoid: serde_json::Value| {
            OpenSettings::from_params(
                &json!({ "presentation": "carve", "anchor": anchor, "avoid": avoid }),
            )
        };
        // At the limit.
        let edge = MAX_COORDINATE;
        let (request, ignored) = read(
            json!({ "x": edge, "y": -edge }),
            json!([-edge, -edge, edge, edge]),
        );
        assert!(ignored.is_empty(), "{ignored:?}");
        assert!(request.anchor.is_some() && request.avoid.is_some());
        // Beyond it, fractional, missing, extra, or of the wrong type: dropped one by one, the
        // presentation stays.
        for anchor in [
            json!({ "x": edge + 1, "y": 0 }),
            json!({ "x": 1.5, "y": 0 }),
            json!({ "x": 1 }),
            json!({ "x": 1, "y": 2, "z": 3 }),
            json!({ "x": "1", "y": 2 }),
            json!([1, 2]),
            json!(7),
            json!({ "x": i64::MAX, "y": 0 }),
        ] {
            let (request, ignored) = read(anchor.clone(), json!(null));
            assert_eq!(request.anchor, None, "{anchor}");
            assert_eq!(request.presentation, Some(Presentation::Carve));
            assert_eq!(ignored.len(), 1, "{anchor}: {ignored:?}");
        }
        for avoid in [
            json!([0, 0, 10]),
            json!([0, 0, 10, 10, 10]),
            json!([10, 0, 10, 10]),
            json!([0, 10, 10, 0]),
            json!([0, 0, edge + 1, 10]),
            json!([0, 0, 10.5, 10]),
            json!(["0", 0, 10, 10]),
            json!({ "left": 0 }),
        ] {
            let (request, ignored) = read(json!(null), avoid.clone());
            assert_eq!(request.avoid, None, "{avoid}");
            assert_eq!(ignored.len(), 1, "{avoid}: {ignored:?}");
        }
    }

    #[test]
    fn the_command_line_values_are_parsed_strictly() {
        assert_eq!(Anchor::from_text("12,-34"), Some(Anchor { x: 12, y: -34 }));
        for refused in [
            "",
            "1",
            "1,2,3",
            "1,",
            ",2",
            "1, 2",
            " 1,2",
            "+1,2",
            "1.0,2",
            "0x10,2",
            "--1,2",
            "-,2",
            "１,2",
            "100001,0",
            "99999999999,0",
            "1,2\n",
        ] {
            assert_eq!(Anchor::from_text(refused), None, "{refused:?}");
        }
        assert_eq!(avoid_from_text("0,0,1,1"), Some([0, 0, 1, 1]));
        for refused in ["", "0,0,1", "0,0,1,1,1", "0,0,0,1", "0,0,1,0", "a,b,c,d"] {
            assert_eq!(avoid_from_text(refused), None, "{refused:?}");
        }
        // A bad value is dropped with a reason that does not echo it.
        let (request, ignored) = OpenSettings::from_arguments([
            "--carve",
            "--anchor=calc.exe",
            "--avoid=1,2,3",
            "--route=advanced",
        ]);
        assert_eq!(request.presentation, Some(Presentation::Carve));
        assert_eq!((request.anchor, request.avoid), (None, None));
        assert_eq!(request.route.as_deref(), Some("advanced"));
        assert_eq!(ignored.len(), 2);
        assert!(ignored.iter().all(|line| !line.contains("calc")));
        // The first value of a repeated flag wins.
        let (request, ignored) =
            OpenSettings::from_arguments(["--carve", "--anchor=1,2", "--anchor=3,4", "--carve"]);
        assert_eq!(request.anchor, Some(Anchor { x: 1, y: 2 }));
        assert_eq!(ignored.len(), 2);
    }

    #[test]
    fn presentations_are_a_closed_vocabulary() {
        for presentation in Presentation::ALL {
            assert_eq!(
                Presentation::from_slug(presentation.slug()),
                Some(presentation)
            );
        }
        assert_eq!(Presentation::from_slug("Carve"), None);
        assert_eq!(Presentation::from_slug("settings"), None);
        let (request, ignored) = OpenSettings::from_params(&json!({
            "route": "advanced",
            "presentation": "fullscreen",
            "anchor": { "x": 1, "y": 2 },
        }));
        assert_eq!(request.presentation, None);
        assert_eq!(request.route.as_deref(), Some("advanced"));
        // The unknown presentation, then the anchor that lost its presentation.
        assert_eq!(ignored.len(), 2, "{ignored:?}");
        assert!(ignored.iter().all(|line| !line.contains("fullscreen")));
        let (_, ignored) = OpenSettings::from_params(&json!({ "presentation": 3 }));
        assert_eq!(ignored.len(), 1);
    }
}
