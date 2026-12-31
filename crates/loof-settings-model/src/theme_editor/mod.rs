//! The display data of Carve's Look face and of Every value, without GPUI.
//!
//! The engine (`crate::engine`) knows how to resolve and write; this module derives from it what the
//! view shows, as comparable data (`PartialEq`) that the view draws without deciding anything:
//!
//! | Module          | Content                                                              |
//! | --------------- | -------------------------------------------------------------------- |
//! | [`hierarchy`]   | parent, label, crumb and foundation reference of an id               |
//! | [`tree`]        | the places tree as owned types                                       |
//! | [`flow`]        | which Effects a panel is the panel of, which shared Module type a node belongs to |
//! | [`mod@derive`]  | what inherits structurally                                 |
//! | [`advanced`]    | the groups and rows of Every value, the cascade trace                |
//! | [`palette`]     | the harmonized palette generator (Accent)                            |
//! | [`look`]        | Carve's Look face: who wrote a line, values in words, tiers, dead levers, the row |

pub mod advanced;
pub mod derive;
pub mod flow;
pub mod hierarchy;
pub mod look;
pub mod palette;
pub mod tree;

pub use tree::{NodeInfo, RootInfo, owned_tree};
