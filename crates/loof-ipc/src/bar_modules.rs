//! The command namespace of the built-in Bar Modules
//! ([`DetailModule::BAR_MODULES`]): `module.<type>.<name>`, `<type>` being the config type
//! (`windows_update`) and `<name>` a command of that Module (`open`, `set_level`).
//!
//! Unlike the `system.*` commands, which each have a constant, a Module declares its own commands
//! in its own files: the core routes the whole namespace to the Module named by `<type>`, which
//! answers its names and refuses the others. Only a type of [`DetailModule::BAR_MODULES`] is part
//! of the namespace.

use crate::module_detail::DetailModule;

/// The namespace of every Bar Module command.
pub const MODULE_COMMAND_PREFIX: &str = "module.";

/// Longest command name, in bytes.
pub const MAX_COMMAND_NAME_LEN: usize = 64;

/// The method of the command `name` of the Module of config type `type_`:
/// `module.<type>.<name>`.
pub fn module_command(type_: &str, name: &str) -> String {
    format!("{MODULE_COMMAND_PREFIX}{type_}.{name}")
}

/// The Module and the command name of a method of the namespace. `None` for any other method, for
/// a type that is not one of [`DetailModule::BAR_MODULES`], and for a name that is empty, too long
/// or made of anything but lowercase ASCII letters, digits and `_`.
pub fn parse_module_command(method: &str) -> Option<(DetailModule, &str)> {
    let rest = method.strip_prefix(MODULE_COMMAND_PREFIX)?;
    let (type_, name) = rest.split_once('.')?;
    let module = DetailModule::from_slug(type_).filter(|module| module.is_bar_module())?;
    let valid_name = !name.is_empty()
        && name.len() <= MAX_COMMAND_NAME_LEN
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
    valid_name.then_some((module, name))
}

/// Whether `method` is in the namespace at all, valid or not: what the core routes to
/// [`parse_module_command`] (and refuses there) instead of to any other handler.
pub fn is_module_command(method: &str) -> bool {
    method.starts_with(MODULE_COMMAND_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_round_trips_for_every_bar_module() {
        for module in DetailModule::BAR_MODULES {
            let method = module_command(module.slug(), "open");
            assert!(is_module_command(&method));
            assert_eq!(parse_module_command(&method), Some((module, "open")));
        }
        assert_eq!(
            module_command("windows_update", "check"),
            "module.windows_update.check"
        );
    }

    #[test]
    fn unknown_types_and_malformed_names_are_refused() {
        for refused in [
            "module.toaster.open",
            // The older Flyout Modules keep their `system.*` commands.
            "module.cpu.open",
            // The registry id is not the type.
            "module.windows-update.check",
            "module.weather",
            "module.weather.",
            "module.weather.Open",
            "module.weather.open.now",
            "module.weather.open now",
            "system.weather.open",
            "weather.open",
        ] {
            assert_eq!(parse_module_command(refused), None, "{refused}");
        }
        let long = module_command("weather", &"a".repeat(MAX_COMMAND_NAME_LEN + 1));
        assert_eq!(parse_module_command(&long), None);
        let longest = module_command("weather", &"a".repeat(MAX_COMMAND_NAME_LEN));
        assert!(parse_module_command(&longest).is_some());
        assert!(is_module_command("module.toaster.open"));
        assert!(!is_module_command("system.module_detail"));
    }
}
