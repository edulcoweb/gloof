//! The least band height a Status bar needs, with the module chips (the `chip` part): the
//! common inset and the widest border among the chips that are on, the base or a module type's own.

use loof_settings_model::Registry;
use loof_settings_model::engine::Values;
use loof_settings_model::objects::bar_minimum_height;

fn registry() -> Registry {
    Registry::from_value(&loof_registry::Registry.to_json()).expect("the compiled registry")
}

fn values(pairs: &[(&str, &str)]) -> Values {
    pairs
        .iter()
        .map(|(id, value)| ((*id).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn chips_add_twice_the_inset_and_the_widest_border_of_the_chips_that_are_on() {
    let registry = registry();
    let height = |pairs: &[(&str, &str)]| bar_minimum_height(&registry, &values(pairs));
    let without = height(&[]);

    // The base on: the factory inset (4px) and border (1px), on both sides.
    assert_eq!(
        height(&[("modules.common.chip.enabled", "1")]),
        without + 10.
    );
    // The common inset is the one that counts.
    assert_eq!(
        height(&[
            ("modules.common.chip.enabled", "1"),
            ("modules.common.chip.size.inset", "6px"),
        ]),
        without + 14.
    );
    // A type that turns its own chip on, with a wider border, makes the band taller.
    assert_eq!(
        height(&[
            ("modules.cpu.chip.enabled", "1"),
            ("modules.cpu.chip.border.width", "3px"),
        ]),
        without + 14.
    );
    // A wide border on a chip that is off costs nothing: the base is off, and so is `ram`.
    assert_eq!(
        height(&[("modules.ram.chip.border.width", "8px")]),
        without,
        "no chip is on"
    );
    // The base on with a thin border: the widest of the chips that are on wins, here `cpu`'s.
    assert_eq!(
        height(&[
            ("modules.common.chip.enabled", "1"),
            ("modules.common.chip.border.width", "0px"),
            ("modules.cpu.chip.border.width", "2px"),
        ]),
        without + 12.
    );
}
