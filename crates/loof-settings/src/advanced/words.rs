//! What each line of the System page says: the **help** in the window of its name (the sentence,
//! without jargon),
//! the **state** under the label (only when the line is in one), and the **reading** between the
//! label and the control. The registry keeps its descriptions, which are the model's and feed the
//! schema; these are the page's own words, so they can change without regenerating anything. The
//! labels of the settings stay the registry's; the tools' are here or in
//! [`loof_settings_model::repair`].

use loof_settings_model::registry::Param;

use super::help::user_facing_help;

pub(super) const HIDE_TASKBAR_HELP: &str = "Hides the Windows taskbar once every Bar is up, and brings it back if gloof stops. Restarting Explorer brings it back too.";

/// The line under "While an app is fullscreen": what the setting is about. What each value does is
/// the legend under it ([`value_legend`]), which the registry words; neither is repeated in the window.
pub(super) const FULLSCREEN_LINE: &str =
    "For the Bars and Docks the app does not cover: other screens, or a Dock that stays up.";
pub(super) const FULLSCREEN_HELP: &str = "Modules keep updating in every mode. The Bars and Docks on the screen of the fullscreen app always sleep, whatever you choose.";

/// The line under "Customize with right-click plus": the gesture it is about. The help says the rest.
pub(super) const CUSTOMIZE_MODIFIER_LINE: &str =
    "Hold it and right-click a module, a Bar or a Dock on the desktop.";
pub(super) const CUSTOMIZE_MODIFIER_HELP: &str = "Hold this key while you right-click a module, a Bar or a Dock to customize it. A right-click alone only does what the module does.";

/// The line says the situation and its button the gesture, in the words of the situation.
pub(super) const RESTART_LABEL: &str = "Bars or Docks not responding";
pub(super) const RESTART_BUTTON: &str = "Restart gloof";

/// With a draft, the restart costs it: the line says so, in the `warn` tone.
pub(super) const RESTART_HINT_DRAFT: &str = "Unsaved changes in this window are discarded.";
pub(super) const RESTART_HELP: &str = "Restart the shell and reconnect this window. Stops the shell and starts it again; this window joins the new one on its own. Nothing is saved or applied by it.";

pub(super) const CONFIG_FILE_HELP: &str = "The file gloof reads at start. Open it to fix a setting by hand when the desktop will not start.";
pub(super) const LOGS_HELP: &str = "Crash reports and diagnostics to attach to a bug report.";

pub(super) const BUNDLE_READING: &str = "For a bug report. Nothing is sent.";
pub(super) const BUNDLE_HELP: &str = "A zip of logs and update records, for a bug report. It stays on this PC until you send it. Your settings, themes and files are not included, and your user folder is masked.";

pub(super) const DEVELOPER_HELP: &str =
    "The UI kit and the performance recipe. Applies at once, without Save.";
pub(super) const TOUR_READING: &str = "Four things to try, then a few tips";
pub(super) const UI_KIT_HELP: &str =
    "Every widget of the kit in each state, in a window of its own.";

pub(super) const UNINSTALL_LABEL: &str = "Remove gloof from this PC";
pub(super) const UNINSTALL_BUTTON: &str = "Uninstall";
pub(super) const UNINSTALL_HELP: &str = "Remove gloof from this PC. You choose whether settings, themes and logs go too. The Windows taskbar is restored.";
/// A copy that is not the installed one cannot uninstall itself; the help says where it runs.
pub(super) const UNINSTALL_ELSEWHERE_HINT: &str =
    "Only a copy installed by the setup can uninstall itself.";

/// What each value of a closed choice does: `(value, label, sentence)` in the order of the registry.
/// Empty unless every value has a sentence, so that a legend never leaves one out.
pub(super) fn value_legend(param: &Param) -> Vec<(String, String, String)> {
    let values = param.values.as_deref().unwrap_or_default();
    let labels = param.value_labels.as_deref().unwrap_or_default();
    let descriptions = param.value_descriptions.as_deref().unwrap_or_default();
    let legend: Vec<_> = values
        .iter()
        .filter_map(|value| {
            let text = descriptions.iter().find(|(key, _)| key == value)?.1.clone();
            let label = labels
                .iter()
                .find(|(key, _)| key == value)
                .map_or_else(|| value.clone(), |(_, label)| label.clone());
            Some((value.clone(), label, text))
        })
        .collect();
    if legend.len() == values.len() {
        legend
    } else {
        Vec::new()
    }
}

/// The line (for a segment) and the help of a setting of the page. The two known ones have their own
/// words; a setting added to the registry falls back on its description, in its window, until it gets
/// some.
pub(super) fn param_words(param: &Param, value: &str) -> (Option<String>, Option<String>) {
    let described = || {
        param
            .value_descriptions
            .iter()
            .flatten()
            .find(|(option, _)| option == value)
            .map(|(_, text)| text.clone())
    };
    match param.id.as_str() {
        "behavior.hide-taskbar" => (None, Some(HIDE_TASKBAR_HELP.to_owned())),
        "behavior.fullscreen-saving" => (
            Some(FULLSCREEN_LINE.to_owned()),
            Some(FULLSCREEN_HELP.to_owned()),
        ),
        "behavior.customize-modifier" => (
            Some(CUSTOMIZE_MODIFIER_LINE.to_owned()),
            Some(CUSTOMIZE_MODIFIER_HELP.to_owned()),
        ),
        _ => (
            described(),
            param
                .description
                .as_deref()
                .map(user_facing_help)
                .filter(|text| !text.is_empty()),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::HINT_MAX;

    fn registry() -> loof_settings_model::Registry {
        loof_settings_model::Registry::from_value(&loof_registry::Registry.to_json())
            .expect("the compiled registry")
    }

    #[test]
    fn every_short_line_of_the_page_fits_its_place() {
        for hint in [
            RESTART_HINT_DRAFT,
            UNINSTALL_ELSEWHERE_HINT,
            BUNDLE_READING,
            CUSTOMIZE_MODIFIER_LINE,
        ] {
            assert!(hint.chars().count() <= HINT_MAX, "{hint}");
            assert!(!hint.contains('\n'), "{hint}");
        }
    }

    #[test]
    fn the_two_settings_have_their_own_words_and_the_choice_is_legended_in_full() {
        let registry = registry();
        let taskbar = registry.param("behavior.hide-taskbar").unwrap();
        let (hint, help) = param_words(taskbar, "false");
        assert_eq!(hint, None);
        assert_eq!(help.as_deref(), Some(HIDE_TASKBAR_HELP));
        let saving = registry.param("behavior.fullscreen-saving").unwrap();
        for value in saving.values.as_ref().unwrap() {
            let (hint, help) = param_words(saving, value);
            assert_eq!(hint.as_deref(), Some(FULLSCREEN_LINE), "{value}");
            assert_eq!(help.as_deref(), Some(FULLSCREEN_HELP));
        }
        // The three values are described at once, each in a short sentence of the registry.
        let legend = value_legend(saving);
        let labels: Vec<&str> = legend.iter().map(|(_, label, _)| label.as_str()).collect();
        assert_eq!(labels, ["Keep running", "Slow down", "Pause"]);
        for (value, _, text) in &legend {
            assert!(text.chars().count() <= HINT_MAX, "{value}: {text}");
        }
        assert!(FULLSCREEN_LINE.chars().count() <= HINT_MAX);
        // A choice with a value left undescribed has no legend.
        let mut partial = saving.clone();
        partial.value_descriptions = Some(vec![("normal".into(), "As usual.".into())]);
        assert!(value_legend(&partial).is_empty());
    }
}
