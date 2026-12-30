//! Kit gallery: each widget in each of its states. Visual acceptance test bench.
//!
//! Two entry points: the `gallery` example (`cargo run -p loof-gpui-kit --example gallery`, a thin
//! shell that creates the application and reads the command line) and [`open_window`], which
//! Settings calls (Advanced › Developer mode) to open the gallery in **its own process**, without
//! cargo: the window is added to the already-running application, whose tokens, kit keyboard and
//! presentation provider it reuses.
//!
//! ```powershell
//! cd crates/loof-gpui-host
//! cargo run -p loof-gpui-kit --example gallery                 # interactive, with navigation
//! cargo run -p loof-gpui-kit --example gallery -- --page buttons
//! cargo run -p loof-gpui-kit --example gallery -- --list       # page names
//! ```
//!
//! The "hover" and "focus" states of the matrices are frozen (`.preview(…)`): a capture cannot
//! hold the mouse. The "Live" section of each page stays interactive.

mod layout;
mod page_buttons;
mod page_choices;
mod page_color;
mod page_feedback;
mod page_fields;
mod page_navigation;
mod page_numeric;
mod page_overlays;
mod page_scroll;
mod page_select;
mod page_sidebar;
mod page_toggles;
mod page_tokens;
mod page_type;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FontWeight, IntoElement, Render, SharedString,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions, div, prelude::*, px, size,
};

use crate::button::Button;
use crate::checkbox::Checked;
use crate::dialog::{Dialog, DialogKind};
use crate::tabs::{TabItem, Tabs};
use crate::toast::{ToastCenter, ToastKind};
use crate::tokens::tokens;

/// The gallery pages, in navigation order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Buttons,
    Toggles,
    Choices,
    Numeric,
    Select,
    Color,
    Navigation,
    Sidebar,
    Feedback,
    Overlays,
    Scroll,
    Tokens,
    Type,
    Fields,
}

impl Page {
    pub const ALL: [Page; 14] = [
        Page::Buttons,
        Page::Toggles,
        Page::Choices,
        Page::Numeric,
        Page::Select,
        Page::Color,
        Page::Navigation,
        Page::Sidebar,
        Page::Feedback,
        Page::Overlays,
        Page::Scroll,
        Page::Tokens,
        Page::Type,
        Page::Fields,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Page::Buttons => "buttons",
            Page::Toggles => "toggles",
            Page::Choices => "choices",
            Page::Numeric => "numeric",
            Page::Select => "select",
            Page::Color => "color",
            Page::Navigation => "navigation",
            Page::Sidebar => "sidebar",
            Page::Feedback => "feedback",
            Page::Overlays => "overlays",
            Page::Scroll => "scroll",
            Page::Tokens => "tokens",
            Page::Type => "type",
            Page::Fields => "fields",
        }
    }

    /// Short label of the tab.
    pub fn tab(self) -> &'static str {
        match self {
            Page::Buttons => "Buttons",
            Page::Toggles => "Toggles",
            Page::Choices => "Choices",
            Page::Numeric => "Numeric",
            Page::Select => "Select",
            Page::Color => "Color",
            Page::Navigation => "Tabs",
            Page::Sidebar => "Sidebar",
            Page::Feedback => "Banners",
            Page::Overlays => "Overlays",
            Page::Scroll => "Scroll",
            Page::Tokens => "Colors",
            Page::Type => "Type",
            Page::Fields => "Fields",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Buttons => "Buttons",
            Page::Toggles => "Switch and checkbox",
            Page::Choices => "Choice cards and segmented control",
            Page::Numeric => "Slider and number field",
            Page::Select => "Select",
            Page::Color => "Color picker",
            Page::Navigation => "Tabs and breadcrumb",
            Page::Sidebar => "Sidebar",
            Page::Feedback => "Cost marks and banner",
            Page::Overlays => "Toast, tooltip and dialog",
            Page::Scroll => "Scroll area",
            Page::Tokens => "Design tokens: colors",
            Page::Type => "Design tokens: shape, type and shadows",
            Page::Fields => "Text input and virtual list",
        }
    }

    /// Window size that shows the whole page (captures): 1180 px wide, height depending on the
    /// page.
    pub fn size(self) -> (f32, f32) {
        let height = match self {
            Page::Buttons | Page::Toggles | Page::Scroll => 600.,
            Page::Fields => 880.,
            Page::Numeric | Page::Select | Page::Color | Page::Choices | Page::Navigation => 900.,
            Page::Sidebar | Page::Feedback | Page::Tokens => 700.,
            Page::Overlays => 740.,
            Page::Type => 640.,
        };
        (1180., height)
    }

    pub fn parse(name: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|page| page.name() == name)
    }
}

/// Values of the gallery's "live" widgets.
pub struct Live {
    pub switch: bool,
    pub checkbox: Checked,
    pub card: SharedString,
    pub segment: SharedString,
    pub slider: f64,
    pub number: f64,
    pub select: SharedString,
    pub color: gpui::Rgba,
    pub tab: SharedString,
    pub dialog_open: bool,
}

pub struct Gallery {
    pub page: Page,
    pub live: Live,
    pub fields: page_fields::Fields,
    pub toasts: Entity<ToastCenter>,
    /// Navigation between pages: absent in capture mode.
    nav: bool,
}

impl Render for Gallery {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens(cx);
        let body: AnyElement = match self.page {
            Page::Buttons => page_buttons::render(self, &t, cx),
            Page::Toggles => page_toggles::render(self, &t, cx),
            Page::Choices => page_choices::render(self, &t, cx),
            Page::Numeric => page_numeric::render(self, &t, cx),
            Page::Select => page_select::render(self, &t, cx),
            Page::Color => page_color::render(self, &t, cx),
            Page::Navigation => page_navigation::render(self, &t, cx),
            Page::Sidebar => page_sidebar::render(self, &t, cx),
            Page::Feedback => page_feedback::render(self, &t, cx),
            Page::Overlays => page_overlays::render(self, &t, cx),
            Page::Scroll => page_scroll::render(self, &t, cx),
            Page::Tokens => page_tokens::render(self, &t, cx),
            Page::Type => page_type::render(self, &t, cx),
            Page::Fields => page_fields::render(self, &t, cx),
        };
        let entity = cx.entity();
        // The gallery navigation is made of the kit's tabs.
        let nav = self.nav.then(|| {
            Tabs::new("gallery-pages")
                .tabs(Page::ALL.map(|page| TabItem::new(page.name(), page.tab())))
                .selected(self.page.name())
                .on_select({
                    let entity = entity.clone();
                    move |id, _, cx| {
                        if let Some(page) = Page::parse(id) {
                            entity.update(cx, |gallery, cx| {
                                gallery.page = page;
                                cx.notify();
                            })
                        }
                    }
                })
        });
        let dialog = self.live.dialog_open.then(|| {
            let close = {
                let entity = entity.clone();
                move |_: &mut Window, cx: &mut App| {
                    entity.update(cx, |gallery, cx| {
                        gallery.live.dialog_open = false;
                        cx.notify();
                    })
                }
            };
            Dialog::new("gallery-dialog")
                .kind(DialogKind::Danger)
                .title("Discard unsaved changes?")
                .description("Tab cycles inside the dialog. Esc or either button closes it.")
                .action(Button::new("dlg-live-keep", "Keep editing").on_click(close.clone()))
                .action(
                    Button::new("dlg-live-discard", "Discard")
                        .danger()
                        .on_click(close.clone()),
                )
                .on_dismiss(close)
        });
        crate::focus::tab_navigation(div().id("gallery-root"))
            .relative()
            .size_full()
            .bg(t.colors.bg)
            .text_color(t.colors.text)
            .font_family(t.typography.font.clone())
            .text_size(px(t.typography.body))
            .px(px(24.))
            .py(px(16.))
            .flex()
            .flex_col()
            .children(nav)
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .mt(px(12.))
                    .child(
                        div()
                            .text_size(px(t.typography.title))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.colors.text_strong)
                            .child(self.page.title()),
                    )
                    .child(
                        div()
                            .text_color(t.colors.text_muted)
                            .child("loof-gpui-kit gallery"),
                    ),
            )
            // The page scrolls under the tabs and the title: a window smaller than the page shows
            // all of its content.
            .child(
                crate::scroll_area::ScrollArea::new(gpui::SharedString::from(format!(
                    "gallery-scroll-{}",
                    self.page.name()
                )))
                .flex_1()
                .min_h(px(0.))
                .mt(px(8.))
                .child(body),
            )
            .child(self.toasts.clone())
            .children(dialog)
    }
}

/// Title of the gallery window opened by default.
pub const WINDOW_TITLE: &str = "gloof UI kit";

/// What [`open_window`] opens.
#[derive(Clone, Debug)]
pub struct Options {
    pub page: Page,
    /// Navigation between pages (the kit's tabs); without it, the page alone (captures).
    pub nav: bool,
    /// Size of the client area in logical pixels; by default that of the navigation, or that of
    /// the page without navigation.
    pub size: Option<(f32, f32)>,
    /// Opens the modal dialog right away (capture).
    pub dialog: bool,
    /// Shows a stack of toasts right away (capture).
    pub toasts: bool,
    pub title: SharedString,
}

impl Default for Options {
    /// The navigable gallery, as a developer sees it: first page, title "gloof UI kit".
    fn default() -> Self {
        Self {
            page: Page::Buttons,
            nav: true,
            size: None,
            dialog: false,
            toasts: false,
            title: WINDOW_TITLE.into(),
        }
    }
}

/// Opens a gallery window in the running application.
///
/// Creates neither `Application`, nor tokens, nor presentation provider: the caller has already
/// installed the tokens ([`Tokens::install`](crate::tokens::Tokens::install)), the keyboard
/// ([`crate::init`]) and, under Windows, [`crate::presentation::register`], and registered
/// [`crate::icons::KitAssets`] (or an asset source that contains them). Closing the window does not
/// quit the application; it is up to the caller to decide when it quits.
pub fn open_window(cx: &mut App, options: Options) -> gpui::Result<WindowHandle<Gallery>> {
    let (width, height) = options.size.unwrap_or_else(|| {
        if options.nav {
            (1180., 860.)
        } else {
            options.page.size()
        }
    });
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(options.title.clone()),
                appears_transparent: false,
                ..Default::default()
            }),
            focus: true,
            show: true,
            kind: WindowKind::Normal,
            window_background: WindowBackgroundAppearance::Opaque,
            ..Default::default()
        },
        |_, cx| {
            cx.new(|cx| Gallery {
                page: options.page,
                nav: options.nav,
                fields: page_fields::Fields::new(cx),
                toasts: cx.new(|cx| {
                    let mut center = ToastCenter::new();
                    if options.toasts {
                        for (kind, text) in [
                            (ToastKind::Success, "Layout saved."),
                            (ToastKind::Warning, "The core is slow to answer."),
                            (ToastKind::Error, "Could not reach the core."),
                        ] {
                            center.push_for(kind, text, std::time::Duration::from_secs(600), cx);
                        }
                    }
                    center
                }),
                live: Live {
                    switch: true,
                    checkbox: Checked::No,
                    card: "dark".into(),
                    segment: "b".into(),
                    slider: 40.,
                    number: 96.,
                    select: "dock".into(),
                    color: crate::tokens::hex(0xb853ca),
                    tab: "themes".into(),
                    dialog_open: options.dialog,
                },
            })
        },
    )
}
