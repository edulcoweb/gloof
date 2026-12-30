//! Guard: no off-scale size comes back into the overlay components.
//!
//! The design system puts spacing on a 4 px grid, and `Tokens::{spacing, typography,
//! radii}` carry the steps. In the guarded sources, a pixel literal (`px(<number>)`) or a
//! `const NAME: f32 = <number>;` must be on the grid (a multiple of 4) or a hairline (0, 1 or 2 px:
//! strokes and separators belong to the drawing, not to the spacing scale). Anything else has to
//! come from a token, or be rounded to the grid.
//!
//! To guard another component, add its source to [`GUARDED`].

/// Sources under guard: the ones brought back to the scales.
const GUARDED: [(&str, &str); 3] = [
    ("dialog.rs", include_str!("../src/dialog.rs")),
    ("select.rs", include_str!("../src/select.rs")),
    ("tooltip.rs", include_str!("../src/tooltip.rs")),
];

/// Hairlines kept as they are, in px.
const HAIRLINES: [f32; 3] = [0., 1., 2.];

fn on_scale(value: f32) -> bool {
    HAIRLINES.contains(&value) || value % 4. == 0.
}

/// Production code of a source: line comments dropped, and the `#[cfg(test)]` module (always last)
/// cut off.
fn production_code(source: &str) -> String {
    let code = source.split("#[cfg(test)]").next().unwrap_or(source);
    code.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The number at the start of `text` (after blanks), if the text starts with one.
fn leading_number(text: &str) -> Option<(f32, &str)> {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '_'))
        .unwrap_or(text.len());
    let value = text[..end].replace('_', "").parse().ok()?;
    Some((value, &text[end..]))
}

/// Every off-scale literal of `source`, as written: `px(14.)` and `const X: f32 = 6.;` forms.
fn off_scale_literals(source: &str) -> Vec<String> {
    let code = production_code(source);
    let mut found = Vec::new();
    let mut rest = code.as_str();
    while let Some(at) = rest.find("px(") {
        let after = &rest[at + 3..];
        // Only a bare literal: `px(14.)`, not `px(t.spacing.md)` or `px(size * 2.)`.
        if let Some((value, tail)) = leading_number(after)
            && tail.trim_start().starts_with(')')
            && !on_scale(value)
        {
            found.push(format!("px({value})"));
        }
        rest = after;
    }
    for line in code.lines() {
        let line = line.trim();
        if let Some(declaration) = line
            .strip_prefix("const ")
            .or_else(|| line.strip_prefix("pub const "))
            && let Some((_, value)) = declaration.split_once(": f32 =")
            && let Some((value, tail)) = leading_number(value)
            && tail.trim_start().starts_with(';')
            && !on_scale(value)
        {
            found.push(format!("const {}", declaration.trim_end_matches(';')));
        }
    }
    found
}

#[test]
fn guarded_components_keep_to_the_design_system_scale() {
    for (name, source) in GUARDED {
        let found = off_scale_literals(source);
        assert!(
            found.is_empty(),
            "{name}: off-scale size(s) {found:?}; use `Tokens::{{spacing, typography, radii}}` or the 4 px grid"
        );
    }
}

#[test]
fn the_guard_flags_off_scale_literals_and_spares_the_grid() {
    let sample = "
        div().gap(px(14.)).p(px(20.)).m(px(1.)).w(px(t.spacing.md)).h(px(size * 3.))
        // .gap(px(5.)) in a comment
        const PAD: f32 = 6.;
        const WIDE: f32 = 240.;
        pub const EDGE: f32 = 10.;
        #[cfg(test)]
        mod tests { fn t() { px(7.); } }
    ";
    assert_eq!(
        off_scale_literals(sample),
        ["px(14)", "const PAD: f32 = 6.", "const EDGE: f32 = 10."]
    );
}
