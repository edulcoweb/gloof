//! A bound that only restrains is not declared. An opacity is a proportion, so it is bounded
//! 0 to 1, no narrower; a Theme length is never negative, except an offset that may be.

use loof_registry::{Document, Kind, Registry};

fn theme_params() -> impl Iterator<Item = &'static loof_registry::Param> {
    Registry
        .params()
        .iter()
        .filter(|param| param.document == Document::Theme)
}

#[test]
fn an_opacity_is_bounded_from_0_to_1_and_no_narrower() {
    let opacities: Vec<_> = theme_params()
        .filter(|param| {
            param.kind == Kind::Number
                && (param.id.ends_with("opacity") || param.id.ends_with("-opacity"))
        })
        .collect();
    // The material ones and the grain of every surface (no layer opacity; the highlight
    // left the registry).
    assert!(opacities.len() >= 14, "found {}", opacities.len());
    for param in opacities {
        assert_eq!(
            (param.min, param.max),
            (Some(0.), Some(1.)),
            "{} is an opacity: 0 to 1",
            param.id
        );
    }
}

#[test]
fn a_bound_never_excludes_a_default() {
    // The Effects' own parameters are Theme settings too.
    for param in theme_params() {
        let Some(number) = param
            .default
            .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
            .parse::<f64>()
            .ok()
        else {
            continue; // An alias, a color, a keyword.
        };
        if let Some(min) = param.min {
            assert!(number >= min, "{}: default {number} under {min}", param.id);
        }
        if let Some(max) = param.max {
            assert!(number <= max, "{}: default {number} over {max}", param.id);
        }
    }
}

#[test]
fn a_length_of_a_surface_never_goes_below_zero_unless_it_is_an_offset() {
    for param in theme_params().filter(|param| param.kind == Kind::Length) {
        let Some(min) = param.min else { continue };
        if min < 0. {
            assert!(
                param.id.ends_with("offset") || param.id.ends_with(".y"),
                "{} lets a length go negative, only an offset may",
                param.id
            );
        }
    }
}
