//! The cost of a change and the sidebar entries that carry a draft.
//!
//! The split rule aligns the sections almost exactly with the costs:
//!
//! | Section            | Draft | Cost                           |
//! | ------------------ | ----- | ------------------------------ |
//! | Objects            | yes   | `Restart` ↻ (restart)          |
//! | Theme and Effects  | yes   | `Live` ◐ (no restart)          |
//! | Library            | no    | `Immediate` ⚡ (right away)     |
//! | System             | yes   | `Restart` ↻                    |
//!
//! A configuration change costs a restart, unless it only touches Module options the registry
//! declares `live = true` (see [`crate::config_schema::ConfigParam::live`]): the core then pushes
//! them to the running surfaces, and the pending change costs `Live`. The page markers stay
//! per section.

/// What a change costs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Cost {
    /// ↻ Shell restart: the configuration.
    Restart,
    /// ◐ Applied without a restart: the Theme and the Effects.
    Live,
    /// ⚡ Applied right away, outside the draft: the Library actions.
    Immediate,
}

impl Cost {
    /// The marker shown next to a title or in a badge.
    pub fn marker(self) -> &'static str {
        match self {
            Self::Restart => "↻",
            Self::Live => "◐",
            Self::Immediate => "⚡",
        }
    }

    /// A readable name for an accessible label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Restart => "restart",
            Self::Live => "live",
            Self::Immediate => "immediate",
        }
    }
}

impl crate::route::Element {
    /// The cost the page marks next to its title: ↻ for configuration pages (Objects, System), ⚡ for the
    /// Library. Home and Updates, which carry no setting, and the "Coming soon" pages have none. The
    /// view does not decide: it shows what the model says.
    pub fn page_cost(&self) -> Option<Cost> {
        match self {
            // The licenses page reads, it sets nothing.
            Self::Overview | Self::Updates | Self::Licenses | Self::Switcher | Self::Island => None,
            // The Composition, the Theme and the Effects have no page left: their items only parse.
            Self::Composition | Self::Theme { .. } | Self::Effects { .. } => None,
            // The editor marks its costs on its own rows, not next to a page title.
            Self::Carve => None,
            Self::StatusBars(_) | Self::Docks(_) | Self::ModuleDefaults(_) | Self::Advanced => {
                Some(Cost::Restart)
            }
            // Every Launcher setting applies without a restart.
            Self::Launcher => Some(Cost::Live),
            Self::Library { .. } => Some(Cost::Immediate),
        }
    }

    /// The page requires a restart for its settings (↻ marker). As long as all configuration
    /// parameters are `live = false`, one marker per page is enough.
    pub fn restart_marker(&self) -> bool {
        self.page_cost() == Some(Cost::Restart)
    }
}

/// A sidebar entry that can carry a draft, in sidebar order.
/// The Library is not one of them: its actions are immediate, outside the draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Entry {
    /// Objects › Status bars: Bar instances and the type's default values.
    StatusBars,
    /// Objects › Docks: Dock instances and the type's default values.
    Docks,
    /// Objects › Launcher: the `[launcher]` table.
    Launcher,
    /// Objects › Module defaults.
    ModuleDefaults,
    /// Theme: the modified document and the composition (base, layers).
    Theme,
    /// Effects: activation, assignments, imports, deletions.
    Effects,
    /// System (formerly Advanced): the rest of the configuration.
    Advanced,
}

impl Entry {
    pub const ALL: [Entry; 7] = [
        Entry::StatusBars,
        Entry::Docks,
        Entry::Launcher,
        Entry::ModuleDefaults,
        Entry::Theme,
        Entry::Effects,
        Entry::Advanced,
    ];

    pub fn cost(self) -> Cost {
        match self {
            // The Launcher is a table of the configuration.
            Self::StatusBars
            | Self::Docks
            | Self::Launcher
            | Self::ModuleDefaults
            | Self::Advanced => Cost::Restart,
            Self::Theme | Self::Effects => Cost::Live,
        }
    }

    /// The label of the sidebar entry.
    pub fn label(self) -> &'static str {
        match self {
            Self::StatusBars => "Bars",
            Self::Docks => "Docks",
            Self::ModuleDefaults => "Module defaults",
            Self::Launcher => "Launcher",
            Self::Theme => "Theme",
            Self::Effects => "Effects",
            Self::Advanced => "System",
        }
    }

    /// True for the entries whose draft is the configuration.
    pub fn is_config(self) -> bool {
        self.cost() == Cost::Restart
    }
}

/// The pending changes of an entry: what the changes panel lists and what the sidebar badges
/// signal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingChange {
    pub entry: Entry,
    pub cost: Cost,
    /// The entry label (`Entry::label`).
    pub label: &'static str,
    /// The number of changes: modified configuration paths, modified Theme values,
    /// modified Effect assignments. Always at least 1.
    pub count: usize,
}

/// The label of the adaptive save button: no restart happens without this label
/// announcing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveLabel {
    /// Only live changes are pending.
    Save,
    /// The configuration is pending: saving restarts the shell ↻.
    SaveAndRestart,
}

impl SaveLabel {
    pub fn text(self) -> &'static str {
        match self {
            Self::Save => "Save",
            Self::SaveAndRestart => "Save and restart",
        }
    }
}
