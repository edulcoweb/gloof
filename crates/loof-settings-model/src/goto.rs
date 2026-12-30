//! The Go to… palette (Ctrl K): the entries it searches and the search.
//!
//! Four groups plus one, in a fixed order: the **pages** (pages, object instances, Theme
//! documents, Effects, Library tabs, Module types), the **Theme** parameters (registry,
//! id and label), those of the installed **Effects**, the **Objects** options (Status bars, Docks,
//! Module defaults, global settings), and last the **Developer** pages.
//!
//! Each free word must be found, case-insensitively, in the title, the id, the path or the
//! registry's `search_terms` of the setting or node (`font color` finds `Text color`). `@<type>`
//! only keeps the parameters of a type (`@color`, `@duration`): case-insensitive, with a few
//! aliases (`@colour`, `@size`, `@switch`) and by prefix (`@co`); `@kind:<type>`, the advanced
//! Theme editor form, is still understood. A `@` being typed offers the types present
//! ([`completions`]). The palette modifies nothing: an entry leads to a page ([`GotoTarget`]).
//!
//! Since Carve an entry that points to what Carve edits opens Carve on the matching
//! selection: [`GotoTarget::landing`] gives the [`Landing`] the UI opens. A Theme setting that no
//! object or part holds (Foundations, the shared background, the details of the Theme) lands on the
//! root, on `Every value`, looking for the setting ([`GotoTarget::EveryValue`]).

use crate::carve::{Face, Object, Selection};
use crate::config_schema::{ConfigSchema, ConfigScope};
use crate::engine::{TreeLevel, TreeNode, TreeOptions, build_tree};
use crate::nav::{self, NavSource, ObjectKind};
use crate::objects;
use crate::registry::Registry;
use crate::route::legacy::{self, Landing};
use crate::route::{Element, InstanceTab, LibraryTab, ObjectTarget, Route};
use crate::state::SettingsModel;

/// The result groups, in display order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GotoGroup {
    Pages,
    Theme,
    Effects,
    Objects,
    Developer,
}

impl GotoGroup {
    pub const ALL: [GotoGroup; 5] = [
        Self::Pages,
        Self::Theme,
        Self::Effects,
        Self::Objects,
        Self::Developer,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Pages => "Pages",
            Self::Theme => "Theme settings",
            Self::Effects => "Effect settings",
            Self::Objects => "Object settings",
            Self::Developer => "Developer",
        }
    }
}

/// Where an entry leads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GotoTarget {
    /// A page of Settings: Home, a Library tab or sheet, Updates, System.
    Page(Route),
    /// Carve, on this selection.
    Carve(Selection),
    /// A Theme setting no object or part holds (Foundations, the shared background, the details of
    /// the Theme): the root of Carve, on `Every value`, looking for the setting `key`.
    EveryValue { key: String },
    /// A Status bar or Dock option: the object Carve shows if it is one of the same type,
    /// otherwise the type's default values. See [`GotoTarget::landing`].
    ObjectOption { kind: ObjectKind },
    /// The diagnostic page (development).
    Diagnostics,
}

impl GotoTarget {
    /// Where a route leads now: a route of the Objects or Appearance pages is Carve's.
    fn page(route: Route) -> Self {
        match legacy::resolve(&route, None) {
            Landing::Page(route) => Self::Page(route),
            Landing::Carve(selection) => Self::Carve(selection),
        }
    }

    /// Where the entry leads, seen from the selection Carve has: an option of the type of the
    /// selected object opens that object (the instance, or the module's instance) on `Options`,
    /// any other the type's defaults. `None` for a development page.
    pub fn landing(&self, selection: &Selection) -> Option<Landing> {
        Some(match self {
            Self::Page(route) => Landing::Page(route.clone()),
            Self::Carve(selection) => Landing::Carve(selection.clone()),
            Self::EveryValue { .. } => Landing::Carve(Selection::root()),
            Self::ObjectOption { kind } => {
                let shown = match selection.object() {
                    Object::Instance { kind: k, name }
                    | Object::Module {
                        kind: k,
                        instance: name,
                        ..
                    } if k == kind => Object::instance(*kind, name.clone()),
                    _ => Object::Type { kind: *kind },
                };
                Landing::Carve(Selection::new(shown).with_face(Face::Options))
            }
            Self::Diagnostics => return None,
        })
    }
}

fn object_element(kind: ObjectKind, target: ObjectTarget) -> Element {
    match kind {
        ObjectKind::StatusBar => Element::StatusBars(Some(target)),
        ObjectKind::Dock => Element::Docks(Some(target)),
    }
}

/// A palette entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GotoEntry {
    pub group: GotoGroup,
    /// The main text: a page or parameter label.
    pub title: String,
    /// A parameter's identifier, shown in a monospace font.
    pub key: Option<String>,
    /// Where the entry is found: "Objects › Docks", "Theme › Objects › Dock › Background".
    pub path: String,
    /// The type of a parameter, as the registry names it (`@color`, see [`kind_token`]).
    pub kind: Option<String>,
    pub target: GotoTarget,
    /// Other names the entry is found by, such as the label a page had before it was renamed
    /// (Overview for Home, Advanced for System).
    alias: &'static str,
    /// The page whose icon the entry wears, when the target does not say it (the Objects that
    /// share Carve's root: Module defaults, Switcher, Island).
    page: Option<&'static str>,
    /// The registry's `search_terms` of the setting or node, lowercase: synonyms that find the
    /// entry besides its label (`font color` for `Text color`). The result still shows the label.
    terms: Vec<String>,
    /// The searched text, lowercase: title, id, path, aliases and search terms.
    haystack: String,
}

impl GotoEntry {
    fn new(group: GotoGroup, title: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            group,
            title: title.into(),
            key: None,
            path: path.into(),
            kind: None,
            target: GotoTarget::Diagnostics,
            alias: "",
            page: None,
            terms: Vec::new(),
            haystack: String::new(),
        }
    }

    fn alias(mut self, alias: &'static str) -> Self {
        self.alias = alias;
        self
    }

    /// The registry's search terms of the setting or node the entry stands for.
    fn terms(mut self, terms: &[String]) -> Self {
        self.terms = terms.iter().map(|term| term.to_lowercase()).collect();
        self
    }

    fn page_of(mut self, page: &'static str) -> Self {
        self.page = Some(page);
        self
    }

    fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// The identifier of the page the entry leads to (`docks`, `theme`…): the view derives the
    /// row's icon from it, that of the page in the sidebar or the tour.
    pub fn page_id(&self) -> &'static str {
        if let Some(page) = self.page {
            return page;
        }
        let kind_page = |kind: ObjectKind| match kind {
            ObjectKind::StatusBar => "status-bars",
            ObjectKind::Dock => "docks",
        };
        match &self.target {
            GotoTarget::Page(route) => nav::current_item(route).map_or("overview", |item| item.id),
            GotoTarget::Carve(selection) => match selection.object() {
                Object::Effect { .. } | Object::Effects => "effects",
                // The pages of the column, whatever their face.
                Object::Modules => "modules",
                Object::Popups if selection.part().is_none() => "popups",
                Object::Launcher if selection.part().is_none() => "launcher",
                // The page of an object is its kind's; a part of its appearance is the Theme's.
                _ if selection.face() == Face::Look
                    && (selection.part().is_some() || !selection.object().has_object_page()) =>
                {
                    "theme"
                }
                Object::Launcher => "launcher",
                Object::Type { kind }
                | Object::Instance { kind, .. }
                | Object::Module { kind, .. } => kind_page(*kind),
                // The entries of the column: the same icon in both places.
                Object::ModuleType { .. } | Object::AllModules => "modules",
                Object::Popups => "popups",
                Object::Root | Object::Composition => "theme",
            },
            GotoTarget::EveryValue { .. } => "theme",
            GotoTarget::ObjectOption { kind } => kind_page(*kind),
            GotoTarget::Diagnostics => "advanced",
        }
    }

    fn kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }

    fn to(mut self, target: GotoTarget) -> Self {
        self.target = target;
        self.haystack = format!(
            "{} {} {} {} {}",
            self.title,
            self.key.as_deref().unwrap_or_default(),
            self.path,
            self.alias,
            self.terms.join(" | ")
        )
        .to_lowercase();
        self
    }
}

/// A tool or a line of System that the palette finds. `line` is the node of its route: the page opens
/// the part that holds the line and puts the focus on it. `aliases` are the words of the situation it
/// answers and the names it had (the line's label says the situation, the entry keeps the old name).
struct SystemEntry {
    title: &'static str,
    part: &'static str,
    line: &'static str,
    aliases: &'static str,
}

/// The tools and facts of System, in page order. The two settings of the Windows part are not
/// here: their entries come from the registry (they carry a type), through [`SYSTEM_SETTINGS`].
const SYSTEM_ENTRIES: [SystemEntry; 13] = [
    SystemEntry {
        title: "Restart gloof",
        part: "Troubleshooting",
        line: "restart-gloof",
        aliases: "restart, stuck, not responding, frozen, reload",
    },
    SystemEntry {
        title: "Repair gloof",
        part: "Troubleshooting",
        line: "repair-gloof",
        aliases: "repair, damaged, reinstall, broken, crash, installation",
    },
    SystemEntry {
        title: "Configuration file",
        part: "Troubleshooting",
        line: "open-config-file",
        aliases: "config, gloof.toml",
    },
    SystemEntry {
        title: "Logs",
        part: "Troubleshooting",
        line: "open-logs-folder",
        aliases: "log, folder, crash report",
    },
    SystemEntry {
        title: "Activity log",
        part: "Troubleshooting",
        line: "activity-log",
        aliases: "activity, history, gestures",
    },
    SystemEntry {
        title: "Diagnostic bundle",
        part: "Troubleshooting",
        line: "save-diagnostics",
        aliases: "diagnostic, bundle, bug report, zip",
    },
    SystemEntry {
        title: "Start with Windows",
        part: "Windows",
        line: "start-with-windows",
        aliases: "autostart, startup, sign in, boot",
    },
    SystemEntry {
        title: "Version",
        part: "About",
        line: "about",
        aliases: "about, build, commit, location, advanced",
    },
    SystemEntry {
        title: "Tour of gloof",
        part: "About",
        line: "show-the-tour",
        aliases: "tour, tutorial, tips, help, first steps, guide",
    },
    SystemEntry {
        title: "Developer mode",
        part: "Developer",
        line: "developer-mode",
        aliases: "ui kit, performance recipe",
    },
    // `Reset`: the appearance gloof ships, or everything as gloof was installed.
    SystemEntry {
        title: "Reset",
        part: "Reset and remove",
        line: "reset",
        aliases: "reset, undo, restore, default, start over, original, installed, your changes",
    },
    SystemEntry {
        title: "Reset desktop layout",
        part: "Reset and remove",
        line: "reset-layout",
        aliases: "reset, layout, misplaced",
    },
    SystemEntry {
        title: "Uninstall gloof",
        part: "Reset and remove",
        line: "uninstall-gloof",
        aliases: "uninstall, remove, delete",
    },
];

/// The root settings of the Windows part: the key in the document, the line of the page (the
/// registry id) and the words that find them besides their label.
const SYSTEM_SETTINGS: [(&str, &str, &str); 3] = [
    ("hide_taskbar", "behavior.hide-taskbar", "advanced, taskbar"),
    (
        "fullscreen_saving",
        "behavior.fullscreen-saving",
        "advanced, fullscreen, economy, standby, game, keep running, slow down, pause",
    ),
    (
        "customize_modifier",
        "behavior.customize-modifier",
        "advanced, right-click, right click, context menu, modifier, customize, shift, ctrl",
    ),
];

/// The route of a line of System: the page, and the line as its node.
fn system_route(line: &str) -> Route {
    Route::new(Element::Advanced).with_node(line)
}

const SEP: &str = " › ";

/// All the palette entries, based on the Settings state.
pub fn entries(settings: &SettingsModel, source: &impl NavSource) -> Vec<GotoEntry> {
    let mut entries = Vec::new();
    pages(settings, source, &mut entries);
    theme_params(settings, &mut entries);
    effect_params(settings, &mut entries);
    object_options(settings, &mut entries);
    entries.push(
        GotoEntry::new(GotoGroup::Developer, "Diagnostics", "Developer")
            .to(GotoTarget::Diagnostics),
    );
    entries
}

fn pages(settings: &SettingsModel, source: &impl NavSource, entries: &mut Vec<GotoEntry>) {
    for section in nav::sections() {
        for item in section.items {
            // Home and System were Overview and Advanced: both names find them.
            let alias = match item.id {
                "overview" => "overview",
                "advanced" => "advanced",
                _ => "",
            };
            // The page of an object is found by the search terms of its node (`taskbar`).
            let node = match item.id {
                "status-bars" => "bar",
                "docks" => "dock",
                "launcher" => "launcher",
                _ => "",
            };
            let terms = settings
                .registry()
                .node(node)
                .map_or(&[][..], |node| &node.search_terms[..]);
            entries.push(
                GotoEntry::new(GotoGroup::Pages, item.label, "")
                    .alias(alias)
                    .page_of(item.id)
                    .terms(terms)
                    .to(GotoTarget::page(item.route())),
            );
        }
    }
    // The entries of the column that are pages of the editor: the Theme, the list of the
    // modules and the popups. The old names of what the Theme page replaced still find it.
    for (page, alias) in [
        (
            crate::column::Page::Theme,
            "appearance, composition, foundations, look, colors, layers, add-ons, your changes",
        ),
        (crate::column::Page::Modules, "module defaults"),
        (crate::column::Page::Popups, "menus, panels, flyouts"),
    ] {
        if let crate::column::Target::Editor(object) = page.target() {
            entries.push(
                GotoEntry::new(GotoGroup::Pages, page.label(), "")
                    .alias(alias)
                    .to(GotoTarget::Carve(Selection::new(object))),
            );
        }
    }
    for kind in [ObjectKind::StatusBar, ObjectKind::Dock] {
        // Under its section of the column: `Docks`.
        let path = kind.plural().to_owned();
        entries.push(
            GotoEntry::new(GotoGroup::Pages, kind.defaults_label(), path.clone()).to(
                GotoTarget::page(Route::new(object_element(kind, ObjectTarget::All))),
            ),
        );
        for name in source.instances(kind) {
            let target = ObjectTarget::Instance {
                name: name.clone(),
                tab: InstanceTab::Properties,
            };
            // By the name the column gives it (`Bottom dock`); its name in the file finds it too.
            entries.push(
                GotoEntry::new(
                    GotoGroup::Pages,
                    source.instance_title(kind, &name),
                    path.clone(),
                )
                .terms(std::slice::from_ref(&name))
                .to(GotoTarget::page(Route::new(object_element(kind, target)))),
            );
        }
    }
    for (id, label) in source.module_types() {
        entries.push(
            GotoEntry::new(
                GotoGroup::Pages,
                label,
                crate::column::Page::Modules.label(),
            )
            .to(GotoTarget::page(Route::new(Element::ModuleDefaults(Some(
                id,
            ))))),
        );
    }
    // The installed Themes and Effects are the Library's items: a Theme opens its sheet, an Effect
    // its page in Carve.
    for theme in settings
        .library()
        .map_or(&[][..], |library| &library.themes[..])
    {
        let (tab, place) = if theme.is_layer() {
            (LibraryTab::Layers, "Library › Layers")
        } else {
            (LibraryTab::Themes, "Library › Themes")
        };
        entries.push(
            GotoEntry::new(GotoGroup::Pages, theme.name.clone(), place).to(GotoTarget::Page(
                Route::new(Element::Library {
                    tab,
                    item: Some(theme.id.clone()),
                }),
            )),
        );
    }
    for effect in settings.effects_catalog().effects.iter().cloned() {
        entries.push(
            GotoEntry::new(GotoGroup::Pages, effect.name.clone(), "Library › Effects").to(
                GotoTarget::Carve(Selection::new(Object::effect(effect.id.clone()))),
            ),
        );
    }
    for tab in LibraryTab::ALL {
        entries.push(GotoEntry::new(GotoGroup::Pages, tab.label(), "Library").to(
            GotoTarget::page(Route::new(Element::Library { tab, item: None })),
        ));
    }
    // The tools of System come last: the empty palette lists the pages first. One entry each, which
    // opens the part that holds it.
    for tool in &SYSTEM_ENTRIES {
        entries.push(
            GotoEntry::new(
                GotoGroup::Pages,
                tool.title,
                format!("System{SEP}{}", tool.part),
            )
            .alias(tool.aliases)
            .page_of("advanced")
            .to(GotoTarget::Page(system_route(tool.line))),
        );
    }
    // A page of its own under About.
    entries.push(
        GotoEntry::new(
            GotoGroup::Pages,
            "Third-party licenses",
            format!("System{SEP}About"),
        )
        .alias("licenses, open source, credits, notices, copyright")
        .page_of("advanced")
        .to(GotoTarget::page(Route::new(Element::Licenses))),
    );
}

/// The Theme parameters, in editing-tree order (advanced level): each with the
/// path of its node, and the editor opened on that node, the parameter highlighted.
fn theme_params(settings: &SettingsModel, entries: &mut Vec<GotoEntry>) {
    fn walk(registry: &Registry, nodes: &[TreeNode<'_>], entries: &mut Vec<GotoEntry>) {
        for node in nodes {
            push_node(registry, node, entries);
            push_params(node.id, &node.path, &node.params, entries);
            walk(registry, &node.nodes, entries);
        }
    }
    let tree = build_tree(
        settings.registry(),
        TreeOptions {
            document: "theme",
            level: TreeLevel::Advanced,
        },
    );
    for root in &tree {
        push_params(root.id, &root.path, &root.params, entries);
        walk(settings.registry(), &root.nodes, entries);
    }
}

/// A node of the Theme the registry gives search terms (`taskbar` for the Dock): an entry of its own,
/// found by its label and its terms, that opens Carve on it. A node without terms has none: its
/// settings are found one by one.
fn push_node(registry: &Registry, node: &TreeNode<'_>, entries: &mut Vec<GotoEntry>) {
    let Some(terms) = registry
        .node(node.id)
        .map(|declared| &declared.search_terms)
        .filter(|terms| !terms.is_empty())
    else {
        return;
    };
    let parents = match node.path.split_last() {
        Some((last, parents)) if *last == node.label => parents,
        _ => &node.path[..],
    };
    let path = std::iter::once("Theme")
        .chain(parents.iter().copied())
        .collect::<Vec<_>>()
        .join(SEP);
    let selection = Selection::for_theme_node(node.id).unwrap_or_else(Selection::root);
    entries.push(
        GotoEntry::new(GotoGroup::Theme, node.label, path)
            .key(node.id)
            .terms(terms)
            .to(GotoTarget::Carve(selection)),
    );
}

fn push_params(
    node: &str,
    path: &[&str],
    params: &[&crate::registry::Param],
    entries: &mut Vec<GotoEntry>,
) {
    // The shared modules (`modules`, `modules.common…`) are the root's; a route cannot select them.
    let shared_modules = node == "modules" || node.starts_with("modules.common");
    let held_by = Selection::for_theme_node(node).filter(|_| !shared_modules);
    for param in params {
        let target = match &held_by {
            Some(selection) => GotoTarget::Carve(selection.clone()),
            None => GotoTarget::EveryValue {
                key: param.id.clone(),
            },
        };
        // The root of what the whole Theme shares is the `Theme` itself: said once.
        let path: Vec<&str> = path
            .iter()
            .copied()
            .filter(|segment| *segment != "Foundations" && *segment != "Theme")
            .collect();
        entries.push(
            GotoEntry::new(
                GotoGroup::Theme,
                param.label.clone(),
                format!("Theme{SEP}{}", path.join(SEP)),
            )
            .key(param.id.clone())
            .kind(param.kind.clone())
            .terms(&param.search_terms)
            .to(target),
        );
    }
}

/// The parameters of the installed Effects: the Effect page, parameters section.
fn effect_params(settings: &SettingsModel, entries: &mut Vec<GotoEntry>) {
    for effect in settings.effects_catalog().effects.iter().cloned() {
        for param in &effect.params {
            let target = GotoTarget::Carve(Selection::new(Object::effect(effect.id.clone())));
            entries.push(
                GotoEntry::new(
                    GotoGroup::Effects,
                    param.label.clone(),
                    format!("Effects{SEP}{}", effect.name),
                )
                .key(
                    param
                        .registry_id
                        .clone()
                        .unwrap_or_else(|| format!("{}.{}", effect.id, param.name)),
                )
                .kind(param.kind.wire())
                .to(target),
            );
        }
    }
}

/// The options of Status bars and Docks (one entry per type and per option, defaults included),
/// the Module default values and the global settings.
fn object_options(settings: &SettingsModel, entries: &mut Vec<GotoEntry>) {
    let schema = settings.config_schema();
    let mut seen: Vec<(ObjectKind, String)> = Vec::new();
    for param in &schema.params {
        let Some(key) = param.key.clone() else {
            continue;
        };
        match param.scope {
            ConfigScope::Surface | ConfigScope::Defaults => {
                for (kind, page) in [(ObjectKind::StatusBar, "Bars"), (ObjectKind::Dock, "Docks")] {
                    let applies = param
                        .applies_to
                        .as_deref()
                        .is_none_or(|types| types.split(',').any(|t| t.trim() == kind.type_key()));
                    if !applies || seen.contains(&(kind, key.clone())) {
                        continue;
                    }
                    // A Dock's two switches are one `Visibility` row: one entry, found
                    // by the words of both and by their former labels. `Reserve screen space` is
                    // a row of its own.
                    if kind == ObjectKind::Dock
                        && [objects::ON_TOP, objects::AUTO_HIDE].contains(&key.as_str())
                    {
                        let visibility = (kind, objects::VISIBILITY.to_owned());
                        if !seen.contains(&visibility) {
                            seen.push(visibility);
                            entries.push(visibility_entry(schema));
                        }
                        continue;
                    }
                    seen.push((kind, key.clone()));
                    entries.push(
                        GotoEntry::new(
                            GotoGroup::Objects,
                            param.label.clone(),
                            format!("Objects{SEP}{page}"),
                        )
                        .key(format!("{}.{key}", kind.type_key()))
                        .kind(param.kind.clone())
                        .terms(&param.search_terms)
                        .to(GotoTarget::ObjectOption { kind }),
                    );
                }
            }
            ConfigScope::Module => {
                let Some(module) = param.module.clone() else {
                    continue;
                };
                let label = schema
                    .module_definition(&module)
                    .map_or_else(|| module.clone(), |definition| definition.label.clone());
                entries.push(
                    GotoEntry::new(
                        GotoGroup::Objects,
                        param.label.clone(),
                        format!("Objects{SEP}Module defaults{SEP}{label}"),
                    )
                    .key(format!("modules.{module}.{key}"))
                    .kind(param.kind.clone())
                    .terms(&param.search_terms)
                    .to(GotoTarget::page(Route::new(Element::ModuleDefaults(Some(
                        module,
                    ))))),
                );
            }
            ConfigScope::Launcher => entries.push(
                GotoEntry::new(
                    GotoGroup::Objects,
                    param.label.clone(),
                    "Objects › Launcher",
                )
                .key(format!("launcher.{key}"))
                .kind(param.kind.clone())
                .terms(&param.search_terms)
                .to(GotoTarget::page(Route::new(Element::Launcher))),
            ),
            ConfigScope::Root => {
                let known = SYSTEM_SETTINGS.iter().find(|(root, ..)| *root == key);
                let (place, alias, route) = match known {
                    Some((_, line, alias)) => {
                        (format!("System{SEP}Windows"), *alias, system_route(line))
                    }
                    None => (
                        "System".to_owned(),
                        "advanced",
                        Route::new(Element::Advanced),
                    ),
                };
                entries.push(
                    GotoEntry::new(GotoGroup::Objects, param.label.clone(), place)
                        .alias(alias)
                        .key(key)
                        .kind(param.kind.clone())
                        .terms(&param.search_terms)
                        .to(GotoTarget::page(route)),
                );
            }
        }
    }
}

/// The entry of a Dock's `Visibility`: the search terms of the two switches it presents, their
/// labels, the names of its three positions and the former name of the first (`Always visible`).
fn visibility_entry(schema: &ConfigSchema) -> GotoEntry {
    let mut terms: Vec<String> = Vec::new();
    for param in &schema.params {
        if param
            .key
            .as_deref()
            .is_some_and(|key| [objects::ON_TOP, objects::AUTO_HIDE].contains(&key))
            && param
                .applies_to
                .as_deref()
                .is_none_or(|types| types.split(',').any(|t| t.trim() == "dock"))
        {
            terms.push(param.label.clone());
            terms.extend(param.search_terms.iter().cloned());
        }
    }
    terms.extend(
        objects::VISIBILITY_CHOICES
            .iter()
            .map(|(_, label, _)| (*label).to_owned()),
    );
    terms.push("Always visible".to_owned());
    terms.sort();
    terms.dedup();
    GotoEntry::new(
        GotoGroup::Objects,
        "Visibility",
        format!("Objects{SEP}Docks"),
    )
    .key(format!("dock.{}", objects::VISIBILITY))
    .kind("enum")
    .terms(&terms)
    .to(GotoTarget::ObjectOption {
        kind: ObjectKind::Dock,
    })
}

/// How many results to show per group.
pub const PER_GROUP: usize = 8;

// -------------------------------------------------------------------------------------------------
// Parameter types (`@color`)
// -------------------------------------------------------------------------------------------------

/// Common names that designate a type under another name (exact, never by prefix).
const ALIASES: [(&str, &str); 12] = [
    ("colour", "color"),
    ("colors", "color"),
    ("colours", "color"),
    ("size", "length"),
    ("switch", "bool"),
    ("toggle", "bool"),
    ("choice", "enum"),
    ("option", "enum"),
    ("text", "string"),
    ("time", "duration"),
    ("int", "integer"),
    ("opacity", "material-opacity"),
];

/// The word that designates a type after `@`: lowercase, hyphens in place of spaces and
/// underscores; the two names of the boolean (registry `bool`, Effects `boolean`) are merged.
pub fn kind_token(kind: &str) -> String {
    let token: String = kind
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c == ' ' || c == '_' { '-' } else { c })
        .collect();
    if token == "boolean" {
        "bool".to_owned()
    } else {
        token
    }
}

/// A readable label for the type list, when the registry name is obscure.
pub fn kind_label(token: &str) -> Option<&'static str> {
    Some(match token {
        "color" => "Colours",
        "length" => "Lengths and sizes",
        "number" => "Numbers",
        "integer" => "Whole numbers",
        "enum" => "Choices",
        "set" => "Sets of choices",
        "bool" => "Switches",
        "duration" => "Durations",
        "easing" => "Easing curves",
        "string" => "Text",
        "material" => "Materials",
        "shadow" => "Shadows",
        "radius" => "Corner radii",
        "weight" => "Font weights",
        "font" => "Fonts",
        "scale" => "Scales",
        "blur" => "Blur",
        "border-width" => "Border widths",
        "material-opacity" | "border-opacity" | "shadow-opacity" => "Opacities",
        "module-list" => "Module lists",
        "pinned-list" => "Pinned apps",
        "string-list" => "Text lists",
        "string-map" => "Text maps",
        "preset" => "Presets",
        _ => return None,
    })
}

/// A type present in the entries, and how many parameters carry it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindChoice {
    /// The word to write after `@`.
    pub token: String,
    pub count: usize,
}

/// The types of the entries, from most to least frequent.
pub fn kinds(entries: &[GotoEntry]) -> Vec<KindChoice> {
    let mut choices: Vec<KindChoice> = Vec::new();
    for kind in entries.iter().filter_map(|entry| entry.kind.as_deref()) {
        let token = kind_token(kind);
        match choices.iter_mut().find(|choice| choice.token == token) {
            Some(choice) => choice.count += 1,
            None => choices.push(KindChoice { token, count: 1 }),
        }
    }
    choices.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.token.cmp(&b.token)));
    choices
}

/// The exact alias of a word, if it has one.
fn alias_of(word: &str) -> Option<&'static str> {
    ALIASES
        .iter()
        .find(|(alias, _)| *alias == word)
        .map(|(_, target)| *target)
}

/// The types that `word` (without `@`) designates: the exact type or its alias, otherwise all those
/// that start with it. Empty when none matches.
fn resolve_kind(word: &str, kinds: &[KindChoice]) -> Vec<String> {
    let word = kind_token(word);
    let present = |token: &str| kinds.iter().any(|choice| choice.token == token);
    if present(&word) {
        return vec![word];
    }
    if let Some(target) = alias_of(&word).filter(|target| present(target)) {
        return vec![target.to_owned()];
    }
    kinds
        .iter()
        .filter(|choice| choice.token.starts_with(&word))
        .map(|choice| choice.token.clone())
        .collect()
}

/// The type filter of a query.
#[derive(Clone, Debug, PartialEq, Eq)]
enum KindFilter {
    /// No `@`, or a `@` still alone: no filter.
    None,
    /// The types retained.
    Kinds(Vec<String>),
    /// No type matches this word.
    Unknown(String),
}

/// A palette query: the free words, in lowercase, and the type filter.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Query {
    words: Vec<String>,
    kind: KindFilter,
}

/// The type word of an `@…` (`@color`, `@kind:color`), empty for a lone `@`; `None` for a free
/// word.
fn kind_word(word: &str) -> Option<&str> {
    let rest = word.strip_prefix('@')?;
    Some(rest.strip_prefix("kind:").unwrap_or(rest))
}

fn parse_query(query: &str, kinds: &[KindChoice]) -> Query {
    let mut parsed = Query {
        words: Vec::new(),
        kind: KindFilter::None,
    };
    for word in query.split_whitespace() {
        match kind_word(word) {
            // A lone `@`, while typing, filters nothing and does not clear a type already set.
            Some("") => {}
            // The last `@type` wins.
            Some(kind) => {
                let found = resolve_kind(kind, kinds);
                parsed.kind = if found.is_empty() {
                    KindFilter::Unknown(kind.to_owned())
                } else {
                    KindFilter::Kinds(found)
                };
            }
            None => parsed.words.push(word.to_lowercase()),
        }
    }
    parsed
}

/// The completion of a `@` being typed: when the last word of the query starts with `@`
/// and no space has closed it yet, every type that starts with it (or that its
/// alias designates), in the order of [`kinds`].
pub fn completions<'a>(query: &str, kinds: &'a [KindChoice]) -> Vec<&'a KindChoice> {
    if query.ends_with(char::is_whitespace) {
        return Vec::new();
    }
    let Some(word) = query.split_whitespace().last().and_then(kind_word) else {
        return Vec::new();
    };
    let word = kind_token(word);
    let alias = alias_of(&word);
    kinds
        .iter()
        .filter(|choice| choice.token.starts_with(&word) || alias == Some(choice.token.as_str()))
        .collect()
}

/// The query after choosing a proposed type: the `@` in progress becomes `@<type> `.
pub fn complete(query: &str, token: &str) -> String {
    let start = query
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(index, c)| index + c.len_utf8());
    format!("{}@{token} ", &query[..start])
}

// -------------------------------------------------------------------------------------------------
// Search
// -------------------------------------------------------------------------------------------------

/// The result of a search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchOutcome {
    /// The positions of the entries shown in `entries`, grouped and ranked.
    pub indices: Vec<usize>,
    /// The groups truncated to [`PER_GROUP`], with the number of entries that are not shown.
    pub hidden: Vec<(GotoGroup, usize)>,
    /// The word of an `@` that no type recognizes: nothing is shown.
    pub unknown_kind: Option<String>,
}

/// The entries that match `query`, grouped in the order of [`GotoGroup::ALL`] and ranked
/// within each group (exact title, then exact search term, then start of the title, id or a search
/// term, then the rest in the original order), at most [`PER_GROUP`] per group. Without text, only
/// the pages.
pub fn search<'a>(entries: &'a [GotoEntry], query: &str) -> Vec<&'a GotoEntry> {
    search_indices(entries, query)
        .into_iter()
        .map(|index| &entries[index])
        .collect()
}

/// Like [`search`], but the positions of the entries in `entries`.
pub fn search_indices(entries: &[GotoEntry], query: &str) -> Vec<usize> {
    search_with(entries, &kinds(entries), query).indices
}

/// The full search, with the [`kinds`] types computed once at opening.
pub fn search_with(entries: &[GotoEntry], kinds: &[KindChoice], query: &str) -> SearchOutcome {
    search_in(entries, kinds, query, None)
}

// -------------------------------------------------------------------------------------------------
// The page the search was opened from
// -------------------------------------------------------------------------------------------------

/// What a search opened from a page keeps of the entries: those of that page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScopeFilter {
    /// A page of the column (`theme`, `modules`, `advanced`…): the entries that wear its icon
    /// ([`GotoEntry::page_id`]).
    Page(&'static str),
    /// A Bar or a Dock (`name`), or all of a kind (`None`): its options, its appearance and its page.
    Kind {
        kind: ObjectKind,
        name: Option<String>,
    },
    /// A module type: its page, its defaults and its appearance.
    ModuleType(String),
    /// An Effect: its page and its settings.
    Effect(String),
}

/// The tag the search field shows when it was opened from a page: the page's name and what it keeps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchScope {
    /// The page's displayed name (`Bottom dock`, `Theme`, `System`).
    pub label: String,
    pub filter: ScopeFilter,
}

impl SearchScope {
    /// The scope of the page the window shows, under the name `label`; `None` on Home, which
    /// searches everything.
    pub fn of(showing: crate::column::Showing<'_>, label: impl Into<String>) -> Option<Self> {
        use crate::column::Showing;
        use crate::route::Root;
        let filter = match showing {
            Showing::Page(route) => match Root::of(route)? {
                Root::Home => return None,
                Root::Library => ScopeFilter::Page("library"),
                Root::System => ScopeFilter::Page("advanced"),
                Root::Updates => ScopeFilter::Page("updates"),
                Root::Carve | Root::Composition => ScopeFilter::Page("theme"),
            },
            Showing::Editor(object) => match object {
                Object::Root | Object::Composition => ScopeFilter::Page("theme"),
                Object::Modules | Object::AllModules => ScopeFilter::Page("modules"),
                Object::Effects => ScopeFilter::Page("effects"),
                Object::Popups => ScopeFilter::Page("popups"),
                Object::Launcher => ScopeFilter::Page("launcher"),
                Object::Type { kind } => ScopeFilter::Kind {
                    kind: *kind,
                    name: None,
                },
                Object::Instance { kind, name } => ScopeFilter::Kind {
                    kind: *kind,
                    name: Some(name.clone()),
                },
                Object::Module { module_type, .. } | Object::ModuleType { module_type } => {
                    ScopeFilter::ModuleType(module_type.clone())
                }
                Object::Effect { id } => ScopeFilter::Effect(id.clone()),
            },
        };
        Some(Self {
            label: label.into(),
            filter,
        })
    }

    /// The entry belongs to the page.
    pub fn holds(&self, entry: &GotoEntry) -> bool {
        match &self.filter {
            ScopeFilter::Page(page) => entry.page_id() == *page,
            ScopeFilter::Kind { kind, name } => {
                let named = |other: &str| name.as_deref().is_none_or(|name| name == other);
                match &entry.target {
                    GotoTarget::ObjectOption { kind: k } => k == kind,
                    GotoTarget::Carve(selection) => match selection.object() {
                        Object::Type { kind: k } => k == kind,
                        Object::Instance { kind: k, name: n }
                        | Object::Module {
                            kind: k,
                            instance: n,
                            ..
                        } => k == kind && named(n),
                        _ => false,
                    },
                    GotoTarget::Page(route) => {
                        let (k, target) = match route.element() {
                            Element::StatusBars(Some(target)) => (ObjectKind::StatusBar, target),
                            Element::Docks(Some(target)) => (ObjectKind::Dock, target),
                            _ => return false,
                        };
                        k == *kind
                            && match target {
                                ObjectTarget::Instance { name: n, .. } => named(n),
                                _ => name.is_none(),
                            }
                    }
                    GotoTarget::EveryValue { .. } | GotoTarget::Diagnostics => false,
                }
            }
            ScopeFilter::ModuleType(module_type) => match &entry.target {
                GotoTarget::Carve(selection) => match selection.object() {
                    Object::ModuleType { module_type: t }
                    | Object::Module { module_type: t, .. } => t == module_type,
                    _ => false,
                },
                GotoTarget::Page(route) => {
                    matches!(route.element(), Element::ModuleDefaults(Some(t)) if t == module_type)
                }
                _ => false,
            },
            ScopeFilter::Effect(id) => matches!(
                &entry.target,
                GotoTarget::Carve(selection)
                    if matches!(selection.object(), Object::Effect { id: e } if e == id)
            ),
        }
    }
}

/// [`search_with`] limited to the entries of `scope` when there is one. Without text, a scoped search
/// lists everything of its page (each group truncated to [`PER_GROUP`]); an unscoped one, the pages.
pub fn search_in(
    entries: &[GotoEntry],
    kinds: &[KindChoice],
    query: &str,
    scope: Option<&SearchScope>,
) -> SearchOutcome {
    let parsed = parse_query(query, kinds);
    let wanted = match parsed.kind {
        KindFilter::None => None,
        KindFilter::Kinds(kinds) => Some(kinds),
        KindFilter::Unknown(word) => {
            return SearchOutcome {
                unknown_kind: Some(word),
                ..SearchOutcome::default()
            };
        }
    };
    let words = parsed.words;
    let empty = words.is_empty() && wanted.is_none();
    // Without text and without a page, the pages alone, untruncated.
    let blank = empty && scope.is_none();
    let joined = words.join(" ");
    let mut found: Vec<(GotoGroup, u8, usize)> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            if scope.is_some_and(|scope| !scope.holds(entry)) {
                return false;
            }
            if blank {
                return entry.group == GotoGroup::Pages;
            }
            if empty {
                return true;
            }
            if let Some(wanted) = &wanted {
                let kind = entry.kind.as_deref().map(kind_token);
                if !kind.is_some_and(|kind| wanted.contains(&kind)) {
                    return false;
                }
            }
            words
                .iter()
                .all(|word| entry.haystack.contains(word.as_str()))
        })
        .map(|(index, entry)| {
            let title = entry.title.to_lowercase();
            let key = entry.key.as_deref().unwrap_or_default().to_lowercase();
            // A search term ranks like a label, one step after an exact label: `font color` is
            // `Text color` found by its synonym, after a setting called `Font color` if one existed.
            let terms = &entry.terms;
            let rank = if blank || title == joined || key == joined {
                0
            } else if terms.contains(&joined) {
                1
            } else if title.starts_with(&joined)
                || key.starts_with(&joined)
                || terms.iter().any(|term| term.starts_with(&joined))
            {
                2
            } else if title.contains(&joined)
                || key.contains(&joined)
                || terms.iter().any(|term| term.contains(&joined))
            {
                3
            } else {
                4
            };
            (entry.group, rank, index)
        })
        .collect();
    found.sort_unstable();
    let mut counts = [0usize; GotoGroup::ALL.len()];
    let mut indices = Vec::new();
    for (group, _, index) in found {
        let slot = GotoGroup::ALL.iter().position(|g| *g == group).unwrap_or(0);
        counts[slot] += 1;
        if blank || counts[slot] <= PER_GROUP {
            indices.push(index);
        }
    }
    let hidden = if blank {
        Vec::new()
    } else {
        GotoGroup::ALL
            .into_iter()
            .zip(counts)
            .filter(|(_, count)| *count > PER_GROUP)
            .map(|(group, count)| (group, count - PER_GROUP))
            .collect()
    };
    SearchOutcome {
        indices,
        hidden,
        unknown_kind: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::NoSource;

    fn entry(group: GotoGroup, title: &str, key: Option<&str>, kind: Option<&str>) -> GotoEntry {
        let mut entry = GotoEntry::new(group, title, "Somewhere");
        if let Some(key) = key {
            entry = entry.key(key);
        }
        if let Some(kind) = kind {
            entry = entry.kind(kind);
        }
        entry.to(GotoTarget::page(Route::new(Element::Overview)))
    }

    fn titles(found: &[&GotoEntry]) -> Vec<String> {
        found.iter().map(|entry| entry.title.clone()).collect()
    }

    fn scoped_titles(entries: &[GotoEntry], query: &str, scope: &SearchScope) -> Vec<String> {
        search_in(entries, &kinds(entries), query, Some(scope))
            .indices
            .into_iter()
            .map(|index| entries[index].title.clone())
            .collect()
    }

    fn scope_entries() -> Vec<GotoEntry> {
        let to = |group, title: &str, target| GotoEntry::new(group, title, "Somewhere").to(target);
        let dock = |name: &str| Object::instance(ObjectKind::Dock, name.to_owned());
        vec![
            to(
                GotoGroup::Pages,
                "Bottom dock",
                GotoTarget::Carve(Selection::new(dock("main_dock"))),
            ),
            to(
                GotoGroup::Pages,
                "Left dock",
                GotoTarget::Carve(Selection::new(dock("games"))),
            ),
            to(
                GotoGroup::Objects,
                "Auto-hide delay",
                GotoTarget::ObjectOption {
                    kind: ObjectKind::Dock,
                },
            ),
            to(
                GotoGroup::Objects,
                "Thickness",
                GotoTarget::ObjectOption {
                    kind: ObjectKind::StatusBar,
                },
            ),
            to(
                GotoGroup::Theme,
                "Dock background",
                GotoTarget::Carve(Selection::new(Object::Type {
                    kind: ObjectKind::Dock,
                })),
            ),
            to(
                GotoGroup::Theme,
                "Accent",
                GotoTarget::EveryValue {
                    key: "palette.accent".into(),
                },
            ),
            to(
                GotoGroup::Pages,
                "Startup",
                GotoTarget::Page(Route::new(Element::Advanced)),
            ),
        ]
    }

    #[test]
    fn a_search_opened_from_a_page_keeps_that_page_only() {
        let entries = scope_entries();
        let dock = Object::instance(ObjectKind::Dock, "main_dock".to_owned());
        let scope = SearchScope::of(crate::column::Showing::Editor(&dock), "Bottom dock").unwrap();
        assert_eq!(scope.label, "Bottom dock");
        // Without text: everything of the dock, its own page, its options and its appearance; not the
        // other dock, the Bar or the Theme's shared settings.
        assert_eq!(
            scoped_titles(&entries, "", &scope),
            ["Bottom dock", "Dock background", "Auto-hide delay"]
        );
        assert_eq!(
            scoped_titles(&entries, "delay", &scope),
            ["Auto-hide delay"]
        );
        assert!(scoped_titles(&entries, "thickness", &scope).is_empty());
        // The page of all the docks keeps both.
        let all = Object::Type {
            kind: ObjectKind::Dock,
        };
        let scope = SearchScope::of(crate::column::Showing::Editor(&all), "All docks").unwrap();
        assert_eq!(scoped_titles(&entries, "dock", &scope).len(), 3);
        // The Theme keeps what wears its icon; System its lines.
        let scope =
            SearchScope::of(crate::column::Showing::Editor(&Object::Root), "Theme").unwrap();
        assert_eq!(scoped_titles(&entries, "", &scope), ["Accent"]);
        let system = Route::new(Element::Advanced);
        let scope = SearchScope::of(crate::column::Showing::Page(&system), "System").unwrap();
        assert_eq!(scoped_titles(&entries, "", &scope), ["Startup"]);
        // Without the tag the search is the global one.
        assert_eq!(
            search_in(&entries, &kinds(&entries), "dock", None),
            search_with(&entries, &kinds(&entries), "dock")
        );
    }

    #[test]
    fn home_has_no_tag() {
        let home = crate::route::Root::Home.landing();
        assert_eq!(
            SearchScope::of(crate::column::Showing::Page(&home), "Home"),
            None
        );
    }

    #[test]
    fn an_empty_query_lists_the_pages_only() {
        let entries = [
            entry(
                GotoGroup::Theme,
                "Blur",
                Some("material.blur"),
                Some("length"),
            ),
            entry(GotoGroup::Pages, "Docks", None, None),
        ];
        assert_eq!(titles(&search(&entries, "  ")), ["Docks"]);
    }

    #[test]
    fn every_word_must_match_and_groups_keep_their_order() {
        let entries = [
            entry(
                GotoGroup::Theme,
                "Blur radius",
                Some("dock.background.blur-radius"),
                Some("length"),
            ),
            entry(GotoGroup::Pages, "Docks", None, None),
            entry(
                GotoGroup::Theme,
                "Glow blur",
                Some("material.blur"),
                Some("length"),
            ),
            entry(
                GotoGroup::Effects,
                "Blur",
                Some("effects.dock-organic-motion.blur"),
                None,
            ),
        ];
        assert_eq!(
            titles(&search(&entries, "dock blur")),
            ["Blur radius", "Blur"]
        );
        // The title that starts with the text goes first, without changing the group order.
        assert_eq!(
            titles(&search(&entries, "blur")),
            ["Blur radius", "Glow blur", "Blur"]
        );
        assert_eq!(titles(&search(&entries, "glow")), ["Glow blur"]);
    }

    fn typed_entries() -> Vec<GotoEntry> {
        vec![
            entry(
                GotoGroup::Theme,
                "Accent",
                Some("palette.accent"),
                Some("color"),
            ),
            entry(
                GotoGroup::Theme,
                "Radius",
                Some("shape.radius"),
                Some("length"),
            ),
            entry(
                GotoGroup::Theme,
                "Dock background",
                Some("dock.background"),
                Some("color"),
            ),
            entry(GotoGroup::Effects, "Enabled", None, Some("boolean")),
            entry(GotoGroup::Objects, "Autohide", None, Some("bool")),
            entry(GotoGroup::Objects, "Pinned", None, Some("pinned list")),
            entry(GotoGroup::Pages, "Theme", None, None),
        ]
    }

    #[test]
    fn at_and_a_type_keeps_the_settings_of_that_type() {
        let entries = typed_entries();
        assert_eq!(
            titles(&search(&entries, "@color")),
            ["Accent", "Dock background"]
        );
        // Case-insensitive, the advanced editor form, an alias, a prefix.
        for query in ["@Color", "@kind:color", "@colour", "@co"] {
            assert_eq!(search(&entries, query).len(), 2, "{query}");
        }
        // The type and the free words combine, in any order.
        assert_eq!(
            titles(&search(&entries, "@color dock")),
            ["Dock background"]
        );
        assert_eq!(
            titles(&search(&entries, "dock @color")),
            ["Dock background"]
        );
        // The two booleans (registry and Effects) are a single type; a type with a space is written
        // with a hyphen.
        assert_eq!(
            titles(&search(&entries, "@switch")),
            ["Enabled", "Autohide"]
        );
        assert_eq!(titles(&search(&entries, "@pinned-list")), ["Pinned"]);
    }

    #[test]
    fn a_lone_at_filters_nothing_and_an_unknown_type_says_so() {
        let entries = typed_entries();
        // A lone `@`, while typing: the ordinary list, the pages.
        assert_eq!(titles(&search(&entries, "@")), ["Theme"]);
        assert_eq!(titles(&search(&entries, "@ accent")), ["Accent"]);
        let unknown = search_with(&entries, &kinds(&entries), "@sparkle");
        assert!(unknown.indices.is_empty());
        assert_eq!(unknown.unknown_kind.as_deref(), Some("sparkle"));
    }

    #[test]
    fn the_types_are_counted_and_an_at_being_typed_proposes_them() {
        let entries = typed_entries();
        let all = kinds(&entries);
        let tokens: Vec<(&str, usize)> = all
            .iter()
            .map(|choice| (choice.token.as_str(), choice.count))
            .collect();
        assert_eq!(
            tokens,
            [("bool", 2), ("color", 2), ("length", 1), ("pinned-list", 1)]
        );
        let proposed = |query: &str| -> Vec<String> {
            completions(query, &all)
                .into_iter()
                .map(|choice| choice.token.clone())
                .collect()
        };
        assert_eq!(proposed("@").len(), all.len());
        assert_eq!(proposed("dock @c"), ["color"]);
        assert_eq!(proposed("@size"), ["length"]);
        // A space closes the word; a free word offers nothing.
        assert!(proposed("@color ").is_empty());
        assert!(proposed("dock").is_empty());
        assert_eq!(complete("dock @c", "color"), "dock @color ");
        assert_eq!(complete("@", "length"), "@length ");
    }

    #[test]
    fn each_group_shows_at_most_a_few_results_and_counts_the_rest() {
        let entries: Vec<GotoEntry> = (0..20)
            .map(|index| entry(GotoGroup::Theme, &format!("Color {index}"), None, None))
            .collect();
        assert_eq!(search(&entries, "color").len(), PER_GROUP);
        let outcome = search_with(&entries, &kinds(&entries), "color");
        assert_eq!(outcome.hidden, [(GotoGroup::Theme, 20 - PER_GROUP)]);
    }

    #[test]
    fn the_type_names_read_well() {
        assert_eq!(kind_token("string list"), "string-list");
        assert_eq!(kind_token("border_width"), "border-width");
        assert_eq!(kind_token("Boolean"), "bool");
        assert_eq!(kind_label("color"), Some("Colours"));
        assert_eq!(kind_label("pinned-list"), Some("Pinned apps"));
        assert_eq!(kind_label("sparkle"), None);
    }

    #[test]
    fn the_effect_settings_carry_their_type() {
        assert_eq!(
            crate::effects::ParamKind::from_wire(crate::effects::ParamKind::Color.wire()),
            Some(crate::effects::ParamKind::Color)
        );
    }

    #[test]
    fn an_object_entry_opens_carve_on_the_matching_selection() {
        let target = GotoTarget::ObjectOption {
            kind: ObjectKind::Dock,
        };
        let carve = |object, face| Landing::Carve(Selection::new(object).with_face(face));
        // From inside Carve: the selected Dock, the Dock of a selected module, else the defaults.
        let on = |selection: Selection| target.landing(&selection).unwrap();
        let main = Object::instance(ObjectKind::Dock, "main");
        assert_eq!(
            on(Selection::new(main.clone())),
            carve(main.clone(), Face::Options)
        );
        assert_eq!(
            on(Selection::new(Object::module(
                ObjectKind::Dock,
                "main",
                crate::objects::Zone::Center,
                0,
                "clock"
            ))),
            carve(main, Face::Options)
        );
        let defaults = carve(
            Object::Type {
                kind: ObjectKind::Dock,
            },
            Face::Options,
        );
        assert_eq!(on(Selection::root()), defaults);
        // An open Status bar does not count for a Dock option.
        assert_eq!(
            on(Selection::new(Object::instance(
                ObjectKind::StatusBar,
                "top"
            ))),
            defaults
        );
        assert_eq!(GotoTarget::Diagnostics.landing(&Selection::root()), None);
    }

    #[test]
    fn a_page_entry_lands_where_its_route_does_now() {
        let carve = |selection: Selection| Some(Landing::Carve(selection));
        // An Objects page is Carve's.
        let docks = GotoTarget::page(Route::new(Element::Docks(Some(ObjectTarget::All))));
        assert_eq!(
            docks.landing(&Selection::root()),
            carve(
                Selection::new(Object::Type {
                    kind: ObjectKind::Dock
                })
                .with_face(Face::Options)
            )
        );
        // A page of Settings stays one.
        let sheet = Route::new(Element::Library {
            tab: LibraryTab::Themes,
            item: Some("violet".into()),
        });
        assert_eq!(
            GotoTarget::Page(sheet.clone()).landing(&Selection::root()),
            Some(Landing::Page(sheet))
        );
        // An Effect is its page in Carve.
        let effect = GotoTarget::Carve(Selection::new(Object::effect("e")));
        assert_eq!(
            effect.landing(&Selection::root()),
            carve(Selection::new(Object::effect("e")))
        );
    }

    /// A source with one Bar and one Dock, named as the column names them.
    struct TwoObjects;

    impl NavSource for TwoObjects {
        fn instances(&self, kind: ObjectKind) -> Vec<String> {
            vec![kind.type_key().to_owned()]
        }
        fn instance_title(&self, kind: ObjectKind, _name: &str) -> String {
            match kind {
                ObjectKind::StatusBar => "Top bar".to_owned(),
                ObjectKind::Dock => "Bottom dock".to_owned(),
            }
        }
    }

    #[test]
    fn every_page_result_lands_on_an_entry_of_the_column() {
        use crate::column::{ColumnObject, Showing, column, lit};
        let lines = column(
            [ObjectKind::StatusBar, ObjectKind::Dock]
                .map(|kind| ColumnObject {
                    kind,
                    name: kind.type_key().to_owned(),
                    title: TwoObjects.instance_title(kind, ""),
                    off: false,
                })
                .to_vec(),
            false,
        );
        let all = entries(&SettingsModel::new(), &TwoObjects);
        let lit_by = |entry: &GotoEntry| {
            let index = match entry.target.landing(&Selection::root())? {
                Landing::Page(route) => lit(&lines, Showing::Page(&route)),
                Landing::Carve(selection) => lit(&lines, Showing::Editor(selection.object())),
            };
            index.map(|index| lines[index].label())
        };
        for entry in all.iter().filter(|entry| entry.group == GotoGroup::Pages) {
            assert!(lit_by(entry).is_some(), "{} lights no entry", entry.title);
        }
        let landed = |title: &str| {
            let entry = all
                .iter()
                .find(|entry| entry.group == GotoGroup::Pages && entry.title == title)
                .unwrap_or_else(|| panic!("{title}"));
            lit_by(entry)
        };
        for (title, entry) in [
            ("Theme", "Theme"),
            ("Modules", "Modules"),
            ("Popups", "Popups"),
            ("Launcher", "Launcher"),
            ("Top bar", "Top bar"),
            ("Bottom dock", "Bottom dock"),
            ("All docks", "Docks"),
            ("Shared desktops", "Library"),
            ("Home", "Home"),
            ("Updates", "Updates"),
        ] {
            assert_eq!(landed(title).as_deref(), Some(entry), "{title}");
        }
        // The old names of what the Theme page replaced find it.
        for query in ["composition", "foundations", "appearance"] {
            assert!(
                search(&all, query)
                    .iter()
                    .any(|entry| entry.group == GotoGroup::Pages && entry.title == "Theme"),
                "{query}"
            );
        }
        // An object is found by the name of its file too.
        assert!(
            search(&all, "dock")
                .iter()
                .any(|entry| entry.title == "Bottom dock")
        );
    }

    #[test]
    fn home_and_system_are_found_by_their_old_names_too() {
        let all = entries(&SettingsModel::new(), &NoSource);
        let found = |query: &str| -> Vec<&str> {
            search(&all, query)
                .into_iter()
                .filter(|entry| entry.group == GotoGroup::Pages)
                .map(|entry| entry.title.as_str())
                .collect()
        };
        assert!(found("home").contains(&"Home"));
        assert!(found("overview").contains(&"Home"));
        assert!(found("advanced").contains(&"System"));
        assert!(found("system").contains(&"System"));
    }

    #[test]
    fn the_licenses_page_is_found_by_its_names() {
        let all = entries(&SettingsModel::new(), &NoSource);
        for query in ["licenses", "open source", "credits", "third-party"] {
            let entry = search(&all, query)
                .into_iter()
                .find(|entry| entry.title == "Third-party licenses")
                .unwrap_or_else(|| panic!("{query}"));
            assert_eq!(entry.page_id(), "advanced");
            assert_eq!(
                entry.target,
                GotoTarget::page(Route::new(Element::Licenses))
            );
        }
        let route = Route::from_path("system/licenses").unwrap();
        assert_eq!(route.element(), &Element::Licenses);
        assert_eq!(route.to_path(), "system/licenses");
    }

    #[test]
    fn each_entry_names_the_page_it_opens_for_its_icon() {
        let all = entries(&SettingsModel::new(), &NoSource);
        let page = |title: &str| {
            all.iter()
                .find(|entry| entry.title == title)
                .map(GotoEntry::page_id)
        };
        assert_eq!(page("Home"), Some("overview"));
        assert_eq!(page("Docks"), Some("docks"));
        assert_eq!(page("Module defaults"), Some("module-defaults"));
        assert_eq!(page("Shared desktops"), Some("library"));
        assert_eq!(page("Diagnostics"), Some("advanced"));
        // The Theme and the Effects have no page, but their icons stay.
        let theme = GotoEntry::new(GotoGroup::Theme, "Radius", "Theme › Dock")
            .to(GotoTarget::Carve(Selection::root()));
        assert_eq!(theme.page_id(), "theme");
        let effect = GotoEntry::new(GotoGroup::Pages, "Magnification", "Library › Effects")
            .to(GotoTarget::Carve(Selection::new(Object::effect("m"))));
        assert_eq!(effect.page_id(), "effects");
        let option = GotoEntry::new(GotoGroup::Objects, "Height", "Objects › Docks").to(
            GotoTarget::ObjectOption {
                kind: ObjectKind::Dock,
            },
        );
        assert_eq!(option.page_id(), "docks");
        // Every page of the menu has an entry that names it.
        for item in nav::items() {
            assert!(
                all.iter().any(|entry| entry.page_id() == item.id),
                "{}",
                item.id
            );
        }
    }

    #[test]
    fn an_empty_model_still_offers_every_page_and_the_diagnostics() {
        let settings = SettingsModel::new();
        let all = entries(&settings, &NoSource);
        let pages = all.iter().filter(|e| e.group == GotoGroup::Pages).count();
        // Ten pages, the three pages of the editor in the column (Theme, Modules, Popups), two
        // "All", five Library tabs, the tools of System and its licenses page.
        assert_eq!(
            pages,
            nav::items().len() + 3 + 2 + LibraryTab::ALL.len() + SYSTEM_ENTRIES.len() + 1
        );
        assert_eq!(all.last().unwrap().target, GotoTarget::Diagnostics);
    }

    /// A model on the real registry, with `gloof` as the active Theme.
    fn real_model() -> SettingsModel {
        let registry = serde_json::from_str(include_str!("../tests/fixtures/registry.json"))
            .expect("the registry fixture");
        let mut model = SettingsModel::new();
        model
            .adopt_snapshot(&crate::Snapshot {
                revision: "sha256:config".to_owned(),
                config: serde_json::json!({ "version": 9, "surface": [] }),
                registry,
                appearance: serde_json::json!({
                    "available": true,
                    "revision": "sha256:theme",
                    "values": {},
                    "library": {
                        "active_theme": "gloof",
                        "active_layers": [],
                        "themes": [{ "id": "gloof", "name": "Gloof", "kind": "base",
                                     "revision": "rev", "values": {}, "protected": true }],
                        "stack": [],
                        "composed_values": {}
                    }
                }),
                effects: serde_json::json!({ "available": false }),
            })
            .expect("a valid snapshot");
        model
    }

    /// `Search settings` reads the registry's `search_terms`, and shows the real label.
    #[test]
    fn a_search_term_finds_the_setting_under_its_own_label() {
        let model = real_model();
        let all = entries(&model, &NoSource);
        for query in ["font color", "text colour", "Font Colour", "foreground"] {
            let found = search(&all, query);
            let text = found
                .iter()
                .find(|entry| entry.key.as_deref() == Some("bar.composed.text"))
                .unwrap_or_else(|| {
                    panic!("{query} finds the Bar's Text color: {:?}", titles(&found))
                });
            assert_eq!(text.title, "Text color", "{query}");
            assert_eq!(text.group, GotoGroup::Theme, "{query}");
        }
    }

    /// A Dock's two switches (`on_top`, `auto_hide`) are found as the one `Visibility`
    /// they are on screen, by their words and their labels; `Reserve screen space` is its own row.
    #[test]
    fn the_dock_s_visibility_is_found_by_its_words_and_its_former_labels() {
        let model = real_model();
        let all = entries(&model, &NoSource);
        for query in [
            "auto-hide",
            "hide dock",
            "always on top",
            "always visible",
            "Stay above windows",
            "windows can cover",
            "visibility",
        ] {
            let found = search(&all, query);
            let visibility = found
                .iter()
                .find(|entry| entry.key.as_deref() == Some("dock.visibility"))
                .unwrap_or_else(|| panic!("{query} finds Visibility: {:?}", titles(&found)));
            assert_eq!(visibility.title, "Visibility", "{query}");
        }
        // The switches themselves are no entries of their own any more.
        assert!(all.iter().all(|entry| {
            !matches!(entry.key.as_deref(), Some("dock.on_top" | "dock.auto_hide"))
        }));
        // The reservation is found as itself.
        for query in ["Reserve screen space", "reserve space", "maximized windows"] {
            let found = search(&all, query);
            assert!(
                found
                    .iter()
                    .any(|entry| entry.key.as_deref() == Some("dock.reserves_space")),
                "{query} finds Reserve screen space: {:?}",
                titles(&found)
            );
        }
    }

    #[test]
    fn a_search_term_of_a_node_finds_the_node() {
        let model = real_model();
        let all = entries(&model, &NoSource);
        // `systray` is a search term of the tray node of the Bar and of the Dock, and nothing else.
        let found = search(&all, "systray");
        let nodes: Vec<&str> = found
            .iter()
            .filter(|entry| entry.group == GotoGroup::Theme)
            .filter_map(|entry| entry.key.as_deref())
            .collect();
        assert!(nodes.contains(&"bar.modules.tray"), "{nodes:?}");
        assert!(nodes.contains(&"dock.modules.tray"), "{nodes:?}");
        let tray = found
            .iter()
            .find(|entry| entry.key.as_deref() == Some("bar.modules.tray"))
            .unwrap();
        assert!(tray.target.landing(&Selection::root()).is_some());
        // The page of an object is found by its node's terms too.
        assert!(
            search(&all, "taskbar")
                .iter()
                .any(|entry| entry.group == GotoGroup::Pages && entry.page_id() == "docks"),
            "taskbar finds the Docks page"
        );
    }

    #[test]
    fn an_exact_label_ranks_before_an_exact_search_term() {
        let by_term = GotoEntry::new(GotoGroup::Theme, "Text color", "Theme")
            .key("bar.composed.text")
            .terms(&["font color".to_owned()])
            .to(GotoTarget::Diagnostics);
        let by_label = GotoEntry::new(GotoGroup::Theme, "Font color", "Theme")
            .key("x.font")
            .to(GotoTarget::Diagnostics);
        let by_prefix = GotoEntry::new(GotoGroup::Theme, "Font color of the chip", "Theme")
            .key("y.font")
            .to(GotoTarget::Diagnostics);
        let all = [by_prefix, by_term, by_label];
        assert_eq!(
            titles(&search(&all, "font color")),
            ["Font color", "Text color", "Font color of the chip"]
        );
    }

    #[test]
    fn a_theme_setting_leads_to_carve_and_nothing_is_called_after_a_vanished_page() {
        let model = real_model();
        let all = entries(&model, &NoSource);
        let theme: Vec<&GotoEntry> = all
            .iter()
            .filter(|entry| entry.group == GotoGroup::Theme)
            .collect();
        assert!(theme.len() > 100, "{} Theme settings", theme.len());
        let mut loose = 0;
        for entry in &theme {
            let landing = entry
                .target
                .landing(&Selection::root())
                .expect("a Theme setting leads somewhere");
            assert!(landing.carve().is_some(), "{}: {landing:?}", entry.title);
            // No object holds the setting: the root, and `Every value` looks for the setting.
            if let GotoTarget::EveryValue { key } = &entry.target {
                loose += 1;
                assert_eq!(Some(key), entry.key.as_ref(), "{}", entry.title);
                assert_eq!(landing.carve(), Some(&Selection::root()), "{key}");
            }
        }
        assert!(loose > 0, "Foundations and the shared background are loose");
        assert!(loose < theme.len(), "the objects are not");
        // The setting of the shared background, the palette and an object, by its key.
        let target = |key: &str| {
            theme
                .iter()
                .find(|entry| entry.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("{key}"))
                .target
                .clone()
        };
        for key in ["shell.background.color", "palette.accent.rest"] {
            assert!(
                matches!(target(key), GotoTarget::EveryValue { .. }),
                "{key}"
            );
        }
        let GotoTarget::Carve(selection) = target("dock.background.grain.opacity") else {
            panic!("a Dock setting is held by the Dock");
        };
        assert_eq!(selection.part(), Some("dock.background"));
        // What a Dock keeps for a module is the module's page: `Shared edge line` of the
        // indicators leads to `Applications › Indicators`, the Tray's spacing to its `Size`.
        for (key, module_type, part) in [
            (
                "dock.modules.applications.indicators.edge-offset",
                "applications",
                "dock.modules.applications.indicators",
            ),
            (
                "dock.modules.applications.indicators.focus.color",
                "applications",
                "dock.modules.applications.indicators",
            ),
            ("dock.modules.tray.gap", "systray", "dock.modules.tray"),
            (
                "bar.modules.applications.gap",
                "applications",
                "bar.modules.applications",
            ),
        ] {
            let GotoTarget::Carve(selection) = target(key) else {
                panic!("{key} is held by a module");
            };
            assert_eq!(
                selection.object(),
                &Object::module_type(module_type),
                "{key}"
            );
            assert_eq!(selection.part(), Some(part), "{key}");
        }
        // No visible text names a page that is gone.
        for entry in &all {
            for text in [entry.title.as_str(), entry.path.as_str()] {
                assert!(
                    !text.contains("Appearance") && !text.contains("Composition"),
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn the_installed_themes_and_effects_are_the_librarys() {
        let mut model = real_model();
        model
            .adopt_snapshot(&crate::Snapshot {
                revision: "sha256:config".to_owned(),
                config: serde_json::json!({ "version": 9, "surface": [] }),
                registry: serde_json::from_str(include_str!("../tests/fixtures/registry.json"))
                    .expect("the registry fixture"),
                appearance: serde_json::json!({
                    "available": true,
                    "revision": "sha256:theme",
                    "values": {},
                    "library": {
                        "active_theme": "gloof",
                        "active_layers": [],
                        "themes": [
                            { "id": "gloof", "name": "Gloof", "kind": "base",
                              "revision": "rev", "values": {}, "protected": true },
                            { "id": "violet", "name": "Violet", "kind": "base",
                              "revision": "rev", "values": {} }
                        ],
                        "stack": [],
                        "composed_values": {}
                    }
                }),
                effects: serde_json::json!({
                    "available": true, "revision": "r", "surfaces": [], "assignments": [],
                    "effects": [{ "id": "glow", "name": "Glow", "targets": ["dock"],
                                  "parameters": {} }]
                }),
            })
            .expect("a valid snapshot");
        let all = entries(&model, &NoSource);
        let find = |title: &str| all.iter().find(|entry| entry.title == title).unwrap();
        let violet = find("Violet");
        assert_eq!(violet.path, "Library › Themes");
        assert_eq!(
            violet.target,
            GotoTarget::Page(Route::new(Element::Library {
                tab: LibraryTab::Themes,
                item: Some("violet".into()),
            }))
        );
        let glow = find("Glow");
        assert_eq!(glow.path, "Library › Effects");
        assert_eq!(
            glow.target,
            GotoTarget::Carve(Selection::new(Object::effect("glow")))
        );
    }

    #[test]
    fn each_tool_of_system_has_an_entry_that_opens_its_line_and_the_words_of_its_situation_find_it()
    {
        let all = entries(&SettingsModel::new(), &NoSource);
        let found = |query: &str| -> Vec<&str> {
            search(&all, query)
                .into_iter()
                .filter(|entry| entry.group == GotoGroup::Pages)
                .map(|entry| entry.title.as_str())
                .collect()
        };
        // The alias table of the issue: each word finds its tool.
        for (query, title) in [
            ("stuck", "Restart gloof"),
            ("frozen", "Restart gloof"),
            ("not responding", "Restart gloof"),
            ("damaged", "Repair gloof"),
            ("reinstall", "Repair gloof"),
            ("gloof.toml", "Configuration file"),
            ("crash report", "Logs"),
            ("bug report", "Diagnostic bundle"),
            ("zip", "Diagnostic bundle"),
            ("startup", "Start with Windows"),
            ("boot", "Start with Windows"),
            ("commit", "Version"),
            ("ui kit", "Developer mode"),
            ("performance recipe", "Developer mode"),
            ("misplaced", "Reset desktop layout"),
            ("uninstall", "Uninstall gloof"),
            ("delete", "Uninstall gloof"),
        ] {
            assert!(found(query).contains(&title), "{query} -> {title}");
        }
        // The node of every entry is a line of the page, and the route is System's.
        for tool in &SYSTEM_ENTRIES {
            let entry = all
                .iter()
                .find(|entry| entry.title == tool.title)
                .unwrap_or_else(|| panic!("no entry for {}", tool.title));
            assert_eq!(
                entry.target,
                GotoTarget::Page(Route::new(Element::Advanced).with_node(tool.line)),
                "{}",
                tool.title
            );
            assert_eq!(entry.page_id(), "advanced");
        }
    }

    #[test]
    fn the_settings_of_the_windows_part_keep_their_type_and_open_their_line() {
        // Through the table, since the registry is not loaded here: the key finds the line.
        for (key, line, alias) in SYSTEM_SETTINGS {
            assert!(line.starts_with("behavior."), "{key}");
            assert!(alias.starts_with("advanced"), "{key}");
            assert_eq!(system_route(line).node(), Some(line));
        }
    }
}
