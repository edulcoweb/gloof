//! The Flyout of the Bluetooth Module of the Bar. Its chip is in `../bluetooth.rs`.
//!
//! The switch of the radio in the header (the whole row is the control), then the paired devices,
//! the connected ones first, each with its icon, its state and its battery, and the Windows
//! Bluetooth & devices settings as the bottom action. Windows has no public way to connect or
//! disconnect a device, so a device's row leads to those settings too.
//!
//! Everything comes from the `bluetooth` topic: there is no detail and nothing to ask again.

use std::time::Duration;

use loof_ipc::bluetooth::{BluetoothDevice, BluetoothStatus, DeviceKind, OPEN_SETTINGS, Power};
use serde_json::{Value, json};

use crate::module_flyout::{Feed, Line, Parts, State};

/// Devices listed at most: a Flyout is not a device manager, and the settings have the rest.
const LISTED: usize = 8;
/// How long the switch shows the state that was asked for while the radio has not answered.
const SWITCHING: Duration = Duration::from_secs(4);

/// Whether a click on the chip opens this Flyout.
pub(super) fn has_flyout() -> bool {
    true
}

/// How often the open Flyout asks again for its detail; `None`: it has none.
pub(super) fn cadence() -> Option<Duration> {
    None
}

/// The state the switch shows: what was asked for until the radio says so (or `SWITCHING` is over),
/// then the radio's own.
fn shown_on(actual: bool, asked: Option<(bool, Duration)>) -> bool {
    match asked {
        Some((wanted, age)) if age < SWITCHING => wanted,
        _ => actual,
    }
}

/// The lines above the bottom action. `feed.value` is the last value of the `bluetooth` topic.
pub(super) fn lines(
    _parts: &Parts,
    _detail: Option<&Value>,
    feed: &Feed,
    state: &State,
) -> Vec<Line> {
    let status = feed
        .value
        .as_ref()
        .and_then(BluetoothStatus::from_payload)
        .unwrap_or_default();
    let asked = state.radio.map(|(wanted, at)| (wanted, at.elapsed()));
    build(&status, shown_on(status.is_on(), asked))
}

fn icon(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Headphones => "headphones",
        DeviceKind::Mouse => "mouse",
        DeviceKind::Keyboard => "keyboard",
        DeviceKind::Phone => "phone",
        DeviceKind::Computer => "computer",
        DeviceKind::Other => "other",
    }
}

/// What a device row says: connected with its battery, or not connected.
fn device_state(device: &BluetoothDevice) -> String {
    match (device.connected, device.battery) {
        (true, Some(battery)) => format!("Connected · {battery}%"),
        (true, None) => "Connected".to_owned(),
        (false, _) => "Not connected".to_owned(),
    }
}

/// The lines for `status`, the switch showing `on`.
fn build(status: &BluetoothStatus, on: bool) -> Vec<Line> {
    let mut lines = vec![Line::Switch {
        title: "Bluetooth",
        on,
        // A radio Windows holds off (a hardware switch, a policy) cannot be switched from here.
        enabled: status.power != Power::Disabled,
    }];
    if status.power == Power::Disabled {
        lines.push(Line::Message("Bluetooth is turned off by Windows."));
    } else if !on {
        lines.push(Line::Message("Bluetooth is off."));
    } else if status.devices.is_empty() {
        lines.push(Line::Message("No paired devices."));
    } else {
        lines.push(Line::Caption("Paired devices"));
        for (index, device) in status.devices.iter().take(LISTED).enumerate() {
            lines.push(Line::Device {
                index,
                icon: icon(device.kind),
                name: device.name.clone(),
                // The dot says it, a radio that is going off says nothing is connected.
                connected: device.connected && status.is_on(),
                state: if status.is_on() {
                    device_state(device)
                } else {
                    "Not connected".to_owned()
                },
            });
        }
    }
    lines
}

/// The bottom action: the Windows Bluetooth & devices settings.
pub(super) fn action(_parts: &Parts, _detail: Option<&Value>, _feed: &Feed) -> Option<Line> {
    Some(settings())
}

fn settings() -> Line {
    Line::Action {
        label: "Bluetooth & devices",
        method: OPEN_SETTINGS,
        params: json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(
        name: &str,
        kind: DeviceKind,
        connected: bool,
        battery: Option<u8>,
    ) -> BluetoothDevice {
        BluetoothDevice {
            id: name.to_lowercase(),
            name: name.into(),
            kind,
            connected,
            battery,
        }
    }

    fn status(power: Power, devices: Vec<BluetoothDevice>) -> BluetoothStatus {
        BluetoothStatus {
            present: true,
            power,
            devices,
        }
    }

    fn row(index: usize, icon: &'static str, name: &str, connected: bool, state: &str) -> Line {
        Line::Device {
            index,
            icon,
            name: name.into(),
            connected,
            state: state.into(),
        }
    }

    #[test]
    fn the_paired_devices_are_listed_with_their_state_and_battery() {
        let status = status(
            Power::On,
            vec![
                device("WH-1000XM4", DeviceKind::Headphones, true, Some(82)),
                device("Travel Mouse", DeviceKind::Mouse, true, None),
                device("Phone", DeviceKind::Phone, false, None),
            ],
        );
        assert_eq!(
            build(&status, true),
            vec![
                Line::Switch {
                    title: "Bluetooth",
                    on: true,
                    enabled: true
                },
                Line::Caption("Paired devices"),
                row(0, "headphones", "WH-1000XM4", true, "Connected · 82%"),
                row(1, "mouse", "Travel Mouse", true, "Connected"),
                row(2, "phone", "Phone", false, "Not connected"),
            ]
        );
    }

    #[test]
    fn an_off_radio_says_so_and_lists_nothing() {
        let status = status(
            Power::Off,
            vec![device("Phone", DeviceKind::Phone, true, None)],
        );
        assert_eq!(
            build(&status, false),
            vec![
                Line::Switch {
                    title: "Bluetooth",
                    on: false,
                    enabled: true
                },
                Line::Message("Bluetooth is off."),
            ]
        );
    }

    #[test]
    fn a_radio_windows_holds_off_has_a_switch_that_does_nothing() {
        let lines = build(&status(Power::Disabled, Vec::new()), false);
        assert_eq!(
            lines[0],
            Line::Switch {
                title: "Bluetooth",
                on: false,
                enabled: false
            }
        );
        assert_eq!(
            lines[1],
            Line::Message("Bluetooth is turned off by Windows.")
        );
    }

    #[test]
    fn an_on_radio_without_a_paired_device_says_so() {
        let lines = build(&status(Power::On, Vec::new()), true);
        assert_eq!(lines[1], Line::Message("No paired devices."));
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn a_switch_just_pressed_shows_what_was_asked_until_the_radio_answers() {
        // Asked for on, the radio still says off: the switch is already on.
        assert!(shown_on(false, Some((true, Duration::from_millis(500)))));
        // The radio agreed.
        assert!(shown_on(true, Some((true, Duration::from_secs(1)))));
        // The request was lost: after the delay the radio's word wins.
        assert!(!shown_on(false, Some((true, SWITCHING))));
        assert!(!shown_on(false, None));
        // While the radio goes off, no device is shown connected.
        let status = status(
            Power::On,
            vec![device("Phone", DeviceKind::Phone, true, Some(50))],
        );
        let lines = build(&status, false);
        assert_eq!(lines[1], Line::Message("Bluetooth is off."));
    }

    #[test]
    fn a_long_list_is_cut_where_the_settings_take_over() {
        let devices = (0..12)
            .map(|n| device(&format!("D{n}"), DeviceKind::Other, false, None))
            .collect();
        let lines = build(&status(Power::On, devices), true);
        assert_eq!(lines.len(), 2 + LISTED);
    }

    #[test]
    fn the_action_opens_the_windows_settings() {
        assert_eq!(
            settings(),
            Line::Action {
                label: "Bluetooth & devices",
                method: OPEN_SETTINGS,
                params: json!({}),
            }
        );
    }
    /// The Flyout in three states (the devices, the radio off, no paired device) under a shipped
    /// Theme, written to `<target>/captures-theme/<theme>/bluetooth-flyout-<state>.png`. GPUI runs
    /// one application per process: one Theme per run, `LOOF_THEME_CAPTURE_ONLY=<id>`.
    #[test]
    #[ignore = "opens GPUI windows outside every screen and reads their own swap chains"]
    fn theme_captures_of_the_bluetooth_flyout() {
        use crate::module_flyout::capture::{Hosted, park};
        use crate::module_flyout::{Content, ModuleFlyout, WIDTH};
        use gpui::{
            AppContext, Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind,
            WindowOptions, px,
        };
        use loof_ipc::module_detail::DetailModule;
        use std::time::{Duration, Instant};

        let themes = crate::theme_captures::themes();
        assert_eq!(
            themes.len(),
            1,
            "one Theme per run: LOOF_THEME_CAPTURE_ONLY=<id>"
        );
        let (theme, values) = themes.into_iter().next().expect("a Theme");
        crate::popup_theme::set_style(&crate::theme_captures::style(
            loof_style::popup::tokens(),
            &values,
        ));
        let dir = std::env::var_os("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target")
            })
            .join("captures-theme")
            .join(theme);
        std::fs::create_dir_all(&dir).expect("output folder");
        let devices = json!([
            { "id": "a", "name": "CMF Buds Pro 2", "kind": "headphones", "connected": true, "battery": 82 },
            { "id": "b", "name": "Travel Mouse", "kind": "mouse", "connected": true },
            { "id": "c", "name": "Phone", "kind": "phone", "connected": false },
            { "id": "d", "name": "K3 Keyboard", "kind": "keyboard", "connected": false }
        ]);
        let states: Vec<(&str, Value)> = vec![
            (
                "devices",
                json!({ "present": true, "power": "on", "devices": devices }),
            ),
            (
                "off",
                json!({ "present": true, "power": "off", "devices": [] }),
            ),
            (
                "empty",
                json!({ "present": true, "power": "on", "devices": [] }),
            ),
        ];
        let expected = states.len();
        let written = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let done = written.clone();
        Application::new().run(move |cx| {
            let registration = loof_gpui_kit::presentation::register().expect("presentation");
            std::mem::forget(registration);
            let mut windows = Vec::new();
            for (state, payload) in states {
                let (commands, core) = std::sync::mpsc::channel();
                std::mem::forget(core);
                let bar = cx.new(|cx| {
                    let mut bar = crate::bar::Bar::new(
                        loof_ipc::SurfaceId::new_public("bar").expect("surface id"),
                        std::path::PathBuf::new(),
                        commands.clone(),
                        false,
                    );
                    bar.configure(
                        &json!({ "edge": "top", "end": [{ "type": "bluetooth" }] }),
                        true,
                        cx,
                    );
                    bar.feed_at("bluetooth", payload, Instant::now());
                    bar
                });
                let parts = Parts {
                    module: DetailModule::Bluetooth,
                    owner: "test".into(),
                    anchor: crate::popup::Anchor {
                        span: (px(0.), px(24.)),
                        edge: px(0.),
                        side: crate::args::Edge::Top,
                        screen: Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1920.), px(1080.)),
                        ),
                        work: Bounds::new(
                            gpui::point(px(0.), px(0.)),
                            gpui::size(px(1920.), px(1080.)),
                        ),
                    },
                    source: crate::module_flyout::Source::Bar(bar.downgrade()),
                    commands,
                    resource_monitor: false,
                    icons: Default::default(),
                    warn: loof_style::Rgba::new(0.9, 0.4, 0.4, 1.),
                    options: json!({}),
                };
                // The Bar belongs to its surface in the shell; here the test keeps it alive.
                std::mem::forget(bar);
                let feed = Feed::read(&parts, cx);
                let height = Content::of(&parts, None, &feed, &State::default()).height();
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
                            window_background: WindowBackgroundAppearance::Transparent,
                            ..Default::default()
                        },
                        |_, cx| {
                            let flyout = cx.new(|cx| ModuleFlyout::new(1, parts, None, height, cx));
                            cx.new(|_| Hosted(flyout.into()))
                        },
                    )
                    .expect("window");
                windows.push((
                    handle,
                    height,
                    dir.join(format!("bluetooth-flyout-{state}.png")),
                ));
            }
            cx.spawn(async move |cx| {
                for _ in 0..2 {
                    for (handle, height, _) in &windows {
                        let _ = handle.update(cx, |_, window, _| park(window, (WIDTH, *height)));
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                for (handle, _, path) in &windows {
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
