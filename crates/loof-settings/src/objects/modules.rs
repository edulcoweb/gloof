//! What the Module catalog and the option rows share: the filter of the catalog (Carve's `Add`
//! uses it) and the label of a Module type. The composition card, the "Add a Module" dialog and the
//! inspector of the old Modules tab are gone with the Objects pages (4G1): Carve's Options face
//! places and edits the Modules (`carve/options`, `carve/add`).

use loof_settings_model::config_schema::ConfigModule;

use crate::app::Shell;

/// The catalog Modules that the filter keeps: label, type or description each contain
/// every entered word (case-insensitive). An empty filter keeps everything, in catalog order.
pub(crate) fn filter_catalog<'a>(
    modules: &[&'a ConfigModule],
    query: &str,
) -> Vec<&'a ConfigModule> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    modules
        .iter()
        .copied()
        .filter(|module| {
            let haystack = format!(
                "{} {} {}",
                module.label,
                module.type_name.replace('_', " "),
                module.description.as_deref().unwrap_or_default()
            )
            .to_lowercase();
            words.iter().all(|word| haystack.contains(word.as_str()))
        })
        .collect()
}

impl Shell {
    /// The name of a Module type.
    pub(crate) fn obj_module_label(&self, module_type: &str) -> String {
        self.settings
            .config_schema()
            .module_definition(module_type)
            .map_or_else(|| module_type.to_owned(), |module| module.label.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(type_name: &str, label: &str, description: &str) -> ConfigModule {
        ConfigModule {
            type_name: type_name.to_owned(),
            label: label.to_owned(),
            applies_to: "bar,dock".to_owned(),
            description: Some(description.to_owned()),
        }
    }

    #[test]
    fn the_filter_matches_label_type_and_description_word_by_word() {
        let catalog = [
            module(
                "system_menu",
                "System menu",
                "Popup for lock and power actions.",
            ),
            module("systray", "Tray", "Native notification-area icons."),
            module("datetime", "Date & time", "Local date and time."),
        ];
        let all: Vec<&ConfigModule> = catalog.iter().collect();
        let names = |query: &str| -> Vec<String> {
            filter_catalog(&all, query)
                .into_iter()
                .map(|module| module.type_name.clone())
                .collect()
        };
        assert_eq!(names(""), ["system_menu", "systray", "datetime"]);
        assert_eq!(names("  "), ["system_menu", "systray", "datetime"]);
        // The type counts ("systray" is not read in "Tray"), case-insensitive.
        assert_eq!(names("SYS"), ["system_menu", "systray"]);
        // The words of the type are separated: "menu" finds `system_menu`.
        assert_eq!(names("menu"), ["system_menu"]);
        // Every word must be found somewhere: label and description together.
        assert_eq!(names("date local"), ["datetime"]);
        assert!(names("weather").is_empty());
    }
}
