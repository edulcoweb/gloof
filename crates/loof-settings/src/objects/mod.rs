//! What Carve's Options face and the Library share from the former Objects pages (batch
//! B10): the option rows, their controls and editors, "Manage applications" and the writes into the
//! configuration draft (↻). The pages themselves (the lists of Status bars and Docks, an instance
//! with its Properties, Modules and Appearance, "Defaults" and Module defaults, their rail and their
//! end-to-end test) went in 4G1: Carve's `Options` face covers them, and the old
//! `objects/…` routes resolve into it (`loof_settings_model::route::legacy`).
//!
//! The logic is in `loof_settings_model::objects` and `loof_settings_model::options`; this module
//! paints with the kit and relays the gestures.
//!
//! | File | Content |
//! | --- | --- |
//! | `mod.rs` | state of the editors, write target, text fields, writes into the draft |
//! | `lines.rs` | line grammar: section, line, inheritance chip |
//! | `fields.rs` | one row control per setting, widget chosen from the `kind` |
//! | `lists.rs` | list editors (`string_list`, `string_map`) |
//! | `datetime.rs` | date blocks: preview, full format, drag-and-drop row, free text |
//! | `gloofy.rs` | animated gallery of Gloofy expressions |
//! | `modules.rs` | the filter of the Module catalog, the label of a Module type |
//! | `manage.rs` | "Manage applications" (modal): the pinned items of a Dock as icons, groups, and the search of installed applications |
//! | `manage_plan.rs` | what a drop in that modal comes down to, as core commands |
//! | `apps.rs` | the icons of applications: the core's cache, and their thumbnails |
//! | `pictograms.rs` | the pictograms of the option controls |
//! | `demo.rs` | scenarios without a core for the captures |

mod apps;
pub(crate) mod datetime;
pub(crate) mod demo;
pub(crate) mod fields;
mod gloofy;
pub(crate) mod lines;
mod lists;
mod manage;
mod manage_plan;
pub(crate) mod modules;
pub(crate) mod pictograms;

use std::collections::HashMap;

use gpui::{Context, Entity, FocusHandle, Task, prelude::*};
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_settings_model::nav::ObjectKind;
use loof_settings_model::objects::{self, Field};
use loof_settings_model::route::{Element, InstanceTab, ObjectTarget, Route};
use serde_json::Value;

use crate::app::Shell;

/// A monitor screen, as the core offers it (`monitors` of the snapshot).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub target: String,
    pub label: String,
}

/// What a line writes: a place in the configuration document. The model's, shared with Carve's
/// Options face.
pub use loof_settings_model::options::Target;

/// What a text field of the page writes when its content changes.
#[derive(Clone, Debug)]
enum Binding {
    /// A text-type option.
    Field(Target, String),
    /// An entry of a string table (`labels`, `descriptions`).
    MapEntry(Target, String, String),
    /// The full format of the date blocks (`%YYYY-%MM…`); the last element is the field.
    DateFormat(Target, String, String),
    /// The text of the free-text block at this index.
    DateText(Target, String, usize),
    /// The "Custom text" field: its content is added on Enter or by "Add text"; the last
    /// element is the field.
    DateDraft(Target, String, String),
}

/// What a text field shows and accepts.
pub(crate) struct InputSpec<'a> {
    /// The text the model expects.
    pub expected: &'a str,
    pub placeholder: &'a str,
    pub max_chars: Option<usize>,
    /// The entered text is not applicable: do not replace it while it is being corrected.
    pub hold: bool,
}

struct InputSlot {
    entity: Entity<TextInput>,
    placeholder: String,
}

/// The state specific to the editors of the options: what the model does not carry.
#[derive(Default)]
pub struct Objects {
    /// The core's monitors, for the screen choice of an instance.
    pub(crate) monitors: Vec<Monitor>,
    /// The same screens with their rectangle, for the Home card.
    pub(crate) info: Vec<loof_settings_model::overview::MonitorInfo>,
    inputs: HashMap<String, InputSlot>,
    /// The "Manage applications" dialog of a Dock (`manage.rs`), its search of installed
    /// applications and the label field of an open group, created with the first dialog, the
    /// focus to give back when it closes, and the timer that sends a label typed.
    pub(crate) manage: Option<manage::ManageDialog>,
    pub(crate) manage_picker: Option<Entity<loof_gpui_kit::app_picker::AppPicker>>,
    pub(crate) manage_label: Option<Entity<TextInput>>,
    pub(crate) manage_label_due: Option<Task<()>>,
    pub(crate) manage_return: Option<FocusHandle>,
    pub(crate) manage_generation: u64,
    /// The Dock whose "Manage applications" dialog opens as soon as the window is in Carve: the
    /// request came while full Settings was shown, and the dialog does not outlive a switch.
    pub(crate) manage_pending: Option<String>,
    /// The refused full format of date blocks, per field.
    pub(crate) format_notes: HashMap<String, datetime::FormatNote>,
    /// The free-text block open under its row: the row (`<page>-<key>`) and its place.
    pub(crate) open_text: Option<(String, usize)>,
    /// The clock of the animated previews of Gloofy expressions (`gloofy.rs`).
    pub(crate) gloofy: gloofy::Previews,
}

impl Objects {
    /// Keeps what the snapshot says about the screens.
    pub fn adopt_monitors(&mut self, monitors: &Value) {
        self.info = loof_settings_model::overview::MonitorInfo::from_snapshot(monitors);
        self.monitors = monitors
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|monitor| {
                Some(Monitor {
                    target: monitor.get("target")?.as_str()?.to_owned(),
                    label: monitor
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                })
            })
            .collect();
    }
}

/// The route of an object type for a target: the form the old Objects pages had. Nothing opens it
/// any more; the launch plan and the demonstrations build it to feed the legacy resolver
/// (`route::legacy`), which lands it in Carve.
pub fn object_route(kind: ObjectKind, target: Option<ObjectTarget>) -> Route {
    Route::new(match kind {
        ObjectKind::StatusBar => Element::StatusBars(target),
        ObjectKind::Dock => Element::Docks(target),
    })
}

/// The route of an instance, on a tab.
pub fn instance_route(kind: ObjectKind, name: &str, tab: InstanceTab) -> Route {
    object_route(
        kind,
        Some(ObjectTarget::Instance {
            name: name.to_owned(),
            tab,
        }),
    )
}

/// Whether the route item is one of the old Objects pages: parse-only, the legacy resolver sends
/// it to Carve.
pub(crate) fn is_objects_element(element: &Element) -> bool {
    matches!(
        element,
        Element::StatusBars(_)
            | Element::Docks(_)
            | Element::Switcher
            | Element::Island
            | Element::Launcher
            | Element::ModuleDefaults(_)
    )
}

impl Shell {
    /// The editable lines of a target, with their inheritance.
    pub(crate) fn obj_fields_for(&self, target: &Target) -> Vec<Field> {
        self.obj_fields_in(self.settings.config().draft(), target)
    }

    /// The lines of a target, read from `config` (draft or reference).
    fn obj_fields_in(&self, config: &Value, target: &Target) -> Vec<Field> {
        let registry = self.settings.registry();
        match target {
            Target::Instance(kind, name) => objects::instance_fields(registry, config, *kind, name),
            Target::TypeDefaults(kind) => objects::defaults_fields(registry, config, *kind),
            Target::ModuleDefaults(module_type) => objects::module_fields(
                registry,
                self.settings.config_schema(),
                config,
                module_type,
                None,
                None,
            ),
            Target::KindModuleDefaults { kind, module_type } => objects::kind_module_fields(
                registry,
                self.settings.config_schema(),
                config,
                module_type,
                *kind,
            ),
            Target::Occurrence {
                kind,
                name,
                zone,
                index,
            } => {
                let Some(occurrence) = objects::occurrence_at(config, *kind, name, *zone, *index)
                else {
                    return Vec::new();
                };
                objects::module_fields(
                    registry,
                    self.settings.config_schema(),
                    config,
                    &occurrence.module_type,
                    Some(&occurrence.options),
                    Some(*kind),
                )
            }
        }
    }

    pub(crate) fn obj_field_for(&self, target: &Target, key: &str) -> Option<Field> {
        self.obj_fields_for(target)
            .into_iter()
            .find(|field| field.key == key)
    }

    /// Writes (`Some`) or removes (`None`) the value of a line in the configuration draft.
    pub(crate) fn obj_write_field(
        &mut self,
        target: &Target,
        key: &str,
        value: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        // A row may stand for more than one stored key (a Dock's Visibility, a Bar's thickness
        // with the reserve that follows it): the model writes them together.
        self.settings.write_option(target, key, value);
        self.changed(cx);
    }

    /// Modifies the configuration draft by a model operation.
    pub(crate) fn obj_edit_config(
        &mut self,
        edit: impl FnOnce(&mut Value, &Value),
        cx: &mut Context<Self>,
    ) {
        let baseline = self.settings.config().baseline().clone();
        self.settings
            .config_mut()
            .edit(|config| edit(config, &baseline));
        self.changed(cx);
    }

    /// Adds an instance of `kind` to the draft and returns its name. The window stays where it is:
    /// Carve selects it, no page opens.
    pub(crate) fn obj_add_instance(&mut self, kind: ObjectKind, cx: &mut Context<Self>) -> String {
        let mut added = String::new();
        self.obj_edit_config(|config, _| added = objects::add_instance(config, kind), cx);
        added
    }

    // -----------------------------------------------------------------------------------------
    // Text fields
    // -----------------------------------------------------------------------------------------

    /// The text field `slot`, created if needed. It shows `expected`: a value that changes outside
    /// it (Discard, snapshot, another instance) updates it, what it itself entered does not
    /// (and nothing is replaced while `hold`).
    fn obj_input(
        &mut self,
        slot: &str,
        binding: Binding,
        spec: InputSpec<'_>,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        let InputSpec {
            expected,
            placeholder,
            max_chars,
            hold,
        } = spec;
        if !self.objects.inputs.contains_key(slot) {
            let entity = cx.new(|cx| {
                let input = TextInput::new(cx);
                match max_chars {
                    Some(max) => input.with_max_chars(max),
                    None => input,
                }
            });
            cx.subscribe(
                &entity,
                move |this, input, event: &TextInputEvent, cx| match event {
                    TextInputEvent::Changed => {
                        let text = input.read(cx).value().to_owned();
                        this.obj_on_object_text(&binding, &text, cx);
                    }
                    TextInputEvent::Submitted => this.obj_on_object_submit(&binding, cx),
                    TextInputEvent::Cancelled => {}
                },
            )
            .detach();
            self.objects.inputs.insert(
                slot.to_owned(),
                InputSlot {
                    entity,
                    placeholder: String::new(),
                },
            );
            let entity = self.objects.inputs[slot].entity.clone();
            entity.update(cx, |input, cx| input.set_value_at_start(expected, cx));
        }
        let slot_state = self.objects.inputs.get_mut(slot).expect("just created");
        let entity = slot_state.entity.clone();
        let typed = entity.read(cx).value().to_owned();
        let same = typed == expected || objects::normalize_name(&typed) == expected;
        // `hold`: the entered text is not applicable (a refused name); it is not replaced
        // while the user is correcting it.
        if !same && !hold {
            entity.update(cx, |input, cx| input.set_value_at_start(expected, cx));
        }
        if slot_state.placeholder != placeholder {
            slot_state.placeholder = placeholder.to_owned();
            entity.update(cx, |input, cx| {
                input.set_placeholder(placeholder.to_owned(), cx)
            });
        }
        entity
    }

    fn obj_on_object_text(&mut self, binding: &Binding, text: &str, cx: &mut Context<Self>) {
        match binding {
            Binding::Field(target, key) => {
                let value = (!text.is_empty()).then(|| Value::String(text.to_owned()));
                self.obj_write_field(target, key, value, cx);
            }
            Binding::DateFormat(target, key, slot) => {
                self.obj_datetime_format_typed(target, key, slot, text, cx);
            }
            Binding::DateText(target, key, index) => {
                self.obj_datetime_text_typed(target, key, *index, text, cx);
            }
            // The text of a "Custom text" field applies only on confirmation; the "Add text" button
            // nevertheless follows what is typed.
            Binding::DateDraft(..) => cx.notify(),
            Binding::MapEntry(target, key, entry) => {
                let Some(field) = self.obj_field_for(target, key) else {
                    return;
                };
                let value = objects::edit_string_map(field.effective(), entry, text);
                self.obj_write_field(target, key, value, cx);
            }
        }
    }

    /// Enter in a text field: only "Custom text" does anything with it.
    fn obj_on_object_submit(&mut self, binding: &Binding, cx: &mut Context<Self>) {
        if let Binding::DateDraft(target, key, slot) = binding {
            self.obj_datetime_add_draft(target, key, slot, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn monitors_are_read_from_the_snapshot_and_unnamed_ones_dropped() {
        let mut objects = Objects::default();
        objects.adopt_monitors(&json!([
            { "target": "primary", "label": "Primary display" },
            { "target": "mon-2", "label": "DELL U2720Q" },
            { "label": "no target" },
            { "target": "mon-3" }
        ]));
        let targets: Vec<&str> = objects
            .monitors
            .iter()
            .map(|monitor| monitor.target.as_str())
            .collect();
        assert_eq!(targets, ["primary", "mon-2", "mon-3"]);
        assert_eq!(objects.monitors[2].label, "");
        objects.adopt_monitors(&json!(null));
        assert!(objects.monitors.is_empty());
    }

    #[test]
    fn an_old_objects_route_keeps_its_path_and_is_one_of_the_parse_only_items() {
        let route = instance_route(ObjectKind::Dock, "main-dock", InstanceTab::Modules);
        assert_eq!(route.to_path(), "objects/docks/main-dock/modules");
        assert_eq!(
            object_route(ObjectKind::StatusBar, None).to_path(),
            "objects/status-bars"
        );
        assert_eq!(
            object_route(ObjectKind::Dock, Some(ObjectTarget::All)).to_path(),
            "objects/docks/*"
        );
        assert!(is_objects_element(route.element()));
        assert!(is_objects_element(&Element::Switcher));
        assert!(is_objects_element(&Element::ModuleDefaults(None)));
        assert!(!is_objects_element(&Element::Overview));
    }

    /// The words the user reads in the option editors: never the internal word for a bar or a
    /// Dock. The test reads the code (outside comments, outside demonstration data)
    /// and refuses a literal that contains it.
    #[test]
    fn no_text_of_the_option_editors_gives_a_bar_or_a_dock_its_internal_name() {
        let word = concat!("sur", "face");
        let sources = [
            ("mod.rs", include_str!("mod.rs")),
            ("fields.rs", include_str!("fields.rs")),
            ("lines.rs", include_str!("lines.rs")),
            ("lists.rs", include_str!("lists.rs")),
            ("modules.rs", include_str!("modules.rs")),
        ];
        for (file, source) in sources {
            let code = source.split("#[cfg(test)]").next().unwrap_or(source);
            for line in code.lines() {
                let line = line.trim();
                if line.starts_with("//") {
                    continue;
                }
                let mut rest = line;
                while let Some(open) = rest.find('"') {
                    let Some(close) = rest[open + 1..].find('"') else {
                        break;
                    };
                    let literal = &rest[open + 1..open + 1 + close];
                    assert!(
                        !literal.to_lowercase().contains(word),
                        "{file}: \"{literal}\" uses the internal name"
                    );
                    rest = &rest[open + close + 2..];
                }
            }
        }
    }
}
