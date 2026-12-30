//! The Bluetooth Module of the Bar: its chip. Its Flyout is in `flyouts/bluetooth.rs`.
//!
//! The chip is the Bluetooth rune alone when the radio is off (struck through, muted), on, or on
//! with a device connected (between two dots). With `battery = true` and a connected device that
//! reports one, it adds the battery glyph and the percentage of the device that has the least; the
//! glyph warns at 20 % or less and the figure keeps the text colour. The figure sits in a box as
//! wide as `100%`, measured by the real font, like the GPU chip's.
//!
//! The chip draws nothing on a computer without a Bluetooth radio, nor with `show = "connected"`
//! while no device is connected. A click opens the Flyout, or the Windows Bluetooth & devices
//! settings with `click = "tool"`, where a right click opens the Flyout.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use loof_ipc::bluetooth::{BluetoothStatus, OPEN_SETTINGS, TOPIC, is_low};
use serde_json::{Value, json};

use super::Kind;
use crate::bar::{Bar, RESOURCE_ICON, Reaction};
use crate::bar_theme::ChipKind;

/// The widest percentage the figure's box keeps room for.
const WIDEST_PERCENT: &str = "100%";

/// The options of a Bluetooth Module, as its declaration gives them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Options {
    /// `click = "tool"`: Windows settings on a click, the Flyout on a right click.
    pub tool: bool,
    /// `show = "always"` (the default); `connected`: only while a device is connected.
    pub always: bool,
    /// `battery = true` (the default).
    pub battery: bool,
}

impl Options {
    pub(crate) fn parse(options: &Value) -> Self {
        let text = |key: &str| options.get(key).and_then(Value::as_str);
        Self {
            tool: text("click") == Some("tool"),
            always: text("show") != Some("connected"),
            battery: options.get("battery").and_then(Value::as_bool) != Some(false),
        }
    }

    /// Whether the chip is on the Bar for `status`.
    pub(crate) fn shows(&self, status: &BluetoothStatus) -> bool {
        status.present && (self.always || status.any_connected())
    }

    /// The battery the chip shows: the lowest of the connected devices, when asked for.
    pub(crate) fn battery_of(&self, status: &BluetoothStatus) -> Option<u8> {
        self.battery.then(|| status.lowest_battery()).flatten()
    }
}

/// A chip answers every click: the Flyout, or the settings (and the Flyout on a right click).
pub(super) fn reaction(_options: &Value) -> Reaction {
    Reaction::Control
}

impl Bar {
    /// The chip of the Module at `id`; `None` draws nothing. The last value of the `bluetooth` topic
    /// is `self.values["bluetooth"]`.
    pub(super) fn bluetooth_chip(
        &mut self,
        options: &Value,
        id: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let options = Options::parse(options);
        let status = self
            .values
            .get(TOPIC)
            .and_then(BluetoothStatus::from_payload)?;
        if !options.shows(&status) {
            return None;
        }
        // Off is muted; on and connected are the text colour.
        let ink = if status.is_on() {
            self.theme.text
        } else {
            self.theme.muted
        };
        let ink = self.theme.icon_inks.ink(ChipKind::Bluetooth, ink);
        let mut chip = div()
            .id(SharedString::from(id.clone()))
            .flex()
            .items_center()
            .gap(px(6.))
            .map(|chip| self.control(Some(ChipKind::Bluetooth)).apply(chip))
            .child(
                self.windy(
                    gpui::img(crate::glyphs::bluetooth(
                        !status.is_on(),
                        status.any_connected(),
                        ink,
                        RESOURCE_ICON,
                        scale,
                    ))
                    .flex_none()
                    .size(px(RESOURCE_ICON)),
                ),
            );
        if let Some(battery) = options.battery_of(&status) {
            let glyph = &self.theme.bluetooth_battery;
            let color = if is_low(battery) {
                self.theme.badge
            } else {
                glyph.color
            };
            chip = chip
                .child(
                    self.windy(
                        gpui::img(crate::glyphs::bluetooth_battery(
                            battery, color, glyph.size, scale,
                        ))
                        .flex_none()
                        .w(px(glyph.size))
                        .h(px(glyph.size * 10. / 18.)),
                    ),
                )
                .child(super::gpu::fixed(
                    format!("{battery}%"),
                    WIDEST_PERCENT,
                    crate::dock_theme::color(self.theme.text),
                ));
        }
        let direct = (OPEN_SETTINGS, json!({}));
        let chip = self.module_click(chip, &id, TOPIC, false, direct, cx);
        Some(if options.tool {
            self.open_on_right_click(chip, &id, Kind::Bluetooth, cx)
                .into_any_element()
        } else {
            chip.into_any_element()
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use loof_ipc::bluetooth::{BluetoothDevice, Power};
    use serde_json::json;

    use super::*;

    fn status(power: Power, devices: &[(bool, Option<u8>)]) -> BluetoothStatus {
        BluetoothStatus {
            present: true,
            power,
            devices: devices
                .iter()
                .map(|(connected, battery)| BluetoothDevice {
                    name: "Buds".into(),
                    connected: *connected,
                    battery: *battery,
                    ..BluetoothDevice::default()
                })
                .collect(),
        }
    }

    #[test]
    fn the_options_default_to_an_always_shown_chip_with_its_battery() {
        let options = Options::parse(&Value::Null);
        assert_eq!(
            options,
            Options {
                tool: false,
                always: true,
                battery: true
            }
        );
        let set = Options::parse(&json!({
            "click": "tool", "show": "connected", "battery": false
        }));
        assert!(set.tool && !set.always && !set.battery);
        // A bad value falls back.
        let bad = Options::parse(&json!({ "click": 1, "show": "never", "battery": "no" }));
        assert_eq!(bad, options);
    }

    #[test]
    fn the_chip_is_hidden_without_a_radio_and_by_show_connected() {
        let always = Options::parse(&json!({}));
        let connected = Options::parse(&json!({ "show": "connected" }));
        let none = BluetoothStatus::default();
        assert!(!always.shows(&none) && !connected.shows(&none));
        let off = status(Power::Off, &[(true, None)]);
        assert!(always.shows(&off));
        // Nothing is connected while the radio is off.
        assert!(!connected.shows(&off));
        assert!(!connected.shows(&status(Power::On, &[(false, None)])));
        assert!(connected.shows(&status(Power::On, &[(true, None)])));
    }

    #[test]
    fn the_chip_shows_the_lowest_battery_only_when_asked_for() {
        let on = status(Power::On, &[(true, Some(82)), (true, Some(12))]);
        assert_eq!(Options::parse(&json!({})).battery_of(&on), Some(12));
        assert_eq!(
            Options::parse(&json!({ "battery": false })).battery_of(&on),
            None
        );
        assert_eq!(
            Options::parse(&json!({})).battery_of(&status(Power::On, &[(true, None)])),
            None
        );
    }

    /// The `bluetooth` payload the captures feed.
    pub(crate) fn sample(power: &str, devices: Value) -> Value {
        json!({ "present": true, "power": power, "devices": devices })
    }
    /// The chip in its states, under both shipped Themes, written to
    /// `<target>/captures-theme/<theme>/bluetooth-chip-<state>.png`: off, on with nothing
    /// connected, a device connected, with its battery, and with a low battery.
    /// `LOOF_THEME_CAPTURE_ONLY=<id>` keeps one Theme.
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_bluetooth_chip() {
        use gpui::{
            AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions,
        };
        use std::time::{Duration, Instant};

        const SIZE: (f32, f32) = (150., 36.);
        let buds = |battery: Value| {
            json!([{ "id": "a", "name": "CMF Buds Pro 2", "kind": "headphones",
                "connected": true, "battery": battery }])
        };
        let states: Vec<(&str, Value)> = vec![
            ("off", sample("off", json!([]))),
            ("on", sample("on", json!([]))),
            ("connected", sample("on", buds(Value::Null))),
            ("battery", sample("on", buds(json!(82)))),
            ("low", sample("on", buds(json!(12)))),
        ];
        let mut shots = Vec::new();
        for (theme, values) in crate::theme_captures::themes() {
            let style = crate::theme_captures::style(
                &[loof_style::bar::tokens(), loof_style::systray::drag()].concat(),
                &values,
            );
            for (state, payload) in &states {
                shots.push((
                    super::super::gpu::tests::captures_dir(theme)
                        .join(format!("bluetooth-chip-{state}.png")),
                    payload.clone(),
                    style.clone(),
                ));
            }
        }
        let expected = shots.len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (path, payload, style) in shots {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let handle = cx
                    .open_window(
                        WindowOptions {
                            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                                gpui::point(px(0.), px(0.)),
                                gpui::size(px(1.), px(1.)),
                            ))),
                            titlebar: None,
                            focus: false,
                            show: false,
                            kind: WindowKind::PopUp,
                            is_movable: false,
                            is_resizable: false,
                            window_background: WindowBackgroundAppearance::Opaque,
                            ..Default::default()
                        },
                        |_, cx| {
                            cx.new(|cx| {
                                let mut bar = Bar::new(
                                    loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                                    std::path::PathBuf::new(),
                                    commands,
                                    false,
                                );
                                bar.set_style(&style, true);
                                bar.without_material();
                                bar.configure(
                                    &json!({ "edge": "top", "end": [{ "type": "bluetooth" }] }),
                                    true,
                                    cx,
                                );
                                bar.feed_at(TOPIC, payload, Instant::now());
                                bar
                            })
                        },
                    )
                    .expect("window");
                windows.push((handle, path));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, _) in &windows {
                        let _ = handle.update(cx, |_, window, _| {
                            crate::module_flyout::capture::park(window, SIZE)
                        });
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, path) in &windows {
                    match loof_gpui_kit::capture::capture_to(*handle, cx, path).await {
                        Ok(()) => done.borrow_mut().push(path.clone()),
                        Err(error) => eprintln!("[capture] {}: {error}", path.display()),
                    }
                }
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });
        for path in written.borrow().iter() {
            eprintln!("[capture] {}", path.display());
        }
        assert_eq!(written.borrow().len(), expected, "a capture failed");
    }
}
