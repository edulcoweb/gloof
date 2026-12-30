//! The view must produce pixels in a real GPUI window, read back in-process.
//!
//! The view is the real `Launcher`, drawn in a transparent popup window under the same transform
//! and opacity as the `Stage`'s. The window is created hidden and outside every screen (left of the
//! whole virtual desktop) and only then shown, and the capture reads its own swap chain
//! (`loof_gpui_kit::capture`), never the screen. It opens six windows for about five seconds, so
//! it is ignored by default: `cargo test launcher_paints -- --ignored`. With
//! `LOOF_LAUNCHER_SHOTS=<folder>` it also leaves the images there, to look at. One capture test
//! per process: a second application in the same process draws nothing, so run each by its name.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Application, Bounds, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions,
    point, size,
};
use loof_ipc::launcher::QueryResult;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetClientRect, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetWindowLongPtrW, SetWindowPos, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

use super::*;

const WIDTH: f32 = 560.;

/// What a popup window shows around its content: the `Stage` of `popup.rs`, without its entry.
struct Hosted(gpui::AnyView);

impl Render for Hosted {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .opacity(1.)
            .child(crate::dock::Transformed::around(
                self.0.clone(),
                1.,
                (0.5, 0.5),
                (0., 0.),
            ))
    }
}

/// Puts the hidden window left of the whole virtual desktop, shown without activation.
fn park(window: &Window, size: (f32, f32)) {
    let Some(hwnd) = crate::native::hwnd_of(window) else {
        return;
    };
    let scale = window.scale_factor();
    let (width, height) = (
        (size.0 * scale).round() as i32,
        (size.1 * scale).round() as i32,
    );
    // SAFETY: the window of this process, on its own thread: styles and position only.
    unsafe {
        let hwnd = HWND(hwnd as *mut _);
        // The shell's popups have no frame (its window procedure removes it); this window keeps
        // the system's, which the outer size makes up for.
        let (mut outer, mut client) = (RECT::default(), RECT::default());
        let _ = GetWindowRect(hwnd, &mut outer);
        let _ = GetClientRect(hwnd, &mut client);
        let (width, height) = (
            width + (outer.right - outer.left) - (client.right - client.left),
            height + (outer.bottom - outer.top) - (client.bottom - client.top),
        );
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let style = (style & !(WS_EX_APPWINDOW.0 as isize))
            | WS_EX_TOOLWINDOW.0 as isize
            | WS_EX_NOACTIVATE.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
        let _ = SetWindowPos(
            hwnd,
            None,
            GetSystemMetrics(SM_XVIRTUALSCREEN) - width - 4_000,
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
        );
    }
}

fn entry(n: usize, label: &str, kind: ItemKind, icon: Option<&str>, favorite: bool) -> Item {
    Item {
        id: format!("1.{n}"),
        label: label.into(),
        kind,
        icon: icon.map(str::to_owned),
        confirm: false,
        favorite,
    }
}

fn model_of_tiles() -> Model {
    let mut model = Model::new();
    let token = model.begin_home();
    let app = |n: usize, label: &str| entry(n, label, ItemKind::Application, None, false);
    model.accept_home(
        token,
        Home {
            recent: vec![
                app(1, "Visual Studio Code"),
                app(2, "Windows Terminal"),
                entry(3, "Lock", ItemKind::Command, Some("lock"), false),
                app(4, "File Explorer"),
                app(5, "Microsoft Teams"),
            ],
            favorites: vec![
                app(6, "Firefox"),
                entry(7, "Restart gloof", ItemKind::Command, Some("gloof"), true),
                entry(
                    8,
                    "Settings: Theme",
                    ItemKind::Command,
                    Some("settings"),
                    true,
                ),
            ],
        },
    );
    // The second tile of Recent is the one the keyboard is on.
    model.press(Key::Down, false);
    model.press(Key::Right, false);
    model
}

fn model_of_results() -> Model {
    let mut model = model_of_tiles();
    let Typed::Query { seq, .. } = model.typed("te") else {
        panic!("a query");
    };
    model.accept_query(QueryResult {
        seq,
        results: vec![
            entry(1, "Windows Terminal", ItemKind::Application, None, false),
            entry(2, "Microsoft Teams", ItemKind::Application, None, false),
            entry(
                3,
                "Settings: Theme",
                ItemKind::Command,
                Some("settings"),
                false,
            ),
            entry(4, "Task Manager", ItemKind::Application, None, false),
        ],
        superseded: false,
    });
    model
}

/// The RGB pixels of a PNG written by the capture.
fn decode(path: &std::path::Path) -> (usize, usize, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(path).expect("capture file"),
    ))
    .read_info()
    .expect("png header");
    let mut buffer = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut buffer).expect("png frame");
    assert_eq!(info.color_type, png::ColorType::Rgb);
    (info.width as usize, info.height as usize, buffer)
}

/// A captured card, read in logical pixels.
struct Shot {
    width: usize,
    height: usize,
    rgb: Vec<u8>,
    scale: f32,
}

impl Shot {
    fn read(path: &std::path::Path, logical_width: f32) -> Self {
        let (width, height, rgb) = decode(path);
        Self {
            width,
            height,
            rgb,
            scale: width as f32 / logical_width,
        }
    }

    fn at(&self, x: f32, y: f32) -> [i32; 3] {
        let (x, y) = (
            (x * self.scale).round() as usize,
            (y * self.scale).round() as usize,
        );
        let index = (y * self.width + x) * 3;
        [
            i32::from(self.rgb[index]),
            i32::from(self.rgb[index + 1]),
            i32::from(self.rgb[index + 2]),
        ]
    }

    /// How far two pixels are apart, in the channel that differs most.
    fn apart(a: [i32; 3], b: [i32; 3]) -> i32 {
        (0..3).map(|c| (a[c] - b[c]).abs()).max().unwrap_or(0)
    }

    /// Pixels of the box (logical `x`, `y`, width, height) that differ from `from` by more than
    /// `margin`: what is drawn there beyond the plain surface.
    fn lit(&self, x: f32, y: f32, width: f32, height: f32, from: [i32; 3], margin: i32) -> usize {
        let mut lit = 0;
        let mut row = y;
        while row < y + height {
            let mut column = x;
            while column < x + width {
                lit += usize::from(Self::apart(self.at(column, row), from) > margin);
                column += 1. / self.scale;
            }
            row += 1. / self.scale;
        }
        lit
    }
}

/// A state to draw: its presentation, the size of its window, and the model it shows.
struct Scene {
    name: &'static str,
    kind: Kind,
    /// The window, in logical pixels: the card of the Flyout, or the screen of the Fullscreen.
    size: (f32, f32),
    model: Model,
}

impl Scene {
    fn card(name: &'static str, model: Model) -> Self {
        let theme = crate::popup_theme::current();
        let border = theme.launcher_surface(Kind::Flyout).border_vertical();
        Self {
            name,
            kind: Kind::Flyout,
            size: (
                WIDTH,
                layout::flyout_height(&model, &crate::popup_theme::launcher_look(), border),
            ),
            model,
        }
    }

    fn screen(name: &'static str, model: Model) -> Self {
        Self {
            name,
            kind: Kind::Overlay,
            size: SCREEN,
            model,
        }
    }
}

/// The screen of a Fullscreen scene.
const SCREEN: (f32, f32) = (1280., 720.);

/// Opens a window per scene, captures each, and returns the images' paths.
fn shoot(scenes: Vec<Scene>) -> Vec<std::path::PathBuf> {
    let folder = std::env::var_os("LOOF_LAUNCHER_SHOTS")
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    let _ = std::fs::create_dir_all(&folder);
    let outputs: Vec<std::path::PathBuf> = scenes
        .iter()
        .map(|scene| folder.join(format!("loof-launcher-243-{}.png", scene.name)))
        .collect();
    for out in &outputs {
        let _ = std::fs::remove_file(out);
    }
    let targets = outputs.clone();
    let scenes = Rc::new(RefCell::new(Some(scenes)));
    Application::new().run(move |cx| {
        let registration = loof_gpui_kit::presentation::register().expect("presentation");
        std::mem::forget(registration);
        let (commands, core) = std::sync::mpsc::channel();
        // Nobody answers: the icons stay blank, which is what is drawn.
        std::mem::forget(core);
        let mut windows = Vec::new();
        for scene in scenes.borrow_mut().take().expect("scenes") {
            let setup = Setup {
                kind: scene.kind,
                width: WIDTH,
                card: None,
                model: scene.model,
                commands: commands.clone(),
                late_home: None,
                sample: false,
            };
            // Created hidden, and already left of every screen.
            // SAFETY: a read of the system's metrics.
            let left =
                unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) } as f32 - scene.size.0 - 4_300.;
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(gpui::px(left), gpui::px(0.)),
                            size(gpui::px(scene.size.0), gpui::px(scene.size.1)),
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
                        let view = cx.new(|cx| Launcher::new(1, setup, cx));
                        cx.new(|_| Hosted(view.into()))
                    },
                )
                .expect("window");
            windows.push((handle, scene.size));
        }
        let targets = targets.clone();
        cx.spawn(async move |cx| {
            for (handle, size) in &windows {
                for _ in 0..2 {
                    let _ = handle.update(cx, |_, window, _| park(window, *size));
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                }
            }
            for ((handle, _), target) in windows.iter().zip(&targets) {
                let result = loof_gpui_kit::capture::capture_to(*handle, cx, target).await;
                if let Err(error) = &result {
                    eprintln!("[capture] {error}");
                }
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
    outputs
}

fn model_of_question() -> Model {
    let mut model = model_of_results();
    let mut restart = entry(9, "Restart", ItemKind::Command, Some("restart"), false);
    restart.confirm = true;
    model.ask(restart);
    model
}

fn model_of_nothing_found() -> Model {
    let mut model = model_of_tiles();
    let Typed::Query { seq, .. } = model.typed("zq") else {
        panic!("a query");
    };
    model.accept_query(QueryResult {
        seq,
        results: Vec::new(),
        superseded: false,
    });
    model
}

#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chain"]
fn launcher_paints_pixels_in_all_its_states() {
    let paths = shoot(vec![
        Scene::card("tiles", model_of_tiles()),
        Scene::card("results", model_of_results()),
        Scene::card("question", model_of_question()),
        Scene::card("nothing", model_of_nothing_found()),
        Scene::screen("fullscreen-tiles", model_of_tiles()),
        Scene::screen("fullscreen-results", model_of_results()),
    ]);
    for path in &paths {
        assert!(path.exists(), "the capture wrote no image: {path:?}");
    }
    let lit = 40;
    // --- Tiles: the field, two captions, eight tiles with the second of Recent selected. --------
    let tiles = Shot::read(&paths[0], WIDTH);
    // The plain surface, in the padding of the card.
    let surface = tiles.at(5., 150.);
    assert!(
        tiles.lit(12. + 28., 9. + 12., 250., 22., surface, 60) >= lit,
        "the placeholder of the field is drawn"
    );
    assert!(
        tiles.lit(9. + 12., 62. + 14., 70., 14., surface, 50) >= 12,
        "the caption Recent is drawn"
    );
    let tile = (WIDTH - 2. * 9. - 16.) / 5.;
    let corner = |index: f32, y: f32| tiles.at(9. + index * (tile + 4.) + 6., y);
    assert!(
        Shot::apart(corner(1., 94. + 6.), surface) >= 12,
        "the selected tile has its fill"
    );
    assert!(
        Shot::apart(corner(0., 94. + 6.), surface) < 6,
        "the others have none"
    );
    // The icon of an application that has none yet: a quiet tile, not a letter and not nothing.
    let blank = tiles.at(9. + tile / 2., 94. + 9. + 16.);
    assert!(
        (6..60).contains(&Shot::apart(blank, surface)),
        "a blank tile waits for the icon of Visual Studio Code"
    );
    assert!(
        tiles.lit(9. + 4., 94. + 9. + 40., tile - 8., 14., surface, 50) >= 15,
        "the label of the first tile is drawn"
    );
    // A command draws its pictogram on its bordered tile.
    let lock = 9. + 2. * (tile + 4.) + tile / 2.;
    assert!(
        tiles.lit(lock - 9., 94. + 9. + 7., 18., 18., surface, 30) >= 15,
        "the pictogram of Lock is drawn"
    );

    // --- Results: four lines, the first selected, the footer. ----------------------------------
    let results = Shot::read(&paths[1], WIDTH);
    let surface = results.at(5., 150.);
    let selected = results.at(14., 62. + 20.);
    assert!(
        Shot::apart(selected, surface) >= 12,
        "the selected line has its fill"
    );
    assert!(
        Shot::apart(results.at(14., 62. + 80. + 20.), surface) < 6,
        "the others have none"
    );
    assert!(
        Shot::apart(results.at(34., 62. + 40. + 20.), surface) >= 6,
        "a line has the tile of its icon"
    );
    assert!(
        results.lit(58., 62. + 40. + 10., 120., 20., surface, 60) >= lit,
        "the label of the second line is drawn"
    );
    assert!(
        results.lit(WIDTH - 9. - 12. - 90., 62. + 10., 90., 20., selected, 50) >= 20,
        "the type is written on the selected line"
    );
    assert!(
        results.lit(
            WIDTH - 9. - 12. - 90.,
            62. + 40. + 10.,
            90.,
            20.,
            surface,
            50
        ) < 3,
        "and nowhere else"
    );
    assert!(
        results.lit(9. + 12., 62. + 160. + 4. + 8., 200., 16., surface, 50) >= lit,
        "the footer is drawn"
    );

    // --- The question of a command, and a search that found nothing. ---------------------------
    let question = Shot::read(&paths[2], WIDTH);
    let surface = question.at(5., 100.);
    assert!(
        question.lit(WIDTH / 2. - 60., 62. + 60., 120., 24., surface, 60) >= lit,
        "the question is asked"
    );
    let nothing = Shot::read(&paths[3], WIDTH);
    let surface = nothing.at(5., 40.);
    assert!(
        nothing.lit(9. + 12., 62. + 20., 120., 16., surface, 60) >= 20,
        "the line that says nothing was found is drawn"
    );

    // --- The Fullscreen presentation: the content, centred, on the Overlay. --------------------
    for index in [4, 5] {
        let screen = Shot::read(&paths[index], SCREEN.0);
        let surface = screen.at(20., 400.);
        let left = (SCREEN.0 - WIDTH) / 2.;
        assert!(
            screen.lit(left + 12. + 28., 130. + 12., 250., 22., surface, 60) >= lit,
            "the field is drawn, centred, at 18 % of the screen"
        );
        assert!(
            Shot::apart(screen.at(left - 20., 130. + 24.), surface) < 6,
            "and nothing is drawn beside it"
        );
    }
}

/// What the Theme sets in the test below: a taller field and taller lines, square corners, a red
/// selection, another tint.
const OVERRIDES: &[(&str, &str)] = &[
    ("launcher.frame.radius", "0px"),
    ("launcher.background.color", "#203040"),
    ("launcher.field.height", "64px"),
    ("launcher.items.height", "56px"),
    ("launcher.items.radius", "0px"),
    ("launcher.items.selected-background", "#ff0000"),
    ("launcher.tiles.height", "90px"),
];

#[test]
#[ignore = "opens GPUI windows outside every screen and reads their own swap chain"]
fn launcher_paints_what_a_theme_sets_for_it() {
    use loof_style::{Declaration, Layer, Origin, popup, resolve};
    let style = resolve(
        popup::tokens(),
        &[
            loof_style::derive::registry_layer(popup::tokens()),
            Layer {
                origin: Origin::Theme,
                declarations: OVERRIDES
                    .iter()
                    .map(|(name, raw)| Declaration {
                        name: (*name).to_owned(),
                        raw: (*raw).to_owned(),
                    })
                    .collect(),
            },
        ],
    );
    crate::popup_theme::set_style(&style);
    let paths = shoot(vec![
        Scene::card("themed-tiles", model_of_tiles()),
        Scene::card("themed-results", model_of_results()),
        Scene::screen("themed-fullscreen-results", model_of_results()),
    ]);
    for path in &paths {
        assert!(path.exists(), "the capture wrote no image: {path:?}");
    }
    // The window is the height of the look: field 64, rule 5, four lines of 56, footer 36, padding 18.
    let results = Shot::read(&paths[1], WIDTH);
    assert_eq!(results.height, (347. * results.scale).round() as usize);
    // The selected line is red, the one under it is the plain surface of the new tint.
    let selected = results.at(14., 9. + 64. + 5. + 28.);
    assert!(
        selected[0] > 200 && selected[1] < 60 && selected[2] < 60,
        "the selection has the red the Theme sets: {selected:?}"
    );
    let surface = results.at(5., 200.);
    assert!(
        Shot::apart(results.at(14., 9. + 64. + 5. + 56. + 28.), surface) < 8,
        "the others have no fill"
    );
    // Square corners: the very corner of the card is painted, not left clear.
    assert!(
        Shot::apart(results.at(0., 0.), surface) < 40,
        "a card without rounded corners has its corner"
    );
    // The tiles: ninety pixels high, and the footer of the selected one.
    let tiles = Shot::read(&paths[0], WIDTH);
    assert_eq!(
        tiles.height,
        ((9. * 2. + 64. + 5. + 2. * (32. + 90. + 4.) + 36.) * tiles.scale).round() as usize
    );
    // Fullscreen: the veil takes the tint the Theme sets, and the field is 64 high.
    let screen = Shot::read(&paths[2], SCREEN.0);
    let veil = screen.at(20., 400.);
    assert!(
        veil[2] > veil[0] && veil[2] > 30,
        "the veil has the bluish tint of the Theme: {veil:?}"
    );
}
