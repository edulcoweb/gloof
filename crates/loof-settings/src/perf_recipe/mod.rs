//! The performance recipe in Settings: a scripted run of a few minutes that measures what
//! gloof costs at rest, under the pointer, behind a full screen and across a restart, and leaves
//! a journal of the figures (`<logs>\perf\perf-<version>-<stamp>.json` and a `.txt` to paste in an
//! issue). It lives in Advanced › Developer and exists only in developer mode.
//!
//! **Settings drives it, because Settings survives the shell's restart.** The window state, the
//! chip and the clipboard are here, on the GPUI side; the run itself is a thread (`runner`) that
//! talks to the window through a channel of [`runner::Message`]s: step away, step back, the chip's
//! text, "restart the shell and tell me when the core is joined again", and "finished".
//!
//! - `probe`: the pure decisions (which process, which Dock window, the restart's ready time, the
//!   user's input, the journal's context and files);
//! - `native`: the Win32 calls (pointer, windows, the black window, the machine);
//! - `runner`: the sequence over a [`runner::Driver`], and the real driver;
//! - `chip`: the small window that says where the run stands;
//! - `table`: the result card as plain values; `view`: its painting and the dialog;
//! - `demo`: a made-up run for the tests and the capture without a core.

pub(crate) mod chip;
pub(crate) mod demo;
mod native;
pub(crate) mod probe;
pub(crate) mod runner;
pub(crate) mod table;
mod view;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use futures::StreamExt;
use gpui::{ClipboardItem, Context, Window};
use loof_gpui_kit::toast::ToastKind;
use loof_ipc::settings::Provenance;
use loof_settings_model::about::short_commit;
use loof_settings_model::perf_recipe::{ContextInfo, GloofInfo};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::app::Shell;
use crate::model::Link;
use probe::LastRun;
use runner::{Finished, Message, Progress, Setup};

/// A run in progress.
struct Run {
    /// Esc, or the loss of the window, sets it; the run looks at it every tenth of a second.
    cancel: Arc<AtomicBool>,
    /// The Settings window, for the engine's orders to step away and back.
    hwnd: isize,
}

impl Drop for Run {
    /// A run that is dropped (the window closed, the run over) is told to stop.
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

/// What the Developer line, its dialog and its card hold.
#[derive(Default)]
pub(crate) struct State {
    /// The confirmation dialog is open.
    pub(crate) confirm: bool,
    run: Option<Run>,
    /// The newest journal on disk and the one before it.
    pub(crate) last: Option<LastRun>,
    /// The folder was read (once, and again after each run).
    loaded: bool,
    /// The result card is open under the line.
    pub(crate) result_open: bool,
    chip: Option<chip::ChipWindow>,
    chip_shown: bool,
    /// Where the answer of the restart goes while the engine waits for it.
    restart_reply: Option<mpsc::Sender<Result<(), String>>>,
}

impl State {
    pub(crate) fn running(&self) -> bool {
        self.run.is_some()
    }
}

/// What a `Provenance` is called in the journal.
fn installation(provenance: Provenance) -> &'static str {
    match provenance {
        Provenance::Public => "public",
        Provenance::Daily => "daily",
        Provenance::Development => "dev",
        Provenance::Unknown => "unknown",
    }
}

fn hwnd_of(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}

impl Shell {
    /// "Run" is offered: the core is joined, nothing is running, nothing is being saved or
    /// restarted.
    pub(crate) fn perf_usable(&self) -> bool {
        self.conn.link == Link::Connected && !self.perf.running() && !self.busy()
    }

    /// Reads the newest journal from disk, once. The line and the card show what is on disk, so
    /// that a run of an earlier session is still there.
    pub(crate) fn refresh_perf_last(&mut self) {
        if self.perf.loaded {
            return;
        }
        self.perf.loaded = true;
        self.perf.last = probe::perf_dir().and_then(|folder| probe::load_last(&folder));
    }

    /// What Settings knows of the running gloof, for the journal's header.
    fn perf_gloof(&self) -> GloofInfo {
        let build = &self.conn.build;
        GloofInfo {
            version: crate::updates::current_version(self),
            channel: self
                .conn
                .update
                .as_ref()
                .and_then(|status| status.channel)
                .map_or("unknown", |channel| channel.as_str())
                .to_owned(),
            installation: installation(build.provenance).to_owned(),
            commit: (!build.commit.is_empty()).then(|| {
                let short = short_commit(&build.commit);
                if build.dirty {
                    format!("{short}+dirty")
                } else {
                    short.to_owned()
                }
            }),
        }
    }

    /// The Theme and the surfaces the shell runs with: the saved configuration, not the draft.
    fn perf_context(&self) -> ContextInfo {
        let theme = self
            .settings
            .library()
            .and_then(|library| library.active_base())
            .map_or("unknown", |theme| theme.name.as_str())
            .to_owned();
        probe::context_of(self.settings.config().baseline(), theme)
    }

    /// "Run": the confirmation dialog.
    pub(crate) fn open_perf_confirm(&mut self, cx: &mut Context<Self>) {
        if self.perf_usable() {
            self.perf.confirm = true;
            cx.notify();
        }
    }

    pub(crate) fn close_perf_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.perf.confirm = false;
        window.focus(&self.root_focus);
        cx.notify();
    }

    /// "Run" of the dialog: the engine starts on its own thread, and its messages come back here.
    pub(crate) fn start_perf_recipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.perf.confirm = false;
        window.focus(&self.root_focus);
        // The keyboard run sheet activates every control: this one moves the pointer and restarts
        // the shell, so it does nothing there.
        if crate::inert::is_on() || !self.perf_usable() {
            cx.notify();
            return;
        }
        let Some(hwnd) = hwnd_of(window) else {
            self.toast(
                ToastKind::Error,
                "The performance recipe could not find this window.",
                cx,
            );
            return;
        };
        let (sender, mut receiver) = futures::channel::mpsc::unbounded();
        let cancel = Arc::new(AtomicBool::new(false));
        let setup = Setup {
            gloof: self.perf_gloof(),
            context: self.perf_context(),
        };
        if let Err(error) = runner::spawn(setup, sender, cancel.clone()) {
            self.toast(
                ToastKind::Error,
                format!("The performance recipe could not start: {error}"),
                cx,
            );
            return;
        }
        self.perf.run = Some(Run { cancel, hwnd });
        self.perf.result_open = false;
        cx.spawn(async move |this, cx| {
            while let Some(message) = receiver.next().await {
                let finished = matches!(message, Message::Finished(_));
                let applied = this.update(cx, |shell, cx| shell.apply_perf_message(message, cx));
                if applied.is_err() || finished {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// One order of the engine.
    fn apply_perf_message(&mut self, message: Message, cx: &mut Context<Self>) {
        let hwnd = self.perf.run.as_ref().map(|run| run.hwnd);
        match message {
            Message::Minimize => {
                if let Some(hwnd) = hwnd {
                    native::minimize(hwnd);
                }
            }
            Message::Restore => {
                if let Some(hwnd) = hwnd {
                    native::restore(hwnd);
                }
            }
            Message::Progress(progress) => self.show_perf_progress(&progress, cx),
            Message::Restart(reply) => match self.restart_gloof_for_perf(cx) {
                Ok(()) => self.perf.restart_reply = Some(reply),
                Err(reason) => {
                    let _ = reply.send(Err(reason));
                }
            },
            Message::Finished(finished) => self.finish_perf(finished, cx),
        }
    }

    /// The chip follows the engine: opened with the first step, its text once per second, hidden
    /// behind the black window.
    fn show_perf_progress(&mut self, progress: &Progress, cx: &mut Context<Self>) {
        if self.perf.chip.is_none() {
            self.perf.chip = chip::ChipWindow::open(progress, cx);
            self.perf.chip_shown = self.perf.chip.is_some();
        }
        let Some(chip) = &self.perf.chip else {
            return;
        };
        chip.set_text(chip::text(progress), cx);
        if progress.chip != self.perf.chip_shown {
            self.perf.chip_shown = progress.chip;
            chip.set_visible(progress.chip);
        }
    }

    /// The core's answer to the recipe's restart: forwarded to the engine, which waits for it.
    pub(crate) fn perf_restart_done(&mut self, outcome: Result<(), String>) {
        if let Some(reply) = self.perf.restart_reply.take() {
            let _ = reply.send(outcome);
        }
    }

    /// The run is over: the chip goes, the window comes back with the newest journal.
    fn finish_perf(&mut self, finished: Finished, cx: &mut Context<Self>) {
        let hwnd = self.perf.run.take().map(|run| run.hwnd);
        self.perf.restart_reply = None;
        if let Some(chip) = self.perf.chip.take() {
            chip.close(cx);
        }
        self.perf.chip_shown = false;
        if let Some(hwnd) = hwnd {
            native::restore(hwnd);
        }
        match finished.written {
            Ok(Some(_)) => {
                self.perf.loaded = false;
                self.refresh_perf_last();
                self.perf.result_open = true;
                if finished.cancelled {
                    self.toast(
                        ToastKind::Warning,
                        "Performance recipe stopped. What was measured is in the report.",
                        cx,
                    );
                } else {
                    self.toast(ToastKind::Success, "Performance recipe done.", cx);
                }
            }
            Ok(None) => self.toast(
                ToastKind::Info,
                "Performance recipe stopped before anything was measured.",
                cx,
            ),
            Err(reason) => self.toast(
                ToastKind::Error,
                format!("The performance report was not saved: {reason}"),
                cx,
            ),
        }
        cx.notify();
    }

    /// "Show last result" / "Hide result".
    pub(crate) fn toggle_perf_result(&mut self, cx: &mut Context<Self>) {
        self.perf.result_open = !self.perf.result_open;
        cx.notify();
    }

    /// "Copy summary": the `.txt` of the run, ready to paste in an issue.
    pub(crate) fn copy_perf_summary(&mut self, cx: &mut Context<Self>) {
        let Some(summary) = self.perf.last.as_ref().map(LastRun::summary) else {
            return;
        };
        // The keyboard run sheet does not touch the user's clipboard.
        if crate::inert::is_on() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(summary));
        self.toast(ToastKind::Success, "Summary copied.", cx);
    }

    /// "Open report": Explorer on the folder, the journal selected.
    pub(crate) fn open_perf_report(&mut self, cx: &mut Context<Self>) {
        use std::os::windows::process::CommandExt;
        let Some(path) = self.perf.last.as_ref().map(|last| last.json.clone()) else {
            return;
        };
        if crate::inert::is_on() {
            return;
        }
        let opened = std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{}\"", path.display()))
            .spawn();
        if let Err(error) = opened {
            self.toast(
                ToastKind::Error,
                format!("Cannot open the report: {error}"),
                cx,
            );
        }
    }

    /// The captures without a core (`LOOF_SETTINGS_GPUI_OFFLINE`), the Developer section in view
    /// with a made-up run (`demo`, nothing of it was measured): `advanced-perf` (the line and its
    /// last run), `advanced-perf-result` (same, the result card open) and `advanced-perf-confirm`
    /// (the dialog). The link is shown as joined, so that "Run" is as a user sees it.
    pub(crate) fn apply_perf_demo(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let (result_open, confirm) = match name {
            "advanced-perf" => (false, false),
            "advanced-perf-result" => (true, false),
            "advanced-perf-confirm" => (false, true),
            _ => return false,
        };
        let (journal, previous) = demo::pair();
        self.perf.loaded = true;
        self.perf.last = Some(LastRun {
            journal,
            previous: Some(previous),
            json: std::path::PathBuf::from(
                r"C:\Users\demo\AppData\Roaming\gloof\logs\perf\perf-0.1.0-beta.3-20261028-1432.json",
            ),
        });
        self.perf.result_open = result_open;
        self.perf.confirm = confirm;
        self.developer_mode = true;
        self.conn.link = Link::Connected;
        if self.dev.is_none() {
            self.navigate(
                loof_settings_model::route::Route::new(
                    loof_settings_model::route::Element::Advanced,
                ),
                cx,
            );
            // The Developer part opens at once; once the page is laid out, it is brought to the top.
            self.pick_advanced_section("developer", None, cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(300))
                    .await;
                let _ = this.update(cx, |shell, cx| {
                    shell.pick_advanced_section("developer", None, cx)
                });
            })
            .detach();
        }
        cx.notify();
        true
    }
}
