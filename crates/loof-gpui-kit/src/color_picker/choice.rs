//! The logic, without a window, of the Theme-list picker: what it returns to the caller,
//! the state of its selection while it is open, and the filter of the named list.
//!
//! The picker has only two kinds of choice: a **Theme color** (returned as its
//! reference, never as a copy of its value) or a **free color** (a literal in the
//! value's notation). Nothing is final before OK: the picker notifies the caller at each
//! change (live preview), then gives it the choice at OK, or asks it to restore
//! the old value at Cancel, Escape, a click outside or a focus exit.
//!
//! **The alpha belongs to the color**. A Theme color carries its alpha ([`TokenAlpha`]):
//! a percentage of its own, or a link to a numeric setting of the Theme ([`AlphaLink`], for example
//! the material's border opacity). Touching the alpha slider **keeps the token** and only changes
//! the alpha, breaking the link; choosing another token keeps the current alpha, link included;
//! touching the plane, the hue or the code, or choosing "Custom", writes a free color with its
//! alpha.

use gpui::{Rgba, SharedString};

use super::{PaletteColor, same};
use crate::color::{ColorFormat, alpha_percent, serialize_color};

/// The alpha of a Theme color, as the picker returns it.
#[derive(Clone, Debug, PartialEq)]
pub enum TokenAlpha {
    /// An alpha of its own, from 0 to 1; 1 is the bare reference.
    Fixed(f32),
    /// The alpha follows a numeric setting of the Theme: its identifier.
    Linked(SharedString),
}

/// A numeric Theme setting (from 0 to 1) that a color's alpha can follow.
#[derive(Clone, Debug, PartialEq)]
pub struct AlphaLink {
    /// The setting's identifier (`material.border.opacity`).
    pub id: SharedString,
    /// Its readable name ("Material border opacity").
    pub label: SharedString,
    /// Its current value, from 0 to 1: the alpha slider's position as long as the link holds.
    pub value: f32,
}

/// What the picker returns to the caller.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorChoice {
    /// A Theme color: its reference (the value follows the Theme), its alpha and the color it
    /// gives (the token's tint at that alpha).
    Reference {
        reference: SharedString,
        color: Rgba,
        alpha: TokenAlpha,
    },
    /// A free color: the text to write, in the value's original notation.
    Literal { text: String, color: Rgba },
}

impl ColorChoice {
    pub fn color(&self) -> Rgba {
        match self {
            Self::Reference { color, .. } | Self::Literal { color, .. } => *color,
        }
    }

    /// The chosen reference; `None` for a free color.
    pub fn reference(&self) -> Option<&SharedString> {
        match self {
            Self::Reference { reference, .. } => Some(reference),
            Self::Literal { .. } => None,
        }
    }

    /// The alpha of the chosen Theme color; `None` for a free color (its own is in its text).
    pub fn alpha(&self) -> Option<&TokenAlpha> {
        match self {
            Self::Reference { alpha, .. } => Some(alpha),
            Self::Literal { .. } => None,
        }
    }
}

/// "82%": an alpha stated to the nearest percent.
pub fn percent_text(alpha: f32) -> String {
    format!("{} %", alpha_percent(alpha))
}

/// What the trigger and the footer say about the alpha of a Theme color: "82%", or
/// "18% (Material border opacity)" when it is linked. `None` for an opaque, unlinked color.
pub fn alpha_summary(alpha: f32, link: Option<&AlphaLink>) -> Option<String> {
    match link {
        Some(link) => Some(format!("{} ({})", percent_text(alpha), link.label)),
        None if alpha_percent(alpha) < 100 => Some(percent_text(alpha)),
        None => None,
    }
}

/// What the selection designates: a Theme color (its reference) or the free color.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Theme(SharedString),
    Custom,
}

/// The selection of an open picker: what there was at opening and what there is now.
/// Choosing a Theme color selects it; touching the plane, the hue or the code, or the "Custom"
/// row, switches to the free color; touching the alpha keeps the selection and breaks the alpha's
/// link.
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    before: Pick,
    before_color: Rgba,
    before_link: Option<AlphaLink>,
    now: Pick,
    /// The setting that the alpha follows; only with a Theme color.
    link: Option<AlphaLink>,
}

impl Session {
    /// At opening: the reference that the value carries (`None`: a free color) and its color, alpha
    /// included.
    pub fn open(reference: Option<SharedString>, color: Rgba) -> Self {
        Self::open_with(reference, color, None)
    }

    /// Like [`Session::open`], with the setting that the Theme color's alpha follows (`link`). A
    /// free color has no linked alpha.
    pub fn open_with(
        reference: Option<SharedString>,
        color: Rgba,
        link: Option<AlphaLink>,
    ) -> Self {
        let link = link.filter(|_| reference.is_some());
        let before = reference.map_or(Pick::Custom, Pick::Theme);
        Self {
            now: before.clone(),
            before,
            before_color: color,
            before_link: link.clone(),
            link,
        }
    }

    pub fn before_color(&self) -> Rgba {
        self.before_color
    }

    pub fn now(&self) -> &Pick {
        &self.now
    }

    /// The setting that the alpha follows right now.
    pub fn link(&self) -> Option<&AlphaLink> {
        self.link.as_ref()
    }

    /// A Theme color is chosen (its value is loaded into the editor by the caller, at the current
    /// alpha). The alpha, linked or not, is kept.
    pub fn pick_theme(&mut self, reference: SharedString) {
        self.now = Pick::Theme(reference);
    }

    /// The plane, the hue or the code is touched, or the "Custom" row chosen: the selection becomes
    /// free, with the current alpha spelled out.
    pub fn pick_custom(&mut self) {
        self.now = Pick::Custom;
        self.link = None;
    }

    /// The alpha slider is touched: the selection stays what it is (the token is kept), the alpha
    /// becomes its own and the link is broken.
    pub fn touch_alpha(&mut self) {
        self.link = None;
    }

    /// Puts the alpha back on `link`. Only a Theme color can follow a setting; false otherwise.
    pub fn relink(&mut self, link: AlphaLink) -> bool {
        if !matches!(self.now, Pick::Theme(_)) {
            return false;
        }
        self.link = Some(link);
        true
    }

    /// What the picker returns with the color `color` (alpha included) and, for a free color, the
    /// text `text`.
    pub fn choice(&self, color: Rgba, text: &str) -> ColorChoice {
        match &self.now {
            Pick::Theme(reference) => ColorChoice::Reference {
                reference: reference.clone(),
                color,
                alpha: match &self.link {
                    Some(link) => TokenAlpha::Linked(link.id.clone()),
                    None => TokenAlpha::Fixed(color.a),
                },
            },
            Pick::Custom => ColorChoice::Literal {
                text: text.to_owned(),
                color,
            },
        }
    }

    /// OK would write nothing: the same Theme color at the same alpha (the same link, or the same
    /// percentage), or the same free color as at opening. A free color that equals a token stays
    /// free: going from one to the other is a change.
    pub fn unchanged(&self, color: Rgba) -> bool {
        match (&self.before, &self.now) {
            (Pick::Theme(before), Pick::Theme(now)) => {
                before == now
                    && self.before_link == self.link
                    && (self.link.is_some() || (self.before_color.a - color.a).abs() < 0.003)
            }
            (Pick::Custom, Pick::Custom) => same(self.before_color, color),
            _ => false,
        }
    }
}

/// A group of the list: its title (empty for a palette without sections) and the indexes of its
/// colors in the palette.
#[derive(Clone, Debug, PartialEq)]
pub struct ListGroup {
    pub title: SharedString,
    pub entries: Vec<usize>,
}

/// An entry's color in hexadecimal, with its alpha below 100%.
pub fn hex_of(color: Rgba) -> String {
    serialize_color(color, ColorFormat::Hex)
}

/// The entry matches `query`: each word of the search is found (case-insensitively)
/// in its section, its label, its full name, its hexadecimal value or its reference. An empty
/// search keeps everything.
pub fn entry_matches(entry: &PaletteColor, query: &str) -> bool {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return true;
    }
    let haystack = format!(
        "{} {} {} {} {}",
        entry.section.as_ref().map_or("", |section| &**section),
        entry.label,
        entry.full_name(),
        hex_of(entry.color),
        entry
            .reference
            .as_ref()
            .map_or("", |reference| &**reference),
    )
    .to_lowercase();
    words.iter().all(|word| haystack.contains(word.as_str()))
}

/// The groups of the list for `query`, in order of first appearance of the palette's sections,
/// without the empty groups. The entries without a section of a mixed palette form the last group,
/// "Other"; a palette without any section is a single untitled group.
pub fn list_groups(palette: &[PaletteColor], query: &str) -> Vec<ListGroup> {
    let sections = super::palette_sections(palette);
    // The `Auto` entry leads the list, in a group without a title.
    let automatic: Vec<usize> = (0..palette.len())
        .filter(|&index| palette[index].automatic.is_some())
        .collect();
    let groups: Vec<ListGroup> = if sections.is_empty() {
        vec![ListGroup {
            title: SharedString::default(),
            entries: (0..palette.len())
                .filter(|index| !automatic.contains(index))
                .collect(),
        }]
    } else {
        sections
            .into_iter()
            .map(|section| ListGroup {
                title: section.title,
                entries: section.entries,
            })
            .collect()
    };
    let lead = (!automatic.is_empty()).then(|| ListGroup {
        title: SharedString::default(),
        entries: automatic,
    });
    lead.into_iter()
        .chain(groups)
        .map(|group| ListGroup {
            entries: group
                .entries
                .into_iter()
                .filter(|&index| entry_matches(&palette[index], query))
                .collect(),
            ..group
        })
        .filter(|group| !group.entries.is_empty())
        .collect()
}

/// The first row of the list filtered by `query` (in display order: groups then rows): what
/// Enter picks in the search. `None` when nothing matches.
pub fn first_match(palette: &[PaletteColor], query: &str) -> Option<usize> {
    list_groups(palette, query)
        .into_iter()
        .find_map(|group| group.entries.first().copied())
}

/// What Escape does in the search field: empty a non-empty search, otherwise cancel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchEscape {
    ClearSearch,
    Cancel,
}

pub fn search_escape(query: &str) -> SearchEscape {
    if query.is_empty() {
        SearchEscape::Cancel
    } else {
        SearchEscape::ClearSearch
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::rgb;

    fn token(section: &str, label: &str, hex: u32, reference: &str) -> PaletteColor {
        PaletteColor::new(label.to_owned(), rgb(hex))
            .section(section.to_owned())
            .referencing(reference.to_owned())
    }

    fn palette() -> Vec<PaletteColor> {
        vec![
            token("Primary", "Hover", 0xbe61ce, "palette.primary.400"),
            token("Primary", "Primary", 0xb853ca, "palette.primary.500"),
            token("Plane", "Background", 0x08090a, "palette.plane.bg"),
            token("Feedback", "Warning", 0xe8b34b, "palette.feedback.warn"),
        ]
    }

    #[test]
    fn a_session_opens_on_what_the_value_is() {
        let linked = Session::open(Some("palette.primary.500".into()), rgb(0xb853ca));
        assert_eq!(linked.now(), &Pick::Theme("palette.primary.500".into()));
        let free = Session::open(None, rgb(0x123456));
        assert_eq!(free.now(), &Pick::Custom);
        assert!(free.unchanged(rgb(0x123456)));
    }

    #[test]
    fn picking_a_theme_colour_then_touching_the_editor_ends_on_custom() {
        let mut session = Session::open(None, rgb(0x123456));
        session.pick_theme("palette.primary.400".into());
        assert_eq!(session.now(), &Pick::Theme("palette.primary.400".into()));
        assert_eq!(
            session.choice(rgb(0xbe61ce), "#be61ce"),
            ColorChoice::Reference {
                reference: "palette.primary.400".into(),
                color: rgb(0xbe61ce),
                alpha: TokenAlpha::Fixed(1.),
            }
        );
        // A gesture in the editor: the selection becomes free, with the editor's text.
        session.pick_custom();
        let choice = session.choice(rgb(0xbe61cf), "#be61cf");
        assert_eq!(
            choice,
            ColorChoice::Literal {
                text: "#be61cf".into(),
                color: rgb(0xbe61cf),
            }
        );
        assert_eq!(choice.reference(), None);
    }

    #[test]
    fn ok_writes_nothing_when_the_choice_is_the_one_the_picker_opened_on() {
        // A Theme color, chosen again after another one: nothing to write.
        let mut linked = Session::open(Some("palette.primary.500".into()), rgb(0xb853ca));
        linked.pick_theme("palette.primary.400".into());
        assert!(!linked.unchanged(rgb(0xbe61ce)));
        linked.pick_theme("palette.primary.500".into());
        assert!(linked.unchanged(rgb(0xb853ca)));
        // A free color touched up then brought back to its original value: nothing either.
        let mut free = Session::open(None, rgb(0x123456));
        free.pick_custom();
        assert!(free.unchanged(rgb(0x123456)));
        assert!(!free.unchanged(rgb(0x123457)));
    }

    #[test]
    fn a_free_colour_equal_to_a_token_is_still_a_change() {
        // Opened on a Theme color, switching to "Custom" without touching the value detaches it.
        let mut session = Session::open(Some("palette.primary.500".into()), rgb(0xb853ca));
        session.pick_custom();
        assert!(!session.unchanged(rgb(0xb853ca)));
        // And the reverse: a free color equal to a token becomes a reference by choosing it.
        let mut free = Session::open(None, rgb(0xb853ca));
        free.pick_theme("palette.primary.500".into());
        assert!(!free.unchanged(rgb(0xb853ca)));
    }

    fn translucent(hex: u32, alpha: f32) -> Rgba {
        Rgba {
            a: alpha,
            ..rgb(hex)
        }
    }

    fn border_opacity(value: f32) -> AlphaLink {
        AlphaLink {
            id: "material.border.opacity".into(),
            label: "Material border opacity".into(),
            value,
        }
    }

    #[test]
    fn a_session_opens_on_the_token_and_the_alpha_the_value_carries() {
        let session = Session::open_with(
            Some("palette.primary.500".into()),
            translucent(0xb853ca, 0.82),
            None,
        );
        assert_eq!(session.now(), &Pick::Theme("palette.primary.500".into()));
        assert_eq!(session.link(), None);
        assert_eq!(
            session.choice(translucent(0xb853ca, 0.82), "#b853ca"),
            ColorChoice::Reference {
                reference: "palette.primary.500".into(),
                color: translucent(0xb853ca, 0.82),
                alpha: TokenAlpha::Fixed(0.82),
            }
        );
        // Nothing touched: OK writes nothing.
        assert!(session.unchanged(translucent(0xb853ca, 0.82)));
    }

    #[test]
    fn touching_the_alpha_of_a_token_keeps_the_token() {
        let mut session = Session::open_with(
            Some("palette.primary.500".into()),
            translucent(0xb853ca, 1.),
            None,
        );
        session.touch_alpha();
        assert_eq!(session.now(), &Pick::Theme("palette.primary.500".into()));
        let choice = session.choice(translucent(0xb853ca, 0.4), "#b853ca66");
        assert_eq!(
            choice.reference(),
            Some(&SharedString::from("palette.primary.500"))
        );
        assert_eq!(choice.alpha(), Some(&TokenAlpha::Fixed(0.4)));
        assert!(!session.unchanged(translucent(0xb853ca, 0.4)));
        // Back to 100 %: the same token, the same alpha, so OK has nothing to write.
        assert!(session.unchanged(translucent(0xb853ca, 1.)));
        assert_eq!(
            session.choice(translucent(0xb853ca, 1.), "#b853ca").alpha(),
            Some(&TokenAlpha::Fixed(1.))
        );
    }

    #[test]
    fn touching_the_alpha_of_a_free_colour_stays_free() {
        let mut session = Session::open(None, translucent(0x123456, 1.));
        session.touch_alpha();
        assert_eq!(session.now(), &Pick::Custom);
        let choice = session.choice(translucent(0x123456, 0.5), "#12345680");
        assert_eq!(choice.reference(), None);
        assert_eq!(choice.alpha(), None);
    }

    #[test]
    fn a_linked_alpha_is_kept_until_the_slider_moves_and_then_broken() {
        let mut session = Session::open_with(
            Some("palette.primary.500".into()),
            translucent(0xb853ca, 0.18),
            Some(border_opacity(0.18)),
        );
        let linked = session.choice(translucent(0xb853ca, 0.18), "#b853ca2e");
        assert_eq!(
            linked.alpha(),
            Some(&TokenAlpha::Linked("material.border.opacity".into()))
        );
        assert!(session.unchanged(translucent(0xb853ca, 0.18)));
        // Another token keeps the alpha, link included.
        session.pick_theme("palette.primary.400".into());
        assert_eq!(
            session
                .choice(translucent(0xbe61ce, 0.18), "#be61ce2e")
                .alpha(),
            Some(&TokenAlpha::Linked("material.border.opacity".into()))
        );
        // The slider breaks the link: the alpha becomes the colour's own.
        session.touch_alpha();
        assert_eq!(session.link(), None);
        assert_eq!(
            session
                .choice(translucent(0xbe61ce, 0.25), "#be61ce40")
                .alpha(),
            Some(&TokenAlpha::Fixed(0.25))
        );
        // And OK would write something, even back at the linked value: the link is gone.
        session.pick_theme("palette.primary.500".into());
        assert!(!session.unchanged(translucent(0xb853ca, 0.18)));
    }

    #[test]
    fn a_free_colour_never_follows_a_setting() {
        // A link given with no token is dropped.
        let free = Session::open_with(
            None,
            translucent(0x123456, 0.18),
            Some(border_opacity(0.18)),
        );
        assert_eq!(free.link(), None);
        // The plane, the hue and the code (a free colour) break the link too.
        let mut linked = Session::open_with(
            Some("palette.primary.500".into()),
            translucent(0xb853ca, 0.18),
            Some(border_opacity(0.18)),
        );
        linked.pick_custom();
        assert_eq!(linked.link(), None);
        assert_eq!(linked.now(), &Pick::Custom);
        // A free colour cannot be linked; a token can.
        assert!(!linked.relink(border_opacity(0.18)));
        linked.pick_theme("palette.primary.500".into());
        assert!(linked.relink(border_opacity(0.18)));
        assert_eq!(linked.link(), Some(&border_opacity(0.18)));
    }

    #[test]
    fn relinking_is_a_change_even_at_the_same_percentage() {
        let mut session = Session::open_with(
            Some("palette.primary.500".into()),
            translucent(0xb853ca, 0.18),
            None,
        );
        assert!(session.unchanged(translucent(0xb853ca, 0.18)));
        assert!(session.relink(border_opacity(0.18)));
        assert!(!session.unchanged(translucent(0xb853ca, 0.18)));
    }

    #[test]
    fn the_alpha_is_told_as_a_percentage_with_its_origin_when_linked() {
        assert_eq!(percent_text(0.82), "82 %");
        assert_eq!(alpha_summary(1., None), None);
        assert_eq!(alpha_summary(0.82, None).as_deref(), Some("82 %"));
        assert_eq!(
            alpha_summary(0.18, Some(&border_opacity(0.18))).as_deref(),
            Some("18 % (Material border opacity)")
        );
        // A link at 100 % still says where the alpha comes from.
        assert_eq!(
            alpha_summary(1., Some(&border_opacity(1.))).as_deref(),
            Some("100 % (Material border opacity)")
        );
    }

    #[test]
    fn the_search_matches_name_group_value_and_reference_in_any_case() {
        let palette = palette();
        let found = |query: &str| -> Vec<usize> {
            list_groups(&palette, query)
                .into_iter()
                .flat_map(|group| group.entries)
                .collect()
        };
        assert_eq!(found(""), [0, 1, 2, 3]);
        assert_eq!(found("hover"), [0]);
        assert_eq!(found("PLANE"), [2]);
        assert_eq!(found("#e8b3"), [3]);
        assert_eq!(found("feedback.warn"), [3]);
        // Each word counts: group and label together.
        assert_eq!(found("primary hover"), [0]);
        assert_eq!(found("primary zzz"), Vec::<usize>::new());
    }

    fn auto() -> PaletteColor {
        PaletteColor::automatic(
            "Auto",
            rgb(0xc9cdd8),
            rgb(0xb853ca),
            "Text, Accent for gloof drawings",
        )
    }

    #[test]
    fn the_auto_entry_leads_the_list_in_a_group_without_a_title() {
        let mut palette = palette();
        palette.insert(0, auto());
        assert_eq!(
            palette[0].reference.as_ref().map(|r| r.as_ref()),
            Some("auto")
        );
        let groups = list_groups(&palette, "");
        let titles: Vec<String> = groups.iter().map(|group| group.title.to_string()).collect();
        assert_eq!(titles, ["", "Primary", "Plane", "Feedback"]);
        assert_eq!(groups[0].entries, [0]);
        // The sections keep their colours, and the entry is in none of them.
        assert_eq!(groups[1].entries, [1, 2]);
        // It is found by its name, and Enter in the search picks it when it is the first row.
        assert_eq!(first_match(&palette, "auto"), Some(0));
        assert_eq!(first_match(&palette, ""), Some(0));
        let found: Vec<usize> = list_groups(&palette, "warning")
            .into_iter()
            .flat_map(|group| group.entries)
            .collect();
        assert_eq!(found, [4], "a search that is not about it leaves it out");
        // A palette without sections: the entry still leads, once.
        let flat = [auto(), PaletteColor::new("A", rgb(0x111111))];
        let groups = list_groups(&flat, "");
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].entries, [0]);
        assert_eq!(groups[1].entries, [1]);
    }

    #[test]
    fn choosing_auto_returns_its_reference_and_nothing_else() {
        let mut session = Session::open(None, rgb(0x123456));
        session.pick_theme(super::super::AUTO_REFERENCE.into());
        let choice = session.choice(rgb(0xc9cdd8), "#c9cdd8");
        assert_eq!(choice.reference().map(|r| r.as_ref()), Some("auto"));
        // Opened on auto, and left as it was: OK writes nothing.
        let auto = Session::open(Some("auto".into()), rgb(0xc9cdd8));
        assert!(auto.unchanged(rgb(0xc9cdd8)));
    }

    #[test]
    fn the_list_keeps_the_groups_in_order_and_drops_the_empty_ones() {
        let palette = palette();
        let titles = |query: &str| -> Vec<String> {
            list_groups(&palette, query)
                .iter()
                .map(|group| group.title.to_string())
                .collect()
        };
        assert_eq!(titles(""), ["Primary", "Plane", "Feedback"]);
        assert_eq!(titles("e8b3"), ["Feedback"]);
        assert!(titles("nothing like this").is_empty());
    }

    #[test]
    fn enter_in_the_search_picks_the_first_row_shown_or_nothing() {
        let palette = palette();
        // Without a search: the first row of the list.
        assert_eq!(first_match(&palette, ""), Some(0));
        // The order is that of the list, group by group.
        assert_eq!(first_match(&palette, "primary"), Some(0));
        assert_eq!(first_match(&palette, "plane"), Some(2));
        assert_eq!(first_match(&palette, "WARN"), Some(3));
        // Nothing matches: nothing to pick.
        assert_eq!(first_match(&palette, "no such colour"), None);
    }

    #[test]
    fn escape_in_the_search_clears_it_first_and_cancels_the_second_time() {
        assert_eq!(search_escape("hov"), SearchEscape::ClearSearch);
        assert_eq!(search_escape(" "), SearchEscape::ClearSearch);
        assert_eq!(search_escape(""), SearchEscape::Cancel);
    }

    #[test]
    fn a_palette_without_sections_is_one_untitled_group() {
        let flat = [
            PaletteColor::new("A", rgb(0x111111)),
            PaletteColor::new("B", rgb(0x222222)),
        ];
        let groups = list_groups(&flat, "");
        assert_eq!(groups.len(), 1);
        assert!(groups[0].title.is_empty());
        assert_eq!(groups[0].entries, [0, 1]);
    }

    #[test]
    fn names_say_the_group_unless_the_label_repeats_it() {
        let palette = palette();
        assert_eq!(palette[0].short_name(), "Primary · Hover");
        assert_eq!(palette[1].short_name(), "Primary");
        let named = palette[0]
            .clone()
            .with_full_name("Foundations · Primary · Hover");
        assert_eq!(named.full_name(), "Foundations · Primary · Hover");
        assert_eq!(palette[2].full_name(), "Plane · Background");
    }
}
