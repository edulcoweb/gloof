//! Kit icons: embedded line SVGs (18 px grid, 1.5 px stroke, `currentColor`), taken from the
//! mockups. GPUI rasterizes them as a mask colored by `text_color`: an icon takes
//! the text color of its parent.
//!
//! The application registers [`KitAssets`] at startup (`Application::new().with_assets(KitAssets)`);
//! without it the icons do not display (GPUI reports it in its log).

use std::borrow::Cow;

use gpui::{AssetSource, Pixels, SharedString, Styled, Svg, px, svg};

/// The kit icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    ChevronDown,
    ChevronUp,
    ChevronRight,
    /// Earlier, as `ChevronRight` is later: a module one rank toward the start of its zone.
    ChevronLeft,
    /// Right arrow: an action that leads to another page (main action of the Library
    /// card).
    ArrowRight,
    /// Back arrow ("back" button of the header).
    Back,
    Check,
    Close,
    Plus,
    Minus,
    /// A crescent: a module that waits, in standby.
    Moon,
    /// A bin: what goes for good.
    Trash,
    /// An eye: what hides is kept in view while its page is open.
    Eye,
    /// The same eye struck through: it hides as usual.
    EyeOff,
    /// ↻: requires a restart.
    Restart,
    /// ◐: live preview.
    Live,
    /// ⚡: immediate effect.
    Instant,
    /// A clock: a setting that waits for Save to apply, where the others show at once. Not `Live`,
    /// which said the contrary.
    AtSave,
    Info,
    Warning,
    Lock,
    Help,
    Search,
    Palette,
    /// A circle, a square, a triangle and a plus: the Icons decision.
    Shapes,
    Layers,
    /// A floating surface set over a window: the Scratchpad (reserved to it, `Layers` is the
    /// composition).
    Scratchpad,
    /// Undo (arc arrow): Discard of the header.
    Undo,
    Upload,
    Download,
    /// Outgoing link ("Browse layouts in Library").
    External,
    /// `Star on GitHub`, at the foot of the sidebar.
    Star,
    /// Pencil: open an item's editor (Library rows).
    Edit,
    /// Two rounded squares, one set behind the other: `Duplicate`, a copy of what is there.
    /// Not `WindowRestore`, the square corners of the window's button.
    Duplicate,
    /// Checked circle: activate (a Theme base in the Library).
    Activate,
    /// Three dots: "more actions" (the detail of a Library row). `Info` stays
    /// reserved for explanation popups.
    More,
    /// Two columns of three dots: the handle of a line that is dragged to reorder.
    Grip,
    /// A side panel: fold or unfold the Theme editor's rail.
    PanelLeft,
    /// Two braces "{ }": the keys (identifiers) of the Theme editor's settings.
    Braces,
    /// Closed link: "Inherit", the row follows its source (`ICON_LINK` of mockup v5).
    Link,
    /// Open link: "Override", the row detaches from its source (`ICON_UNLINK` of mockup v5).
    Unlink,
    /// A branch: « Vary », a root setting gets a value of its own for one object (`ICON_VARY` of
    /// mockup v5).
    Vary,
    /// Shape selector of a sides or corners setting (`SEG_ICON` of mockup v5): a
    /// continuous frame (one value), two brackets (per axis), four segments (per item).
    ShapeOne,
    ShapeAxes,
    ShapeEach,
    /// Four detached rounded corners: the kind of a block of corners (a `Radius`), as `ShapeEach` is
    /// the kind of a block of sides.
    ShapeCorners,
    /// Two chevrons down / up: "Expand all" / "Collapse all" of the rail tree.
    ExpandAll,
    CollapseAll,
    /// Three lines each led by a dot / four squares: the list and the grid of a Library tab.
    ViewList,
    ViewGrid,
    /// Sidebar entries (20 px grid, 1.35 px stroke, mockup 1).
    NavOverview,
    NavStatusBars,
    NavDocks,
    NavSwitcher,
    NavIsland,
    NavModuleDefaults,
    NavTheme,
    NavEffects,
    NavLibrary,
    NavAdvanced,
    /// The Launcher: a rocket.
    NavLauncher,
    /// The Modules: a package.
    NavPackage,
    /// The popups: two surfaces, one over the other.
    NavPopups,
    /// Object glyphs (24 px grid, `.glyph` of the mockup): the screen frame alone, then what
    /// is drawn in it; the view overlays them in two colors (GPUI paints an SVG in one color).
    GlyphScreen,
    GlyphBarMarks,
    GlyphDockMarks,
    /// `Use my location`: a target.
    Locate,
    /// Pick: a pointer in a dashed square, the inspector of a developer tool.
    Inspect,
    /// Settings: a gear.
    Settings,
    /// Carve, the editor: the nib of a pen tool, the mark of a design editor.
    Carve,
    /// The form of the Settings window: `Compact` folds it to the column (a window with its
    /// sidebar, an arrow towards the sidebar's divide) and `Expand` opens the whole of Settings (the
    /// arrow the other way). The same frame, so the toggle keeps its place from one form to the other.
    Compact,
    Expand,
    /// The buttons of the window that gloof draws (`Minus` and `Close` are the other two): a
    /// square, and two squares when the window is maximized.
    WindowMaximize,
    WindowRestore,
    /// The column of Carve against the right edge of the work area: a screen with a strip on
    /// its right, the arrow going into the strip (`Attach`) or out of it (`Detach`). Only the arrow
    /// changes from one state to the other.
    Attach,
    Detach,
    /// The wordmark of `assets/branding/prod/gloof-wordmark.svg`, in three layers: the ink (letters
    /// and ring), the solid eye and the arc. See [`crate::wordmark`].
    WordmarkInk,
    WordmarkEye,
    WordmarkArc,
    /// The states of a row, in the window of a row (24 px grid, 1.8 px stroke, a filled disc
    /// where the drawing has one): the value is set here and no longer follows its parent, a small
    /// hollow parent and, apart, the filled child...
    Own,
    /// ...a more precise one keeps its own value, a parent over two children, one filled...
    Kept,
    /// ...and a change that is not saved yet, a floppy disk.
    Unsaved,
    /// The header of the window of a row: show it in the side pane, or as a floating window.
    ToPane,
    ToFloat,
    /// Up arrow: hand a value up to the parent (`Make All popups use this value`).
    ArrowUp,
    /// Play a demonstration (the preview of Popup motion).
    Play,
    /// Pause it.
    Pause,
}

impl Icon {
    pub const ALL: [Icon; 87] = [
        Icon::ChevronDown,
        Icon::ChevronUp,
        Icon::ChevronRight,
        Icon::ChevronLeft,
        Icon::ArrowRight,
        Icon::Back,
        Icon::Check,
        Icon::Close,
        Icon::Plus,
        Icon::Minus,
        Icon::Moon,
        Icon::Trash,
        Icon::Eye,
        Icon::EyeOff,
        Icon::Restart,
        Icon::Live,
        Icon::Instant,
        Icon::AtSave,
        Icon::Info,
        Icon::Warning,
        Icon::Lock,
        Icon::Help,
        Icon::Search,
        Icon::Palette,
        Icon::Shapes,
        Icon::Layers,
        Icon::Scratchpad,
        Icon::Undo,
        Icon::Upload,
        Icon::Download,
        Icon::External,
        Icon::Star,
        Icon::Edit,
        Icon::Duplicate,
        Icon::Activate,
        Icon::More,
        Icon::Grip,
        Icon::PanelLeft,
        Icon::Braces,
        Icon::Link,
        Icon::Unlink,
        Icon::Vary,
        Icon::ShapeOne,
        Icon::ShapeAxes,
        Icon::ShapeEach,
        Icon::ShapeCorners,
        Icon::ExpandAll,
        Icon::CollapseAll,
        Icon::ViewList,
        Icon::ViewGrid,
        Icon::NavOverview,
        Icon::NavStatusBars,
        Icon::NavDocks,
        Icon::NavSwitcher,
        Icon::NavIsland,
        Icon::NavModuleDefaults,
        Icon::NavTheme,
        Icon::NavEffects,
        Icon::NavLibrary,
        Icon::NavAdvanced,
        Icon::NavLauncher,
        Icon::NavPackage,
        Icon::NavPopups,
        Icon::GlyphScreen,
        Icon::GlyphBarMarks,
        Icon::GlyphDockMarks,
        Icon::Locate,
        Icon::Inspect,
        Icon::Settings,
        Icon::Carve,
        Icon::Compact,
        Icon::Expand,
        Icon::WindowMaximize,
        Icon::WindowRestore,
        Icon::Attach,
        Icon::Detach,
        Icon::WordmarkInk,
        Icon::WordmarkEye,
        Icon::WordmarkArc,
        Icon::Own,
        Icon::Kept,
        Icon::Unsaved,
        Icon::ToPane,
        Icon::ToFloat,
        Icon::ArrowUp,
        Icon::Play,
        Icon::Pause,
    ];

    /// Asset path, as `svg().path(…)` asks for it.
    pub fn path(self) -> SharedString {
        SharedString::new_static(match self {
            Icon::ChevronDown => "kit/icons/chevron-down.svg",
            Icon::ChevronUp => "kit/icons/chevron-up.svg",
            Icon::ChevronRight => "kit/icons/chevron-right.svg",
            Icon::ChevronLeft => "kit/icons/chevron-left.svg",
            Icon::ArrowRight => "kit/icons/arrow-right.svg",
            Icon::Back => "kit/icons/back.svg",
            Icon::Check => "kit/icons/check.svg",
            Icon::Close => "kit/icons/close.svg",
            Icon::Plus => "kit/icons/plus.svg",
            Icon::Minus => "kit/icons/minus.svg",
            Icon::Moon => "kit/icons/moon.svg",
            Icon::Trash => "kit/icons/trash.svg",
            Icon::Eye => "kit/icons/eye.svg",
            Icon::EyeOff => "kit/icons/eye-off.svg",
            Icon::Restart => "kit/icons/restart.svg",
            Icon::Live => "kit/icons/live.svg",
            Icon::Instant => "kit/icons/instant.svg",
            Icon::AtSave => "kit/icons/at-save.svg",
            Icon::Info => "kit/icons/info.svg",
            Icon::Warning => "kit/icons/warning.svg",
            Icon::Lock => "kit/icons/lock.svg",
            Icon::Help => "kit/icons/help.svg",
            Icon::Search => "kit/icons/search.svg",
            Icon::Palette => "kit/icons/palette.svg",
            Icon::Shapes => "kit/icons/shapes.svg",
            Icon::Layers => "kit/icons/layers.svg",
            Icon::Scratchpad => "kit/icons/scratchpad.svg",
            Icon::Undo => "kit/icons/undo.svg",
            Icon::Upload => "kit/icons/upload.svg",
            Icon::Download => "kit/icons/download.svg",
            Icon::External => "kit/icons/external.svg",
            Icon::Star => "kit/icons/star.svg",
            Icon::Locate => "kit/icons/locate.svg",
            Icon::Inspect => "kit/icons/inspect.svg",
            Icon::Settings => "kit/icons/settings.svg",
            Icon::Carve => "kit/icons/carve.svg",
            Icon::Compact => "kit/icons/compact.svg",
            Icon::Expand => "kit/icons/expand.svg",
            Icon::WindowMaximize => "kit/icons/window-maximize.svg",
            Icon::WindowRestore => "kit/icons/window-restore.svg",
            Icon::Attach => "kit/icons/attach.svg",
            Icon::Detach => "kit/icons/detach.svg",
            Icon::Edit => "kit/icons/edit.svg",
            Icon::Duplicate => "kit/icons/duplicate.svg",
            Icon::Activate => "kit/icons/activate.svg",
            Icon::More => "kit/icons/more.svg",
            Icon::Grip => "kit/icons/grip.svg",
            Icon::PanelLeft => "kit/icons/panel-left.svg",
            Icon::Braces => "kit/icons/braces.svg",
            Icon::Link => "kit/icons/link.svg",
            Icon::Unlink => "kit/icons/unlink.svg",
            Icon::Vary => "kit/icons/vary.svg",
            Icon::ShapeOne => "kit/icons/shape-one.svg",
            Icon::ShapeAxes => "kit/icons/shape-axes.svg",
            Icon::ShapeEach => "kit/icons/shape-each.svg",
            Icon::ShapeCorners => "kit/icons/shape-corners.svg",
            Icon::ExpandAll => "kit/icons/expand-all.svg",
            Icon::CollapseAll => "kit/icons/collapse-all.svg",
            Icon::ViewList => "kit/icons/view-list.svg",
            Icon::ViewGrid => "kit/icons/view-grid.svg",
            Icon::NavOverview => "kit/icons/nav-overview.svg",
            Icon::NavStatusBars => "kit/icons/nav-status-bars.svg",
            Icon::NavDocks => "kit/icons/nav-docks.svg",
            Icon::NavSwitcher => "kit/icons/nav-switcher.svg",
            Icon::NavIsland => "kit/icons/nav-island.svg",
            Icon::NavModuleDefaults => "kit/icons/nav-module-defaults.svg",
            Icon::NavTheme => "kit/icons/nav-theme.svg",
            Icon::NavEffects => "kit/icons/nav-effects.svg",
            Icon::NavLibrary => "kit/icons/nav-library.svg",
            Icon::NavAdvanced => "kit/icons/nav-advanced.svg",
            Icon::NavLauncher => "kit/icons/nav-launcher.svg",
            Icon::NavPackage => "kit/icons/nav-package.svg",
            Icon::NavPopups => "kit/icons/nav-popups.svg",
            Icon::GlyphScreen => "kit/icons/glyph-screen.svg",
            Icon::GlyphBarMarks => "kit/icons/glyph-bar-marks.svg",
            Icon::GlyphDockMarks => "kit/icons/glyph-dock-marks.svg",
            Icon::WordmarkInk => "kit/icons/wordmark-ink.svg",
            Icon::WordmarkEye => "kit/icons/wordmark-eye.svg",
            Icon::WordmarkArc => "kit/icons/wordmark-arc.svg",
            Icon::Own => "kit/icons/own.svg",
            Icon::Kept => "kit/icons/kept.svg",
            Icon::Unsaved => "kit/icons/unsaved.svg",
            Icon::ToPane => "kit/icons/to-pane.svg",
            Icon::ToFloat => "kit/icons/to-float.svg",
            Icon::ArrowUp => "kit/icons/arrow-up.svg",
            Icon::Play => "kit/icons/play.svg",
            Icon::Pause => "kit/icons/pause.svg",
        })
    }

    fn markup(self) -> Cow<'static, str> {
        match crate::wordmark::Layer::of(self) {
            Some(layer) => Cow::Owned(crate::wordmark::layer_markup(layer)),
            None => Cow::Borrowed(self.static_markup()),
        }
    }

    fn static_markup(self) -> &'static str {
        macro_rules! nav {
            ($body:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                )
            };
        }
        macro_rules! glyph {
            ($body:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                )
            };
        }
        // A 24 px drawing beside the 20 px icons of the navigation, at their weight.
        macro_rules! nav24 {
            ($body:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                )
            };
        }
        // A 24 px drawing in a button: the stroke the 18 px icons have once at their size.
        macro_rules! tool {
            ($body:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                )
            };
        }
        macro_rules! stroke {
            ($d:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d=""#,
                    $d,
                    r#""/></svg>"#
                )
            };
        }
        // The icons of the window of a row: 24 px grid, 1.8 px stroke, as the mockup draws
        // them; a filled part is its own path, with no stroke.
        macro_rules! row {
            ($body:literal) => {
                concat!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#,
                    $body,
                    "</svg>"
                )
            };
        }
        match self {
            Icon::ChevronDown => stroke!("m4 6.5 5 5 5-5"),
            Icon::ChevronUp => stroke!("m4 11.5 5-5 5 5"),
            Icon::ChevronRight => stroke!("m6.5 4 5 5-5 5"),
            Icon::ChevronLeft => stroke!("m11.5 4-5 5 5 5"),
            Icon::ArrowRight => stroke!("M3.5 9h11M10 4.5 14.5 9 10 13.5"),
            Icon::Back => stroke!("m11.5 4.5-4.5 4.5 4.5 4.5M7 9h7"),
            Icon::Check => stroke!("m4 9.5 3.5 3.5L14 5.5"),
            Icon::Close => stroke!("m5 5 8 8m0-8-8 8"),
            Icon::Plus => stroke!("M9 4v10M4 9h10"),
            Icon::Minus => stroke!("M4 9h10"),
            // Two corners drawn in (`Compact`) or pushed out (`Expand`): read at 18 px where the
            // window with its sidebar and a small arrow was not (owner's review). Not the
            // square of `□`, which maximizes.
            Icon::Compact => stroke!("M3.7 10.3h4v4M14.3 7.7h-4v-4M10.3 7.7 15 3M3 15l4.7-4.7"),
            Icon::Expand => stroke!("M11 3h4v4M7 15H3v-4M15 3l-4.7 4.7M3 15l4.7-4.7"),
            Icon::WindowMaximize => stroke!("M4.5 4.5h9v9h-9z"),
            Icon::WindowRestore => stroke!("M6.5 6.5v-2h7v7h-2M4.5 6.5h7v7h-7z"),
            Icon::Attach => {
                stroke!("M2.75 4.25h12.5v9.5H2.75zM11.25 4.25v9.5M4.75 9h4.5M7.5 7l2 2-2 2")
            }
            Icon::Detach => {
                stroke!("M2.75 4.25h12.5v9.5H2.75zM11.25 4.25v9.5M9.5 9H5M6.75 7l-2 2 2 2")
            }
            Icon::Moon => {
                stroke!("M15.75 9.59A6.75 6.75 0 1 1 8.41 2.25 5.25 5.25 0 0 0 15.75 9.59z")
            }
            Icon::Trash => stroke!(
                "M2.25 4.5h13.5M14.25 4.5l-.75 10.5a1.5 1.5 0 0 1-1.5 1.5H6a1.5 1.5 0 0 1-1.5-1.5L3.75 4.5M6 4.5V3a1.5 1.5 0 0 1 1.5-1.5h3A1.5 1.5 0 0 1 12 3v1.5M7.5 8.25v4.5M10.5 8.25v4.5"
            ),
            Icon::Restart => stroke!("M14.5 6.5V3l-1.8 1.8A6 6 0 1 0 14 11.9M14.5 3h-3.4"),
            Icon::Live => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<circle cx="8" cy="8" r="5.2"/><path d="M8 2.8a5.2 5.2 0 0 1 0 10.4z" fill="currentColor"/></svg>"#
            ),
            Icon::Instant => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">"#,
                r#"<path d="M9 2 4.5 9h3.2L7 14l4.5-7H8.3z" fill="currentColor"/></svg>"#
            ),
            Icon::AtSave => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<circle cx="9" cy="9" r="6.2"/><path d="M9 5.4V9l2.4 1.6"/></svg>"#
            ),
            Icon::Info => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<circle cx="9" cy="9" r="6.2"/><path d="M9 8.2V12.4M9 5.6v.1"/></svg>"#
            ),
            Icon::Warning => stroke!("M9 3.2 15.6 14.6H2.4zM9 7.6v3.2M9 12.5v.1"),
            Icon::Lock => stroke!("M4.5 8h9v6.5h-9zM6.5 8V6a2.5 2.5 0 0 1 5 0v2"),
            Icon::Help => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<circle cx="9" cy="9" r="6.2"/><path d="M7.2 7.4a1.9 1.9 0 1 1 2.7 1.7c-.6.3-.9.7-.9 1.4M9 12.6v.1"/></svg>"#
            ),
            Icon::Search => stroke!("M8 3.5a4.5 4.5 0 1 0 0 9 4.5 4.5 0 0 0 0-9zM11.4 11.4 15 15"),
            Icon::Palette => stroke!(
                "M9 3a6 6 0 1 0 0 12c1.2 0 1.6-.8 1.1-1.6-.5-.9 0-1.9 1-1.9H13a2 2 0 0 0 2-2c0-3.5-2.7-6.5-6-6.5zM6 8.5v.1M8.5 6v.1M11.5 7v.1"
            ),
            Icon::Shapes => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<circle cx="5" cy="5" r="2.6"/><rect x="9" y="2.4" width="5" height="5" rx="1"/><path d="M4.8 9.3l2.6 4.3H2.2z"/><path d="M9 11.5h5M11.5 9v5"/></svg>"#
            ),
            Icon::Layers => stroke!("m9 3 6 3-6 3-6-3zM3 9l6 3 6-3M3 12l6 3 6-3"),
            // A window (open at the bottom right), and the surface that floats in front of it.
            Icon::Scratchpad => stroke!(
                "M6 12H4.5A1.5 1.5 0 0 1 3 10.5v-6A1.5 1.5 0 0 1 4.5 3h8A1.5 1.5 0 0 1 14 4.5V6.5M3 6h11M8.5 7.5h5.5a1.5 1.5 0 0 1 1.5 1.5v4a1.5 1.5 0 0 1-1.5 1.5H8.5A1.5 1.5 0 0 1 7 13V9a1.5 1.5 0 0 1 1.5-1.5z"
            ),
            Icon::Undo => stroke!("M3.4 9a5.6 5.6 0 1 0 1.9-4.2L3.4 6.5M3.4 3.4v3.1h3.1"),
            Icon::Upload => stroke!("M9 12V4m-3 3 3-3 3 3M4 13v2h10v-2"),
            Icon::Download => stroke!("M9 3v8m-3-3 3 3 3-3M4 13v2h10v-2"),
            Icon::External => stroke!("M7 4.5H4.5v9h9V11M10 4.5h3.5V8M13.5 4.5 8.5 9.5"),
            Icon::Star => {
                stroke!("m9 2.5 2 4.1 4.5.6-3.3 3.1.8 4.5L9 12.6l-4 2.2.8-4.5-3.3-3.1L7 6.6z")
            }
            Icon::Edit => {
                stroke!("m4 13.8.7-3.1 7.4-7.4 2.6 2.6-7.4 7.4zM10.8 4.6l2.6 2.6M4 13.8l3.3-.5")
            }
            // The copy in front, whole; the original behind it, seen past its corner.
            Icon::Duplicate => stroke!(
                "M4.5 6h6A1.5 1.5 0 0 1 12 7.5v6a1.5 1.5 0 0 1-1.5 1.5h-6A1.5 1.5 0 0 1 3 13.5v-6A1.5 1.5 0 0 1 4.5 6zM6 6V4.5A1.5 1.5 0 0 1 7.5 3h6A1.5 1.5 0 0 1 15 4.5v6a1.5 1.5 0 0 1-1.5 1.5H12"
            ),
            Icon::Activate => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<circle cx="9" cy="9" r="5.8"/><path d="m6.6 9.1 1.7 1.7 3.2-3.4"/></svg>"#
            ),
            Icon::More => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="currentColor" stroke="none">"#,
                r#"<circle cx="4" cy="9" r="1.3"/><circle cx="9" cy="9" r="1.3"/><circle cx="14" cy="9" r="1.3"/></svg>"#
            ),
            Icon::Grip => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="currentColor" stroke="none">"#,
                r#"<circle cx="6.5" cy="4.5" r="1.2"/><circle cx="11.5" cy="4.5" r="1.2"/><circle cx="6.5" cy="9" r="1.2"/><circle cx="11.5" cy="9" r="1.2"/><circle cx="6.5" cy="13.5" r="1.2"/><circle cx="11.5" cy="13.5" r="1.2"/></svg>"#
            ),
            Icon::PanelLeft => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<rect x="2.5" y="3" width="13" height="12" rx="2"/><path d="M7 3v12"/></svg>"#
            ),
            Icon::Braces => stroke!(
                "M7.2 3.5c-1.6 0-2.2.7-2.2 2.1v1.9c0 1-.5 1.5-1.5 1.5 1 0 1.5.5 1.5 1.5v1.9c0 1.4.6 2.1 2.2 2.1M10.8 3.5c1.6 0 2.2.7 2.2 2.1v1.9c0 1 .5 1.5 1.5 1.5-1 0-1.5.5-1.5 1.5v1.9c0 1.4-.6 2.1-2.2 2.1"
            ),
            Icon::Link => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<path d="M6.6 9.4a2.6 2.6 0 0 0 3.7 0l2.2-2.2a2.6 2.6 0 0 0-3.7-3.7l-.9.9"/><path d="M9.4 6.6a2.6 2.6 0 0 0-3.7 0L3.5 8.8a2.6 2.6 0 0 0 3.7 3.7l.9-.9"/></svg>"#
            ),
            Icon::Unlink => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<path d="M10.2 8.6l2.3-2.3a2.6 2.6 0 0 0-3.7-3.7L6.5 4.9"/><path d="M5.8 7.4L3.5 9.7a2.6 2.6 0 0 0 3.7 3.7l2.3-2.3"/><path d="M2.5 5.5h1.5M5.5 2.5v1.5M13.5 10.5H12M10.5 13.5V12"/></svg>"#
            ),
            Icon::Vary => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 14 14" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<circle cx="4" cy="3" r="1.6"/><circle cx="4" cy="11" r="1.6"/><circle cx="10.5" cy="6" r="1.6"/><path d="M4 4.6v4.8M4 8c0-1.6 1.4-2 4.9-2"/></svg>"#
            ),
            // Two chevrons that move apart (expand all) or come together (collapse all).
            Icon::ExpandAll => stroke!("m5 7 4-4 4 4M5 11l4 4 4-4"),
            Icon::CollapseAll => stroke!("m5 3 4 4 4-4M5 15l4-4 4 4"),
            Icon::ViewList => stroke!("M3.5 5h.01M3.5 9h.01M3.5 13h.01M7 5h8M7 9h8M7 13h8"),
            Icon::ViewGrid => stroke!(
                "M3.5 3.5h4.5v4.5H3.5zM10 3.5h4.5v4.5H10zM3.5 10H8v4.5H3.5zM10 10h4.5v4.5H10z"
            ),
            Icon::ShapeOne => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<rect x="2" y="2" width="12" height="12" rx="2"/></svg>"#
            ),
            Icon::ShapeAxes => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<path d="M5 2H3a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h2M11 2h2a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1h-2"/></svg>"#
            ),
            Icon::ShapeEach => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<path d="M5 2h6M14 5v6M5 14h6M2 5v6"/></svg>"#
            ),
            Icon::ShapeCorners => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                r#"<path d="M2 6V4a2 2 0 0 1 2-2h2M10 2h2a2 2 0 0 1 2 2v2M14 10v2a2 2 0 0 1-2 2h-2M6 14H4a2 2 0 0 1-2-2v-2"/></svg>"#
            ),
            Icon::NavOverview => nav!(
                r#"<rect x="3" y="3" width="5" height="5" rx="1"/><rect x="12" y="3" width="5" height="5" rx="1"/><rect x="3" y="12" width="5" height="5" rx="1"/><rect x="12" y="12" width="5" height="5" rx="1"/>"#
            ),
            Icon::NavStatusBars => nav!(
                r#"<rect x="2.5" y="4" width="15" height="11" rx="2"/><path d="M5 7h10M6 17h8M10 15v2"/><circle cx="6.5" cy="7" r=".55"/><circle cx="8.5" cy="7" r=".55"/>"#
            ),
            Icon::NavDocks => nav!(
                r#"<rect x="2.5" y="3.5" width="15" height="13" rx="2"/><rect x="5" y="11" width="10" height="3" rx="1.5"/><circle cx="7.5" cy="12.5" r=".6"/><circle cx="10" cy="12.5" r=".6"/><circle cx="12.5" cy="12.5" r=".6"/>"#
            ),
            Icon::NavSwitcher => nav!(
                r#"<rect x="3" y="5" width="10" height="9" rx="1.5"/><rect x="7" y="2.5" width="10" height="9" rx="1.5"/><path d="m6 16-2 1.5L2 16m12-1.5 2 1.5 2-1.5"/>"#
            ),
            Icon::NavIsland => nav!(
                r#"<path d="M5 5.5h10a2.5 2.5 0 0 1 2.5 2.5v4a2.5 2.5 0 0 1-2.5 2.5H5A2.5 2.5 0 0 1 2.5 12V8A2.5 2.5 0 0 1 5 5.5Z"/><path d="M7 9h6M8.5 11.5h3"/>"#
            ),
            Icon::NavModuleDefaults => nav!(
                r#"<path d="M3 6h7M14 6h3M3 14h3M10 14h7"/><circle cx="12" cy="6" r="2"/><circle cx="8" cy="14" r="2"/>"#
            ),
            Icon::NavTheme => nav!(
                r#"<path d="M10 2.5a7.5 7.5 0 1 0 0 15c1.1 0 1.5-.7 1.1-1.5-.5-1 .2-2 1.4-2H14a3.5 3.5 0 0 0 3.5-3.5A8 8 0 0 0 10 2.5Z"/><circle cx="6.2" cy="8" r=".8"/><circle cx="9" cy="5.8" r=".8"/><circle cx="12.5" cy="6.5" r=".8"/>"#
            ),
            Icon::NavEffects => nav!(
                r#"<path d="m10 2 1.7 4.3L16 8l-4.3 1.7L10 14l-1.7-4.3L4 8l4.3-1.7z"/><path d="m15.5 13 .8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8z"/>"#
            ),
            Icon::NavLibrary => nav!(
                r#"<path d="M4 3.5h3v13H4zM8.5 3.5h3v13h-3z"/><path d="m13 4.7 2.8-.7 2.7 11.6-2.8.7z"/>"#
            ),
            Icon::NavAdvanced => nav!(
                r#"<path d="M11.8 4.1a4.2 4.2 0 0 0-5.3 5.3l-3.7 3.7a1.8 1.8 0 0 0 2.5 2.5L9 11.9a4.2 4.2 0 0 0 5.3-5.3l-2.4 2.3-1.9-.5-.5-1.9z"/>"#
            ),
            Icon::NavLauncher => nav24!(
                r#"<path d="M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09z"/><path d="m12 15-3-3a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.35 22.35 0 0 1-4 2z"/><path d="M9 12H4s.55-3.03 2-4c1.62-1.08 5 0 5 0"/><path d="M12 15v5s3.03-.55 4-2c1.08-1.62 0-5 0-5"/>"#
            ),
            Icon::NavPackage => nav24!(
                r#"<path d="M11 21.73a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16V8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73z"/><path d="M12 22V12"/><path d="M3.29 7 12 12l8.71-5"/><path d="m7.5 4.27 9 5.15"/>"#
            ),
            Icon::NavPopups => nav!(
                r#"<rect x="3" y="7" width="11" height="9" rx="2"/><path d="M7 7V5.5A1.5 1.5 0 0 1 8.5 4h7A1.5 1.5 0 0 1 17 5.5v6a1.5 1.5 0 0 1-1.5 1.5H14"/>"#
            ),
            Icon::GlyphScreen => {
                glyph!(r#"<rect x="2.75" y="4.25" width="18.5" height="15.5" rx="3"/>"#)
            }
            Icon::GlyphBarMarks => glyph!(
                r#"<path d="M5.5 7.5h13" stroke-width="2"/><circle cx="7" cy="7.5" r=".7" fill="currentColor"/><circle cx="9.5" cy="7.5" r=".7" fill="currentColor"/>"#
            ),
            Icon::GlyphDockMarks => glyph!(
                r#"<rect x="6" y="14.25" width="12" height="3.25" rx="1.6" stroke-width="1"/><circle cx="9" cy="15.9" r=".65" fill="currentColor"/><circle cx="12" cy="15.9" r=".65" fill="currentColor"/><circle cx="15" cy="15.9" r=".65" fill="currentColor"/>"#
            ),
            Icon::Locate => tool!(
                r#"<path d="M2 12h3M19 12h3M12 2v3M12 19v3"/><circle cx="12" cy="12" r="7"/><circle cx="12" cy="12" r="3"/>"#
            ),
            Icon::Inspect => tool!(
                r#"<path d="M12.034 12.681a.498.498 0 0 1 .647-.647l9 3.5a.5.5 0 0 1-.033.943l-3.444 1.068a1 1 0 0 0-.66.66l-1.067 3.443a.5.5 0 0 1-.943.033z"/><path d="M5 3a2 2 0 0 0-2 2M19 3a2 2 0 0 1 2 2M5 21a2 2 0 0 1-2-2M9 3h1M9 21h2M14 3h1M3 9v1M21 9v2M3 14v1"/>"#
            ),
            Icon::Settings => tool!(
                r#"<path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/><circle cx="12" cy="12" r="3"/>"#
            ),
            Icon::Carve => tool!(
                r#"<path d="M15.707 21.293a1 1 0 0 1-1.414 0l-1.586-1.586a1 1 0 0 1 0-1.414l5.586-5.586a1 1 0 0 1 1.414 0l1.586 1.586a1 1 0 0 1 0 1.414z"/><path d="m18 13-1.375-6.874a1 1 0 0 0-.746-.776L3.235 2.028a1 1 0 0 0-1.207 1.207L5.35 15.879a1 1 0 0 0 .776.746L13 18"/><path d="m2.3 2.3 7.286 7.286"/><circle cx="11" cy="11" r="2"/>"#
            ),
            // The mockup's eye (`solution.html`), at the weight of a button's glyph.
            Icon::Eye => tool!(
                r#"<path d="M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>"#
            ),
            Icon::EyeOff => tool!(
                r#"<path d="M3 3l18 18M10.6 5.1A10 10 0 0 1 12 5c6 0 10 7 10 7a17 17 0 0 1-3.2 3.9M6.3 6.3C3.6 8.1 2 12 2 12s4 7 10 7c1.7 0 3.2-.4 4.5-1.1M9.9 9.9a3 3 0 0 0 4.2 4.2"/>"#
            ),
            // A small hollow parent, an elbow, and the child apart: a filled disc.
            Icon::Own => row!(
                r#"<circle cx="6" cy="5.5" r="2.5"/><path d="M6 8v5a4 4 0 0 0 4 4h2.5"/><circle cx="17" cy="17" r="4.2" fill="currentColor" stroke="none"/>"#
            ),
            // A parent over two children, one of them filled: it keeps its own value.
            Icon::Kept => row!(
                r#"<circle cx="12" cy="5" r="2.5"/><path d="M12 7.5V12M5 16v-4h14v3"/><circle cx="5" cy="18.5" r="2.5"/><circle cx="19" cy="18.5" r="3.2" fill="currentColor" stroke="none"/>"#
            ),
            Icon::Unsaved => row!(
                r#"<path d="M15.2 3a2 2 0 0 1 1.4.6l3.8 3.8a2 2 0 0 1 .6 1.4V19a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M17 21v-7a1 1 0 0 0-1-1H8a1 1 0 0 0-1 1v7"/><path d="M7 3v4a1 1 0 0 0 1 1h7"/>"#
            ),
            // The frame of the window with its pane on the right...
            Icon::ToPane => row!(
                r#"<path d="M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"/><path d="M15 3v18"/>"#
            ),
            // ...and the frame with a small window set over it, filled.
            Icon::ToFloat => row!(
                r#"<path d="M21 9V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h4"/><path d="M13 13h8a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1h-8a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1z" fill="currentColor" stroke="none"/>"#
            ),
            Icon::ArrowUp => row!(r#"<path d="M5 12l7-7 7 7M12 19V5"/>"#),
            Icon::Play => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18">"#,
                r#"<path d="M5.5 3.6v10.8a.6.6 0 0 0 .9.5l8.6-5.4a.6.6 0 0 0 0-1L6.4 3.1a.6.6 0 0 0-.9.5z" fill="currentColor"/></svg>"#
            ),
            Icon::Pause => concat!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18">"#,
                r#"<rect x="4.5" y="3.5" width="3" height="11" rx=".8" fill="currentColor"/><rect x="10.5" y="3.5" width="3" height="11" rx=".8" fill="currentColor"/></svg>"#
            ),
            Icon::WordmarkInk | Icon::WordmarkEye | Icon::WordmarkArc => {
                unreachable!("the wordmark layers come from `wordmark::layer_markup`")
            }
        }
    }
}

/// Kit asset source: the icons above. To be combined with the application's own assets
/// if there are any (`AssetSource` accepts only one: the application wraps it).
pub struct KitAssets;

impl AssetSource for KitAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(Icon::ALL
            .iter()
            .find(|icon| icon.path() == path)
            .map(|icon| match icon.markup() {
                Cow::Borrowed(text) => Cow::Borrowed(text.as_bytes()),
                Cow::Owned(text) => Cow::Owned(text.into_bytes()),
            }))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .iter()
            .map(|icon| icon.path())
            .filter(|asset| asset.starts_with(path))
            .collect())
    }
}

/// SVG element of the icon, a square of `size` px. **The color must be given on the icon itself**
/// (`.text_color(…)`): GPUI does not take it from the parent for an SVG.
pub fn icon(icon: Icon, size: impl Into<Pixels>) -> Svg {
    let size = size.into();
    svg().path(icon.path()).size(size).flex_none()
}

/// 16 px icon, the size of buttons.
pub fn icon16(which: Icon) -> Svg {
    icon(which, px(16.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_distinct_loadable_asset() {
        let mut seen = std::collections::HashSet::new();
        for icon in Icon::ALL {
            let path = icon.path();
            assert!(seen.insert(path.clone()), "duplicate path: {path}");
            let bytes = KitAssets.load(&path).unwrap().expect("asset present");
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(
                !text.contains("var("),
                "{path}: a CSS variable does not resolve inside a mask SVG"
            );
            assert!(
                text.starts_with("<svg") && text.ends_with("</svg>"),
                "{path}"
            );
            assert!(text.contains("viewBox"), "{path}");
        }
        assert!(KitAssets.load("kit/icons/absent.svg").unwrap().is_none());
        assert_eq!(KitAssets.list("kit/icons/").unwrap().len(), Icon::ALL.len());
    }

    #[test]
    fn duplicate_is_a_line_icon_of_the_kit_and_not_the_window_button() {
        let markup = Icon::Duplicate.static_markup();
        // The 18 px grid, the 1.5 px stroke, the color of the text, round ends: the others' style.
        for wanted in [
            r#"viewBox="0 0 18 18""#,
            r#"stroke="currentColor""#,
            r#"stroke-width="1.5""#,
            r#"stroke-linecap="round""#,
            r#"stroke-linejoin="round""#,
            r#"fill="none""#,
        ] {
            assert!(markup.contains(wanted), "{wanted}");
        }
        assert_ne!(markup, Icon::WindowRestore.static_markup());
        assert_ne!(markup, Icon::Layers.static_markup());
    }
}
