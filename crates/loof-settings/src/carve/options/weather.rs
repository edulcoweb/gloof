//! The place of a Weather Module: a search that proposes places as the person types, and
//! `Use my location`. What is chosen writes the Module's three options, `location_name`, `latitude`
//! and `longitude`. The name stays editable; the coordinates have no row of their own.
//!
//! ```text
//! Location
//! [ Search for a city…            ]  [ ◎ Use my location ]
//!   Lyon                     Auvergne-Rhône-Alpes, France     one line per place, as it is typed
//!   Lyons                    Colorado, United States
//! Place search by Open-Meteo, GeoNames data
//! Lyon · 45.7490, 4.8478                                      what the Module follows now
//! ```
//!
//! The core asks (`module.weather.search`, `module.weather.locate`), never this window. A search
//! leaves a moment after the last key, and an answer that comes after a newer one is dropped.

use std::time::Duration;

use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, prelude::*, px,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::text_input::{TextInput, TextInputEvent};
use loof_gpui_kit::tokens::Tokens;
use loof_ipc::weather::{
    LOCATE, LocateFailure, Located, Place, SEARCH, SEARCH_MIN_CHARS, places_of,
};
use loof_settings_model::carve::Object;
use loof_settings_model::options::{OptionsPlan, Target};
use serde_json::{Value, json};

use crate::app::Shell;

/// How long after the last key a search leaves.
const SEARCH_DELAY: Duration = Duration::from_millis(300);
/// How long the window waits for the core: longer than the core's own limits.
const SEARCH_WAIT: Duration = Duration::from_secs(8);
const LOCATE_WAIT: Duration = Duration::from_secs(12);
/// The name of a place Windows found: nothing says what it is called.
const DETECTED_NAME: &str = "Current location";

/// The options of `object` the tool writes and no row shows.
pub(super) fn is_hidden(object: &Object, key: &str) -> bool {
    object.module_type_key() == Some("weather") && matches!(key, "latitude" | "longitude")
}

/// What the tool has to say beside its places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Note {
    NothingFound,
    SearchFailed,
    LocationDenied,
    LocationUnavailable,
}

impl Note {
    fn text(self) -> &'static str {
        match self {
            Self::NothingFound => "No place found. Try the name of a nearby city.",
            Self::SearchFailed => "The place search cannot be reached right now.",
            Self::LocationDenied => "Windows does not share your location with desktop apps.",
            Self::LocationUnavailable => "Windows could not find your location.",
        }
    }
}

/// What the tool keeps between two frames.
#[derive(Clone, Debug, Default)]
pub(crate) struct Ui {
    input: Option<Entity<TextInput>>,
    places: Vec<Place>,
    /// Bumped by every change of the text: an older answer is dropped.
    generation: u64,
    searching: bool,
    locating: bool,
    note: Option<Note>,
}

/// The three options of a chosen place, as the Module's text fields write them.
fn writes_of(name: &str, latitude: f64, longitude: f64) -> [(&'static str, Value); 3] {
    let (latitude, longitude) = loof_ipc::weather::coordinates_text(latitude, longitude);
    [
        ("location_name", json!(name)),
        ("latitude", json!(latitude)),
        ("longitude", json!(longitude)),
    ]
}

/// What the Module follows now: `Lyon · 45.7640, 4.8357`; `None` without coordinates.
fn current_text(name: &str, latitude: &str, longitude: &str) -> Option<String> {
    if latitude.is_empty() || longitude.is_empty() {
        return None;
    }
    Some(if name.is_empty() {
        format!("{latitude}, {longitude}")
    } else {
        format!("{name} \u{b7} {latitude}, {longitude}")
    })
}

/// A text option of the plan, as it applies here.
fn option_text(plan: &OptionsPlan, key: &str) -> String {
    plan.fields()
        .find(|row| row.field.key == key)
        .and_then(|row| row.field.effective())
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned()
}

impl Shell {
    fn opt_weather_field(&mut self, cx: &mut Context<Self>) -> Entity<TextInput> {
        if let Some(input) = self.carve.options.weather.input.clone() {
            return input;
        }
        let input = cx.new(|cx| TextInput::new(cx).with_placeholder("Search for a city\u{2026}"));
        cx.subscribe(&input, |shell, input, event: &TextInputEvent, cx| {
            match event {
                TextInputEvent::Changed => {
                    let query = input.read(cx).value().trim().to_owned();
                    shell.opt_weather_search(query, cx);
                }
                // Enter takes the first place offered, once there is one.
                TextInputEvent::Submitted => {
                    let first = shell.carve.options.weather.places.first().cloned();
                    let target = shell.opt_weather_target();
                    if let (Some(first), Some(target)) = (first, target) {
                        shell.opt_weather_choose(&target, &first, cx);
                    }
                }
                TextInputEvent::Cancelled => {
                    input.update(cx, |input, cx| input.set_value("", cx));
                    shell.opt_weather_search(String::new(), cx);
                }
            }
        })
        .detach();
        self.carve.options.weather.input = Some(input.clone());
        input
    }

    /// Where the selection's Module writes.
    fn opt_weather_target(&self) -> Option<Target> {
        let selection = self.carve.selection();
        let scope = super::scope::current(&self.settings, selection);
        self.settings.options_plan(selection, scope).target
    }

    /// A moment after the last key, the core asks; a newer key has made this one pointless.
    fn opt_weather_search(&mut self, query: String, cx: &mut Context<Self>) {
        let ui = &mut self.carve.options.weather;
        ui.generation += 1;
        ui.note = None;
        let generation = ui.generation;
        if query.chars().count() < SEARCH_MIN_CHARS {
            ui.places.clear();
            ui.searching = false;
            cx.notify();
            return;
        }
        ui.searching = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let call = this.update(cx, |shell, _| {
                (shell.carve.options.weather.generation == generation).then(|| {
                    shell
                        .client
                        .call_with_timeout(SEARCH, json!({ "query": query }), SEARCH_WAIT)
                })
            });
            let Ok(Some(call)) = call else {
                return;
            };
            let answer = call.await;
            let _ = this.update(cx, |shell, cx| {
                let ui = &mut shell.carve.options.weather;
                if ui.generation != generation {
                    return;
                }
                ui.searching = false;
                match answer {
                    Ok(answer) => {
                        ui.places = places_of(&answer);
                        ui.note = ui.places.is_empty().then_some(Note::NothingFound);
                    }
                    Err(error) => {
                        eprintln!("[loof-settings] {SEARCH}: {error}");
                        ui.places.clear();
                        ui.note = Some(Note::SearchFailed);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `Use my location`: the core asks Windows.
    fn opt_weather_locate(&mut self, target: Target, cx: &mut Context<Self>) {
        let ui = &mut self.carve.options.weather;
        if ui.locating {
            return;
        }
        ui.locating = true;
        ui.note = None;
        cx.notify();
        let call = self
            .client
            .call_with_timeout(LOCATE, json!({}), LOCATE_WAIT);
        cx.spawn(async move |this, cx| {
            let answer = call.await;
            let _ = this.update(cx, |shell, cx| {
                shell.carve.options.weather.locating = false;
                match answer.as_ref().map(Located::from_value) {
                    Ok(Located::At {
                        latitude,
                        longitude,
                    }) => {
                        shell.opt_weather_write(&target, DETECTED_NAME, latitude, longitude, cx);
                    }
                    Ok(Located::Failure(LocateFailure::Denied)) => {
                        shell.carve.options.weather.note = Some(Note::LocationDenied);
                    }
                    Ok(Located::Failure(LocateFailure::Unavailable)) => {
                        shell.carve.options.weather.note = Some(Note::LocationUnavailable);
                    }
                    Err(error) => {
                        eprintln!("[loof-settings] {LOCATE}: {error}");
                        shell.carve.options.weather.note = Some(Note::LocationUnavailable);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn opt_weather_choose(&mut self, target: &Target, place: &Place, cx: &mut Context<Self>) {
        self.opt_weather_write(target, &place.name, place.latitude, place.longitude, cx);
        if let Some(input) = self.carve.options.weather.input.clone() {
            input.update(cx, |input, cx| input.set_value("", cx));
        }
    }

    fn opt_weather_write(
        &mut self,
        target: &Target,
        name: &str,
        latitude: f64,
        longitude: f64,
        cx: &mut Context<Self>,
    ) {
        for (key, value) in writes_of(name, latitude, longitude) {
            self.obj_write_field(target, key, Some(value), cx);
        }
        // An answer still on its way is for a search that is over.
        let ui = &mut self.carve.options.weather;
        ui.generation += 1;
        ui.searching = false;
        ui.places.clear();
        ui.note = None;
        cx.notify();
    }

    /// The tool, on the options of a Weather Module.
    pub(super) fn opt_weather_place(
        &mut self,
        t: &Tokens,
        plan: &OptionsPlan,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if plan.object.module_type_key() != Some("weather") {
            return None;
        }
        let target = plan.target.clone()?;
        let c = t.colors;
        let input = self.opt_weather_field(cx);
        let ui = self.carve.options.weather.clone();
        let locate = {
            let (entity, target) = (cx.entity(), target.clone());
            Button::new(
                "opt-weather-locate",
                if ui.locating {
                    "Locating\u{2026}"
                } else {
                    "Use my location"
                },
            )
            .small()
            .icon(Icon::Locate)
            .disabled(ui.locating)
            .tooltip("Ask Windows where this computer is")
            .on_click(move |_, cx| {
                let target = target.clone();
                entity.update(cx, |shell, cx| shell.opt_weather_locate(target, cx));
            })
        };
        let rows: Vec<AnyElement> = ui
            .places
            .iter()
            .enumerate()
            .map(|(index, place)| {
                let (chosen, target) = (place.clone(), target.clone());
                div()
                    .id(SharedString::from(format!("opt-weather-place-{index}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(t.spacing.control_height_sm))
                    .px(px(8.))
                    .rounded(px(t.radii.sm))
                    .cursor_pointer()
                    .hover(move |style| style.bg(c.control_bg_hover))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.opt_weather_choose(&target, &chosen, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ellipsis()
                            .text_size(px(t.typography.small))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_strong)
                            .child(SharedString::from(place.name.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ellipsis()
                            .text_size(px(t.typography.small))
                            .text_color(c.text_muted)
                            .child(SharedString::from(place.detail.clone())),
                    )
                    .into_any_element()
            })
            .collect();
        let muted = |text: String| {
            div()
                .text_size(px(t.typography.small))
                .text_color(c.text_muted)
                .child(SharedString::from(text))
                .into_any_element()
        };
        let waiting = (ui.searching && rows.is_empty()).then(|| muted("Searching\u{2026}".into()));
        let note = ui.note.map(|note| muted(note.text().to_owned()));
        let settings = (ui.note == Some(Note::LocationDenied)).then(|| {
            div()
                .flex()
                .child(
                    Button::new("opt-weather-privacy", "Open Windows location settings")
                        .small()
                        .ghost()
                        .trailing_icon(Icon::External)
                        .on_click(|_, _| open_location_settings()),
                )
                .into_any_element()
        });
        let current = current_text(
            &option_text(plan, "location_name"),
            &option_text(plan, "latitude"),
            &option_text(plan, "longitude"),
        )
        .unwrap_or_else(|| "No location yet".to_owned());
        Some(
            div()
                .id("opt-weather-place")
                .flex()
                .flex_col()
                .gap(px(t.spacing.xs))
                .child(
                    div()
                        .pt(px(10.))
                        .text_size(px(t.typography.label))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c.text_strong)
                        .child("Location"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(t.spacing.sm))
                        .child(div().flex_1().min_w_0().child(input))
                        .child(locate),
                )
                .children(waiting)
                .children(rows)
                .children(note)
                .children(settings)
                .child(muted(current))
                .child(credit(t, cx))
                .into_any_element(),
        )
    }
}

/// The page of Windows that shares the location with desktop apps.
fn open_location_settings() {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::w;
    // SAFETY: asks the shell to open a fixed address; it copies what it needs before returning.
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:privacy-location"),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Where the Module's data comes from, always under the place: the licenses of MET Norway
/// and GeoNames ask for it to be seen. `Licenses` opens their page in Settings.
fn credit(t: &Tokens, cx: &mut Context<Shell>) -> AnyElement {
    let entity = cx.entity();
    let link = loof_gpui_kit::link::colors(t);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .pt(px(t.spacing.sm))
        .text_size(px(t.typography.small))
        .text_color(t.colors.text_muted)
        .child("Forecasts by MET Norway \u{b7} Places from GeoNames, through Open-Meteo \u{b7}")
        .child(
            activatable_row(
                div()
                    .id("opt-weather-licenses")
                    .text_color(link.rest)
                    .underline()
                    .hover(move |style| style.text_color(link.hover)),
                t,
                move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.open_licenses_on(crate::licenses::WEATHER_COMPONENT, cx)
                    });
                },
            )
            .child("Licenses"),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_coordinates_of_the_weather_alone_have_no_row() {
        let weather = Object::module_type("weather");
        assert!(is_hidden(&weather, "latitude"));
        assert!(is_hidden(&weather, "longitude"));
        assert!(!is_hidden(&weather, "location_name"));
        assert!(!is_hidden(&Object::module_type("clock"), "latitude"));
    }

    #[test]
    fn a_place_writes_the_three_options_at_four_decimals() {
        let writes = writes_of("Lyon", 45.74906, 4.84789);
        assert_eq!(writes[0], ("location_name", json!("Lyon")));
        assert_eq!(writes[1], ("latitude", json!("45.7490")));
        assert_eq!(writes[2], ("longitude", json!("4.8478")));
    }

    #[test]
    fn the_current_place_needs_both_coordinates() {
        assert_eq!(
            current_text("Lyon", "45.7490", "4.8478").as_deref(),
            Some("Lyon \u{b7} 45.7490, 4.8478")
        );
        assert_eq!(
            current_text("", "45.7490", "4.8478").as_deref(),
            Some("45.7490, 4.8478")
        );
        assert_eq!(current_text("Lyon", "", "4.8478"), None);
    }
}
