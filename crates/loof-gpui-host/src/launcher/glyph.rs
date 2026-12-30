//! Pictograms of the Launcher, drawn like the other glyphs of the host (an SVG of resolved colors,
//! rasterized at the physical size of the screen): a command, the magnifier of the field, the star
//! of a pin.
//!
//! An application never gets a drawn icon: its own icon, or a blank tile.

use std::sync::Arc;

use gpui::Image;
use loof_style::Rgba;

/// Sliders: a page of Settings.
const SETTINGS: &str = r#"<path d="M3 7.5h7.5M16.5 7.5h4.5M3 16.5h3M12 16.5h9"/><circle cx="13.5" cy="7.5" r="2.4"/><circle cx="9" cy="16.5" r="2.4"/>"#;
/// The ring of gloof and its eye.
const GLOOF: &str = r#"<circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="12" r="2.6"/>"#;
/// A prompt: a command with no pictogram of its own.
const PROMPT: &str = r#"<path d="M5 8l4 4-4 4M12 16h7"/>"#;
const MAGNIFIER: &str = r#"<circle cx="10.5" cy="10.5" r="6.5"/><path d="M15.5 15.5l5 5"/>"#;
const STAR: &str =
    r#"<path d="M12 3.6l2.5 5.2 5.7.8-4.1 4 1 5.7-5.1-2.7-5.1 2.7 1-5.7-4.1-4 5.7-.8z"/>"#;

/// The SVG body of the pictogram the core names for a command (`Item::icon`).
pub fn body(name: &str) -> &'static str {
    match name {
        "settings" => SETTINGS,
        "gloof" => GLOOF,
        _ => crate::system_menu::pictogram(name).unwrap_or(PROMPT),
    }
}

fn paint(color: Rgba) -> (String, f32) {
    (
        format!("#{:06x}", color.to_u32() >> 8),
        color.a.clamp(0., 1.),
    )
}

fn drawn(body: &str, color: Rgba, fill: bool, side: f32, scale: f32) -> Arc<Image> {
    let (hex, opacity) = paint(color);
    let filling = if fill { hex.as_str() } else { "none" };
    crate::glyphs::image(crate::glyphs::svg_document(
        &format!(
            r#"<g fill="{filling}" stroke="{hex}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" opacity="{opacity}">{body}</g>"#
        ),
        "0 0 24 24",
        side,
        side,
        scale,
    ))
}

/// The pictogram of a command, `side` px across.
pub fn command(name: &str, color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    drawn(body(name), color, false, side, scale)
}

/// The magnifier at the head of the field.
pub fn magnifier(color: Rgba, side: f32, scale: f32) -> Arc<Image> {
    drawn(MAGNIFIER, color, false, side, scale)
}

/// A star: filled for a favorite, an outline for an entry that can be pinned.
pub fn star(color: Rgba, filled: bool, side: f32, scale: f32) -> Arc<Image> {
    drawn(STAR, color, filled, side, scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_commands_of_the_core_have_a_pictogram_and_an_unknown_one_a_prompt() {
        // The names `loof-core` gives its commands (`COMMANDS`).
        for name in [
            "settings", "lock", "sleep", "sign_out", "restart", "shutdown", "gloof",
        ] {
            assert_ne!(body(name), PROMPT, "{name}");
        }
        assert_eq!(body("no such icon"), PROMPT);
        // The session ones are the System menu's own.
        assert_eq!(body("lock"), crate::system_menu::pictogram("lock").unwrap());
    }

    #[test]
    fn every_pictogram_is_a_well_formed_svg() {
        for body in [SETTINGS, GLOOF, PROMPT, MAGNIFIER, STAR] {
            let document = crate::glyphs::svg_document(
                &format!(r##"<g fill="none" stroke="#ffffff">{body}</g>"##),
                "0 0 24 24",
                16.,
                16.,
                1.,
            );
            let png = crate::glyphs::rasterize(&document).expect("a drawing");
            assert!(!png.is_empty());
        }
    }

    #[test]
    fn a_favorite_is_a_filled_star_and_the_others_an_outline() {
        let ink = Rgba::new(1., 1., 1., 1.);
        let filled = star(ink, true, 14., 1.);
        let outline = star(ink, false, 14., 1.);
        assert_ne!(filled.bytes, outline.bytes);
    }
}
