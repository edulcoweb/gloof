//! What only a COM interface of Windows tells the Windows Update Module: the updates that
//! wait (Windows Update Agent) and the restart Windows planned (Task Scheduler).
//!
//! Both are heavy or rare. A search of the agent takes one to five seconds on a quiet machine and
//! runs a service of Windows, so it is never made at rest: [`super`] asks for it when the Flyout
//! opens and, when a Bar shows pending updates, every six hours. It is made OFFLINE: the agent
//! answers from the scan Windows itself made last, gloof never has it reach the network.

use loof_ipc::windows_update::{ListKind, LocalTime};
use windows::Win32::Foundation::VARIANT_FALSE;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::TaskScheduler::{ITaskService, TaskScheduler};
use windows::Win32::System::UpdateAgent::{IUpdateSession, UpdateSession};
use windows::Win32::System::Variant::VARIANT;
use windows::core::BSTR;

/// The criteria of the agent for each list: the installed updates that wait for the restart, and
/// the updates that wait to be installed (hidden ones are the user's choice).
pub(super) fn criteria(kind: ListKind) -> &'static str {
    match kind {
        ListKind::Waiting => "IsInstalled=1 and RebootRequired=1",
        ListKind::Ready => "IsInstalled=0 and IsHidden=0",
    }
}

/// The titles of the updates `kind` lists, from the agent's last scan. Runs in a COM apartment of
/// the caller, which is not the UI thread.
pub(super) fn search(kind: ListKind) -> Result<Vec<String>, String> {
    let refused =
        |what: &'static str| move |error: windows::core::Error| format!("{what}: {error}");
    // SAFETY: COM calls on interfaces owned here, inside the apartment of the caller.
    unsafe {
        let session: IUpdateSession = CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER)
            .map_err(refused("update session unavailable"))?;
        let searcher = session
            .CreateUpdateSearcher()
            .map_err(refused("update searcher unavailable"))?;
        searcher
            .SetOnline(VARIANT_FALSE)
            .map_err(refused("offline search refused"))?;
        let found = searcher
            .Search(&BSTR::from(criteria(kind)))
            .map_err(refused("update search failed"))?;
        let updates = found
            .Updates()
            .map_err(refused("update list unavailable"))?;
        let count = updates
            .Count()
            .map_err(refused("update count unavailable"))?;
        let mut titles = Vec::with_capacity(count.max(0) as usize);
        for index in 0..count {
            let title = updates
                .get_Item(index)
                .and_then(|update| update.Title())
                .map(|title| title.to_string())
                .unwrap_or_default();
            titles.push(title);
        }
        Ok(titles)
    }
}

/// The tasks of the Update Orchestrator that restart the computer, by power state.
const RESTART_TASKS: [&str; 3] = ["Reboot", "Reboot_AC", "Reboot_Battery"];

/// When Windows plans to restart, from the Task Scheduler: the earliest next run of the Update
/// Orchestrator's restart tasks. `None` when there is none, or when the user cannot read them (the
/// folder is the system's own: a standard user may not see it, which is not an error here).
pub(super) fn scheduled_restart() -> Option<LocalTime> {
    // SAFETY: COM calls on interfaces owned here, inside the apartment of the caller.
    unsafe {
        let service: ITaskService =
            CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).ok()?;
        let nothing = VARIANT::default();
        service
            .Connect(&nothing, &nothing, &nothing, &nothing)
            .ok()?;
        let folder = service
            .GetFolder(&BSTR::from(r"\Microsoft\Windows\UpdateOrchestrator"))
            .ok()?;
        RESTART_TASKS
            .iter()
            .filter_map(|name| {
                let task = folder.GetTask(&BSTR::from(*name)).ok()?;
                task.Enabled().ok()?.as_bool().then_some(())?;
                date_to_local(task.NextRunTime().ok()?)
            })
            .min_by_key(|time| (time.year, time.month, time.day, time.hour, time.minute))
    }
}

/// An OLE automation date (days since 1899-12-30, the fraction being the time of day, in local
/// time) as a wall-clock time. `None` for the date the Task Scheduler answers when nothing is
/// planned (1899-12-30 itself) and for anything that is not a date.
pub(super) fn date_to_local(date: f64) -> Option<LocalTime> {
    if !date.is_finite() || !(1.0..2_958_465.0).contains(&date) {
        return None;
    }
    let minutes = (date.fract() * 1440.).round() as i64;
    let days = date.trunc() as i64 + minutes / 1440;
    let minutes = minutes % 1440;
    let (year, month, day) = civil_from_days(days - OLE_TO_UNIX_DAYS);
    Some(LocalTime {
        year: u16::try_from(year).ok()?,
        month,
        day,
        hour: (minutes / 60) as u8,
        minute: (minutes % 60) as u8,
    })
}

/// Days from 1899-12-30 to 1970-01-01.
const OLE_TO_UNIX_DAYS: i64 = 25_569;

/// The calendar date of a day count since 1970-01-01 (proleptic Gregorian).
fn civil_from_days(days: i64) -> (i64, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u8;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u8;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: u16, month: u8, day: u8, hour: u8, minute: u8) -> LocalTime {
        LocalTime {
            year,
            month,
            day,
            hour,
            minute,
        }
    }

    #[test]
    fn each_list_has_its_own_criteria() {
        assert!(criteria(ListKind::Waiting).contains("RebootRequired=1"));
        assert!(criteria(ListKind::Waiting).contains("IsInstalled=1"));
        assert!(criteria(ListKind::Ready).contains("IsInstalled=0"));
        assert!(criteria(ListKind::Ready).contains("IsHidden=0"));
    }

    #[test]
    fn an_ole_date_is_a_wall_clock_time() {
        // 2026-10-30 03:00 is 46325.125 days after 1899-12-30.
        assert_eq!(date_to_local(46_325.125), Some(at(2026, 10, 30, 3, 0)));
        // 1970-01-01 is day 25569; 2000-02-29 (a leap day) is 36585.
        assert_eq!(date_to_local(25_569.0), Some(at(1970, 1, 1, 0, 0)));
        assert_eq!(date_to_local(36_585.75), Some(at(2000, 2, 29, 18, 0)));
        // The last minute of a day does not spill over into a 24th hour.
        assert_eq!(
            date_to_local(46_325.0 + 1439. / 1440.),
            Some(at(2026, 10, 30, 23, 59))
        );
        // Rounding up to the next midnight moves the day.
        assert_eq!(
            date_to_local(46_325.0 + 86_399.7 / 86_400.),
            Some(at(2026, 10, 31, 0, 0))
        );
    }

    #[test]
    fn nothing_planned_is_no_time() {
        // What the Task Scheduler answers for a task with no next run.
        assert_eq!(date_to_local(0.0), None);
        assert_eq!(date_to_local(-3.5), None);
        assert_eq!(date_to_local(f64::NAN), None);
        assert_eq!(date_to_local(f64::INFINITY), None);
        assert_eq!(date_to_local(9_999_999.0), None);
    }

    #[test]
    fn the_calendar_counts_leap_years() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(11_017), (2000, 3, 1));
        assert_eq!(civil_from_days(20_088), (2024, 12, 31));
    }
}
