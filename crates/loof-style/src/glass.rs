//! Glass grain (`.glass-decoration`), derived from the registry: its tokens per surface, painted
//! above the surface's background whatever its material.
//! The grain keeps its own opacity; the tint's is the alpha of its color. `object` is a
//! registry id prefix (`"bar"`, `"dock"`, `"surfaces.flyout"`, `"surfaces.panel"`,
//! `"surfaces.overlay"`); the ids are already in the object's slice (their `consumers`
//! include its name), `glass()` only groups them for the host.

use crate::derive::token_by_id;
use crate::resolve::Token;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Glass {
    pub grain_opacity: Token,
    pub grain_size: Token,
    /// One for the whole Shell: the grain in grey only.
    pub grain_grey: Token,
}

pub fn glass(object: &str) -> Glass {
    Glass {
        grain_opacity: token_by_id(&format!("{object}.background.grain.opacity")),
        grain_size: token_by_id(&format!("{object}.background.grain.size")),
        grain_grey: token_by_id("shell.background.grain.grey"),
    }
}

/// The veil Windows lays over the Acrylic and Thin system materials: tint color, tint
/// strength and luminosity depth. Inert for the other materials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Veil {
    pub color: Token,
    pub strength: Token,
    pub depth: Token,
}

pub fn veil(object: &str) -> Veil {
    Veil {
        color: token_by_id(&format!("{object}.background.veil.color")),
        strength: token_by_id(&format!("{object}.background.veil.strength")),
        depth: token_by_id(&format!("{object}.background.veil.depth")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn veil_ids_are_declared_and_in_their_slice() {
        for (object, slice) in [
            ("bar", crate::bar::tokens()),
            ("dock", crate::dock::tokens()),
            ("surfaces.flyout", crate::popup::tokens()),
            ("surfaces.panel", crate::popup::tokens()),
            ("surfaces.overlay", crate::popup::tokens()),
        ] {
            let v = veil(object);
            for token in [v.color, v.strength, v.depth] {
                assert!(token.id.starts_with(object));
                assert!(
                    slice.iter().any(|t| t.id == token.id),
                    "{} outside its slice",
                    token.id
                );
            }
        }
    }

    #[test]
    fn bar_and_dock_glass_ids_are_declared() {
        for object in [
            "bar",
            "dock",
            "surfaces.flyout",
            "surfaces.panel",
            "surfaces.overlay",
        ] {
            let g = glass(object);
            assert!(g.grain_opacity.id.starts_with(object));
            assert!(g.grain_size.id.starts_with(object));
        }
    }
}
