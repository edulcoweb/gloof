//! Common look of the fields (numeric input, dropdown list, hexadecimal): `--bg` background,
//! discreet border, orchid border and ring on focus, red on error (`.input`, `.select`).

use crate::interaction::{Look, Looks, ring};
use crate::tokens::{Tokens, mix_hsla};

pub fn field_looks(t: &Tokens) -> Looks {
    raw_field_looks(t).bounded(t).legible(t).focusable(t)
}

fn raw_field_looks(t: &Tokens) -> Looks {
    let c = &t.colors;
    let normal = Look {
        bg: c.field_bg,
        border: c.border_subtle,
        text: c.text,
        ring: None,
        opacity: 1.,
    };
    Looks {
        hover: Look {
            bg: c.surface,
            border: c.border,
            text: c.text_strong,
            ring: None,
            opacity: 1.,
        },
        focus: Look {
            border: c.primary_600,
            text: c.text_strong,
            ring: Some(ring(c.focus_ring)),
            ..normal.clone()
        },
        disabled: Look {
            opacity: 0.42,
            ..normal.clone()
        },
        error: Look {
            border: c.danger,
            bg: mix_hsla(c.danger, 6., c.field_bg),
            ring: Some(ring(crate::tokens::alpha_hsla(c.danger, 0.16))),
            ..normal.clone()
        },
        normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_states_are_distinct() {
        let t = Tokens::fallback();
        let looks = field_looks(&t);
        assert_ne!(looks.normal.border, looks.focus.border);
        assert_eq!(looks.error.border, t.colors.danger);
        assert!(looks.focus.ring.is_some() && looks.error.ring.is_some());
        assert!(looks.disabled.opacity < 1.);
    }
}
