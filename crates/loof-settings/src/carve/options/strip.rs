//! The band of the modules, what does not paint: where it shows, how tall it is, and how a
//! change of its chips moves.
//!
//! The band is in the `Modules` section of the page of an instance, never on the page of a
//! module, whose `▾` lists its neighbours, nor on the page of a part. One line per zone, never a
//! wrap, and no line for a zone that is empty: its height only depends on how many lines are
//! there, never on how many modules. It folds to its head, as the Effects foot does.
//!
//! A change of the chips (a module put in standby, removed, brought back, its `Undo`) is read by
//! comparing the band with the one of the frame before: a chip that left closes where it was, a chip
//! that came opens where it is, and a line that appears or goes (`STANDBY`, a zone emptied or filled)
//! opens or closes. Under reduced motion only the
//! final state is drawn.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{FocusHandle, Pixels, Point, ScrollHandle};
use loof_gpui_kit::pose::Bezier;
use loof_settings_model::carve::{Object, Selection};
use loof_settings_model::objects::Zone;

use super::module::host_of;

/// The band's padding above its head.
pub(crate) const PAD_TOP: f32 = 8.;
/// The band's padding under its last line.
pub(crate) const PAD_BOTTOM: f32 = 10.;
/// `Modules` and its `Add`.
pub(crate) const HEAD_HEIGHT: f32 = 28.;
/// One line of chips.
pub(crate) const ROW_HEIGHT: f32 = 30.;
/// Between the head and a line, and between two lines.
pub(crate) const ROW_GAP: f32 = 4.;
/// Between two chips of a line.
pub(crate) const CHIP_GAP: f32 = 6.;
/// The side padding of a chip.
pub(crate) const CHIP_PAD: f32 = 9.;
/// The width of the fade that says a line goes on.
pub(crate) const FADE: f32 = 32.;

/// A chip that leaves closes in this time; a line opens or closes in it too.
pub(crate) const LEAVE: Duration = Duration::from_millis(140);
/// A chip that comes opens in this time, half of [`LEAVE`] after the start.
pub(crate) const ENTER: Duration = Duration::from_millis(140);
const ENTER_DELAY: Duration = Duration::from_millis(70);
/// The emphasized curve, `cubic-bezier(.2, 0, 0, 1)`.
pub(crate) const EASE: Bezier = Bezier([0.2, 0., 0., 1.]);

/// How tall the band is with `lines` lines of chips: 148 px with three lines, 182 px with four,
/// whatever the number of modules.
pub(crate) fn band_height(lines: f32) -> f32 {
    PAD_TOP + PAD_BOTTOM + HEAD_HEIGHT + lines * (ROW_HEIGHT + ROW_GAP)
}

/// Whether the band shows for `selection`: the page of an instance, in its `Modules`,
/// whatever the scope (its modules are its own). Not on the page of one of its parts, nor on a
/// module's.
pub(crate) fn shows_on(selection: &Selection) -> bool {
    host_of(selection.object()).is_some() && selection.part().is_none()
}

/// A line of the band.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Line {
    Zone(Zone),
    Standby,
}

impl Line {
    /// Every line, in the order of the band: the zones from start to end, then `STANDBY`.
    pub(crate) const ALL: [Line; 4] = [
        Line::Zone(Zone::Start),
        Line::Zone(Zone::Center),
        Line::Zone(Zone::End),
        Line::Standby,
    ];
}

/// A chip as the band lays it out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Chip {
    /// Its place in the configuration, `end-1`: a chip put in standby keeps it, so its focus follows.
    pub key: String,
    /// What it is, to tell a chip that moved from one that changed: `end/battery`.
    pub ident: String,
    pub label: String,
    /// The module, for its page and its menu.
    pub module: Object,
    /// In standby: drawn dimmed.
    pub standby: bool,
}

/// The lines of the band, in their order.
pub(crate) type Layout = Vec<(Line, Vec<Chip>)>;

/// What a line draws during a change: the chips of now, and the ones that left at their old place.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Step {
    /// The chip of now at this index, which was there before.
    Stay(usize),
    /// The chip of now at this index, which was not.
    Enter(usize),
    /// A chip that was there and is not any more, drawn closing.
    Leave(Chip),
}

/// The steps of a line from `old` to `new`: the chips of both that keep their order stay (the
/// longest common run of what they are), the others leave or enter.
pub(crate) fn align(old: &[Chip], new: &[Chip]) -> Vec<Step> {
    let (n, m) = (old.len(), new.len());
    // The longest common subsequence, by what the chips are.
    let mut table = vec![vec![0_usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if old[i].ident == new[j].ident {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut steps = Vec::with_capacity(n.max(m));
    while i < n || j < m {
        if i < n && j < m && old[i].ident == new[j].ident {
            steps.push(Step::Stay(j));
            i += 1;
            j += 1;
        } else if j < m && (i == n || table[i][j + 1] >= table[i + 1][j]) {
            steps.push(Step::Enter(j));
            j += 1;
        } else {
            steps.push(Step::Leave(old[i].clone()));
            i += 1;
        }
    }
    steps
}

/// A change of the band, playing.
#[derive(Clone, Debug)]
pub(crate) struct Motion {
    pub started: Instant,
    /// The steps of each line that changed; a line not here draws its chips as they are.
    pub lines: HashMap<Line, Vec<Step>>,
    /// The lines that open (they were not there) or close (they are not there any more).
    pub opening: HashMap<Line, bool>,
}

impl Motion {
    /// The motion from `old` to `new`, or none when no chip moved.
    pub(crate) fn between(old: &Layout, new: &Layout, now: Instant) -> Option<Self> {
        let chips_of = |layout: &Layout, line: Line| -> Vec<Chip> {
            layout
                .iter()
                .find(|(at, _)| *at == line)
                .map(|(_, chips)| chips.clone())
                .unwrap_or_default()
        };
        let has = |layout: &Layout, line: Line| layout.iter().any(|(at, _)| *at == line);
        let mut lines = HashMap::new();
        let mut opening = HashMap::new();
        for line in Line::ALL {
            let (before, after) = (chips_of(old, line), chips_of(new, line));
            let steps = align(&before, &after);
            if steps.iter().any(|step| !matches!(step, Step::Stay(_))) {
                lines.insert(line, steps);
            }
            match (has(old, line), has(new, line)) {
                (false, true) => {
                    opening.insert(line, true);
                }
                (true, false) => {
                    opening.insert(line, false);
                }
                _ => {}
            }
        }
        (!lines.is_empty() || !opening.is_empty()).then_some(Self {
            started: now,
            lines,
            opening,
        })
    }

    /// How far a chip that leaves has closed, in [0, 1].
    pub(crate) fn leaving(&self, now: Instant) -> f32 {
        ease(fraction(now.saturating_duration_since(self.started), LEAVE))
    }

    /// How far a chip that comes has opened, in [0, 1].
    pub(crate) fn entering(&self, now: Instant) -> f32 {
        let since = now.saturating_duration_since(self.started);
        ease(fraction(since.saturating_sub(ENTER_DELAY), ENTER))
    }

    /// How much of `line` is drawn, in [0, 1] (1 when it neither opens nor closes).
    pub(crate) fn line_open(&self, line: Line, now: Instant) -> f32 {
        let p = ease(fraction(now.saturating_duration_since(self.started), LEAVE));
        match self.opening.get(&line) {
            Some(true) => p,
            Some(false) => 1. - p,
            None => 1.,
        }
    }

    /// Whether `line` is closing: no longer in the band, still drawn while it closes.
    pub(crate) fn closes(&self, line: Line) -> bool {
        self.opening.get(&line) == Some(&false)
    }

    /// Whether everything has arrived.
    pub(crate) fn done(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.started) >= ENTER_DELAY + ENTER
    }
}

/// The emphasized curve at `x`, exact at both ends (the curve's own solve is approximate there).
fn ease(x: f32) -> f32 {
    match x {
        x if x <= 0. => 0.,
        x if x >= 1. => 1.,
        x => EASE.at(x),
    }
}

fn fraction(elapsed: Duration, of: Duration) -> f32 {
    (elapsed.as_secs_f32() / of.as_secs_f32()).clamp(0., 1.)
}

/// The menu of a chip, open on the page of the object: the `⋯` of the module, where it is.
#[derive(Clone, Debug)]
pub(crate) struct ChipMenu {
    /// The module whose menu it is.
    pub module: Object,
    /// The chip it opened on, to give the focus back to.
    pub chip: String,
    /// Where the pointer opened it, in the window; `None` from the keyboard: anchored on the chip.
    pub at: Option<Point<Pixels>>,
    /// The entries, for the arrows and the first focus.
    pub entries: Vec<FocusHandle>,
    /// How many of them the menu draws.
    pub count: usize,
}

/// What the band keeps from one frame to the next.
#[derive(Clone, Debug, Default)]
pub(crate) struct Band {
    /// The focus of each chip, by its key: the same chip keeps it when it moves to `STANDBY`.
    pub focus: HashMap<String, FocusHandle>,
    /// The horizontal scroll of each line.
    pub scroll: HashMap<Line, ScrollHandle>,
    /// The instance and the band drawn on the frame before; none when the band was not drawn.
    pub last: Option<(Object, Layout)>,
    /// The change playing.
    pub motion: Option<Motion>,
    /// The chip that had the focus on the frame before: a chip that takes it is scrolled into view.
    pub focused: Option<String>,
    /// The menu of a chip.
    pub menu: Option<ChipMenu>,
    /// Folded to its head: open by default, kept from one object to the next.
    pub folded: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use loof_settings_model::carve::Face;
    use loof_settings_model::nav::ObjectKind;

    fn chip(zone: &str, index: usize, module_type: &str) -> Chip {
        let at = Zone::ALL
            .into_iter()
            .find(|candidate| candidate.key() == zone)
            .expect("a zone");
        Chip {
            key: format!("{zone}-{index}"),
            ident: format!("{zone}/{module_type}"),
            label: module_type.to_owned(),
            module: Object::module(ObjectKind::Dock, "main", at, index, module_type),
            standby: false,
        }
    }

    #[test]
    fn the_band_is_148_px_tall_and_182_with_the_standby_line() {
        assert_eq!(band_height(3.), 148.);
        assert_eq!(band_height(4.), 182.);
    }

    #[test]
    fn the_band_is_in_the_page_of_an_instance_whatever_the_scope_not_on_a_part_nor_a_module() {
        let dock = Object::instance(ObjectKind::Dock, "main");
        let page = Selection::new(dock.clone());
        assert!(shows_on(&page));
        // Its modules are its own: `All docks` still shows them.
        assert!(shows_on(&page.clone().designated()));
        assert!(shows_on(&page.clone().with_face(Face::Options)));
        let mut part = Selection::new(dock);
        assert!(part.descend_part("dock.items"));
        assert!(!shows_on(&part), "a part is a page of the appearance");
        let module = Object::module(ObjectKind::Dock, "main", Zone::End, 0, "battery");
        assert!(!shows_on(&Selection::new(module)));
        assert!(!shows_on(&Selection::new(Object::Launcher)));
    }

    #[test]
    fn a_chip_put_in_standby_leaves_its_zone_and_enters_the_standby_line() {
        let old: Layout = vec![(
            Line::Zone(Zone::End),
            vec![
                chip("end", 0, "cpu"),
                chip("end", 1, "battery"),
                chip("end", 2, "clock"),
            ],
        )];
        let new: Layout = vec![
            (
                Line::Zone(Zone::End),
                vec![chip("end", 0, "cpu"), chip("end", 2, "clock")],
            ),
            (Line::Standby, vec![chip("end", 1, "battery")]),
        ];
        let now = Instant::now();
        let motion = Motion::between(&old, &new, now).expect("a motion");
        assert_eq!(motion.opening, HashMap::from([(Line::Standby, true)]));
        assert_eq!(
            motion.lines[&Line::Zone(Zone::End)],
            vec![
                Step::Stay(0),
                Step::Leave(chip("end", 1, "battery")),
                Step::Stay(1)
            ]
        );
        assert_eq!(motion.lines[&Line::Standby], vec![Step::Enter(0)]);
        // `Undo` plays the inverse.
        let back = Motion::between(&new, &old, now).expect("a motion");
        assert!(back.closes(Line::Standby));
        assert_eq!(
            back.lines[&Line::Zone(Zone::End)],
            vec![Step::Stay(0), Step::Enter(1), Step::Stay(2)]
        );
        assert_eq!(
            back.lines[&Line::Standby],
            vec![Step::Leave(chip("end", 1, "battery"))]
        );
    }

    #[test]
    fn a_removed_chip_leaves_and_its_neighbours_stay_though_their_rank_changed() {
        let old: Layout = vec![(
            Line::Zone(Zone::End),
            vec![
                chip("end", 0, "cpu"),
                chip("end", 1, "battery"),
                chip("end", 2, "clock"),
            ],
        )];
        let new: Layout = vec![(
            Line::Zone(Zone::End),
            vec![chip("end", 0, "cpu"), chip("end", 1, "clock")],
        )];
        let motion = Motion::between(&old, &new, Instant::now()).expect("a motion");
        assert!(motion.opening.is_empty());
        assert_eq!(
            motion.lines[&Line::Zone(Zone::End)],
            vec![
                Step::Stay(0),
                Step::Leave(chip("end", 1, "battery")),
                Step::Stay(1)
            ]
        );
    }

    #[test]
    fn a_zone_emptied_closes_its_line_and_one_filled_opens_it() {
        // The only module of the centre goes to standby: the centre's line closes.
        let old: Layout = vec![(Line::Zone(Zone::Center), vec![chip("center", 0, "clock")])];
        let new: Layout = vec![(Line::Standby, vec![chip("center", 0, "clock")])];
        let motion = Motion::between(&old, &new, Instant::now()).expect("a motion");
        assert!(motion.closes(Line::Zone(Zone::Center)));
        assert_eq!(motion.opening.get(&Line::Standby), Some(&true));
        assert_eq!(
            motion.lines[&Line::Zone(Zone::Center)],
            vec![Step::Leave(chip("center", 0, "clock"))]
        );
    }

    #[test]
    fn nothing_moves_when_nothing_changed() {
        let layout: Layout = vec![(Line::Zone(Zone::Start), vec![chip("start", 0, "launcher")])];
        assert!(Motion::between(&layout, &layout, Instant::now()).is_none());
    }

    #[test]
    fn a_chip_closes_in_140_ms_and_one_that_comes_opens_after_it_started() {
        let start = Instant::now();
        let motion = Motion {
            started: start,
            lines: HashMap::new(),
            opening: HashMap::from([(Line::Standby, true), (Line::Zone(Zone::Center), false)]),
        };
        assert_eq!(motion.leaving(start), 0.);
        assert_eq!(motion.leaving(start + LEAVE), 1.);
        assert_eq!(motion.entering(start + ENTER_DELAY), 0.);
        assert_eq!(motion.entering(start + ENTER_DELAY + ENTER), 1.);
        assert_eq!(motion.line_open(Line::Standby, start), 0.);
        assert_eq!(motion.line_open(Line::Standby, start + LEAVE), 1.);
        assert_eq!(motion.line_open(Line::Zone(Zone::Center), start), 1.);
        assert_eq!(
            motion.line_open(Line::Zone(Zone::Center), start + LEAVE),
            0.
        );
        assert_eq!(motion.line_open(Line::Zone(Zone::End), start), 1.);
        assert!(!motion.done(start + LEAVE));
        assert!(motion.done(start + ENTER_DELAY + ENTER));
    }
}
