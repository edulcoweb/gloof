//! How a Bar or a Dock is called on screen: by its edge when gloof gave its
//! name (`Top bar`), with its screen when the edge is taken on another screen too (`Bottom dock ·
//! Screen 2`) and a number for two on one edge of one screen (`Left dock 2`); by its own name
//! otherwise (`Dock main`, `side-bar`). See [`placed_title`].
//!
//! Settings names an object from the configuration it edits (`loof_settings_model::objects::
//! instance_title`), the shell from the surfaces the core declared to it (`Customize Top bar` of
//! the right-click menu). Both read the same words from here, so the menu of the desktop and the
//! page it opens never call the object two different things.

/// The two kinds of object a name is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Noun {
    Bar,
    Dock,
}

impl Noun {
    /// The kind of a `type` of `surface[]` (`bar`, `dock`).
    pub fn of_type_key(key: &str) -> Option<Self> {
        match key {
            "bar" => Some(Self::Bar),
            "dock" => Some(Self::Dock),
            _ => None,
        }
    }

    /// The `type` value of the object in `surface[]`.
    pub fn type_key(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Dock => "dock",
        }
    }

    /// `Bar` or `Dock`.
    pub fn singular(self) -> &'static str {
        match self {
            Self::Bar => "Bar",
            Self::Dock => "Dock",
        }
    }
}

/// How an object named `name` is called in a heading, a title or a sentence: `Dock main`. A name
/// that already says what it is stands alone (`dock-main`, `side-bar`), and a name that is only the
/// type (`bar`, `dock`, `status-bar`) is the type alone: never `Bar bar`.
pub fn title(noun: Noun, name: &str) -> String {
    let bare = |text: &str| -> String {
        text.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let plain = bare(name);
    if plain == noun.type_key()
        || plain == bare(noun.singular())
        || (noun == Noun::Bar && plain == "statusbar")
    {
        noun.singular().to_owned()
    } else if name.to_lowercase().contains(noun.type_key()) {
        name.to_owned()
    } else {
        format!("{} {name}", noun.singular())
    }
}

/// A name gloof gave (`bar`, `dock`, `dock-2`): the type, alone or numbered. It says nothing the
/// user chose, so the edge names the object instead ([`edge_title`]).
pub fn is_given_name(noun: Noun, name: &str) -> bool {
    let Some(rest) = name.strip_prefix(noun.type_key()) else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix('-')
            .is_some_and(|number| !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()))
}

/// The word of an edge in a title (`Top`), `None` for a value that is not an edge.
fn edge_word(edge: &str) -> Option<&'static str> {
    match edge {
        "top" => Some("Top"),
        "bottom" => Some("Bottom"),
        "left" => Some("Left"),
        "right" => Some("Right"),
        _ => None,
    }
}

/// The title of the object `name` that stands on `edge`: `Top bar` when gloof gave its name,
/// `Top bar 2` for the second one of the edge (`rank` 1, see [`rank_on_edge`]); otherwise, or
/// without a known edge, [`title`].
pub fn edge_title(noun: Noun, name: &str, edge: Option<&str>, rank: usize) -> String {
    if !is_given_name(noun, name) {
        return title(noun, name);
    }
    let Some(word) = edge.and_then(edge_word) else {
        return title(noun, name);
    };
    let noun_word = noun.singular().to_lowercase();
    if rank == 0 {
        format!("{word} {noun_word}")
    } else {
        format!("{word} {noun_word} {}", rank + 1)
    }
}

/// The rank of `name` among the objects of its kind that gloof named on `edge`, in the order of
/// `objects` (`(type, name, edge)`, the order of the configuration file). 0 when it is not among
/// them.
pub fn rank_on_edge<'a>(
    noun: Noun,
    name: &str,
    edge: &str,
    objects: impl IntoIterator<Item = (&'a str, &'a str, Option<&'a str>)>,
) -> usize {
    objects
        .into_iter()
        .filter(|(kind, other, other_edge)| {
            *kind == noun.type_key() && is_given_name(noun, other) && *other_edge == Some(edge)
        })
        .position(|(_, other, _)| other == name)
        .unwrap_or(0)
}

/// A Bar or a Dock as the naming rule reads it: its `type` key, its name, its edge and the
/// number of its screen (`1` for the main screen, then in the order Home's map numbers them), when
/// the caller knows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed<'a> {
    pub type_key: &'a str,
    pub name: &'a str,
    pub edge: Option<&'a str>,
    pub screen: Option<usize>,
}

/// What the object `name` is called among `objects` (the Bars and the Docks of the configuration,
/// in the order of the file), the screens included: the edge alone while
/// it is unique among the objects of the kind that gloof named (`Bottom dock`); the screen joins in
/// when the same edge is taken on another screen (`Bottom dock · Screen 2`); the number only for two
/// on the same edge of the same screen (`Bottom dock 2`). A name the user chose stays
/// ([`title`]). When the screen of one of the objects on that edge is unknown (Settings offline,
/// a host that could not read its screens), the rule is the one without screens: the rank on the
/// edge, across the screens.
pub fn placed_title(noun: Noun, name: &str, objects: &[Placed<'_>]) -> String {
    if !is_given_name(noun, name) {
        return title(noun, name);
    }
    let Some(me) = objects
        .iter()
        .find(|object| object.type_key == noun.type_key() && object.name == name)
    else {
        return title(noun, name);
    };
    let Some(edge) = me.edge.filter(|edge| edge_word(edge).is_some()) else {
        return title(noun, name);
    };
    let same: Vec<&Placed<'_>> = objects
        .iter()
        .filter(|object| {
            object.type_key == noun.type_key()
                && is_given_name(noun, object.name)
                && object.edge == Some(edge)
        })
        .collect();
    let rank_among = |list: &[&Placed<'_>]| {
        list.iter()
            .position(|object| object.name == name)
            .unwrap_or(0)
    };
    if same.iter().any(|object| object.screen.is_none()) {
        return edge_title(noun, name, Some(edge), rank_among(&same));
    }
    let here: Vec<&Placed<'_>> = same
        .iter()
        .copied()
        .filter(|object| object.screen == me.screen)
        .collect();
    let text = edge_title(noun, name, Some(edge), rank_among(&here));
    match me.screen {
        Some(screen) if same.iter().any(|object| object.screen != me.screen) => {
            format!("{text} \u{b7} Screen {screen}")
        }
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed<'a>(
        type_key: &'a str,
        name: &'a str,
        edge: &'a str,
        screen: Option<usize>,
    ) -> Placed<'a> {
        Placed {
            type_key,
            name,
            edge: Some(edge),
            screen,
        }
    }

    #[test]
    fn the_edge_alone_names_an_object_while_it_is_unique() {
        let objects = [
            placed("bar", "bar", "top", Some(1)),
            placed("dock", "dock", "bottom", Some(1)),
            placed("dock", "dock-2", "left", Some(2)),
        ];
        assert_eq!(placed_title(Noun::Bar, "bar", &objects), "Top bar");
        assert_eq!(placed_title(Noun::Dock, "dock", &objects), "Bottom dock");
        // Alone on its edge, even on another screen: no screen in its name.
        assert_eq!(placed_title(Noun::Dock, "dock-2", &objects), "Left dock");
    }

    #[test]
    fn the_screen_joins_in_when_the_edge_repeats_on_another_screen() {
        let objects = [
            placed("dock", "dock", "bottom", Some(1)),
            placed("bar", "bar", "bottom", Some(2)),
            placed("dock", "dock-2", "bottom", Some(2)),
        ];
        assert_eq!(
            placed_title(Noun::Dock, "dock", &objects),
            "Bottom dock \u{b7} Screen 1"
        );
        assert_eq!(
            placed_title(Noun::Dock, "dock-2", &objects),
            "Bottom dock \u{b7} Screen 2"
        );
        // A Bar on the same edge is of another kind: it changes nothing.
        assert_eq!(placed_title(Noun::Bar, "bar", &objects), "Bottom bar");
    }

    #[test]
    fn the_number_is_for_two_on_the_same_edge_of_the_same_screen() {
        let objects = [
            placed("dock", "dock", "left", Some(1)),
            placed("dock", "dock-2", "left", Some(1)),
            placed("dock", "dock-3", "left", Some(2)),
        ];
        assert_eq!(
            placed_title(Noun::Dock, "dock", &objects),
            "Left dock \u{b7} Screen 1"
        );
        assert_eq!(
            placed_title(Noun::Dock, "dock-2", &objects),
            "Left dock 2 \u{b7} Screen 1"
        );
        assert_eq!(
            placed_title(Noun::Dock, "dock-3", &objects),
            "Left dock \u{b7} Screen 2"
        );
        let one_screen = [
            placed("dock", "dock", "left", Some(1)),
            placed("dock", "dock-2", "left", Some(1)),
        ];
        assert_eq!(
            placed_title(Noun::Dock, "dock-2", &one_screen),
            "Left dock 2"
        );
    }

    #[test]
    fn without_the_screens_the_rank_runs_across_them() {
        let objects = [
            placed("dock", "dock", "left", None),
            placed("dock", "dock-2", "left", Some(2)),
        ];
        assert_eq!(placed_title(Noun::Dock, "dock", &objects), "Left dock");
        assert_eq!(placed_title(Noun::Dock, "dock-2", &objects), "Left dock 2");
    }

    #[test]
    fn a_name_the_user_chose_or_an_unknown_object_keeps_its_title() {
        let objects = [
            placed("dock", "main", "bottom", Some(1)),
            placed("dock", "dock", "bottom", Some(2)),
        ];
        assert_eq!(placed_title(Noun::Dock, "main", &objects), "Dock main");
        // `main` is no name gloof gave: it does not count on the edge.
        assert_eq!(placed_title(Noun::Dock, "dock", &objects), "Bottom dock");
        assert_eq!(placed_title(Noun::Dock, "dock-9", &objects), "dock-9");
        let edgeless = [Placed {
            type_key: "bar",
            name: "bar",
            edge: None,
            screen: Some(1),
        }];
        assert_eq!(placed_title(Noun::Bar, "bar", &edgeless), "Bar");
    }

    #[test]
    fn a_name_gloof_gave_is_called_by_its_edge() {
        assert_eq!(edge_title(Noun::Bar, "bar", Some("top"), 0), "Top bar");
        assert_eq!(
            edge_title(Noun::Dock, "dock-2", Some("left"), 0),
            "Left dock"
        );
        // The second object gloof named on the same edge is numbered.
        assert_eq!(
            edge_title(Noun::Dock, "dock-3", Some("left"), 1),
            "Left dock 2"
        );
        // A name the user chose stays, and so does a name without a known edge.
        assert_eq!(
            edge_title(Noun::Dock, "main", Some("bottom"), 0),
            "Dock main"
        );
        assert_eq!(edge_title(Noun::Dock, "dock", None, 0), "Dock");
        assert_eq!(edge_title(Noun::Bar, "bar", Some("middle"), 0), "Bar");
    }

    #[test]
    fn a_name_that_says_what_it_is_stands_alone() {
        assert_eq!(title(Noun::Dock, "dock-main"), "dock-main");
        assert_eq!(title(Noun::Bar, "status-bar"), "Bar");
        assert_eq!(title(Noun::Bar, "main"), "Bar main");
        assert!(is_given_name(Noun::Dock, "dock-12"));
        assert!(!is_given_name(Noun::Dock, "dock-"));
        assert!(!is_given_name(Noun::Dock, "dock-main"));
    }

    #[test]
    fn the_rank_counts_only_the_named_objects_of_the_same_kind_and_edge() {
        let objects = [
            ("dock", "dock", Some("left")),
            ("bar", "bar", Some("left")),
            ("dock", "mine", Some("left")),
            ("dock", "dock-2", Some("bottom")),
            ("dock", "dock-3", Some("left")),
        ];
        assert_eq!(rank_on_edge(Noun::Dock, "dock", "left", objects), 0);
        assert_eq!(rank_on_edge(Noun::Dock, "dock-3", "left", objects), 1);
        assert_eq!(rank_on_edge(Noun::Dock, "dock-2", "bottom", objects), 0);
        assert_eq!(rank_on_edge(Noun::Dock, "absent", "left", objects), 0);
        assert_eq!(Noun::of_type_key("dock"), Some(Noun::Dock));
        assert_eq!(Noun::of_type_key("island"), None);
    }
}
