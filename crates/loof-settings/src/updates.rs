//! The in-app update: the Updates page (System group), the "Apply anyway"
//! confirmation and the calls to the core behind them.
//!
//! The page follows the reviewed mockup: one
//! status block (an icon, a title, a line, at most one action), *What's new* flat under it, a
//! compact *History*, then the *Preferences* as rows of the shared grammar ([`crate::section`]). A blocked installation keeps the block
//! and the installed release notes only. Opening the page acknowledges an unseen rollback, whose
//! global banner the block replaces here.
//!
//! The renderer asks, the core checks and executes: every `settings.update.*` call answers with the
//! whole [`UpdateStatus`], which replaces the one in [`crate::model::Model::update`] (as does each
//! push on the `update` topic, see `Model::apply`). The words, sizes and dates come from
//! `loof_settings_model::update`; nothing here decides anything beyond drawing them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    Animation, AnimationExt, AnyElement, App, Context, Entity, FontWeight, Hsla, IntoElement,
    RenderOnce, ScrollHandle, SharedString, Transformation, Window, div, img, percentage,
    prelude::*, px, relative,
};
use loof_gpui_kit::button::Button;
use loof_gpui_kit::choice_cards::Choice;
use loof_gpui_kit::dialog::{Dialog, DialogKind};
use loof_gpui_kit::focus::activatable_row;
use loof_gpui_kit::icons::{Icon, icon};
use loof_gpui_kit::scroll_area::ScrollArea;
use loof_gpui_kit::select::Select;
use loof_gpui_kit::switch::Switch;
use loof_gpui_kit::toast::ToastKind;
use loof_gpui_kit::tokens::Tokens;
use loof_ipc::update::{
    ApplyRequest, Channel, DismissRequest, SetAutoCheckRequest, SetChannelRequest, UpdateStatus,
    method,
};
use loof_settings_model::release_notes;
use loof_settings_model::repair::DOWNLOAD_URL;
use loof_settings_model::update::{self as words, Action, Glyph, Hero, Progress, Tone};
use serde_json::{Value, json};

use crate::app::Shell;
use crate::client::CallError;
use crate::layout::centered;
use crate::model::Link;
use crate::motion::reduced_motion;
use crate::section::{CONTROL_WIDTH, GROUP_GAP, PAGE_TOP, Row, section_head};

/// What the Updates page remembers of its own, for this session.
#[derive(Debug, Default)]
pub(crate) struct Ui {
    /// The version the "Apply anyway" confirmation is open for.
    pub confirm: Option<String>,
    /// The release notes on offer are unfolded past their first blocks ("Show all").
    pub notes_expanded: bool,
    /// The notes of the installed release are unfolded (*What's new in this version*).
    pub installed_open: bool,
    /// The link of the release notes under the pointer: its block and its rank in that block.
    pub hovered_link: Option<crate::release_notes::HoveredLink>,
    /// The transaction of the history whose *Details* are open.
    pub details: Option<String>,
    /// The history shows every transaction the core sent, not only the last ones.
    pub history_all: bool,
    /// The rollback this page acknowledged, so that it asks once.
    pub acknowledged: Option<String>,
    /// The page's scroll, to bring *History* up from the status block's *Details*.
    pub scroll: ScrollHandle,
    /// The channel list opens with the page (the `updates-channel-open` capture).
    pub channel_open: bool,
    /// The Theme whose section of `Themes` is unfolded: `None` or `Some(None)`, none (the default);
    /// `Some(Some(id))`, the one the user chose or came for.
    pub theme_open: Option<Option<String>>,
    /// Each gesture on `Themes` takes a number, so that the motion of the unfolding and of the arrival
    /// plays again.
    pub theme_epoch: u64,
    /// The Theme whose line has just arrived (an answer, a `Go back`): it settles in.
    pub theme_entered: Option<String>,
}

/// The time now and the offset of the local clock from UTC, to tell when something happened.
pub(crate) fn clock() -> (u64, i64) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    let local = crate::objects::datetime::local_moment();
    (now, words::utc_offset_secs(&local, now))
}

/// What a refused or failed call tells the user: the core's own message when it gave one.
fn call_error_text(error: &CallError) -> String {
    match error {
        CallError::Rejected(rpc) => rpc.message.clone(),
        other => other.to_string(),
    }
}

impl Shell {
    // -----------------------------------------------------------------------------------------
    // Calls to the core
    // -----------------------------------------------------------------------------------------

    /// On each connection: the status, then one check of the feed when the core can update, is
    /// idle and checks automatically (off, nothing checks but the user).
    pub(crate) fn refresh_update(&mut self, cx: &mut Context<Self>) {
        let call = self.client.call(method::STATUS, json!({}));
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                let idle = shell.conn.update.as_ref().is_some_and(|status| {
                    status.blocked.is_none()
                        && status.phase == loof_ipc::update::Phase::Idle
                        && status.auto_check
                });
                if shell.adopt_update_call(outcome, cx) && idle {
                    shell.check_update(cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn check_update(&mut self, cx: &mut Context<Self>) {
        self.update_call(method::CHECK, json!({}), cx);
    }

    /// Installing an update restarts gloof: with changes pending, the recap sheet asks first.
    pub(crate) fn apply_update(
        &mut self,
        version: String,
        accept_unproven: bool,
        cx: &mut Context<Self>,
    ) {
        let action = crate::app::AfterRecap::ApplyUpdate {
            version: version.clone(),
            accept_unproven,
        };
        if !self.ask_before(action, cx) {
            self.send_apply_update(version, accept_unproven, cx);
        }
    }

    /// The installation itself, once nothing pending stands in the way.
    pub(crate) fn send_apply_update(
        &mut self,
        version: String,
        accept_unproven: bool,
        cx: &mut Context<Self>,
    ) {
        let request = ApplyRequest {
            version,
            accept_unproven,
        };
        self.update_call(method::APPLY, json!(request), cx);
    }

    pub(crate) fn dismiss_update(&mut self, transaction_id: String, cx: &mut Context<Self>) {
        self.update_call(
            method::DISMISS,
            json!(DismissRequest { transaction_id }),
            cx,
        );
    }

    fn set_update_channel(&mut self, channel: Channel, cx: &mut Context<Self>) {
        self.update_call(
            method::SET_CHANNEL,
            json!(SetChannelRequest { channel }),
            cx,
        );
    }

    fn set_auto_check(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.update_call(
            method::SET_AUTO_CHECK,
            json!(SetAutoCheckRequest { enabled }),
            cx,
        );
    }

    fn update_call(&mut self, method: &str, params: Value, cx: &mut Context<Self>) {
        let call = self.client.call(method, params);
        cx.spawn(async move |this, cx| {
            let outcome = call.await;
            let _ = this.update(cx, |shell, cx| {
                shell.adopt_update_call(outcome, cx);
            });
        })
        .detach();
    }

    /// Keeps the status a call answered with, or tells why it failed. Whether the call succeeded.
    fn adopt_update_call(
        &mut self,
        outcome: Result<Value, CallError>,
        cx: &mut Context<Self>,
    ) -> bool {
        let adopted = outcome
            .map_err(|error| call_error_text(&error))
            .and_then(|result| {
                self.conn
                    .adopt_update(&result)
                    .map_err(|error| format!("Unreadable update status: {error}"))
            });
        let succeeded = adopted.is_ok();
        self.sync_update_dot(cx);
        if let Err(text) = adopted {
            self.toast(ToastKind::Error, text, cx);
        }
        cx.notify();
        succeeded
    }

    // -----------------------------------------------------------------------------------------
    // Gestures
    // -----------------------------------------------------------------------------------------

    /// The Updates page is open: an automatic rollback or abort the user has not seen yet is seen
    /// now (its banner goes from the other pages). Once per transaction, and only with the core.
    fn acknowledge_on_page(&mut self, status: &UpdateStatus, cx: &mut Context<Self>) {
        let Some(last) = status.last().filter(|last| last.wants_banner()) else {
            return;
        };
        if self.conn.link != Link::Connected
            || self.updates.acknowledged.as_deref() == Some(last.transaction_id.as_str())
        {
            return;
        }
        let transaction_id = last.transaction_id.clone();
        self.updates.acknowledged = Some(transaction_id.clone());
        self.dismiss_update(transaction_id, cx);
    }

    pub(crate) fn open_update_confirm(&mut self, version: String, cx: &mut Context<Self>) {
        self.updates.confirm = Some(version);
        cx.notify();
    }

    pub(crate) fn close_update_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.updates.confirm.take().is_some() {
            window.focus(&self.root_focus);
            cx.notify();
        }
    }

    /// *Details* of the status block: that transaction unfolds in the history, brought up.
    pub(crate) fn show_update_details(&mut self, transaction_id: String, cx: &mut Context<Self>) {
        self.updates.details = Some(transaction_id);
        if let Some(index) = self.updates_history_index() {
            self.updates.scroll.scroll_to_top_of_item(index);
        }
        cx.notify();
    }

    /// The rank of *History* among the page's sections, when it shows.
    fn updates_history_index(&self) -> Option<usize> {
        let status = self.conn.update.as_ref()?;
        if status.blocked.is_some()
            || (status.history.is_empty() && self.settings.update_history().is_empty())
        {
            return None;
        }
        Some(1 + usize::from(self.theme_updates_shown()) + usize::from(has_whats_new(status)))
    }

    fn run_update_action(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Check { .. } | Action::RetryCheck => self.check_update(cx),
            Action::Apply { version } | Action::Retry { version, .. } => {
                self.apply_update(version, false, cx)
            }
            Action::Download => cx.open_url(DOWNLOAD_URL),
            Action::ApplyAnyway { version } => self.open_update_confirm(version, cx),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Page
    // -----------------------------------------------------------------------------------------

    pub(crate) fn render_updates(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let Some(status) = self.conn.update.clone() else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(t.colors.text_faint)
                .text_size(px(t.typography.label))
                .child("Connect to the running core to check for updates.")
                .into_any_element();
        };
        self.acknowledge_on_page(&status, cx);
        let entity = cx.entity();
        let (now, offset) = clock();
        let reduced = reduced_motion();
        let hero = words::hero(&status, now, offset);
        let mut sections = vec![section_frame(
            t,
            PAGE_TOP,
            hero_block(t, &hero, &entity, reduced),
        )];
        // The Themes gloof ships new versions of: decided here and nowhere else.
        if let Some(themes) = self.theme_updates_block(t, &entity) {
            sections.push(section_frame(t, GROUP_GAP, themes));
        }
        if let Some(notes) = self.whats_new(t, &status, &entity) {
            sections.push(section_frame(t, GROUP_GAP, notes));
        }
        if status.blocked.is_none() {
            if !status.history.is_empty() || !self.settings.update_history().is_empty() {
                let history = self.history(t, &status, now, offset, &entity);
                sections.push(section_frame(t, GROUP_GAP, history));
            }
            let preferences = self.preferences(t, &status, &entity, cx);
            sections.push(section_frame(t, GROUP_GAP, preferences));
        }
        ScrollArea::new("updates")
            .size_full()
            .track_scroll(&self.updates.scroll)
            .children(sections)
            .into_any_element()
    }

    /// *What's new*: the notes of the release on offer, flat under the status block; with nothing
    /// on offer, the notes of the installed release, folded.
    fn whats_new(
        &self,
        t: &Tokens,
        status: &UpdateStatus,
        entity: &Entity<Shell>,
    ) -> Option<AnyElement> {
        if let Some(available) = &status.available {
            let blocks = release_notes::parse(&available.notes_markdown);
            let view = crate::release_notes::View {
                expanded: self.updates.notes_expanded,
                hovered: self.updates.hovered_link,
            };
            let (notes, foldable) = crate::release_notes::notes_flat(t, &blocks, view, entity)
                .unwrap_or_else(|| (div().into_any_element(), false));
            let mut foot = div().flex().items_center().gap(px(16.)).pt(px(8.));
            if foldable {
                let toggle = {
                    let entity = entity.clone();
                    Button::new(
                        "update-notes-fold",
                        if self.updates.notes_expanded {
                            "Show less"
                        } else {
                            "Show all"
                        },
                    )
                    .small()
                    .on_click(move |_, cx| {
                        entity.update(cx, |shell, cx| {
                            shell.updates.notes_expanded = !shell.updates.notes_expanded;
                            shell.updates.hovered_link = None;
                            cx.notify();
                        })
                    })
                };
                foot = foot.child(toggle);
            }
            foot = foot.child(changelog_link(t));
            // A block, not a flex column: the notes keep their maximum width and wrap where they
            // are measured.
            return Some(
                div()
                    .child(section_head(t, "What's new", None))
                    .child(notes)
                    .child(foot)
                    .into_any_element(),
            );
        }
        let blocks = release_notes::parse(&status.installed_notes_markdown);
        if blocks.is_empty() {
            return None;
        }
        let open = self.updates.installed_open;
        let fold = {
            let entity = entity.clone();
            // The separator is the outer line; the row inside is the Tab stop (a focus ring needs a
            // border of its own, transparent at rest).
            let row = activatable_row(
                div()
                    .id("update-installed-notes")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(40.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(t.radii.control)),
                t,
                move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.updates.installed_open = !shell.updates.installed_open;
                        shell.updates.hovered_link = None;
                        cx.notify();
                    })
                },
            )
            .child(
                icon(
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    px(14.),
                )
                .text_color(t.colors.text_muted),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(t.typography.base))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_strong)
                    .child("What's new in this version"),
            )
            .child(changelog_link(t));
            div()
                .border_b_1()
                .border_color(t.colors.border_subtle)
                .child(row)
        };
        let mut body = div().child(fold);
        if open {
            let view = crate::release_notes::View {
                expanded: true,
                hovered: self.updates.hovered_link,
            };
            if let Some((notes, _)) = crate::release_notes::notes_flat(t, &blocks, view, entity) {
                body = body.child(notes);
            }
        }
        Some(body.into_any_element())
    }

    /// *History*: one line per transaction, the most recent first; only failures unfold.
    fn history(
        &self,
        t: &Tokens,
        status: &UpdateStatus,
        now: u64,
        offset: i64,
        entity: &Entity<Shell>,
    ) -> AnyElement {
        let rows = words::history_rows(status, now, offset);
        let shown = if self.updates.history_all {
            rows.len()
        } else {
            rows.len().min(words::HISTORY_SHOWN)
        };
        let mut list = div()
            .flex()
            .flex_col()
            .children(self.theme_history_rows(t, entity));
        for row in &rows[..shown] {
            let open = self.updates.details.as_deref() == Some(row.transaction_id.as_str());
            list = list.child(history_row(t, row, open, entity));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .child(section_head(t, "History", None))
            .child(list);
        if rows.len() > shown {
            let entity = entity.clone();
            body = body.child(
                div().pt(px(8.)).child(
                    Button::new("update-history-older", "Show older")
                        .ghost()
                        .small()
                        .on_click(move |_, cx| {
                            entity.update(cx, |shell, cx| {
                                shell.updates.history_all = true;
                                cx.notify();
                            })
                        }),
                ),
            );
        }
        body.into_any_element()
    }

    /// *Preferences*: *Check automatically*, then *Channel* when the installation follows one.
    fn preferences(
        &mut self,
        t: &Tokens,
        status: &UpdateStatus,
        entity: &Entity<Shell>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const CRUMB: &str = "Updates \u{203a} Preferences";
        let free = words::can_check(status);
        // The core takes *Check automatically* at any time; the channel waits for it to be free.
        let auto = {
            let entity = entity.clone();
            Switch::new("update-auto-check", status.auto_check).on_toggle(move |enabled, _, cx| {
                entity.update(cx, |shell, cx| shell.set_auto_check(enabled, cx))
            })
        };
        let auto = Row::new(
            "updates-auto-check",
            "Check automatically",
            auto.into_any_element(),
        )
        .about(words::AUTO_CHECK_TEXT);
        let mut body = div()
            .flex()
            .flex_col()
            .child(section_head(t, "Preferences", None))
            .child(self.page_row(t, auto, CRUMB, cx));
        if let Some(channel) = status.channel {
            let select = {
                let entity = entity.clone();
                // The control column of the row: the kit's list is as wide as its trigger.
                Select::new("update-channel")
                    .width(CONTROL_WIDTH)
                    .choices(words::CHANNELS.iter().map(|choice| {
                        Choice::new(choice.as_str(), words::channel_label(*choice))
                            .description(words::channel_choice_description(*choice, status))
                    }))
                    .selected(channel.as_str())
                    .initially_open(self.updates.channel_open)
                    .disabled(!free)
                    .on_select(move |id, _, cx| {
                        if let Some(channel) = Channel::from_name(id) {
                            entity.update(cx, |shell, cx| shell.set_update_channel(channel, cx));
                        }
                    })
            };
            let row = Row::new("updates-channel", "Channel", select.into_any_element())
                .about(format!("{}.", words::channel_description(channel)))
                .note(words::channel_note(status).map(|note| channel_note(t, note)));
            body = body.child(self.page_row(t, row, CRUMB, cx));
        }
        body.into_any_element()
    }

    /// The "Apply anyway" confirmation: what changes for the user, focus on *Cancel*.
    pub(crate) fn update_confirm_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let version = self.updates.confirm.clone()?;
        let current = current_version(self);
        let entity = cx.entity();
        let cancel = {
            let entity = entity.clone();
            move |window: &mut Window, cx: &mut App| {
                entity.update(cx, |shell, cx| shell.close_update_confirm(window, cx));
            }
        };
        let apply = {
            let version = version.clone();
            move |window: &mut Window, cx: &mut App| {
                let version = version.clone();
                entity.update(cx, |shell, cx| {
                    shell.close_update_confirm(window, cx);
                    shell.apply_update(version, true, cx);
                });
            }
        };
        let (title, description) = words::apply_anyway_text(&version, &current);
        Some(
            Dialog::new("update-confirm")
                .kind(DialogKind::Danger)
                .title(title)
                .description(description)
                .action(
                    Button::new("update-confirm-cancel", "Cancel")
                        .ghost()
                        .on_click(cancel.clone()),
                )
                .action(
                    Button::new("update-confirm-apply", "Apply anyway")
                        .danger()
                        .on_click(apply),
                )
                .on_dismiss(move |window, cx| cancel(window, cx))
                .into_any_element(),
        )
    }
}

/// Whether the page shows *What's new*: the notes on offer, or those of the installed release.
fn has_whats_new(status: &UpdateStatus) -> bool {
    status.available.is_some() || !release_notes::parse(&status.installed_notes_markdown).is_empty()
}

/// One section of the page, a direct child of the scroll (so that it can be brought up): the gutter
/// of every rubric, `top` above it.
fn section_frame(t: &Tokens, top: f32, child: AnyElement) -> AnyElement {
    centered(
        div()
            .px(px(t.spacing.page_padding))
            .pt(px(top))
            .child(child),
    )
    .flex_none()
    .into_any_element()
}

/// The colour of a tone: primary 500 the anchor of an offer, 300 the motion (as text: the
/// accent text, the same step wherever it reads).
pub(crate) fn tone_color(t: &Tokens, tone: Tone) -> Hsla {
    match tone {
        Tone::Ok => t.colors.ok,
        Tone::Offer => t.colors.primary_500,
        Tone::Motion => t.colors.accent_text,
        Tone::Warn => t.colors.warn,
        Tone::Muted => t.colors.text_muted,
    }
}

/// The tinted icon of a state: `box_size` square, the glyph at half of it.
pub(crate) fn state_icon(t: &Tokens, hero: &Hero, box_size: f32, reduced: bool) -> AnyElement {
    let color = tone_color(t, hero.tone);
    let size = (box_size / 2.).round();
    let glyph: AnyElement = match hero.glyph {
        Glyph::Restart => {
            let spinner = icon(Icon::Restart, px(size)).text_color(color);
            if reduced {
                spinner.into_any_element()
            } else {
                spinner
                    .with_animation(
                        "update-restart-spin",
                        Animation::new(Duration::from_millis(1200)).repeat(),
                        |svg, delta| {
                            svg.with_transformation(Transformation::rotate(percentage(delta)))
                        },
                    )
                    .into_any_element()
            }
        }
        glyph => GlyphImage { glyph, color, size }.into_any_element(),
    };
    div()
        .flex_none()
        .size(px(box_size))
        .rounded(px(t.radii.md))
        .bg(t.colors.raised)
        .child(
            div()
                .size_full()
                .rounded(px(t.radii.md))
                .bg(color.opacity(0.14))
                .flex()
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .into_any_element()
}

/// A glyph of the status block drawn from the mockup's paths, rasterized at the window's scale.
#[derive(IntoElement)]
struct GlyphImage {
    glyph: Glyph,
    color: Hsla,
    size: f32,
}

impl RenderOnce for GlyphImage {
    fn render(self, window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let ink = loof_gpui_kit::color::display(self.color.to_rgb());
        let stroke = format!(
            r#"fill="none" stroke="{ink}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round""#
        );
        let (view_box, paths) = match self.glyph {
            Glyph::UpToDate => (
                "0 0 20 20",
                r#"<circle cx="10" cy="10" r="7.5"/><path d="m6.8 10.2 2.2 2.2 4.2-4.6"/>"#,
            ),
            Glyph::Download => (
                "0 0 20 20",
                r#"<path d="M10 3v9M6.5 8.5 10 12l3.5-3.5M4 16h12"/>"#,
            ),
            Glyph::Warning => (
                "0 0 20 20",
                r#"<path d="M10 3.2 17.5 16H2.5z"/><path d="M10 8v3.5M10 13.8v.2"/>"#,
            ),
            Glyph::Rollback => (
                "0 0 18 18",
                r#"<path d="M3.4 9a5.6 5.6 0 1 0 1.9-4.2L3.4 6.5M3.4 3.4v3.1h3.1"/>"#,
            ),
            Glyph::Off => (
                "0 0 20 20",
                r#"<circle cx="10" cy="10" r="7.5"/><path d="M5 15 15 5"/>"#,
            ),
            Glyph::Restart => (
                "0 0 18 18",
                r#"<path d="M14.5 6.5V3l-1.8 1.8A6 6 0 1 0 14 11.9M14.5 3h-3.4"/>"#,
            ),
        };
        let body = format!("<g {stroke}>{paths}</g>");
        let image = loof_gpui_kit::svg_image::svg_image(
            &body,
            view_box,
            self.size,
            self.size,
            window.scale_factor(),
        );
        img(image).flex_none().size(px(self.size))
    }
}

/// The status block: the tinted icon, the title, the progress, the line, the one action.
fn hero_block(t: &Tokens, hero: &Hero, entity: &Entity<Shell>, reduced: bool) -> AnyElement {
    let mut copy = div().flex_1().min_w_0().flex().flex_col().child(
        div()
            .text_size(px(t.typography.base))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_strong)
            .child(SharedString::from(hero.title.clone())),
    );
    if let Some(progress) = hero.progress {
        copy = copy.child(progress_bar(t, progress, reduced));
    }
    if hero.line.is_some() || hero.details.is_some() {
        copy = copy
            .child(state_line(t, hero.line.as_deref(), hero.details.clone(), entity).mt(px(4.)));
    }
    let mut block = div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(state_icon(t, hero, 40., reduced))
        .child(copy);
    if let Some(action) = hero.action.clone() {
        let entity = entity.clone();
        let label = action.label();
        let mut button = Button::new("update-action", label).disabled(action.disabled());
        if action.primary() {
            button = button.primary();
        } else if action.danger() {
            button = button.danger();
        }
        block = block.child(button.on_click(move |_, cx| {
            let action = action.clone();
            entity.update(cx, |shell, cx| shell.run_update_action(action, cx));
        }));
    }
    block.into_any_element()
}

/// The line of a state: its parts separated by faint dots, then *Details* when it leads somewhere.
pub(crate) fn state_line(
    t: &Tokens,
    line: Option<&str>,
    details: Option<String>,
    entity: &Entity<Shell>,
) -> gpui::Div {
    let mut parts: Vec<AnyElement> = Vec::new();
    let separator = || {
        div()
            .px(px(4.))
            .text_color(t.colors.text_faint)
            .child("\u{b7}")
            .into_any_element()
    };
    for (index, part) in line
        .into_iter()
        .flat_map(|line| line.split(" \u{b7} "))
        .enumerate()
    {
        if index > 0 {
            parts.push(separator());
        }
        parts.push(
            div()
                // A part longer than the block wraps inside it, instead of running under the action.
                .max_w_full()
                .child(SharedString::from(part.to_owned()))
                .into_any_element(),
        );
    }
    if let Some(transaction_id) = details {
        if !parts.is_empty() {
            parts.push(separator());
        }
        let entity = entity.clone();
        let link = loof_gpui_kit::link::colors(t);
        parts.push(
            activatable_row(
                div()
                    .id("update-details")
                    // The ring's border, cancelled by a margin so that the line does not grow.
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .m(px(-1.))
                    .rounded(px(t.radii.sm))
                    .text_color(link.rest)
                    .underline()
                    .hover(move |style| style.text_color(link.hover)),
                t,
                move |_, cx| {
                    let transaction_id = transaction_id.clone();
                    entity.update(cx, |shell, cx| {
                        shell.show_update_details(transaction_id, cx)
                    });
                },
            )
            .child("Details")
            .into_any_element(),
        );
    }
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .text_size(px(t.typography.body))
        .line_height(px(16.))
        .text_color(t.colors.text_muted)
        .children(parts)
}

/// The bar of a download (its percent) or of a preparation (a segment that slides, still under
/// reduced motion), in the colour of motion.
pub(crate) fn progress_bar(t: &Tokens, progress: Progress, reduced: bool) -> AnyElement {
    let track = div()
        .relative()
        .w_full()
        .max_w(px(360.))
        .h(px(4.))
        .mt(px(8.))
        .rounded_full()
        .overflow_hidden()
        .bg(t.colors.raised);
    let fill = div()
        .absolute()
        .top_0()
        .h_full()
        .rounded_full()
        .bg(t.colors.accent_text);
    match progress {
        Progress::Percent(percent) => track
            .child(
                fill.left_0()
                    .w(relative(f32::from(percent.min(100)) / 100.)),
            )
            .into_any_element(),
        Progress::Indeterminate if reduced => track
            .child(fill.left(relative(0.3)).w(relative(0.32)).opacity(0.8))
            .into_any_element(),
        Progress::Indeterminate => track
            .child(fill.w(relative(0.32)).opacity(0.8).with_animation(
                "update-preparing",
                Animation::new(Duration::from_millis(1400)).repeat(),
                |fill, delta| fill.left(relative(-0.32 + 1.32 * delta)),
            ))
            .into_any_element(),
    }
}

/// "Full changelog on gloof.app ↗": a text link, orchid and underlined.
fn changelog_link(t: &Tokens) -> AnyElement {
    let colors = loof_gpui_kit::link::colors(t);
    activatable_row(
        div()
            .id("update-changelog")
            .flex()
            .items_center()
            .gap(px(4.))
            // The ring's border, cancelled by a margin so that the row does not grow.
            .border_1()
            .border_color(gpui::transparent_black())
            .m(px(-1.))
            .rounded(px(t.radii.sm))
            .text_size(px(t.typography.small))
            .font_weight(FontWeight::MEDIUM)
            .text_color(colors.rest)
            .hover(move |style| style.text_color(colors.hover)),
        t,
        |_, cx| cx.open_url(words::CHANGELOG_URL),
    )
    .child(loof_gpui_kit::link::underlined(div()).child("Full changelog on gloof.app"))
    .child(icon(Icon::External, px(12.)).text_color(colors.rest))
    .into_any_element()
}

/// One line of the history, and its unfolded reason and log.
fn history_row(
    t: &Tokens,
    row: &words::HistoryRow,
    open: bool,
    entity: &Entity<Shell>,
) -> AnyElement {
    let dot = match row.tone {
        Tone::Warn => t.colors.warn,
        Tone::Motion => t.colors.accent_text,
        _ => t.colors.ok,
    };
    let outcome = if row.tone == Tone::Warn {
        t.colors.warn
    } else {
        t.colors.text_muted
    };
    let mut action = div().flex_none().w(px(80.)).flex().justify_end();
    if row.has_details() {
        let entity = entity.clone();
        let id = row.transaction_id.clone();
        let hover = t.colors.text;
        action = action.child(
            activatable_row(
                div()
                    .id(SharedString::from(format!("update-history-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .h(px(28.))
                    .px(px(8.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .rounded(px(t.radii.control))
                    .text_size(px(t.typography.small))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if open {
                        t.colors.text
                    } else {
                        t.colors.text_muted
                    })
                    .hover(move |style| style.text_color(hover)),
                t,
                move |_, cx| {
                    let id = id.clone();
                    entity.update(cx, |shell, cx| {
                        shell.updates.details =
                            (shell.updates.details.as_deref() != Some(id.as_str())).then_some(id);
                        cx.notify();
                    })
                },
            )
            .child("Details")
            .child(
                icon(
                    if open {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    },
                    px(12.),
                )
                .text_color(if open {
                    t.colors.text
                } else {
                    t.colors.text_muted
                }),
            ),
        );
    }
    let line = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(40.))
        .text_size(px(t.typography.body))
        .child(div().flex_none().size(px(8.)).rounded_full().bg(dot))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(t.colors.text)
                .child(SharedString::from(row.versions.clone())),
        )
        .child(
            div()
                .flex_none()
                .w(px(112.))
                .text_color(t.colors.text_muted)
                .child(SharedString::from(row.when.clone())),
        )
        .child(
            div()
                .flex_none()
                .w(px(132.))
                .text_color(outcome)
                .child(row.outcome),
        )
        .child(action);
    let mut item = div()
        .flex()
        .flex_col()
        .border_b_1()
        .border_color(t.colors.border_subtle)
        .child(line);
    if open && row.has_details() {
        let mut detail = div().flex().flex_col().gap(px(8.)).pl(px(20.)).pb(px(12.));
        if let Some(reason) = &row.reason {
            detail = detail.child(
                div()
                    .flex()
                    .gap(px(4.))
                    .text_size(px(t.typography.body))
                    .text_color(t.colors.text)
                    .child(div().text_color(t.colors.text_muted).child("Reason:"))
                    .child(SharedString::from(reason.clone())),
            );
        }
        if !row.log.is_empty() {
            detail = detail.child(log_block(t, &row.log));
        }
        item = item.child(detail);
    }
    item.into_any_element()
}

/// The guardian's log, as text: a surface tone and no border (one chrome).
fn log_block(t: &Tokens, lines: &[String]) -> AnyElement {
    div()
        .px(px(12.))
        .py(px(8.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(t.radii.sm))
        .bg(t.colors.surface)
        .font_family(t.typography.mono.clone())
        .text_size(px(t.typography.caption))
        .line_height(px(16.))
        .text_color(t.colors.text_muted)
        .children(lines.iter().map(|line| {
            div()
                .whitespace_nowrap()
                .child(SharedString::from(line.clone()))
        }))
        .into_any_element()
}

/// The note under the channel line: what the installation is behind, with its own mark.
fn channel_note(t: &Tokens, note: String) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(t.typography.small))
        .text_color(t.colors.text_muted)
        .child(icon(Icon::Info, px(14.)).text_color(t.colors.text_muted))
        .child(SharedString::from(note))
        .into_any_element()
}

/// The installed version, for the Overview card and the confirmation.
pub(crate) fn current_version(shell: &Shell) -> String {
    shell
        .conn
        .update
        .as_ref()
        .map(|status| status.current_version.clone())
        .or_else(|| shell.conn.core_version.clone())
        .unwrap_or_else(|| "\u{2014}".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section::HINT_MAX;

    #[test]
    fn the_preference_sentences_are_short_enough_for_a_bubble() {
        // They live in the window of their line; it stays a line or two.
        assert!(words::AUTO_CHECK_TEXT.chars().count() <= HINT_MAX);
        for channel in words::CHANNELS {
            let line = format!("{}.", words::channel_description(channel));
            assert!(line.chars().count() <= HINT_MAX, "{line}");
        }
    }

    #[test]
    fn the_page_shares_the_top_of_the_other_rubrics() {
        assert_eq!(PAGE_TOP, 20.);
        assert_eq!(GROUP_GAP, 24.);
    }
}
