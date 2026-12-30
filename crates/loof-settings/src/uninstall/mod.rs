//! "Uninstall gloof": a small GPUI window of `gloof-settings.exe`, opened by
//! `--uninstall` from the notification-area menu of the core or from Settings → Advanced → Repair &
//! recovery.
//!
//! Two processes, because Velopack kills every process running from the install root:
//!
//! 1. **Confirm** (`--uninstall`, from `%LOCALAPPDATA%\gloof\current\`): a short explanation, the
//!    "Also delete my settings, themes and logs" box (unchecked), Cancel / Uninstall. Uninstall
//!    copies this executable to `%TEMP%\gloof-uninstall-<id>\`, starts the copy with the request and
//!    quits. Outside the public installation the window only explains.
//! 2. **Run** (`--uninstall-run`, from the copy): `Update.exe --uninstall --silent`, verification,
//!    the user's files if asked, the result, then the delayed removal of its own folder.
//!
//! `LOOF_SETTINGS_GPUI_UNINSTALL_DEMO=confirm|confirm-shared|unavailable|running|done|done-deleted|
//! partial` shows a state with sample data and inert buttons, for the in-process capture
//! (`LOOF_SETTINGS_GPUI_CAPTURE`); it never runs anything.

pub mod plan;
mod system;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::StreamExt;
use gpui::{
    AnyElement, App, Application, Bounds, Context, FontWeight, IntoElement, SharedString,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    div, prelude::*, px, size,
};
use loof_gpui_kit::banner::{Banner, BannerKind};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::checkbox::Checkbox;
use loof_gpui_kit::focus;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_gpui_kit::wordmark::Wordmark;
use loof_profile::install::UNINSTALL_KEY;

use plan::{Data, KeepReason, Observed, Outcome, RunRequest};
pub use plan::{Mode, parse_mode};

/// Title of the window, by which a second request finds the first.
const WINDOW_TITLE: &str = "Uninstall gloof";
const WINDOW_SIZE: (f32, f32) = (580., 440.);
/// The copy waits this long for the confirmation, which holds the instance, to quit.
const INSTANCE_WAIT: Duration = Duration::from_secs(5);

/// What the window shows.
#[derive(Clone, Debug)]
enum Stage {
    /// Not the public installation: explanation and Close.
    Unavailable,
    /// The question.
    Confirm { delete_user_data: bool },
    /// The copy could not be prepared or started, or the run request was refused.
    Failed(String),
    /// The copy works: the current step.
    Running(&'static str),
    /// The result, and where its report was written.
    Done(Box<Outcome>, Option<PathBuf>),
}

pub struct UninstallWindow {
    stage: Stage,
    context: system::Context,
    /// Demonstration: sample data, every action inert.
    demo: bool,
    /// The run of the temporary copy: its folder is removed once the window closes.
    run_copy: bool,
}

static SELF_REMOVAL_SCHEDULED: AtomicBool = AtomicBool::new(false);

/// Leaves: the temporary copy schedules the removal of its own folder first (once).
fn leave(run_copy: bool, cx: &mut App) {
    if run_copy && !SELF_REMOVAL_SCHEDULED.swap(true, Ordering::SeqCst) {
        system::schedule_self_removal();
    }
    cx.quit();
}

/// Entry point of `--uninstall` and `--uninstall-run`.
pub fn run(mode: Mode) -> Result<(), Box<dyn std::error::Error>> {
    let demo = std::env::var("LOOF_SETTINGS_GPUI_UNINSTALL_DEMO").ok();
    let wait = if matches!(mode, Mode::Run(_)) {
        INSTANCE_WAIT
    } else {
        Duration::ZERO
    };
    let _instance = match crate::instance::acquire_uninstall(wait)? {
        crate::instance::Instance::Primary(guard) => guard,
        crate::instance::Instance::Existing => {
            crate::instance::focus_window(WINDOW_TITLE);
            return Ok(());
        }
    };
    crate::presentation::install_logger();
    Application::new()
        .with_assets(loof_gpui_kit::icons::KitAssets)
        .run(move |cx| {
            match crate::presentation::register() {
                Ok(registration) => std::mem::forget(registration),
                Err(error) => {
                    eprintln!("[loof-settings] presentation refused: {error}");
                    cx.quit();
                    return;
                }
            }
            loof_gpui_kit::tokens::Tokens::fallback().install(cx);
            loof_gpui_kit::init(cx);
            let run_copy = matches!(mode, Mode::Run(_)) && demo.is_none();
            let bounds = Bounds::centered(None, size(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)), cx);
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some(WINDOW_TITLE.into()),
                        appears_transparent: false,
                        ..Default::default()
                    }),
                    focus: true,
                    show: true,
                    kind: WindowKind::Normal,
                    is_movable: true,
                    is_resizable: false,
                    is_minimizable: true,
                    window_background: WindowBackgroundAppearance::Opaque,
                    ..Default::default()
                },
                |window, cx| {
                    cx.new(|cx| UninstallWindow::new(&mode, demo.as_deref(), run_copy, window, cx))
                },
            );
            let handle = match opened {
                Ok(handle) => handle,
                Err(error) => {
                    eprintln!("[loof-settings] uninstall window not opened: {error}");
                    cx.quit();
                    return;
                }
            };
            crate::capture::spawn_if_requested(handle, cx);
            cx.on_window_closed(move |cx| {
                if cx.windows().is_empty() {
                    leave(run_copy, cx);
                }
            })
            .detach();
        });
    Ok(())
}

/// What the worker thread reports.
enum Progress {
    Step(&'static str),
    Done(Box<Outcome>, Option<PathBuf>),
}

impl UninstallWindow {
    fn new(
        mode: &Mode,
        demo: Option<&str>,
        run_copy: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(name) = demo {
            let (stage, context) = demo_state(name);
            return Self {
                stage,
                context,
                demo: true,
                run_copy: false,
            };
        }
        let context = system::Context::detect();
        let stage = match mode {
            Mode::Run(request) => match system::own_work_dir() {
                Some((_, id)) => {
                    start_worker(request.clone(), id, cx);
                    Stage::Running(system::STEP_REMOVING)
                }
                None => Stage::Failed(
                    "The uninstaller only runs from its temporary copy. Use Uninstall gloof\u{2026} again."
                        .to_owned(),
                ),
            },
            _ if context.install_root.is_some() => Stage::Confirm {
                delete_user_data: false,
            },
            _ => Stage::Unavailable,
        };
        // Closing is refused while the copy works: the result must be seen, and the folder of
        // the copy is only removed afterwards.
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.read_with(cx, |view, _| !matches!(view.stage, Stage::Running(_)))
                .unwrap_or(true)
        });
        Self {
            stage,
            context,
            demo: false,
            run_copy,
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Stage::Confirm { delete_user_data } = self.stage else {
            return;
        };
        if self.demo {
            eprintln!("[uninstall demo] Uninstall clicked (inert)");
            return;
        }
        match system::hand_off(delete_user_data && !self.context.other_installation) {
            Ok(()) => cx.quit(),
            Err(error) => {
                self.stage = Stage::Failed(error);
                cx.notify();
            }
        }
    }

    fn set_delete(&mut self, value: bool, cx: &mut Context<Self>) {
        if let Stage::Confirm { delete_user_data } = &mut self.stage {
            *delete_user_data = value && !self.context.other_installation;
            cx.notify();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if matches!(self.stage, Stage::Running(_)) {
            return;
        }
        if self.demo {
            eprintln!("[uninstall demo] Close clicked (inert)");
            return;
        }
        leave(self.run_copy, cx);
    }
}

fn start_worker(request: RunRequest, id: String, cx: &mut Context<UninstallWindow>) {
    let (sender, mut receiver) = futures::channel::mpsc::unbounded();
    std::thread::Builder::new()
        .name("gloof-uninstall".into())
        .spawn(move || {
            let outcome = system::perform(&request, |step| {
                let _ = sender.unbounded_send(Progress::Step(step));
            });
            let report = system::write_report(&outcome, &id);
            let _ = sender.unbounded_send(Progress::Done(Box::new(outcome), report));
        })
        .expect("the uninstall thread starts");
    cx.spawn(async move |this, cx| {
        while let Some(progress) = receiver.next().await {
            let applied = this.update(cx, |view, cx| {
                view.stage = match progress {
                    Progress::Step(step) => Stage::Running(step),
                    Progress::Done(outcome, report) => Stage::Done(outcome, report),
                };
                cx.notify();
            });
            if applied.is_err() {
                break;
            }
        }
    })
    .detach();
}

impl Render for UninstallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        crate::presentation::sync_backdrop(window, t.colors.bg);
        let entity = cx.entity();
        let (body, buttons) = match &self.stage {
            Stage::Unavailable => (self.unavailable(), vec![close_button(&entity, "Close")]),
            Stage::Confirm { delete_user_data } => (
                self.question(*delete_user_data, &entity, &t),
                vec![
                    close_button(&entity, "Cancel"),
                    Button::new("uninstall", "Uninstall")
                        .danger()
                        .on_click({
                            let entity = entity.clone();
                            move |_, cx| entity.update(cx, |view, cx| view.confirm(cx))
                        })
                        .into_any_element(),
                ],
            ),
            Stage::Failed(error) => (
                Banner::new("failed", BannerKind::Danger, error.clone())
                    .title("gloof was not uninstalled.")
                    .into_any_element(),
                vec![close_button(&entity, "Close")],
            ),
            Stage::Running(step) => (running(step, &t), Vec::new()),
            Stage::Done(outcome, report) => (
                self.result(outcome, report.as_deref(), &t),
                vec![close_button(&entity, "Close")],
            ),
        };
        focus::tab_navigation(div().id("uninstall-root"))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(18.))
            .p(px(28.))
            .bg(t.colors.bg)
            .text_color(t.colors.text)
            .font_family(t.typography.font.clone())
            .text_size(px(t.typography.base))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(14.))
                    .child(Wordmark::new(30.))
                    .child(
                        div()
                            .pb(px(2.))
                            .text_size(px(t.typography.title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_strong)
                            .child("Uninstall"),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
            .child(div().flex().justify_end().gap(px(10.)).children(buttons))
    }
}

fn close_button(entity: &gpui::Entity<UninstallWindow>, label: &'static str) -> AnyElement {
    let entity = entity.clone();
    Button::new(SharedString::from(format!("close-{label}")), label)
        .on_click(move |_, cx| entity.update(cx, |view, cx| view.close(cx)))
        .into_any_element()
}

fn paragraph(text: impl Into<SharedString>, t: &Tokens) -> gpui::Div {
    div()
        .text_size(px(t.typography.base))
        .line_height(px(20.))
        .text_color(t.colors.text)
        .child(text.into())
}

fn caption(text: impl Into<SharedString>, t: &Tokens) -> gpui::Div {
    div()
        .text_size(px(t.typography.small))
        .line_height(px(16.))
        .text_color(t.colors.text_muted)
        .child(text.into())
}

fn paths_text(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

fn running(step: &str, t: &Tokens) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .text_size(px(t.typography.base))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text_strong)
                .child(SharedString::from(step.to_owned())),
        )
        .child(caption(
            "This takes up to a minute. The Windows taskbar comes back during this step.",
            t,
        ))
        .into_any_element()
}

impl UninstallWindow {
    fn unavailable(&self) -> AnyElement {
        let place = self
            .context
            .executable_dir
            .as_deref()
            .map(|directory| format!(" This copy runs from {}.", directory.display()))
            .unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                Banner::new(
                    "unavailable",
                    BannerKind::Info,
                    format!(
                        "Only gloof installed by its setup can uninstall itself.{place} Remove other copies by hand."
                    ),
                )
                .title("Uninstall is not available here."),
            )
            .into_any_element()
    }

    fn question(
        &self,
        delete_user_data: bool,
        entity: &gpui::Entity<UninstallWindow>,
        t: &Tokens,
    ) -> AnyElement {
        let shared = self.context.other_installation;
        let toggle = entity.clone();
        let checkbox = Checkbox::new("delete-user-data", delete_user_data)
            .label("Also delete my settings, themes and logs")
            .disabled(shared)
            .on_toggle(move |value, _, cx| {
                toggle.update(cx, |view, cx| view.set_delete(value, cx));
            });
        let detail = if shared {
            "Kept: another gloof installation on this PC uses them.".to_owned()
        } else {
            paths_text(&self.context.user_data)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(paragraph(
                "gloof will close and be removed from this PC. The Windows taskbar comes back as it was before gloof.",
                t,
            ))
            .child(caption(
                "Unsaved changes in Settings are lost. Without the box below, your settings stay on this PC for a later install.",
                t,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .pt(px(6.))
                    .child(checkbox)
                    .child(div().pl(px(26.)).child(caption(detail, t))),
            )
            .into_any_element()
    }

    fn result(&self, outcome: &Outcome, report: Option<&Path>, t: &Tokens) -> AnyElement {
        let report_line = report
            .map(|path| format!("Details: {}", path.display()))
            .unwrap_or_default();
        let banner = if outcome.succeeded() {
            let message = match &outcome.data {
                Data::Deleted { .. } => {
                    "Your settings, themes and logs were deleted too.".to_owned()
                }
                _ => format!(
                    "Your settings, themes and logs are kept in:\n{}",
                    paths_text(&self.context.user_data)
                ),
            };
            Banner::new("done", BannerKind::Success, message).title("gloof was uninstalled.")
        } else {
            let mut lines = outcome.leftovers(UNINSTALL_KEY);
            if !report_line.is_empty() {
                lines.push(report_line);
            }
            Banner::new("partial", BannerKind::Warning, lines.join("\n"))
                .title("gloof was not completely uninstalled.")
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(banner)
            .child(caption(
                "If the Windows taskbar is still hidden, restart Windows Explorer from Task Manager.",
                t,
            ))
            .into_any_element()
    }
}

/// Sample states for the capture, never derived from this machine.
fn demo_state(name: &str) -> (Stage, system::Context) {
    let user_data = vec![
        PathBuf::from(r"C:\Users\you\AppData\Roaming\gloof"),
        PathBuf::from(r"C:\Users\you\AppData\Roaming\loof"),
        PathBuf::from(r"C:\Users\you\AppData\Local\loof"),
    ];
    let install_root = PathBuf::from(r"C:\Users\you\AppData\Local\gloof");
    let mut context = system::Context {
        install_root: Some(install_root.clone()),
        executable_dir: Some(install_root.join("current")),
        other_installation: false,
        user_data,
    };
    let outcome = |observed: Observed, data: Data| {
        Box::new(Outcome {
            install_root: install_root.clone(),
            observed,
            data,
            taskbar_marker_remains: false,
        })
    };
    let stage = match name {
        "unavailable" => {
            context.install_root = None;
            context.executable_dir = Some(PathBuf::from(r"D:\src\loof\x\target\release"));
            Stage::Unavailable
        }
        "confirm-shared" => {
            context.other_installation = true;
            Stage::Confirm {
                delete_user_data: false,
            }
        }
        "running" => Stage::Running(system::STEP_REMOVING),
        "done" => Stage::Done(outcome(Observed::default(), Data::Kept), None),
        "done-deleted" => Stage::Done(
            outcome(
                Observed::default(),
                Data::Deleted {
                    remaining: Vec::new(),
                },
            ),
            None,
        ),
        "partial" => Stage::Done(
            outcome(
                Observed {
                    root_remains: true,
                    key_remains: true,
                    ..Observed::default()
                },
                Data::NotDeleted(KeepReason::ProgramRemains),
            ),
            Some(PathBuf::from(
                r"C:\Users\you\AppData\Roaming\gloof\logs\uninstall.log",
            )),
        ),
        _ => Stage::Confirm {
            delete_user_data: name == "confirm-checked",
        },
    };
    (stage, context)
}
