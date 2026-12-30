//! Kit gallery: each widget in each of its states. Visual acceptance test bench.
//!
//! Thin shell around `loof_gpui_kit::gallery` (the gallery code lives in the library, so that
//! Settings opens it in its own process): creates the application, installs tokens, keyboard and
//! presentation, reads the command line.
//!
//! ```powershell
//! cd crates/loof-gpui-host
//! cargo run -p loof-gpui-kit --example gallery                 # interactive, with navigation
//! cargo run -p loof-gpui-kit --example gallery -- --page buttons
//! cargo run -p loof-gpui-kit --example gallery -- --list       # page names
//! ```

use gpui::{App, Application};
use loof_gpui_kit::gallery::{self, Options, Page};
use loof_gpui_kit::icons::KitAssets;
use loof_gpui_kit::tokens::Tokens;

/// The title, by which a trial finds the window.
const TITLE: &str = "gloof kit gallery";

struct Args {
    options: Options,
    list: bool,
}

fn parse_args() -> Args {
    let mut args = Args {
        options: Options {
            title: TITLE.into(),
            ..Options::default()
        },
        list: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--list" => args.list = true,
            "--dialog" => args.options.dialog = true,
            "--toasts" => args.options.toasts = true,
            "--page" => {
                let name = it.next().unwrap_or_default();
                match Page::parse(&name) {
                    Some(page) => {
                        args.options.page = page;
                        args.options.nav = false;
                    }
                    None => {
                        eprintln!("unknown page: {name}");
                        std::process::exit(2);
                    }
                }
            }
            "--size" => {
                let spec = it.next().unwrap_or_default();
                if let Some((w, h)) = spec.split_once('x')
                    && let (Ok(w), Ok(h)) = (w.parse(), h.parse())
                {
                    args.options.size = Some((w, h));
                }
            }
            other => eprintln!("argument ignored: {other}"),
        }
    }
    args
}

fn main() {
    let args = parse_args();
    if args.list {
        for page in Page::ALL {
            println!("{}", page.name());
        }
        return;
    }
    loof_gpui_kit::presentation::install_logger();
    Application::new()
        .with_assets(KitAssets)
        .run(move |cx: &mut App| {
            match loof_gpui_kit::presentation::register() {
                Ok(registration) => std::mem::forget(registration),
                Err(error) => {
                    eprintln!("presentation rejected: {error}");
                    cx.quit();
                    return;
                }
            }
            Tokens::fallback().install(cx);
            loof_gpui_kit::init(cx);
            match gallery::open_window(cx, args.options) {
                // In-process capture on demand (LOOF_SETTINGS_GPUI_CAPTURE…): never the screen.
                Ok(handle) => loof_gpui_kit::capture::spawn_if_requested(handle, cx),
                Err(error) => {
                    eprintln!("window not opened: {error}");
                    cx.quit();
                    return;
                }
            }
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}
