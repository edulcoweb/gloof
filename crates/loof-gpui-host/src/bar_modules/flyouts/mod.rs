//! The Flyouts of the Bar Modules, one file each (`<type>.rs`): a child of
//! `module_flyout`, so that each one builds its lines with the Flyout's own vocabulary (`Line`,
//! `Figure`, the height of every line). This file only dispatches.
//!
//! A Module's detail is read raw (`Detail::Extra`): each file reads the shape its core file sends.

use std::time::Duration;

use loof_ipc::module_detail::DetailModule;
use serde_json::Value;

use super::{Feed, Line, Parts, State};

mod bluetooth;
mod brightness;
mod gpu;
mod language;
mod media;
mod mic;
mod privacy;
mod weather;
mod windows_update;

/// Whether `module`'s Flyout has content: until it does, a click on its chip opens nothing.
pub(super) fn has_flyout(module: DetailModule) -> bool {
    match module {
        DetailModule::Media => media::has_flyout(),
        DetailModule::WindowsUpdate => windows_update::has_flyout(),
        DetailModule::Privacy => privacy::has_flyout(),
        DetailModule::Language => language::has_flyout(),
        DetailModule::Mic => mic::has_flyout(),
        DetailModule::Gpu => gpu::has_flyout(),
        DetailModule::Bluetooth => bluetooth::has_flyout(),
        DetailModule::Brightness => brightness::has_flyout(),
        DetailModule::Weather => weather::has_flyout(),
        DetailModule::Cpu
        | DetailModule::Ram
        | DetailModule::Net
        | DetailModule::Disk
        | DetailModule::Vol
        // The calendar Flyout (`calendar.rs`) is the Date & time Module's.
        | DetailModule::Datetime => false,
    }
}

/// How often `module`'s open Flyout asks again; `None`: once, on opening.
pub(super) fn cadence(module: DetailModule) -> Option<Duration> {
    match module {
        DetailModule::Media => media::cadence(),
        DetailModule::WindowsUpdate => windows_update::cadence(),
        DetailModule::Privacy => privacy::cadence(),
        DetailModule::Language => language::cadence(),
        DetailModule::Mic => mic::cadence(),
        DetailModule::Gpu => gpu::cadence(),
        DetailModule::Bluetooth => bluetooth::cadence(),
        DetailModule::Brightness => brightness::cadence(),
        DetailModule::Weather => weather::cadence(),
        DetailModule::Cpu
        | DetailModule::Ram
        | DetailModule::Net
        | DetailModule::Disk
        | DetailModule::Vol
        // The calendar Flyout (`calendar.rs`) is the Date & time Module's.
        | DetailModule::Datetime => None,
    }
}

/// Whether `module`'s open Flyout may tick (redraw once a second); [`ticks`] says when it does.
pub(super) fn ticks_module(module: DetailModule) -> bool {
    matches!(module, DetailModule::Media) && media::ticks_module()
}

/// Whether `module`'s open Flyout has something that moves now, given its raw detail.
pub(super) fn ticks(module: DetailModule, detail: Option<&Value>) -> bool {
    match module {
        DetailModule::Media => media::ticks(detail),
        _ => false,
    }
}

/// The progress row of the Media Flyout.
pub(super) use media::progress_row;

/// The lines of `parts.module`'s Flyout above its bottom action.
pub(super) fn lines(
    parts: &Parts,
    detail: Option<&Value>,
    feed: &Feed,
    state: &State,
) -> Vec<Line> {
    match parts.module {
        DetailModule::Media => media::lines(parts, detail, feed, state),
        DetailModule::WindowsUpdate => windows_update::lines(parts, detail, feed, state),
        DetailModule::Privacy => privacy::lines(parts, detail, feed, state),
        DetailModule::Language => language::lines(parts, detail, feed, state),
        DetailModule::Mic => mic::lines(parts, detail, feed, state),
        DetailModule::Gpu => gpu::lines(parts, detail, feed, state),
        DetailModule::Bluetooth => bluetooth::lines(parts, detail, feed, state),
        DetailModule::Brightness => brightness::lines(parts, detail, feed, state),
        DetailModule::Weather => weather::lines(parts, detail, feed, state),
        DetailModule::Cpu
        | DetailModule::Ram
        | DetailModule::Net
        | DetailModule::Disk
        | DetailModule::Vol
        // The calendar Flyout (`calendar.rs`) is the Date & time Module's.
        | DetailModule::Datetime => Vec::new(),
    }
}

/// The bottom action of `parts.module`'s Flyout; `None`: no action, and no rule above it.
pub(super) fn action(parts: &Parts, detail: Option<&Value>, feed: &Feed) -> Option<Line> {
    match parts.module {
        DetailModule::Media => media::action(parts, detail, feed),
        DetailModule::WindowsUpdate => windows_update::action(parts, detail, feed),
        DetailModule::Privacy => privacy::action(parts, detail, feed),
        DetailModule::Language => language::action(parts, detail, feed),
        DetailModule::Mic => mic::action(parts, detail, feed),
        DetailModule::Gpu => gpu::action(parts, detail, feed),
        DetailModule::Bluetooth => bluetooth::action(parts, detail, feed),
        DetailModule::Brightness => brightness::action(parts, detail, feed),
        DetailModule::Weather => weather::action(parts, detail, feed),
        DetailModule::Cpu
        | DetailModule::Ram
        | DetailModule::Net
        | DetailModule::Disk
        | DetailModule::Vol
        // The calendar Flyout (`calendar.rs`) is the Date & time Module's.
        | DetailModule::Datetime => None,
    }
}
