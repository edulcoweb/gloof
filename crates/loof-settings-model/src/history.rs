//! The one history of the window: the pages of Settings and the steps of Carve, in the
//! order they were lived, and the rules that read it. `Previous`, `Next`, `Alt+←`, `Alt+→` and the
//! buttons of the mouse all ask this module what they do; `Esc` and `‹` ask it where they go.
//!
//! The window has two axes that do not depend on each other: the **page** (Home, Carve, Library,
//! Updates, System) and the **form** (`Extended`, or `Compact`: the column, which shows Carve and
//! nothing else). The history is about the first. **The form never enters it**: a [`Stop`] says where
//! the window was, not how wide it was. A stop that does not exist in the form the window has now
//! *extends* it (a page of Settings from the column), and a stop that was the Library panel of the
//! column is the Library page when replayed in the full window.
//!
//! Layers come first. A menu, a Place, Pick, the list under `▾` and the Library panel are not
//! places: they stand over one, and `Previous` and `Esc` take them away before they take a step
//! ([`Situation::layers`]). Behind a modal sheet (the recap, a dialog, `Go to…`) `Previous` does
//! nothing: the sheet is closed by its own buttons and by `Esc`.
//!
//! A stop is noted **after the fact** ([`History::note`]): the shell hands the place the window is
//! in, once per frame, and a place that is not the one noted before pushes it. So no gesture has to
//! report itself, and a place left by any means (a row, a crumb, Pick, a link) is in the history.
//! What changes *within* a place (the tab of the Library panel, the scroll, the text of a search) is
//! the same place, and only updates the stop in place.
//!
//! Pure, without GPUI: the rules are the table of the playable model (`compact.html`: `planBack`,
//! `planNext`, `planEsc`, `sanitize`, `upOf`), read by the tests at the end.

use crate::carve::{Object, Selection};
use crate::catalog::UsageFilter;
use crate::route::{Element, LibraryTab, Route};

/// How many places the history keeps behind the current one.
pub const LIMIT: usize = 100;

/// The form of the window, as the rules need it. The shell has its own `Mode`; this is the same
/// distinction without the Win32 around it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// The column: 520 px, Carve and nothing else.
    Compact,
    /// The whole of Settings, the sidebar and the page.
    Extended,
}

/// What the window shows: the editor, or a page of Settings (the route says which).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Carve,
    Settings,
}

/// The Library as the user left it: the quick filter and the text of the search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryView {
    pub usage: UsageFilter,
    pub search: String,
}

/// A place of the window, with what it takes to put the user back in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub page: Page,
    /// The route of Settings: the tab, the sheet of an item. It is held while the page is Carve too
    /// (the Library panel of the column keeps its tab and its sheet there).
    pub route: Route,
    /// What Carve edits, and its face.
    pub selection: Selection,
    /// The Library panel of the column is open over the selection.
    pub panel: bool,
    /// The filter and the search of the Library.
    pub view: LibraryView,
    /// How far the main area of the page was scrolled, in pixels from its top.
    pub scroll: f32,
    /// The row whose window was pinned open on the page, by the id of its target: coming
    /// back to the place opens it again. It does not make another place.
    pub row: Option<String>,
    /// What the page stands for beside its selection.
    pub place: PagePlace,
}

/// What a page of Carve stands for beside its [`Selection`]: the one home of such state. The
/// shell keeps it here and nowhere else, so every stop of the history holds it and `Previous` and
/// `Next` give it back: `Liquid` of `main_dock` and `Liquid` of the Theme are two places, never the
/// Theme's given back in place of an object's. A page that needs to remember something more than
/// its selection adds a field here;
/// the round trip of the history self-test then covers it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PagePlace {
    /// What opened the page of an Effect: the way back leads there.
    pub effect_return: Option<Selection>,
    /// The instance the page of an Effect offers `Only …` for.
    pub effect_from: Option<(crate::nav::ObjectKind, String)>,
    /// The page of the Effect writes for that instance.
    pub effect_only: bool,
}

impl PagePlace {
    /// What the page of `selection` keeps: the place of an Effect on its page, nothing elsewhere.
    #[must_use]
    pub fn on(&self, selection: &Selection) -> PagePlace {
        if matches!(selection.object(), Object::Effect { .. }) {
            self.clone()
        } else {
            PagePlace::default()
        }
    }
}

impl Stop {
    pub fn new(page: Page, route: Route, selection: Selection) -> Self {
        Self {
            page,
            route,
            selection,
            panel: false,
            view: LibraryView::default(),
            scroll: 0.,
            row: None,
            place: PagePlace::default(),
        }
    }

    /// Whether `other` is the same place: the same page and, on Carve, the same selection (face
    /// included), on a page of Settings the same item and sheet. The panel, the scroll, the filter
    /// and the search do not make another place; neither does the node a route follows while a page
    /// scrolls.
    pub fn same_place(&self, other: &Stop) -> bool {
        self.page == other.page
            && match self.page {
                // The scope of a page is a choice on it, not another place.
                // The page of an Effect is also the object it stands for.
                Page::Carve => {
                    self.selection.same_page(&other.selection) && self.place == other.place
                }
                Page::Settings => self.route.element() == other.route.element(),
            }
    }

    /// Nothing to move to: the same place, the same panel and the same row with its window open. A
    /// step of the history skips such a stop.
    fn stands_on(&self, other: &Stop) -> bool {
        self.same_place(other) && self.panel == other.panel && self.row == other.row
    }

    /// The stop as the window can show it in `form`: the Library panel exists in the column only,
    /// and in the full window it is the Library page, on the same tab and the same sheet.
    #[must_use]
    pub fn in_form(&self, form: Form) -> Stop {
        let mut stop = self.clone();
        if form == Form::Extended && stop.panel {
            stop.page = Page::Settings;
            stop.panel = false;
        }
        stop
    }

    /// The stop needs the full window: it is a page of Settings and the window is the column.
    pub fn needs_extending(&self, form: Form) -> bool {
        form == Form::Compact && self.page == Page::Settings
    }

    /// Where the stop leads, in words (`Home`, `Library › Themes`, `main-dock`, `the Library
    /// panel`). `title` says a selection; the root of the editor is `Theme`.
    pub fn label(&self, form: Form, title: &dyn Fn(&Selection) -> String) -> String {
        if self.panel && form == Form::Compact {
            return "the Library panel".to_owned();
        }
        if self.panel || self.page == Page::Settings {
            return route_label(&self.route);
        }
        if self.selection.is_root() {
            "Theme".to_owned()
        } else {
            title(&self.selection)
        }
    }
}

/// The page a route is, as a title says it: `Home`, `Library › Themes`, the sheet when there is one.
pub fn route_label(route: &Route) -> String {
    match route.element() {
        Element::Overview => "Home".to_owned(),
        Element::Updates => "Updates".to_owned(),
        Element::Advanced => "System".to_owned(),
        Element::Licenses => "System › Third-party licenses".to_owned(),
        Element::Library { tab, item } => {
            let mut label = format!("Library › {}", tab.label());
            if let Some(item) = item {
                label.push_str(" › ");
                label.push_str(item);
            }
            label
        }
        _ => "Settings".to_owned(),
    }
}

/// The layer a step takes away, the most recent first (the order of `planBack` and `planEsc`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    /// A menu or a popover over the page.
    Menu,
    /// A Place in progress.
    Place,
    /// Pick in progress.
    Pick,
    /// The list under `▾`.
    List,
    /// `All settings`, a screen over the page it was opened from: a step closes it and gives that
    /// page back, as its own `‹ Back to …` does. It is no place of the history.
    All,
    /// The sheet of an item, in the Library panel.
    PanelSheet,
    /// The Library panel of the column.
    Panel,
}

/// What stands over the place, as booleans.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Layers {
    pub menu: bool,
    pub place: bool,
    pub pick: bool,
    pub list: bool,
    /// `All settings` is open.
    pub all: bool,
    /// The Library panel is open.
    pub panel: bool,
    /// ... and shows the sheet of an item, not the list.
    pub panel_sheet: bool,
}

impl Layers {
    /// The layer a step takes away now, if any.
    pub fn top(&self) -> Option<Layer> {
        if self.menu {
            Some(Layer::Menu)
        } else if self.place {
            Some(Layer::Place)
        } else if self.pick {
            Some(Layer::Pick)
        } else if self.list {
            Some(Layer::List)
        } else if self.all {
            Some(Layer::All)
        } else if self.panel && self.panel_sheet {
            Some(Layer::PanelSheet)
        } else if self.panel {
            Some(Layer::Panel)
        } else {
            None
        }
    }
}

/// What the rules read of the window besides the history.
#[derive(Clone, Debug)]
pub struct Situation {
    pub form: Form,
    /// The window is on the screen (a column that is hidden answers nothing).
    pub shown: bool,
    /// A modal sheet is open: the recap, a dialog, `Go to…`.
    pub modal: bool,
    pub layers: Layers,
}

/// Why a step does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Idle {
    NotShown,
    BehindSheet,
    /// Nothing before this place: the window started here.
    Start,
    /// Nothing ahead.
    End,
    /// `Esc` at the root of the full window: it never closes it.
    Stays,
}

/// What `Previous` does.
#[derive(Clone, Debug, PartialEq)]
pub enum Back {
    Idle(Idle),
    /// Takes a layer away; the place does not change.
    Layer(Layer),
    /// Goes to a place. `extends`: the window is the column and the place is a page of Settings.
    /// Boxed: a `Stop` is far larger than the other variants.
    Go {
        to: Box<Stop>,
        extends: bool,
    },
}

/// What `Next` does.
#[derive(Clone, Debug, PartialEq)]
pub enum Forward {
    Idle(Idle),
    /// Boxed: a `Stop` is far larger than `Idle`.
    Go {
        to: Box<Stop>,
        extends: bool,
    },
}

/// What `Esc` does when the shell has no layer of its own to close.
#[derive(Clone, Debug, PartialEq)]
pub enum Escape {
    Idle(Idle),
    /// Takes a layer away.
    Layer(Layer),
    /// One step up in Carve.
    Up(Selection),
    /// The column's last `Esc`: it hides (with the recap sheet when there is a draft).
    Leave,
    /// The sheet of an item of the Library page closes.
    CloseSheet,
    /// The open part of System folds.
    FoldPart,
}

/// The one step up from `selection`, if there is one: a placed module goes to its object, the rest
/// one level at a time up to the root, which has none. In the full window the `Composition` page is
/// a root of its own (an entry of the sidebar): it has no step up, in the column it goes to the root
/// it was reached from. `‹` and `Esc` both read this.
pub fn up_of(form: Form, selection: &Selection) -> Option<Selection> {
    if form == Form::Extended && matches!(selection.object(), Object::Composition) {
        return None;
    }
    let mut up = selection.clone();
    up.up().then_some(up)
}

/// The history: the places behind, the place, the places ahead.
#[derive(Clone, Debug)]
pub struct History {
    back: Vec<Stop>,
    forward: Vec<Stop>,
    here: Stop,
    /// A link has led to a row since the place was last noted ([`History::link_followed`]).
    led: bool,
}

impl History {
    pub fn new(here: Stop) -> Self {
        Self {
            back: Vec::new(),
            forward: Vec::new(),
            here,
            led: false,
        }
    }

    pub fn here(&self) -> &Stop {
        &self.here
    }

    pub fn back_len(&self) -> usize {
        self.back.len()
    }

    pub fn forward_len(&self) -> usize {
        self.forward.len()
    }

    /// A link was followed to a row: the next note leaves the row it was followed from behind
    /// as a place, even when the link leads to another row of the same page. `row` is the row whose
    /// window the link was followed from, when it was only a preview: the place noted keeps pinned
    /// windows alone, and this one comes back with it too.
    pub fn link_followed(&mut self, row: Option<String>) {
        self.led = true;
        if row.is_some() {
            self.here.row = row;
        }
    }

    /// Notes the place the window is in. The same place only updates the stop; another one pushes
    /// the place left and forgets what was ahead, as a browser does. `true` if it pushed.
    pub fn note(&mut self, current: Stop) -> bool {
        let led = std::mem::take(&mut self.led);
        if self.here.same_place(&current) && !led {
            self.here = current;
            return false;
        }
        let left = std::mem::replace(&mut self.here, current);
        self.back.push(left);
        if self.back.len() > LIMIT {
            self.back.remove(0);
        }
        self.forward.clear();
        true
    }

    /// The sheet of an item was closed (`current` is the list again): if the list is the place just
    /// before, the window goes back to it instead of stacking the list twice.
    pub fn close_sheet(&mut self, current: Stop) {
        if self
            .back
            .last()
            .is_some_and(|before| before.same_place(&current))
        {
            self.back.pop();
        }
        self.here = current;
    }

    /// `Expand` over the Library panel: the column becomes the full window, and the panel its page.
    /// The place under the panel (the selection, without the panel) stays behind, so `Previous`
    /// returns to Carve; the Library page is the new place. `here` is the stop with the panel.
    pub fn expand_from_panel(&mut self) {
        let mut under = self.here.clone();
        under.panel = false;
        let library = self.here.in_form(Form::Extended);
        if !self.back.last().is_some_and(|last| last.same_place(&under)) {
            self.back.push(under);
        }
        self.forward.clear();
        self.here = library;
    }

    /// The window was dismissed (the column hid): what it lived is forgotten.
    pub fn clear(&mut self, here: Stop) {
        self.back.clear();
        self.forward.clear();
        self.here = here;
    }

    /// Drops the places that do not survive: `exists` says whether a selection of Carve still does (a
    /// module placed, then thrown away by `Discard`, is gone). A stop on a page of Settings only
    /// carries a selection to give back, and is kept.
    pub fn sanitize(&mut self, exists: &dyn Fn(&Selection) -> bool) {
        let alive =
            |stop: &Stop| (stop.page == Page::Settings && !stop.panel) || exists(&stop.selection);
        self.back.retain(alive);
        self.forward.retain(alive);
    }

    /// The place `Previous` would reach: the last one that is not the place the window is in.
    fn target_back(&self) -> Option<&Stop> {
        self.back
            .iter()
            .rev()
            .find(|stop| !self.here.stands_on(stop))
    }

    /// `Previous`, read: the layers first, then the history.
    pub fn plan_back(&self, situation: &Situation) -> Back {
        if !situation.shown {
            return Back::Idle(Idle::NotShown);
        }
        if situation.modal {
            return Back::Idle(Idle::BehindSheet);
        }
        if let Some(layer) = situation.layers.top() {
            return Back::Layer(layer);
        }
        match self.target_back() {
            Some(stop) => {
                let to = stop.in_form(situation.form);
                let extends = to.needs_extending(situation.form);
                Back::Go {
                    to: Box::new(to),
                    extends,
                }
            }
            None => Back::Idle(Idle::Start),
        }
    }

    /// `Next`, read. A layer does not make a step ahead: with one open, `Next` waits.
    pub fn plan_forward(&self, situation: &Situation) -> Forward {
        if !situation.shown {
            return Forward::Idle(Idle::NotShown);
        }
        if situation.modal || situation.layers.place {
            return Forward::Idle(Idle::BehindSheet);
        }
        match self.forward.last() {
            Some(stop) => {
                let to = stop.in_form(situation.form);
                let extends = to.needs_extending(situation.form);
                Forward::Go {
                    to: Box::new(to),
                    extends,
                }
            }
            None => Forward::Idle(Idle::End),
        }
    }

    /// Goes back one place, once the shell has taken the layers away: the place left goes ahead.
    /// `form` is the form the window is in; the place the window reaches is returned as the window
    /// shows it (`Stop::in_form`).
    pub fn go_back(&mut self, form: Form) -> Option<Stop> {
        while let Some(stop) = self.back.pop() {
            if self.here.stands_on(&stop) {
                continue;
            }
            let to = stop.in_form(form);
            let left = std::mem::replace(&mut self.here, to.clone());
            self.forward.push(left);
            return Some(to);
        }
        None
    }

    /// Goes forward one place: the place left goes behind.
    pub fn go_forward(&mut self, form: Form) -> Option<Stop> {
        while let Some(stop) = self.forward.pop() {
            if self.here.stands_on(&stop) {
                continue;
            }
            let to = stop.in_form(form);
            let left = std::mem::replace(&mut self.here, to.clone());
            self.back.push(left);
            return Some(to);
        }
        None
    }
}

/// What `Esc` does, read from the state of the window. The sheets it closes first (`Go to…`, a
/// dialog, the recap) belong to the shell, which asks this only when none is open. `selection` is
/// what Carve edits; `library_sheet` and `system_part` are the two things a page of Settings folds.
pub fn plan_escape(
    situation: &Situation,
    on_carve: bool,
    selection: &Selection,
    library_sheet: bool,
    system_part: bool,
) -> Escape {
    if !situation.shown {
        return Escape::Idle(Idle::NotShown);
    }
    if situation.modal {
        return Escape::Idle(Idle::BehindSheet);
    }
    if let Some(layer) = situation.layers.top() {
        return Escape::Layer(layer);
    }
    if on_carve {
        if let Some(up) = up_of(situation.form, selection) {
            return Escape::Up(up);
        }
        return match situation.form {
            Form::Compact => Escape::Leave,
            Form::Extended => Escape::Idle(Idle::Stays),
        };
    }
    if library_sheet {
        return Escape::CloseSheet;
    }
    if system_part {
        return Escape::FoldPart;
    }
    Escape::Idle(Idle::Stays)
}

/// The stop of a Library tab: the page the sidebar's `Library` leads to, for the tests and the
/// recipes that need one.
pub fn library_stop(tab: LibraryTab, item: Option<&str>) -> Stop {
    Stop::new(
        Page::Settings,
        Route::new(Element::Library {
            tab,
            item: item.map(str::to_owned),
        }),
        Selection::root(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::ObjectKind;

    fn home() -> Stop {
        Stop::new(
            Page::Settings,
            Route::new(Element::Overview),
            Selection::root(),
        )
    }

    fn system() -> Stop {
        Stop::new(
            Page::Settings,
            Route::new(Element::Advanced),
            Selection::root(),
        )
    }

    fn carve(selection: Selection) -> Stop {
        Stop::new(Page::Carve, Route::new(Element::Overview), selection)
    }

    fn dock() -> Selection {
        Selection::new(Object::instance(ObjectKind::Dock, "main-dock"))
    }

    fn module() -> Selection {
        Selection::new(Object::module(
            ObjectKind::Dock,
            "main-dock",
            crate::objects::Zone::Center,
            0,
            "battery",
        ))
    }

    fn panel_over(selection: Selection, tab: LibraryTab, item: Option<&str>) -> Stop {
        let mut stop = carve(selection);
        stop.panel = true;
        stop.route = library_stop(tab, item).route;
        stop
    }

    fn sit(form: Form) -> Situation {
        Situation {
            form,
            shown: true,
            modal: false,
            layers: Layers::default(),
        }
    }

    fn title(selection: &Selection) -> String {
        selection.title(&|_| None)
    }

    /// A history that has lived `places`, the last one being the place the window is in.
    fn lived(places: &[Stop]) -> History {
        let mut history = History::new(places[0].clone());
        for stop in &places[1..] {
            history.note(stop.clone());
        }
        history
    }

    // -- links ---------------------------------------------------------------------------

    #[test]
    fn open_in_from_a_module_in_all_docks_leaves_that_page_behind() {
        use crate::options::Scope;
        // `Applications in all docks` and the same module in its Dock: one object, two pages.
        let everywhere = carve(module().with_scope(Scope::All));
        let mut history = lived(&[carve(dock()), everywhere.clone()]);
        assert!(history.note(carve(module())), "the link is a step");
        let back = history.go_back(Form::Compact).expect("a place behind");
        assert_eq!(back.selection, everywhere.selection);
        let again = history.go_forward(Form::Compact).expect("a place ahead");
        assert_eq!(again.selection, module());
    }

    #[test]
    fn the_scope_of_a_dock_is_still_a_choice_on_its_page() {
        use crate::options::Scope;
        let mut history = lived(&[carve(module()), carve(dock())]);
        assert!(!history.note(carve(dock().with_scope(Scope::Here))));
        assert_eq!(history.back_len(), 1);
    }

    #[test]
    fn a_link_to_another_row_of_the_page_leaves_the_row_behind() {
        let row = |id: &str| {
            let mut stop = carve(dock());
            stop.row = Some(id.to_owned());
            stop
        };
        let mut history = lived(&[carve(module()), row("radius")]);
        // The window of another row, opened by hand: the same place.
        assert!(!history.note(row("opacity")));
        // A link followed from it: the row left stays behind, with its window.
        history.link_followed(None);
        assert!(history.note(row("opacity")));
        assert!(!history.note(row("shadow")));
        let back = history.go_back(Form::Compact).expect("the row left");
        assert_eq!(back.row.as_deref(), Some("opacity"));
        assert!(back.same_place(&carve(dock())));
        let again = history.go_forward(Form::Compact).expect("the row reached");
        assert_eq!(again.row.as_deref(), Some("shadow"));
        // One more step back leaves the page.
        history.go_back(Form::Compact);
        let before = history.go_back(Form::Compact).expect("the page before");
        assert_eq!(before.selection, module());
    }

    // -- planBack -------------------------------------------------------------------------------

    #[test]
    fn previous_does_nothing_where_the_window_started() {
        let history = lived(&[home()]);
        assert_eq!(
            history.plan_back(&sit(Form::Extended)),
            Back::Idle(Idle::Start)
        );
    }

    #[test]
    fn previous_goes_to_the_place_left_and_next_comes_back() {
        let mut history = lived(&[home(), system(), carve(dock())]);
        let back = history.plan_back(&sit(Form::Extended));
        assert_eq!(
            back,
            Back::Go {
                to: Box::new(system()),
                extends: false
            }
        );
        assert_eq!(history.go_back(Form::Extended), Some(system()));
        assert_eq!(
            history.plan_forward(&sit(Form::Extended)),
            Forward::Go {
                to: Box::new(carve(dock())),
                extends: false
            }
        );
        assert_eq!(history.go_forward(Form::Extended), Some(carve(dock())));
        assert_eq!(
            history.plan_forward(&sit(Form::Extended)),
            Forward::Idle(Idle::End)
        );
    }

    /// The page of an Effect opened from `main-dock` is not the same place as the page of the
    /// Effect of the Theme, nor as the same page set for another level: each one is given back with
    /// its object and its level, never the Theme's in place of the Dock's.
    #[test]
    fn the_page_of_an_effect_comes_back_with_the_object_it_was_opened_from() {
        let liquid = Selection::new(Object::effect("liquid"));
        let of_dock = |only: bool| {
            let mut stop = carve(liquid.clone());
            stop.place = PagePlace {
                effect_return: Some(dock()),
                effect_from: Some((ObjectKind::Dock, "main-dock".to_owned())),
                effect_only: only,
            };
            stop
        };
        let of_theme = carve(liquid.clone());
        assert!(!of_dock(false).same_place(&of_theme));
        assert!(!of_dock(false).same_place(&of_dock(true)));
        // main_dock › Liquid › Edit, Previous, Next: Liquid of main_dock again.
        let mut history = lived(&[carve(dock()), of_dock(false)]);
        assert_eq!(history.go_back(Form::Extended), Some(carve(dock())));
        assert_eq!(history.go_forward(Form::Extended), Some(of_dock(false)));
        // `Open in…` another level on the page, then Previous: the level it had.
        let mut history = lived(&[carve(dock()), of_dock(false), of_dock(true)]);
        assert_eq!(history.go_back(Form::Extended), Some(of_dock(false)));
        // Away from the page of an Effect, nothing of it is kept.
        assert_eq!(of_dock(true).place.on(&dock()), PagePlace::default());
        assert_eq!(of_dock(true).place.on(&liquid), of_dock(true).place);
    }

    #[test]
    fn a_new_gesture_empties_next() {
        let mut history = lived(&[home(), system(), carve(dock())]);
        history.go_back(Form::Extended);
        assert_eq!(history.forward_len(), 1);
        // Elsewhere than the place Next would reach.
        history.note(library_stop(LibraryTab::Themes, None));
        assert_eq!(history.forward_len(), 0);
        assert_eq!(
            history.plan_forward(&sit(Form::Extended)),
            Forward::Idle(Idle::End)
        );
    }

    #[test]
    fn previous_from_the_column_to_a_page_of_settings_extends() {
        let history = lived(&[home(), carve(dock())]);
        match history.plan_back(&sit(Form::Compact)) {
            Back::Go { to, extends } => {
                assert_eq!(to.page, Page::Settings);
                assert!(extends, "the column has no Home: the window extends");
            }
            other => panic!("expected a step, got {other:?}"),
        }
        // The full window needs no extending for the same step.
        assert!(matches!(
            history.plan_back(&sit(Form::Extended)),
            Back::Go { extends: false, .. }
        ));
    }

    #[test]
    fn the_words_of_a_step_that_extends_say_so() {
        let stop = home();
        assert_eq!(stop.label(Form::Compact, &title), "Home");
        assert!(stop.needs_extending(Form::Compact));
        assert!(!stop.needs_extending(Form::Extended));
        assert_eq!(
            library_stop(LibraryTab::Layers, None).label(Form::Extended, &title),
            "Library › Layers"
        );
        assert_eq!(
            carve(Selection::root()).label(Form::Compact, &title),
            "Theme"
        );
        assert_eq!(carve(dock()).label(Form::Compact, &title), "main-dock");
    }

    #[test]
    fn previous_behind_a_sheet_does_nothing() {
        let history = lived(&[home(), carve(dock())]);
        let mut situation = sit(Form::Extended);
        situation.modal = true;
        assert_eq!(history.plan_back(&situation), Back::Idle(Idle::BehindSheet));
        assert_eq!(
            history.plan_forward(&situation),
            Forward::Idle(Idle::BehindSheet)
        );
    }

    #[test]
    fn previous_on_a_hidden_column_does_nothing() {
        let history = lived(&[home(), carve(dock())]);
        let mut situation = sit(Form::Compact);
        situation.shown = false;
        assert_eq!(history.plan_back(&situation), Back::Idle(Idle::NotShown));
    }

    #[test]
    fn layers_come_before_the_history_most_recent_first() {
        let history = lived(&[home(), carve(dock())]);
        let mut situation = sit(Form::Compact);
        situation.layers = Layers {
            menu: true,
            place: true,
            pick: true,
            list: true,
            all: true,
            panel: true,
            panel_sheet: true,
        };
        let mut seen = Vec::new();
        loop {
            match history.plan_back(&situation) {
                Back::Layer(layer) => {
                    seen.push(layer);
                    match layer {
                        Layer::Menu => situation.layers.menu = false,
                        Layer::Place => situation.layers.place = false,
                        Layer::Pick => situation.layers.pick = false,
                        Layer::List => situation.layers.list = false,
                        Layer::All => situation.layers.all = false,
                        Layer::PanelSheet => situation.layers.panel_sheet = false,
                        Layer::Panel => situation.layers.panel = false,
                    }
                }
                Back::Go { .. } => break,
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(
            seen,
            [
                Layer::Menu,
                Layer::Place,
                Layer::Pick,
                Layer::List,
                Layer::All,
                Layer::PanelSheet,
                Layer::Panel
            ]
        );
    }

    /// Owner's review of 26 Nov: from the page of a Dock, `All settings`, then the back button of
    /// the mouse went to the page before the Dock. The screen is a layer: a step closes it, and only
    /// the next one goes back in the history; behind a sheet it does nothing, like any step.
    #[test]
    fn all_settings_is_closed_before_the_history_moves() {
        let history = lived(&[home(), carve(dock())]);
        let mut situation = sit(Form::Compact);
        situation.layers.all = true;
        assert_eq!(history.plan_back(&situation), Back::Layer(Layer::All));
        situation.modal = true;
        assert_eq!(history.plan_back(&situation), Back::Idle(Idle::BehindSheet));
        situation.modal = false;
        situation.layers.all = false;
        assert!(matches!(history.plan_back(&situation), Back::Go { .. }));
    }

    // -- the Library panel ------------------------------------------------------------------------

    #[test]
    fn the_panel_is_a_layer_not_a_place() {
        // Carve on a Dock, the panel opens, the user switches tab in it: still one place.
        let mut history = lived(&[home(), carve(dock())]);
        let pushed = history.note(panel_over(dock(), LibraryTab::Themes, None));
        assert!(!pushed, "opening the panel pushes nothing");
        let pushed = history.note(panel_over(dock(), LibraryTab::Layers, Some("glass")));
        assert!(!pushed, "nor does a tab or a sheet inside it");
        assert_eq!(history.back_len(), 1);
    }

    #[test]
    fn leaving_the_panel_for_carve_comes_back_to_the_panel() {
        // The pencil of a row of the panel: Carve opens on another selection.
        let mut history = lived(&[carve(dock())]);
        history.note(panel_over(dock(), LibraryTab::Themes, Some("dusk")));
        history.note(carve(Selection::new(Object::Composition)));
        match history.plan_back(&sit(Form::Compact)) {
            Back::Go { to, extends } => {
                assert!(to.panel, "the panel is what the user left");
                assert_eq!(
                    to.route.element(),
                    &Element::Library {
                        tab: LibraryTab::Themes,
                        item: Some("dusk".to_owned())
                    }
                );
                assert!(!extends);
            }
            other => panic!("expected the panel, got {other:?}"),
        }
    }

    #[test]
    fn the_panel_replayed_in_the_full_window_is_the_library_page() {
        let mut history = lived(&[carve(dock())]);
        history.note(panel_over(dock(), LibraryTab::Layers, Some("glass")));
        history.note(home());
        match history.plan_back(&sit(Form::Extended)) {
            Back::Go { to, extends } => {
                assert_eq!(to.page, Page::Settings);
                assert!(!to.panel);
                assert_eq!(
                    to.route.element(),
                    &Element::Library {
                        tab: LibraryTab::Layers,
                        item: Some("glass".to_owned())
                    }
                );
                assert!(!extends);
            }
            other => panic!("expected the Library page, got {other:?}"),
        }
    }

    #[test]
    fn expanding_over_the_panel_makes_it_the_page_and_previous_returns_to_carve() {
        // The column, the panel open on the sheet of a layer; Expand.
        let mut history = lived(&[home(), carve(dock())]);
        history.note(panel_over(dock(), LibraryTab::Layers, Some("glass")));
        history.expand_from_panel();
        let here = history.here();
        assert_eq!(here.page, Page::Settings);
        assert!(!here.panel);
        assert_eq!(
            here.route.element(),
            &Element::Library {
                tab: LibraryTab::Layers,
                item: Some("glass".to_owned())
            }
        );
        // The next frame notes the Library page: it is the place, nothing is pushed.
        assert!(!history.note(here.clone()));
        match history.plan_back(&sit(Form::Extended)) {
            Back::Go { to, .. } => {
                assert_eq!(to.page, Page::Carve);
                assert!(!to.panel, "Carve under the panel, not the panel again");
                assert_eq!(to.selection, dock());
            }
            other => panic!("expected Carve, got {other:?}"),
        }
    }

    // -- sheets of the Library page ---------------------------------------------------------------

    #[test]
    fn closing_the_sheet_of_a_page_goes_back_to_the_list_it_came_from() {
        let mut history = lived(&[home(), library_stop(LibraryTab::Themes, None)]);
        history.note(library_stop(LibraryTab::Themes, Some("dusk")));
        assert_eq!(history.back_len(), 2);
        history.close_sheet(library_stop(LibraryTab::Themes, None));
        assert_eq!(history.back_len(), 1, "the list is not stacked twice");
        assert_eq!(
            history.here().route.element(),
            &Element::Library {
                tab: LibraryTab::Themes,
                item: None
            }
        );
        // A sheet opened from elsewhere (Go to…): closing it leaves the history alone.
        let mut history = lived(&[home()]);
        history.note(library_stop(LibraryTab::Themes, Some("dusk")));
        history.close_sheet(library_stop(LibraryTab::Themes, None));
        assert_eq!(history.back_len(), 1);
    }

    // -- sanitize -------------------------------------------------------------------------------

    #[test]
    fn a_module_thrown_away_leaves_the_history() {
        let mut history = lived(&[carve(dock()), carve(module()), carve(Selection::root())]);
        history.note(home());
        assert_eq!(history.back_len(), 3);
        history.sanitize(&|selection| !matches!(selection.object(), Object::Module { .. }));
        assert_eq!(history.back_len(), 2);
        let mut seen = Vec::new();
        while let Some(stop) = history.go_back(Form::Extended) {
            seen.push(stop.selection);
        }
        assert_eq!(seen, [Selection::root(), dock()]);
    }

    #[test]
    fn a_page_of_settings_survives_the_sanitize() {
        let mut history = lived(&[home(), system(), carve(dock())]);
        history.sanitize(&|_| false);
        // Home and System carry no selection to lose.
        assert_eq!(history.back_len(), 2);
    }

    #[test]
    fn the_places_that_are_the_same_as_the_current_one_are_skipped() {
        let mut history = lived(&[carve(dock()), carve(module())]);
        history.note(carve(dock()));
        history.sanitize(&|selection| !matches!(selection.object(), Object::Module { .. }));
        // What is left behind is the dock itself, which is where the window is.
        assert_eq!(
            history.plan_back(&sit(Form::Extended)),
            Back::Idle(Idle::Start)
        );
        assert_eq!(history.go_back(Form::Extended), None);
    }

    #[test]
    fn a_dismissed_column_forgets_what_it_lived() {
        let mut history = lived(&[home(), carve(dock())]);
        history.clear(carve(Selection::root()));
        assert_eq!(history.back_len(), 0);
        assert_eq!(history.forward_len(), 0);
    }

    // -- the place of a stop ----------------------------------------------------------------------

    #[test]
    fn the_node_a_route_follows_and_the_scroll_are_not_another_place() {
        let mut history = lived(&[system()]);
        let mut moved = system();
        moved.route = Route::new(Element::Advanced).with_node("windows");
        moved.scroll = 480.;
        assert!(!history.note(moved.clone()));
        assert_eq!(history.here().scroll, 480.);
        // The stop keeps what the page was scrolled to, for the way back.
        history.note(home());
        let back = history.go_back(Form::Extended).expect("System");
        assert_eq!(
            back.scroll, 480.,
            "the page is given back where it was left"
        );
    }

    // -- upOf and planEsc -----------------------------------------------------------------------

    #[test]
    fn a_module_goes_up_to_its_object_and_the_root_has_no_step() {
        // A placed module is the module in its Dock: the way back is the page of that Dock.
        assert_eq!(up_of(Form::Compact, &module()), Some(dock().designated()));
        assert_eq!(up_of(Form::Compact, &dock()), Some(Selection::root()));
        assert_eq!(up_of(Form::Compact, &Selection::root()), None);
        assert_eq!(up_of(Form::Extended, &Selection::root()), None);
    }

    #[test]
    fn the_composition_is_a_root_in_the_full_window_only() {
        let composition = Selection::new(Object::Composition);
        assert_eq!(up_of(Form::Extended, &composition), None);
        assert_eq!(up_of(Form::Compact, &composition), Some(Selection::root()));
    }

    #[test]
    fn escape_at_the_root_of_the_full_window_does_nothing() {
        let situation = sit(Form::Extended);
        assert_eq!(
            plan_escape(&situation, true, &Selection::root(), false, false),
            Escape::Idle(Idle::Stays)
        );
        assert_eq!(
            plan_escape(
                &situation,
                true,
                &Selection::new(Object::Composition),
                false,
                false
            ),
            Escape::Idle(Idle::Stays)
        );
    }

    #[test]
    fn escape_at_the_root_of_the_column_leaves() {
        assert_eq!(
            plan_escape(&sit(Form::Compact), true, &Selection::root(), false, false),
            Escape::Leave
        );
    }

    #[test]
    fn escape_goes_up_one_step_then_leaves() {
        let situation = sit(Form::Compact);
        assert_eq!(
            plan_escape(&situation, true, &module(), false, false),
            Escape::Up(dock().designated())
        );
        assert_eq!(
            plan_escape(&situation, true, &dock(), false, false),
            Escape::Up(Selection::root())
        );
    }

    #[test]
    fn escape_takes_the_layers_before_the_step() {
        let mut situation = sit(Form::Compact);
        situation.layers.panel = true;
        situation.layers.panel_sheet = true;
        assert_eq!(
            plan_escape(&situation, true, &dock(), false, false),
            Escape::Layer(Layer::PanelSheet)
        );
        situation.layers.panel_sheet = false;
        assert_eq!(
            plan_escape(&situation, true, &dock(), false, false),
            Escape::Layer(Layer::Panel)
        );
    }

    #[test]
    fn escape_on_a_page_of_settings_folds_what_is_open_and_never_navigates() {
        let situation = sit(Form::Extended);
        assert_eq!(
            plan_escape(&situation, false, &Selection::root(), true, false),
            Escape::CloseSheet
        );
        assert_eq!(
            plan_escape(&situation, false, &Selection::root(), false, true),
            Escape::FoldPart
        );
        assert_eq!(
            plan_escape(&situation, false, &Selection::root(), false, false),
            Escape::Idle(Idle::Stays)
        );
    }

    #[test]
    fn escape_behind_a_sheet_waits_for_the_sheet() {
        let mut situation = sit(Form::Compact);
        situation.modal = true;
        assert_eq!(
            plan_escape(&situation, true, &dock(), false, false),
            Escape::Idle(Idle::BehindSheet)
        );
    }

    // -- the whole walk ---------------------------------------------------------------------------

    #[test]
    fn home_carve_object_previous_twice_returns_to_home() {
        let mut history = lived(&[home(), carve(Selection::root()), carve(dock())]);
        assert_eq!(
            history.go_back(Form::Extended),
            Some(carve(Selection::root()))
        );
        assert_eq!(history.go_back(Form::Extended), Some(home()));
        assert_eq!(history.go_back(Form::Extended), None);
        assert_eq!(history.forward_len(), 2);
    }

    #[test]
    fn the_limit_forgets_the_oldest_places() {
        let mut history = lived(&[home()]);
        for index in 0..(LIMIT + 10) {
            let selection = Selection::new(Object::instance(ObjectKind::Dock, format!("d{index}")));
            history.note(carve(selection));
        }
        assert_eq!(history.back_len(), LIMIT);
    }
}
