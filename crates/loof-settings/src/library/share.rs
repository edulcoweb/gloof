//! `Share`: the saved desktop as a `.gloof-setup` file.
//!
//! A dialog over the Library. The user names the Setup, signs it, may credit the wallpaper it
//! names, and chooses what goes with it:
//!
//! ```text
//! Share your desktop
//! Name                       Author
//! [ Night Harbor          ]  [ Mira                ]
//! Remix of Harbor by Joe
//! Wallpaper                  Title / Credit / Link (https://)
//! [x] Include my layout (Status bars, Docks and their Modules)
//! [ ] Embed my wallpaper (wallpaper.jpg, 1.4 MB)         <- off unless ticked
//! [x] Also keep it in my Setups
//! What stays on your computer
//!  · 2 Modules are not included (weather, notes)          <- from the core's own count
//!  · Pinned items, file paths and screen names never leave
//! (!) You have 3 unsaved changes. Share uses what is saved.
//!                                         [Cancel] [Share]
//! ```
//!
//! The core captures the **saved** configuration, never a draft (Settings only warns about them),
//! writes the wallpaper reference the author typed and reads the wallpaper file only when the box
//! is ticked; no path of this machine is ever written (`settings.setup.export`).
//! What this dialog reads from the machine is the *name and size* of the wallpaper file,
//! to say them next to the box: the bytes go nowhere until the box is ticked and `Share` pressed.
//!
//! The sentences of what is left out come from the core's own capture: a dry run of the export
//! (`keep` off, the wallpaper not embedded) whose archive is dropped, so that the dialog says what
//! the file would lack before anything is written.

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, ParentElement, SharedString, Styled,
    Window, div, prelude::*, px,
};
use loof_gpui_kit::banner::{Banner, BannerKind};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::checkbox::Checkbox;
use loof_gpui_kit::dialog::Dialog;
use loof_gpui_kit::text_input::TextInput;
use loof_gpui_kit::tokens::{Tokens, tokens};
use loof_ipc::setup::{ExportParams, ExportResult, MAX_NAME_CHARS, WallpaperShare};
use loof_settings_model::catalog::actions::PackageAction;
use loof_settings_model::setup::dropped_sentence;
use serde_json::Value;

use super::actions::ExportTarget;
use crate::app::Shell;

/// The dialog's width, like the other dialogs of Settings.
const DIALOG_WIDTH: f32 = 520.;
/// What the card of the dialog takes around its form: padding, title, description, the buttons and
/// a margin above and below.
const SHARE_CARD_CHROME: f32 = 260.;

/// The name used while the user has not typed one: only for the dry run that counts what is left
/// out; it is never written.
const DRY_RUN_NAME: &str = "My desktop";

/// What never leaves the computer, whatever the desktop holds.
pub const ALWAYS_LEFT_OUT: [&str; 3] = [
    "Pinned items, file paths and the names of your screens never leave your computer.",
    "Modules that are not built into gloof are not included: they are code.",
    "Only what you saved is shared. Your Windows wallpaper is shared as a reference, not as a file.",
];

/// What the machine says about the current wallpaper, for the box that embeds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WallpaperProbe {
    /// A picture of a kind a Setup can carry: the name it would have in the archive, and its size.
    Found {
        file: String,
        bytes: u64,
    },
    /// A solid colour, a slideshow, or no answer from Windows.
    NoPicture,
    /// Larger than a Setup may carry.
    TooLarge,
    /// Not a PNG, a JPEG or a WebP.
    Unsupported,
    Unreadable,
}

impl WallpaperProbe {
    /// Reads the name and the size of the current wallpaper. The bytes are dropped here.
    pub fn read() -> Self {
        use loof_winsys::wallpaper::{WallpaperError, read_current};
        match read_current(loof_ipc::setup::MAX_WALLPAPER_BYTES) {
            Ok(file) => Self::Found {
                file: format!("wallpaper.{}", file.kind.extension()),
                bytes: file.bytes.len() as u64,
            },
            Err(WallpaperError::None) => Self::NoPicture,
            Err(WallpaperError::TooLarge { .. }) => Self::TooLarge,
            Err(WallpaperError::Unsupported) => Self::Unsupported,
            Err(WallpaperError::Unreadable(_)) => Self::Unreadable,
        }
    }

    /// The box's label: `Embed my wallpaper (wallpaper.jpg, 1.4 MB)`.
    pub fn label(&self) -> String {
        match self {
            Self::Found { file, bytes } => {
                format!("Embed my wallpaper ({file}, {})", size_text(*bytes))
            }
            _ => "Embed my wallpaper".to_owned(),
        }
    }

    /// Why the box cannot be ticked, if it cannot.
    pub fn reason(&self) -> Option<&'static str> {
        match self {
            Self::Found { .. } => None,
            Self::NoPicture => {
                Some("Your wallpaper is not a picture file, so there is nothing to embed.")
            }
            Self::TooLarge => {
                Some("Your wallpaper is larger than 6 MB: a shared desktop cannot carry it.")
            }
            Self::Unsupported => Some("Only PNG, JPEG and WebP wallpapers can be embedded."),
            Self::Unreadable => Some("Your wallpaper file could not be read."),
        }
    }

    pub fn can_embed(&self) -> bool {
        matches!(self, Self::Found { .. })
    }
}

/// « 820 KB », « 1.4 MB ».
pub fn size_text(bytes: u64) -> String {
    const KB: f64 = 1024.;
    let kb = bytes as f64 / KB;
    if kb < 1000. {
        format!("{} KB", kb.round().max(1.))
    } else {
        format!("{:.1} MB", kb / KB)
    }
}

/// The note under the box once it is ticked: the file is shared as it is.
pub const EMBED_NOTE: &str =
    "The file is shared as it is. A photo may carry its metadata (camera, place, date).";

/// « You have 3 unsaved changes. … »
pub fn unsaved_text(count: usize) -> String {
    let changes = if count == 1 {
        "1 unsaved change".to_owned()
    } else {
        format!("{count} unsaved changes")
    };
    format!(
        "You have {changes}. Share uses your saved desktop, so they are not in the file. Save them first if they should be."
    )
}

/// What is wrong with the address of the wallpaper, if anything: the core takes `https://` only.
pub fn link_problem(link: &str) -> Option<&'static str> {
    let link = link.trim();
    if link.is_empty() {
        return None;
    }
    let ok = link.starts_with("https://")
        && link.len() > "https://".len()
        && !link.chars().any(|c| c.is_control() || c.is_whitespace());
    (!ok).then_some("Use an https:// address.")
}

/// What the user typed and ticked.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Form {
    pub name: String,
    pub author: String,
    pub wallpaper_title: String,
    pub wallpaper_credit: String,
    pub wallpaper_link: String,
    pub include_layout: bool,
    pub embed: bool,
    pub keep: bool,
}

fn some(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The parameters of the export: `base` is what the model knows (the remix it makes, the layout),
/// the form adds what the user said.
pub fn export_params(base: ExportParams, form: &Form) -> ExportParams {
    let wallpaper = WallpaperShare {
        title: some(&form.wallpaper_title),
        credit: some(&form.wallpaper_credit),
        url: some(&form.wallpaper_link),
        embed: form.embed,
    };
    let named = wallpaper.title.is_some()
        || wallpaper.credit.is_some()
        || wallpaper.url.is_some()
        || wallpaper.embed;
    ExportParams {
        name: form.name.trim().to_owned(),
        author: some(&form.author),
        wallpaper: named.then_some(wallpaper),
        include_desktop: form.include_layout,
        keep: form.keep,
        ..base
    }
}

/// Why `Share` is not available yet, if it is not.
pub fn blocker(form: &Form) -> Option<&'static str> {
    let name = form.name.trim();
    if name.is_empty() {
        return Some("Give your desktop a name.");
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Some("The name is too long.");
    }
    if form.author.trim().chars().count() > MAX_NAME_CHARS {
        return Some("The author is too long.");
    }
    link_problem(&form.wallpaper_link)
}

/// The sentences under « What stays on your computer »: what the core's capture left out, then the
/// ones that are always true.
pub fn left_out_sentences(
    left_out: &[loof_ipc::setup::Dropped],
    warnings: &[String],
) -> Vec<String> {
    let mut sentences: Vec<String> = left_out.iter().map(dropped_sentence).collect();
    sentences.extend(warnings.iter().cloned());
    sentences.extend(ALWAYS_LEFT_OUT.iter().map(|text| (*text).to_owned()));
    sentences
}

/// What the dialog keeps while it is open.
pub struct ShareUi {
    name: Entity<TextInput>,
    author: Entity<TextInput>,
    wallpaper_title: Entity<TextInput>,
    wallpaper_credit: Entity<TextInput>,
    wallpaper_link: Entity<TextInput>,
    include_layout: bool,
    embed: bool,
    keep: bool,
    wallpaper: WallpaperProbe,
    /// The sentences of the dry run, once the core has answered.
    left_out: Option<Vec<String>>,
    /// Each dry run has a number: a late answer to an earlier one is dropped.
    dry_run: u64,
}

impl ShareUi {
    fn new(wallpaper: WallpaperProbe, cx: &mut Context<Shell>) -> Self {
        let field = |cx: &mut Context<Shell>, placeholder: &'static str| {
            let input = cx.new(|cx| TextInput::new(cx).with_placeholder(placeholder));
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            input
        };
        Self {
            name: field(cx, "Name your desktop"),
            author: field(cx, "Your name or alias"),
            wallpaper_title: field(cx, "Title"),
            wallpaper_credit: field(cx, "Credit, such as Photo by Sam"),
            wallpaper_link: field(cx, "https://"),
            include_layout: true,
            embed: false,
            keep: true,
            wallpaper,
            left_out: None,
            dry_run: 0,
        }
    }

    /// What is typed and ticked now.
    pub fn form(&self, cx: &App) -> Form {
        Form {
            name: self.name.read(cx).value().to_owned(),
            author: self.author.read(cx).value().to_owned(),
            wallpaper_title: self.wallpaper_title.read(cx).value().to_owned(),
            wallpaper_credit: self.wallpaper_credit.read(cx).value().to_owned(),
            wallpaper_link: self.wallpaper_link.read(cx).value().to_owned(),
            include_layout: self.include_layout,
            embed: self.embed && self.wallpaper.can_embed(),
            keep: self.keep,
        }
    }

    /// For the demonstrations: the sentences the core would give.
    pub fn with_demo(mut self, left_out: Vec<String>) -> Self {
        self.left_out = Some(left_out);
        self
    }
}

impl Shell {
    /// **Share**: opens the dialog on the saved desktop.
    pub fn library_open_share(&mut self, cx: &mut Context<Self>) {
        if self.library.share.is_some() || self.library.is_busy() {
            return;
        }
        // The real wallpaper is read only on a machine with a core; the demonstrations and the
        // keyboard sweep say a plausible one.
        let wallpaper = if crate::offline::is_offline() || crate::inert::is_on() {
            WallpaperProbe::Found {
                file: "wallpaper.jpg".to_owned(),
                bytes: 1_470_000,
            }
        } else {
            WallpaperProbe::read()
        };
        let share = ShareUi::new(wallpaper, cx);
        self.library.share = Some(share);
        self.library_share_dry_run(cx);
        cx.notify();
    }

    pub fn library_close_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.share.take().is_some() {
            window.focus(&self.root_focus);
            cx.notify();
        }
    }

    /// Asks the core what the file would lack, without keeping or writing anything: an export of the
    /// saved desktop whose archive is dropped.
    fn library_share_dry_run(&mut self, cx: &mut Context<Self>) {
        if crate::offline::is_offline() {
            return;
        }
        let Some(share) = self.library.share.as_mut() else {
            return;
        };
        share.dry_run += 1;
        let number = share.dry_run;
        let form = share.form(cx);
        let mut params = self.settings.share_draft();
        params.name = DRY_RUN_NAME.to_owned();
        params.include_desktop = form.include_layout;
        let params = serde_json::to_value(&params).unwrap_or(Value::Null);
        let call = self.client.call_with_timeout(
            loof_ipc::setup::method::EXPORT,
            params,
            std::time::Duration::from_secs(30),
        );
        cx.spawn(async move |this, cx| {
            let reply = call.await;
            let _ = this.update(cx, |shell, cx| {
                let Some(share) = shell
                    .library
                    .share
                    .as_mut()
                    .filter(|share| share.dry_run == number)
                else {
                    return;
                };
                share.left_out = match reply.map_err(|error| error.to_string()).and_then(|value| {
                    serde_json::from_value::<ExportResult>(value).map_err(|error| error.to_string())
                }) {
                    Ok(result) => Some(left_out_sentences(&result.left_out, &result.warnings)),
                    // The core could not say: the sentences that are always true remain.
                    Err(reason) => {
                        log::warn!("The Share preview could not be made: {reason}");
                        Some(left_out_sentences(&[], &[]))
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn library_share_toggle(&mut self, which: Toggle, on: bool, cx: &mut Context<Self>) {
        let Some(share) = self.library.share.as_mut() else {
            return;
        };
        match which {
            Toggle::Layout => {
                share.include_layout = on;
                share.left_out = None;
                self.library_share_dry_run(cx);
            }
            Toggle::Embed => share.embed = on && share.wallpaper.can_embed(),
            Toggle::Keep => share.keep = on,
        }
        cx.notify();
    }

    /// `Share`: the file is made by the core, then the system's "Save as" box chooses where it goes.
    pub fn library_submit_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(share) = self.library.share.as_ref() else {
            return;
        };
        let form = share.form(cx);
        if blocker(&form).is_some() || self.library.is_busy() {
            return;
        }
        let params = export_params(self.settings.share_draft(), &form);
        self.library_close_share(window, cx);
        self.library_run(PackageAction::ExportSetup(params), ExportTarget::Prompt, cx);
    }

    /// The dialog, when it is open: the last child of the Library page.
    pub(crate) fn render_share_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let share = self.library.share.as_ref()?;
        let t = tokens(cx);
        let entity = cx.entity();
        let form = share.form(cx);
        let blocked = blocker(&form);
        let unsaved = self.settings.unsaved_for_share();
        let remix = self
            .settings
            .remix_of()
            .map(|remix| loof_settings_model::catalog::remix_text(&remix));

        let labelled = |label: &'static str, input: &Entity<TextInput>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(t.spacing.xs))
                .child(field_label(&t, label))
                .child(input.clone())
        };
        let toggle =
            |id: &'static str, label: String, checked: bool, which: Toggle, disabled: bool| {
                let entity = entity.clone();
                Checkbox::new(id, checked)
                    .label(label)
                    .disabled(disabled)
                    .on_toggle(move |on, _, cx| {
                        entity.update(cx, |shell, cx| shell.library_share_toggle(which, on, cx));
                    })
            };

        let name_row = div()
            .flex()
            .gap(px(t.spacing.lg))
            .child(labelled("Name", &share.name))
            .child(labelled("Author", &share.author));
        let wallpaper_block = div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.md))
            .child(field_label(&t, "Wallpaper it names (optional)"))
            .child(
                div()
                    .flex()
                    .gap(px(t.spacing.lg))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(share.wallpaper_title.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(share.wallpaper_credit.clone()),
                    ),
            )
            .child(share.wallpaper_link.clone())
            .children(link_problem(&form.wallpaper_link).map(|problem| {
                div()
                    .text_size(px(t.typography.small))
                    .text_color(t.colors.danger)
                    .child(problem)
            }));
        let embed_ok = share.wallpaper.can_embed();
        let options = div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.md))
            .child(toggle(
                "share-layout",
                "Include my layout (Bars, Docks and their Modules)".to_owned(),
                share.include_layout,
                Toggle::Layout,
                false,
            ))
            .child(toggle(
                "share-embed",
                share.wallpaper.label(),
                share.embed && embed_ok,
                Toggle::Embed,
                !embed_ok,
            ))
            .children(
                share
                    .wallpaper
                    .reason()
                    .map(|reason| quiet_line(&t, reason.to_owned())),
            )
            .children((share.embed && embed_ok).then(|| quiet_line(&t, EMBED_NOTE.to_owned())))
            .child(toggle(
                "share-keep",
                "Also keep it in my shared desktops".to_owned(),
                share.keep,
                Toggle::Keep,
                false,
            ));
        let left_out = div()
            .flex()
            .flex_col()
            .gap(px(t.spacing.xs))
            .child(field_label(&t, "What stays on your computer"))
            .children(match &share.left_out {
                Some(sentences) => sentences
                    .iter()
                    .map(|sentence| bullet(&t, sentence.clone()))
                    .collect::<Vec<_>>(),
                None => vec![quiet_line(
                    &t,
                    "Checking what your desktop holds…".to_owned(),
                )],
            });

        let cancel = entity.clone();
        let submit = entity.clone();
        let dismiss = entity.clone();
        let mut share_button = Button::new("share-submit", "Share")
            .primary()
            .disabled(blocked.is_some());
        if let Some(reason) = blocked {
            share_button = share_button.tooltip(reason);
        }
        let dialog =
            Dialog::new("share-dialog")
                .width(DIALOG_WIDTH)
                .title("Share your desktop")
                .description(
                    "Turns your saved desktop into a .gloof-setup file that anyone can try on.",
                )
                .on_dismiss(move |window: &mut Window, cx: &mut App| {
                    dismiss.update(cx, |shell, cx| shell.library_close_share(window, cx));
                })
                .child(
                    div()
                        .id("share-form")
                        .flex()
                        .flex_col()
                        .gap(px(t.spacing.xl))
                        // The form scrolls when the window is short (704 x 480 at the least).
                        .max_h(px(crate::layout::dialog_body_max(
                            self.viewport_height.get(),
                            SHARE_CARD_CHROME,
                        )))
                        .overflow_y_scroll()
                        .child(name_row)
                        .children(remix.map(|remix| quiet_line(&t, remix)))
                        .child(wallpaper_block)
                        .child(options)
                        .child(left_out)
                        .children((unsaved > 0).then(|| {
                            Banner::new("share-unsaved", BannerKind::Warning, unsaved_text(unsaved))
                        })),
                )
                .action(Button::new("share-cancel", "Cancel").ghost().on_click(
                    move |window, cx| {
                        cancel.update(cx, |shell, cx| shell.library_close_share(window, cx));
                    },
                ))
                .action(share_button.on_click(move |window, cx| {
                    submit.update(cx, |shell, cx| shell.library_submit_share(window, cx));
                }));
        Some(dialog.into_any_element())
    }
}

#[derive(Clone, Copy)]
enum Toggle {
    Layout,
    Embed,
    Keep,
}

fn field_label(t: &Tokens, text: &'static str) -> AnyElement {
    div()
        .text_size(px(t.typography.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.text_muted)
        .child(text)
        .into_any_element()
}

fn quiet_line(t: &Tokens, text: String) -> AnyElement {
    div()
        .text_size(px(t.typography.small))
        .text_color(t.colors.text_muted)
        .child(SharedString::from(text))
        .into_any_element()
}

fn bullet(t: &Tokens, text: String) -> AnyElement {
    div()
        .flex()
        .items_baseline()
        .gap(px(t.spacing.md))
        .text_size(px(t.typography.small))
        .text_color(t.colors.text)
        .child(div().flex_none().text_color(t.colors.text_faint).child("·"))
        .child(div().flex_1().min_w_0().child(SharedString::from(text)))
        .into_any_element()
}

/// The demonstration of the dialog: a probe and the sentences the core would give.
pub(crate) fn demo_dialog(shell: &mut Shell, ticked: bool, cx: &mut Context<Shell>) {
    let ui = ShareUi::new(
        WallpaperProbe::Found {
            file: "wallpaper.jpg".to_owned(),
            bytes: 1_470_000,
        },
        cx,
    )
    .with_demo(left_out_sentences(
        &[loof_ipc::setup::Dropped {
            kind: loof_ipc::setup::DroppedKind::ThirdPartyModules,
            count: 2,
            names: vec!["weather".to_owned(), "notes".to_owned()],
        }],
        &[],
    ));
    ui.name
        .update(cx, |input, cx| input.set_value("Night Harbor", cx));
    ui.author
        .update(cx, |input, cx| input.set_value("Mira", cx));
    ui.wallpaper_credit
        .update(cx, |input, cx| input.set_value("Photo by Sam", cx));
    shell.library.share = Some(ShareUi {
        embed: ticked,
        ..ui
    });
}

#[cfg(test)]
mod tests {
    use loof_ipc::setup::{Dropped, DroppedKind};

    use super::*;

    fn base() -> ExportParams {
        ExportParams {
            id: None,
            name: String::new(),
            author: None,
            description: None,
            remix_of: Some(loof_ipc::setup::RemixOf {
                id: "harbor".to_owned(),
                name: "Harbor".to_owned(),
                author: Some("Joe".to_owned()),
            }),
            wallpaper: None,
            include_desktop: true,
            keep: false,
        }
    }

    fn form() -> Form {
        Form {
            name: "  Night Harbor ".to_owned(),
            include_layout: true,
            ..Form::default()
        }
    }

    #[test]
    fn the_wallpaper_box_says_the_file_and_its_size_and_is_off_by_default() {
        let found = WallpaperProbe::Found {
            file: "wallpaper.jpg".to_owned(),
            bytes: 1_470_000,
        };
        assert_eq!(found.label(), "Embed my wallpaper (wallpaper.jpg, 1.4 MB)");
        assert!(found.can_embed() && found.reason().is_none());
        // Nothing is embedded unless the box was ticked.
        let params = export_params(base(), &form());
        assert_eq!(params.wallpaper, None);
        assert_eq!(size_text(820 * 1024), "820 KB");
        assert_eq!(size_text(10), "1 KB");
        for probe in [
            WallpaperProbe::NoPicture,
            WallpaperProbe::TooLarge,
            WallpaperProbe::Unsupported,
            WallpaperProbe::Unreadable,
        ] {
            assert!(!probe.can_embed() && probe.reason().is_some());
            assert_eq!(probe.label(), "Embed my wallpaper");
        }
    }

    #[test]
    fn the_form_adds_what_was_typed_to_what_the_model_knows() {
        let typed = Form {
            author: " Mira ".to_owned(),
            wallpaper_credit: "Photo by Sam".to_owned(),
            wallpaper_link: "https://example.com/harbor.jpg".to_owned(),
            embed: true,
            keep: true,
            ..form()
        };
        let params = export_params(base(), &typed);
        assert_eq!(params.name, "Night Harbor");
        assert_eq!(params.author.as_deref(), Some("Mira"));
        // The remix provenance is the model's; the form never touches it.
        assert_eq!(params.remix_of, base().remix_of);
        assert!(params.keep && params.include_desktop);
        let wallpaper = params.wallpaper.expect("a wallpaper reference");
        assert_eq!(wallpaper.title, None);
        assert_eq!(wallpaper.credit.as_deref(), Some("Photo by Sam"));
        assert!(wallpaper.embed);
        // Look only: the layout is left out.
        let params = export_params(
            base(),
            &Form {
                include_layout: false,
                ..form()
            },
        );
        assert!(!params.include_desktop);
    }

    #[test]
    fn share_waits_for_a_name_and_a_good_address() {
        assert_eq!(blocker(&Form::default()), Some("Give your desktop a name."));
        assert_eq!(blocker(&form()), None);
        let long = Form {
            name: "n".repeat(MAX_NAME_CHARS + 1),
            ..form()
        };
        assert_eq!(blocker(&long), Some("The name is too long."));
        for bad in [
            "http://example.com",
            "example.com",
            "https://",
            "https://a b",
        ] {
            let form = Form {
                wallpaper_link: bad.to_owned(),
                ..form()
            };
            assert_eq!(blocker(&form), Some("Use an https:// address."), "{bad}");
        }
        assert_eq!(link_problem(""), None);
        assert_eq!(link_problem("https://example.com/a.jpg"), None);
    }

    #[test]
    fn unsaved_changes_are_counted_and_said_not_to_be_shared() {
        assert!(unsaved_text(1).starts_with("You have 1 unsaved change."));
        assert!(unsaved_text(3).starts_with("You have 3 unsaved changes."));
        assert!(unsaved_text(3).contains("not in the file"));
    }

    #[test]
    fn what_stays_home_starts_with_what_the_core_left_out() {
        let dropped = [Dropped {
            kind: DroppedKind::ThirdPartyModules,
            count: 2,
            names: vec!["weather".to_owned(), "notes".to_owned()],
        }];
        let sentences = left_out_sentences(&dropped, &["Careful.".to_owned()]);
        assert_eq!(sentences[0], "2 Modules are not included (weather, notes)");
        assert_eq!(sentences[1], "Careful.");
        assert_eq!(sentences.len(), 2 + ALWAYS_LEFT_OUT.len());
        // Without an answer from the core, the sentences that are always true remain.
        assert_eq!(left_out_sentences(&[], &[]).len(), ALWAYS_LEFT_OUT.len());
    }
}
