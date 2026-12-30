//! What the Brightness Module knows of the screens, with nothing from Windows in it: the table of
//! screens and their levels, the way a WMI panel is matched to a screen, the conversion between a
//! percentage and the range of a monitor, and the queue of writes (last value wins).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use loof_ipc::brightness::{BrightnessDisplay, BrightnessStatus};

/// The name the Flyout gives the panel of a laptop.
pub(super) const BUILT_IN: &str = "Built-in display";

/// How long a write waits for the ones that follow it before it is made: a slider that is dragged
/// sends a value every few tens of milliseconds, a monitor takes 50 to 100 ms to take one.
/// The wait is counted from the first value of a series and not renewed, so that a long drag is
/// followed on screen, and the last value of the series is the one that is written.
pub(super) const DEBOUNCE: Duration = Duration::from_millis(150);

/// Left, top, width, height of a screen in the virtual desktop.
pub(super) type Bounds = (i32, i32, i32, i32);

/// A screen of the desktop, as the system lists it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Screen {
    /// The GDI name, `\\.\DISPLAY2`.
    pub device: String,
    pub physical_id: Option<String>,
    pub primary: bool,
    /// The name in the EDID of the screen, when it has one.
    pub friendly_name: Option<String>,
    /// The identity of the monitor in the device tree, normalised by [`monitor_key`]: what a WMI
    /// instance name is compared with.
    pub key: String,
    /// The rectangle in the virtual desktop; only used to see that the layout changed.
    pub bounds: Bounds,
}

/// What is known of the level of a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Level {
    /// Adjustable as far as is known, not read yet.
    Reading,
    Known(u8),
    /// The system does not let this screen be dimmed (no WMI level, no DDC/CI answer).
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub screen: Screen,
    /// The WMI instance of the panel, when the screen is a laptop's own.
    pub instance: Option<String>,
    pub level: Level,
}

impl Row {
    fn display(&self) -> BrightnessDisplay {
        let internal = self.instance.is_some();
        BrightnessDisplay {
            device: self.screen.device.clone(),
            physical_id: self.screen.physical_id.clone(),
            primary: self.screen.primary,
            name: name_of(&self.screen, internal),
            internal,
            adjustable: self.level != Level::Unsupported,
            percent: match self.level {
                Level::Known(percent) => Some(percent),
                Level::Reading | Level::Unsupported => None,
            },
        }
    }
}

/// How the Flyout names a screen: `Built-in display`, the name in its EDID, else `Display 2`.
pub(super) fn name_of(screen: &Screen, internal: bool) -> String {
    if internal {
        return BUILT_IN.to_owned();
    }
    if let Some(name) = screen
        .friendly_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return name.to_owned();
    }
    let number: String = screen
        .device
        .to_ascii_uppercase()
        .rsplit("DISPLAY")
        .next()
        .unwrap_or_default()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    if number.is_empty() {
        "Display".to_owned()
    } else {
        format!("Display {number}")
    }
}

/// The identity of a monitor as WMI writes it in `InstanceName` (`DISPLAY\BOE0A3F\4&2a5&0&UID265988_0`)
/// and as the device interface of a screen carries it (`\\?\DISPLAY#BOE0A3F#4&2a5&0&UID265988#{e6f0...}`),
/// both reduced to `DISPLAY\BOE0A3F\4&2A5&0&UID265988`.
pub(super) fn monitor_key(name: &str) -> String {
    let mut name = name.trim().trim_start_matches(r"\\?\").to_owned();
    if let Some(guid) = name.find("#{") {
        name.truncate(guid);
    }
    let name = name.replace('#', r"\");
    // WMI's instances end with the index of the panel, `_0`.
    let name = match name.rsplit_once("_") {
        Some((head, tail))
            if !tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            head.to_owned()
        }
        _ => name,
    };
    name.to_ascii_uppercase()
}

/// The percentage of a monitor's reading in its own range (`min..=max`, DDC/CI's brightness is a
/// value of the monitor's choosing, often 0 to 100 but not always). `None` for an empty range.
pub(super) fn percent_of(min: u32, current: u32, max: u32) -> Option<u8> {
    if max <= min {
        return None;
    }
    let current = current.clamp(min, max);
    let span = u64::from(max - min);
    Some(((u64::from(current - min) * 100 + span / 2) / span) as u8)
}

/// The value of a monitor's range for `percent`.
pub(super) fn raw_of(percent: u8, min: u32, max: u32) -> u32 {
    if max <= min {
        return min;
    }
    let span = u64::from(max - min);
    min + ((u64::from(percent.min(100)) * span + 50) / 100) as u32
}

/// The screens, their kind and their level.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Table {
    rows: Vec<Row>,
}

impl Table {
    #[cfg(test)]
    pub(super) fn screens(&self) -> Vec<Screen> {
        self.rows.iter().map(|row| row.screen.clone()).collect()
    }

    /// Whether `screens` is not the layout this table was made for.
    pub(super) fn differs(&self, screens: &[(String, Bounds)]) -> bool {
        self.rows.len() != screens.len()
            || self
                .rows
                .iter()
                .zip(screens)
                .any(|(row, (device, bounds))| {
                    row.screen.device != *device || row.screen.bounds != *bounds
                })
    }

    /// A new layout: the screens `screens`, the panels of this computer with their levels
    /// (`instance`, percent). A screen keeps the level it had when it is the same screen; one that
    /// matches a panel takes the panel's.
    pub(super) fn rebuild(&mut self, screens: Vec<Screen>, panels: &[(String, u8)]) {
        let before: HashMap<String, Level> = self
            .rows
            .iter()
            .map(|row| (row.screen.device.clone(), row.level))
            .collect();
        self.rows = screens
            .into_iter()
            .map(|screen| {
                let panel = panels.iter().find(|(instance, _)| {
                    !screen.key.is_empty() && monitor_key(instance) == screen.key
                });
                let (instance, level) = match panel {
                    Some((instance, percent)) => (Some(instance.clone()), Level::Known(*percent)),
                    None => (
                        None,
                        // A level that was read stays; one that failed is tried again once the
                        // layout changes (a cable plugged back in).
                        match before.get(&screen.device) {
                            Some(Level::Known(percent)) => Level::Known(*percent),
                            _ => Level::Reading,
                        },
                    ),
                };
                Row {
                    screen,
                    instance,
                    level,
                }
            })
            .collect();
    }

    /// The panels' new levels, from WMI. Returns whether anything changed.
    pub(super) fn set_panels(&mut self, panels: &[(String, u8)]) -> bool {
        let mut changed = false;
        for row in &mut self.rows {
            let Some(instance) = &row.instance else {
                continue;
            };
            if let Some((_, percent)) = panels.iter().find(|(name, _)| name == instance) {
                let level = Level::Known(*percent);
                changed |= std::mem::replace(&mut row.level, level) != level;
            }
        }
        changed
    }

    /// The answer of DDC/CI for an external screen: `None`, the monitor does not talk DDC/CI.
    pub(super) fn set_external(&mut self, device: &str, percent: Option<u8>) -> bool {
        let Some(row) = self
            .rows
            .iter_mut()
            .find(|row| row.instance.is_none() && row.screen.device == device)
        else {
            return false;
        };
        // A monitor that stays silent once it has answered is busy, not unable: what was read stays.
        let level = match (percent, row.level) {
            (Some(percent), _) => Level::Known(percent),
            (None, Level::Known(known)) => Level::Known(known),
            (None, _) => Level::Unsupported,
        };
        std::mem::replace(&mut row.level, level) != level
    }

    /// The external screens whose level has not been read.
    pub(super) fn unread_externals(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|row| row.instance.is_none() && row.level == Level::Reading)
            .map(|row| row.screen.device.clone())
            .collect()
    }

    /// Every external screen that may answer, whether read or not (what the Flyout reads again).
    pub(super) fn externals(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|row| row.instance.is_none() && row.level != Level::Unsupported)
            .map(|row| row.screen.device.clone())
            .collect()
    }

    pub(super) fn row(&self, device: &str) -> Option<&Row> {
        self.rows
            .iter()
            .find(|row| row.screen.device.eq_ignore_ascii_case(device))
    }

    /// The level of an adjustable screen that has been read.
    pub(super) fn percent(&self, device: &str) -> Option<u8> {
        match self.row(device)?.level {
            Level::Known(percent) => Some(percent),
            Level::Reading | Level::Unsupported => None,
        }
    }

    /// A level that was asked for, shown at once; the write follows. `false` for a screen that
    /// cannot be dimmed or is not there.
    pub(super) fn target(&mut self, device: &str, percent: u8) -> bool {
        match self
            .rows
            .iter_mut()
            .find(|row| row.screen.device.eq_ignore_ascii_case(device))
        {
            Some(row) if row.level != Level::Unsupported => {
                row.level = Level::Known(percent);
                true
            }
            _ => false,
        }
    }

    pub(super) fn status(&self) -> BrightnessStatus {
        BrightnessStatus {
            displays: self.rows.iter().map(Row::display).collect(),
        }
    }
}

/// The writes that wait for their turn: one value per screen, the last one asked for.
#[derive(Debug, Default)]
pub(super) struct Pending {
    waiting: HashMap<String, (u8, Instant)>,
}

impl Pending {
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Asks for `percent` on `device`. The wait of a series starts with its first value.
    pub(super) fn request(&mut self, device: &str, percent: u8, now: Instant) {
        self.waiting
            .entry(device.to_owned())
            .and_modify(|(value, _)| *value = percent)
            .or_insert((percent, now + DEBOUNCE));
    }

    /// The writes that are due at `now`, each removed from the queue.
    pub(super) fn take_due(&mut self, now: Instant) -> Vec<(String, u8)> {
        let due: Vec<String> = self
            .waiting
            .iter()
            .filter(|(_, (_, at))| *at <= now)
            .map(|(device, _)| device.clone())
            .collect();
        let mut writes: Vec<(String, u8)> = due
            .into_iter()
            .filter_map(|device| {
                let (percent, _) = self.waiting.remove(&device)?;
                Some((device, percent))
            })
            .collect();
        writes.sort();
        writes
    }

    /// How long until the first write is due; `None` with an empty queue.
    pub(super) fn next_due(&self, now: Instant) -> Option<Duration> {
        self.waiting
            .values()
            .map(|(_, at)| at.saturating_duration_since(now))
            .min()
    }

    /// The value waiting for `device`, which is what a step is relative to.
    pub(super) fn value(&self, device: &str) -> Option<u8> {
        self.waiting.get(device).map(|(percent, _)| *percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(device: &str, key: &str, primary: bool) -> Screen {
        Screen {
            device: device.into(),
            key: key.into(),
            primary,
            ..Screen::default()
        }
    }

    const PANEL: &str = r"DISPLAY\BOE0A3F\4&2a5&0&UID265988_0";

    #[test]
    fn a_wmi_instance_and_a_device_interface_name_the_same_monitor() {
        let interface =
            r"\\?\DISPLAY#BOE0A3F#4&2a5&0&UID265988#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(monitor_key(PANEL), r"DISPLAY\BOE0A3F\4&2A5&0&UID265988");
        assert_eq!(monitor_key(interface), monitor_key(PANEL));
        // The index at the end of an instance is not part of the identity, an id that is not
        // numbered is left alone.
        assert_eq!(
            monitor_key(r"DISPLAY\DEL4056\5&1&0&UID4353"),
            r"DISPLAY\DEL4056\5&1&0&UID4353"
        );
        assert_ne!(
            monitor_key(r"DISPLAY\DEL4056\5&1&0&UID4353_0"),
            monitor_key(PANEL)
        );
        assert_eq!(monitor_key(""), "");
    }

    #[test]
    fn a_screen_is_named_by_its_panel_then_its_edid_then_its_number() {
        let mut screen = screen(r"\\.\DISPLAY12", "", false);
        assert_eq!(name_of(&screen, true), BUILT_IN);
        assert_eq!(name_of(&screen, false), "Display 12");
        screen.friendly_name = Some("  LG HDR 4K ".into());
        assert_eq!(name_of(&screen, false), "LG HDR 4K");
        screen.friendly_name = Some("   ".into());
        assert_eq!(name_of(&screen, false), "Display 12");
        screen.device = "weird".into();
        assert_eq!(name_of(&screen, false), "Display");
    }

    #[test]
    fn a_monitors_own_range_is_read_and_written_as_a_percentage() {
        assert_eq!(percent_of(0, 70, 100), Some(70));
        assert_eq!(percent_of(0, 0, 100), Some(0));
        assert_eq!(percent_of(0, 100, 100), Some(100));
        assert_eq!(percent_of(5, 5, 5), None);
        // A monitor whose scale is 0..=255, or one that does not start at 0.
        assert_eq!(percent_of(0, 128, 255), Some(50));
        assert_eq!(percent_of(20, 60, 100), Some(50));
        // A reading outside its range is brought back into it.
        assert_eq!(percent_of(20, 10, 100), Some(0));
        assert_eq!(percent_of(0, 300, 100), Some(100));
        assert_eq!(raw_of(50, 0, 255), 128);
        assert_eq!(raw_of(0, 20, 100), 20);
        assert_eq!(raw_of(100, 20, 100), 100);
        assert_eq!(raw_of(250, 0, 100), 100);
        assert_eq!(raw_of(40, 7, 7), 7);
        // What is written reads back as what was asked.
        for percent in 0..=100 {
            for (min, max) in [(0, 100), (0, 255), (20, 100), (0, 10)] {
                let back = percent_of(min, raw_of(percent, min, max), max).unwrap();
                let slack = (100 / (max - min)).max(1) as u8;
                assert!(
                    back.abs_diff(percent) <= slack,
                    "{percent} on {min}..{max}: {back}"
                );
            }
        }
    }

    #[test]
    fn a_panel_is_matched_to_its_screen_and_the_other_screens_are_still_to_read() {
        let mut table = Table::default();
        table.rebuild(
            vec![
                screen(r"\\.\DISPLAY1", r"DISPLAY\BOE0A3F\4&2A5&0&UID265988", true),
                screen(r"\\.\DISPLAY2", r"DISPLAY\DEL4056\5&1&0&UID4353", false),
            ],
            &[(PANEL.to_owned(), 70)],
        );
        let status = table.status();
        assert!(status.displays[0].internal && status.displays[0].adjustable);
        assert_eq!(status.displays[0].percent, Some(70));
        assert_eq!(status.displays[0].name, BUILT_IN);
        assert!(!status.displays[1].internal);
        assert!(status.displays[1].adjustable);
        assert_eq!(status.displays[1].percent, None);
        assert_eq!(table.unread_externals(), [r"\\.\DISPLAY2"]);
        assert_eq!(table.externals(), [r"\\.\DISPLAY2"]);
    }

    #[test]
    fn a_screen_that_does_not_answer_is_not_adjustable_and_is_counted() {
        let mut table = Table::default();
        table.rebuild(
            vec![
                screen(r"\\.\DISPLAY1", "A", true),
                screen(r"\\.\DISPLAY2", "B", false),
            ],
            &[],
        );
        assert!(table.set_external(r"\\.\DISPLAY1", Some(35)));
        assert!(table.set_external(r"\\.\DISPLAY2", None));
        // The same answer again is no news.
        assert!(!table.set_external(r"\\.\DISPLAY2", None));
        let status = table.status();
        assert_eq!(status.adjustable().count(), 1);
        assert_eq!(status.unadjustable(), 1);
        assert_eq!(table.percent(r"\\.\DISPLAY1"), Some(35));
        assert_eq!(table.percent(r"\\.\DISPLAY2"), None);
        assert!(table.unread_externals().is_empty());
        assert_eq!(table.externals(), [r"\\.\DISPLAY1"]);
        // A screen that cannot be dimmed takes no target.
        assert!(!table.target(r"\\.\DISPLAY2", 10));
        assert!(!table.target(r"\\.\DISPLAY9", 10));
        assert!(table.target(r"\\.\display1", 10));
        assert_eq!(table.percent(r"\\.\DISPLAY1"), Some(10));
    }

    #[test]
    fn the_levels_read_before_a_new_layout_are_kept_for_the_screens_that_stay() {
        let mut table = Table::default();
        table.rebuild(
            vec![
                screen(r"\\.\DISPLAY1", "A", true),
                screen(r"\\.\DISPLAY2", "B", false),
            ],
            &[],
        );
        table.set_external(r"\\.\DISPLAY1", Some(35));
        table.set_external(r"\\.\DISPLAY2", None);
        table.rebuild(
            vec![
                screen(r"\\.\DISPLAY1", "A", true),
                screen(r"\\.\DISPLAY2", "B", false),
                screen(r"\\.\DISPLAY3", "C", false),
            ],
            &[],
        );
        assert_eq!(table.percent(r"\\.\DISPLAY1"), Some(35));
        // A screen that did not answer is asked again, and so is the new one.
        assert_eq!(table.unread_externals(), [r"\\.\DISPLAY2", r"\\.\DISPLAY3"]);
        // The layout check only compares the devices and their rectangles.
        let layout: Vec<(String, Bounds)> = table
            .screens()
            .into_iter()
            .map(|screen| (screen.device, screen.bounds))
            .collect();
        assert!(!table.differs(&layout));
        assert!(table.differs(&layout[..2]));
        let mut moved = layout.clone();
        moved[1].1 = (1920, 0, 1280, 720);
        assert!(table.differs(&moved));
    }

    #[test]
    fn an_event_of_wmi_moves_the_level_of_the_panel_only() {
        let mut table = Table::default();
        table.rebuild(
            vec![
                screen(r"\\.\DISPLAY1", r"DISPLAY\BOE0A3F\4&2A5&0&UID265988", true),
                screen(r"\\.\DISPLAY2", "B", false),
            ],
            &[(PANEL.to_owned(), 70)],
        );
        assert!(table.set_panels(&[(PANEL.to_owned(), 55)]));
        assert!(!table.set_panels(&[(PANEL.to_owned(), 55)]));
        assert!(!table.set_panels(&[("DISPLAY\\OTHER\\1_0".to_owned(), 10)]));
        assert_eq!(table.percent(r"\\.\DISPLAY1"), Some(55));
        // DDC/CI answers are for the external screens: the panel is not one of them.
        assert!(!table.set_external(r"\\.\DISPLAY1", Some(10)));
        assert_eq!(table.percent(r"\\.\DISPLAY1"), Some(55));
    }

    #[test]
    fn the_last_value_asked_for_is_the_one_written_after_the_wait_of_the_first() {
        let start = Instant::now();
        let mut pending = Pending::default();
        assert_eq!(pending.next_due(start), None);
        pending.request("a", 10, start);
        pending.request("a", 20, start + Duration::from_millis(40));
        pending.request("a", 30, start + Duration::from_millis(80));
        pending.request("b", 50, start + Duration::from_millis(100));
        assert_eq!(pending.value("a"), Some(30));
        assert_eq!(
            pending.next_due(start + Duration::from_millis(100)),
            Some(Duration::from_millis(50))
        );
        // Not renewed by the following values: `a` is due 150 ms after its first value.
        assert!(
            pending
                .take_due(start + Duration::from_millis(149))
                .is_empty()
        );
        assert_eq!(
            pending.take_due(start + Duration::from_millis(150)),
            [("a".to_owned(), 30)]
        );
        // `b` waits for its own time, and a value asked for after a write starts a new series.
        pending.request("a", 31, start + Duration::from_millis(160));
        assert_eq!(
            pending.take_due(start + Duration::from_millis(260)),
            [("b".to_owned(), 50)]
        );
        assert!(!pending.is_empty());
        assert_eq!(
            pending.take_due(start + Duration::from_millis(310)),
            [("a".to_owned(), 31)]
        );
        assert!(pending.is_empty());
    }
}
