//! The computer's own time: the calendar date and clock of an instant in the time zone of Windows,
//! and how Windows writes a time and a weekday. The forecast is in UTC; the days it is grouped in,
//! the hours it labels and the sunrise it shows are the ones of this computer (the place the
//! person typed may be elsewhere: MET Norway's forecast carries no time zone to use instead).
//!
//! The calendar arithmetic is pure and tested; the zone, the clock format and the measurement
//! system are Windows calls behind [`Zone`], which the tests replace.

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{
    GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, LOCALE_IMEASURE, LOCALE_RETURN_NUMBER,
    TIME_NOSECONDS,
};
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
use windows::core::{PCWSTR, w};

/// A calendar date and a clock time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::bar_modules) struct Local {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    /// 0 is Sunday.
    pub weekday: u32,
}

impl Local {
    pub(super) fn date(&self) -> (i32, u32, u32) {
        (self.year, self.month, self.day)
    }
}

/// What the Module needs of the computer's time.
pub(in crate::bar_modules) trait Zone: Send + Sync {
    /// The date and the clock of the instant `epoch` (seconds since 1970, UTC) on this computer.
    fn local(&self, epoch: i64) -> Local;
    /// The time of day as Windows writes it (`14:20`, `2:20 PM`).
    fn time(&self, epoch: i64) -> String;
    /// The short name of the weekday, in the language of Windows (`Thu`).
    fn weekday(&self, epoch: i64) -> String;
    /// Windows' measurement system is the American one.
    fn imperial(&self) -> bool;
}

/// Days from 1970-01-01 to the civil date (proleptic Gregorian), after Howard Hinnant.
pub(in crate::bar_modules) fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted_month = i64::from((month + 9) % 12);
    let day_of_year = (153 * shifted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The civil date of a day count since 1970-01-01.
pub(in crate::bar_modules) fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year as i32, month, day)
}

/// The UTC date and clock of `epoch`.
pub(in crate::bar_modules) fn utc(epoch: i64) -> Local {
    let days = epoch.div_euclid(86_400);
    let seconds = epoch.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    Local {
        year,
        month,
        day,
        hour: (seconds / 3_600) as u32,
        minute: (seconds % 3_600 / 60) as u32,
        // 1970-01-01 was a Thursday.
        weekday: (days + 4).rem_euclid(7) as u32,
    }
}

/// The instant of a UTC date and clock, in seconds since 1970.
pub(in crate::bar_modules) fn epoch_of(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
) -> i64 {
    days_from_civil(year, month, day) * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60
}

fn system_time(local: Local) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: local.year as u16,
        wMonth: local.month as u16,
        wDayOfWeek: local.weekday as u16,
        wDay: local.day as u16,
        wHour: local.hour as u16,
        wMinute: local.minute as u16,
        ..SYSTEMTIME::default()
    }
}

/// The time zone, the clock and the measurement system of Windows.
pub(in crate::bar_modules) struct Windows;

impl Windows {
    /// The instant as a clock time on this computer: the zone's rules for that date, daylight
    /// saving included.
    fn clock(&self, epoch: i64) -> SYSTEMTIME {
        let universal = system_time(utc(epoch));
        let mut local = SYSTEMTIME::default();
        // SAFETY: two structures of this function; a null zone is the one in force.
        match unsafe { SystemTimeToTzSpecificLocalTime(None, &universal, &mut local) } {
            Ok(()) => local,
            Err(_) => universal,
        }
    }
}

fn text(units: &[u16], written: i32) -> String {
    // `written` counts the terminating NUL.
    let length = usize::try_from(written - 1).unwrap_or(0).min(units.len());
    String::from_utf16_lossy(&units[..length])
}

impl Zone for Windows {
    fn local(&self, epoch: i64) -> Local {
        let local = self.clock(epoch);
        Local {
            year: i32::from(local.wYear),
            month: u32::from(local.wMonth),
            day: u32::from(local.wDay),
            hour: u32::from(local.wHour),
            minute: u32::from(local.wMinute),
            weekday: u32::from(local.wDayOfWeek),
        }
    }

    fn time(&self, epoch: i64) -> String {
        let local = self.clock(epoch);
        let mut buffer = [0u16; 32];
        // SAFETY: the user's locale (a null name), a structure of this function and a buffer of
        // its own length.
        let written = unsafe {
            GetTimeFormatEx(
                PCWSTR::null(),
                TIME_NOSECONDS,
                Some(&local),
                PCWSTR::null(),
                Some(&mut buffer),
            )
        };
        if written > 0 {
            text(&buffer, written)
        } else {
            format!("{:02}:{:02}", local.wHour, local.wMinute)
        }
    }

    fn weekday(&self, epoch: i64) -> String {
        let local = self.clock(epoch);
        let mut buffer = [0u16; 32];
        // SAFETY: as `time`; the format `ddd` is the abbreviated weekday of the user's language.
        let written = unsafe {
            GetDateFormatEx(
                PCWSTR::null(),
                Default::default(),
                Some(&local),
                w!("ddd"),
                Some(&mut buffer),
                PCWSTR::null(),
            )
        };
        if written > 0 {
            text(&buffer, written)
        } else {
            WEEKDAYS[(local.wDayOfWeek as usize) % 7].to_owned()
        }
    }

    fn imperial(&self) -> bool {
        let mut measure = [0u16; 2];
        // SAFETY: a null name is the locale of the user; with LOCALE_RETURN_NUMBER the buffer
        // receives a 32-bit number: two units.
        let written = unsafe {
            GetLocaleInfoEx(
                PCWSTR::null(),
                LOCALE_IMEASURE | LOCALE_RETURN_NUMBER,
                Some(&mut measure),
            )
        };
        // 0 is metric, 1 is the American system.
        written > 0 && measure[0] == 1 && measure[1] == 0
    }
}

/// English weekdays, for a Windows that does not format one.
pub(super) const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

/// UTC and English, for the tests: no zone, no locale.
#[cfg(test)]
pub(super) struct Utc {
    pub imperial: bool,
}

#[cfg(test)]
impl Zone for Utc {
    fn local(&self, epoch: i64) -> Local {
        utc(epoch)
    }

    fn time(&self, epoch: i64) -> String {
        let local = utc(epoch);
        format!("{:02}:{:02}", local.hour, local.minute)
    }

    fn weekday(&self, epoch: i64) -> String {
        WEEKDAYS[utc(epoch).weekday as usize].to_owned()
    }

    fn imperial(&self) -> bool {
        self.imperial
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calendar_round_trips_through_day_counts() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(
            days_from_civil(2024, 3, 1) - days_from_civil(2024, 2, 28),
            2
        );
        assert_eq!(
            days_from_civil(2023, 3, 1) - days_from_civil(2023, 2, 28),
            1
        );
        for days in (-800..800).map(|n| n * 37) {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days);
        }
    }

    #[test]
    fn an_instant_reads_as_its_utc_date_clock_and_weekday() {
        // 2026-10-29 09:30 UTC was a Thursday.
        let epoch = epoch_of(2026, 10, 29, 9, 30);
        let local = utc(epoch);
        assert_eq!(local.date(), (2026, 10, 29));
        assert_eq!((local.hour, local.minute, local.weekday), (9, 30, 4));
        assert_eq!(utc(0).weekday, 4);
        assert_eq!(utc(-1).date(), (1969, 12, 31));
        assert_eq!(utc(-1).hour, 23);
        let zone = Utc { imperial: false };
        assert_eq!(zone.time(epoch), "09:30");
        assert_eq!(zone.weekday(epoch), "Thu");
    }

    /// Reads this machine's zone once: the instant is the same, its local clock is the one of the
    /// computer, and Windows words the time and the weekday. Only reads.
    #[test]
    fn the_windows_zone_gives_a_local_clock_and_words_for_it() {
        let zone = Windows;
        let epoch = epoch_of(2026, 7, 14, 12, 0);
        let local = zone.local(epoch);
        // Zones are between UTC-12 and UTC+14.
        let hours_apart = i64::from(local.hour) - 12;
        assert!(
            (-12..=14).contains(&hours_apart) || (-12..=14).contains(&(hours_apart - 24)),
            "{local:?}"
        );
        assert!(!zone.time(epoch).is_empty());
        assert!(!zone.weekday(epoch).is_empty());
        println!(
            "{local:?} time {:?} weekday {:?} imperial {}",
            zone.time(epoch),
            zone.weekday(epoch),
            zone.imperial()
        );
    }
}
