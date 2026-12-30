//! The Settings header: the controls every header has (`caption`: `Search settings`,
//! `Select on desktop`, the size and the buttons of the window), then the title of the page under
//! them. **Save** is in the foot of the window (`footer`): one Save everywhere, it opens
//! the recap sheet (`carve::recap`).
//!
//! The header is fixed above the page (sticky: only the body scrolls). The wordmark and the pages
//! are in the sidebar. The title starts on the gutter of the page, like its content, on a line of
//! its own: it fits the narrowest column (see the test at the end), and a title that did not would
//! be abbreviated by its own ellipsis.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, SharedString, Window, div,
    prelude::*, px,
};
use loof_gpui_kit::banner::{Banner, BannerKind};
use loof_gpui_kit::breadcrumb::{Breadcrumb, Crumb};
use loof_gpui_kit::button::{Button, Handler};
use loof_gpui_kit::ellipsis::Ellipsis;
use loof_gpui_kit::icons::Icon;
use loof_gpui_kit::tokens::Tokens;
use loof_gpui_kit::wordmark::Wordmark;
use loof_settings_model::config_load::ConfigLoadSeverity;
use loof_settings_model::cost::SaveLabel;
use loof_settings_model::nav;
use loof_settings_model::route::{Element, Root, Route};
use loof_settings_model::update as words;

use crate::app::{DevPage, Shell};
use crate::model::LinkNotice;

/// The height of the sidebar's logo.
pub(crate) const WORDMARK_HEIGHT: f32 = 30.;
/// The space above the banners under the header, as above every other block of a page.
pub(crate) const STATUS_BANNER_TOP: f32 = 20.;
/// The banner of a window of another build.
pub(crate) const OTHER_BUILD_TEXT: &str =
    "This Settings window is from another version of gloof than the one running.";
impl Shell {
    /// The header of a page of Settings: its title (or, on a development page, its crumbs), then the
    /// controls every header has (`caption`).
    pub(crate) fn render_header(
        &mut self,
        t: &Tokens,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let title = if self.dev.is_some() {
            let mut crumbs = Breadcrumb::new("crumbs");
            let label = match self.dev {
                Some(DevPage::Kinds) => "Widgets by kind",
                _ => "Developer",
            };
            let back = {
                let entity = entity.clone();
                Rc::new(move |window: &mut Window, cx: &mut App| {
                    entity.update(cx, |shell, cx| shell.leave_dev(window, cx));
                }) as Handler
            };
            crumbs = crumbs
                .back(Some(back))
                .crumb(Crumb::new("Developer"))
                .crumb(Crumb::new(label));
            crumbs.into_any_element()
        } else if matches!(
            self.settings.router().current().element(),
            Element::Licenses
        ) {
            // A child page of System: the crumbs of the development pages. Back follows the
            // history (where the page was opened from); the crumb is the place, System.
            let back = {
                let entity = entity.clone();
                Rc::new(move |window: &mut Window, cx: &mut App| {
                    entity.update(cx, |shell, cx| {
                        // A page opened with nothing behind it (a link from outside) goes up.
                        if !shell.previous(window, cx) {
                            shell.navigate(Root::System.landing(), cx);
                        }
                    });
                }) as Handler
            };
            let system = {
                let entity = entity.clone();
                move |_: &mut Window, cx: &mut App| {
                    entity.update(cx, |shell, cx| {
                        shell.navigate(Root::System.landing(), cx);
                    });
                }
            };
            Breadcrumb::new("crumbs")
                .back(Some(back))
                .crumb(Crumb::new("System").on_click(system))
                .crumb(Crumb::new("Third-party licenses"))
                .into_any_element()
        } else {
            self.render_title(t)
        };
        // The title is never crushed by the others; too long, it is cropped by its own box. It sits
        // on the left edge of the window on every page, as Carve's crumbs do.
        self.window_header(t, window, title, cx)
    }

    /// The title of the current page: the root's name.
    fn page_title(&self) -> String {
        let route = self.settings.router().current();
        nav::current_item(route).map_or_else(|| "Settings".to_owned(), |item| item.label.to_owned())
    }

    /// The page title, on the gutter of the page: no side padding, so that its first letter is
    /// above the first letter of the content. It is abbreviated when the room is short.
    fn render_title(&self, t: &Tokens) -> AnyElement {
        div()
            .id("header-title")
            .min_w(px(0.))
            .ellipsis()
            .py(px(3.))
            .text_size(px(t.typography.title))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_strong)
            .child(SharedString::from(self.page_title()))
            .into_any_element()
    }

    /// The wordmark, which returns to Home: click, or Enter and
    /// Space on the keyboard (it is a Tab stop), like an ordinary navigation (history entry). Its
    /// width is that of the logo alone. `height` is [`WORDMARK_HEIGHT`] except at the top of the
    /// folded sidebar.
    pub(crate) fn render_brand(
        &self,
        t: &Tokens,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let brand = div()
            .id("header-brand")
            .flex()
            .flex_none()
            .items_center()
            .rounded(px(t.radii.sm))
            .cursor_pointer()
            .tab_index(0)
            .hover(|style| style.opacity(0.8))
            .tooltip(loof_gpui_kit::tooltip::tooltip_text("Home"))
            .on_click(cx.listener(|shell, _, _, cx| shell.go_overview(cx)))
            .on_key_down(cx.listener(|shell, event: &gpui::KeyDownEvent, _, cx| {
                if loof_gpui_kit::interaction::event_is_activation(event) {
                    shell.go_overview(cx);
                    cx.stop_propagation();
                }
            }))
            .child(Wordmark::new(height));
        loof_gpui_kit::focus::focus_ring(brand, t).into_any_element()
    }

    /// Opens Home from the wordmark; already on it, nothing (no duplicate history entry).
    fn go_overview(&mut self, cx: &mut Context<Self>) {
        if self.dev.is_none()
            && matches!(
                self.settings.router().current().element(),
                Element::Overview
            )
        {
            return;
        }
        self.changes_open = false;
        self.navigate(Route::new(Element::Overview), cx);
    }

    /// The adaptive button: **Save** if only live is modified, **Save and restart** ↻ if the
    /// configuration is. No restart without this label announcing it. It opens the recap sheet,
    /// where the changes are reviewed and saved (one Save everywhere, in Carve and in Settings).
    pub(crate) fn save_button(&self, id: &'static str, entity: &Entity<Shell>) -> AnyElement {
        let label = self.settings.save_label();
        let text = label.map_or("Save", SaveLabel::text);
        let save = entity.clone();
        let mut button = Button::new(id, text)
            .primary()
            .disabled(!self.can_save())
            .on_click(move |_, cx| {
                save.update(cx, |shell, cx| {
                    if !shell.changes_open {
                        shell.open_recap(cx);
                    }
                });
            });
        if label == Some(SaveLabel::SaveAndRestart) {
            button = button.icon(Icon::Restart);
        }
        button.into_any_element()
    }

    /// Closes the recap sheet and gives the focus back to the root.
    pub fn close_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_recap(window, cx);
    }

    /// The banners under the header: the error of the last gesture, otherwise the state of the core
    /// link when it is not good; then this window being of another build than the
    /// Settings the shell asked for; then the reading of `gloof.toml` by the core when it is
    /// not complete; then the rollback of an update.
    pub(crate) fn render_status_banner(
        &self,
        t: &Tokens,
        entity: &Entity<Shell>,
    ) -> Option<AnyElement> {
        self.render_status_banner_spaced(t, entity, STATUS_BANNER_TOP, 0.)
    }

    /// The same banners with their own room above and below: Carve's page has the rhythm of 12 px
    /// of its mockup between the header, the banner and the faces.
    pub(crate) fn render_status_banner_spaced(
        &self,
        t: &Tokens,
        entity: &Entity<Shell>,
        top: f32,
        bottom: f32,
    ) -> Option<AnyElement> {
        let status = self.status_banner(entity);
        let other_build = self.other_build_banner(entity);
        let config_load = self.config_load_banner(entity);
        let update = self.update_banner(entity);
        if status.is_none() && other_build.is_none() && config_load.is_none() && update.is_none() {
            return None;
        }
        // On the same column as the page under it.
        Some(
            crate::layout::centered(
                div()
                    .px(px(t.spacing.page_padding))
                    .pt(px(top))
                    .pb(px(bottom))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .children(status)
                    .children(other_build)
                    .children(config_load)
                    .children(update),
            )
            .into_any_element(),
        )
    }

    /// Whether the banner of the link to the core shows. On Home, with the desktop stopped as well,
    /// the banner of the page already says that the core does not answer: this one stands aside.
    pub(crate) fn link_banner_shown(&self) -> bool {
        self.banner.is_none()
            && self.conn.link_notice().is_some_and(|notice| {
                !(notice == LinkNotice::Disconnected && self.home_banner_says_it())
            })
    }

    /// Home is showing the `Desktop not running` banner, which names the core as well.
    fn home_banner_says_it(&self) -> bool {
        matches!(
            self.settings.router().current().element(),
            Element::Overview
        ) && self.dev.is_none()
            && crate::home::desktop_state().is_some_and(|desktop| !desktop.running)
    }

    fn status_banner(&self, entity: &Entity<Shell>) -> Option<Banner> {
        if self.link_banner_shown()
            && let Some(notice) = self.conn.link_notice()
        {
            let kind = match notice {
                LinkNotice::Disconnected => BannerKind::Warning,
                LinkNotice::Restarting | LinkNotice::Reconnecting => BannerKind::Info,
            };
            return Some(Banner::new("link-banner", kind, notice.text()));
        }
        self.banner.clone().map(|text| {
            let entity = entity.clone();
            Banner::new("status-banner", BannerKind::Danger, text).dismissible(move |_, cx| {
                entity.update(cx, |shell, cx| {
                    shell.banner = None;
                    cx.notify();
                })
            })
        })
    }

    /// This window is from another build than the Settings the shell just asked for, and holds
    /// unsaved changes. `Restart Settings` closes it the usual way (the recap sheet asks
    /// about the changes), then opens the other build; closing the banner keeps this window as is.
    fn other_build_banner(&self, entity: &Entity<Shell>) -> Option<Banner> {
        let other = self.other_build.as_ref()?;
        let dismiss = entity.clone();
        let banner = Banner::new("other-build-banner", BannerKind::Warning, OTHER_BUILD_TEXT)
            .dismissible(move |_, cx| {
                dismiss.update(cx, |shell, cx| {
                    shell.other_build = None;
                    cx.notify();
                })
            });
        // Without the other executable there is nothing to restart into: the banner only says it.
        if other.exe.is_none() {
            return Some(banner);
        }
        let restart = entity.clone();
        Some(
            banner.child(
                Button::new("other-build-restart", "Restart Settings")
                    .icon(Icon::Restart)
                    .on_click(move |window, cx| {
                        restart.update(cx, |shell, cx| shell.restart_settings(window, cx))
                    }),
            ),
        )
    }

    /// An update that rolled back on its own or stopped before installing, until the user has seen
    /// it. "Details" opens the Updates page; closing the banner dismisses that transaction.
    /// Not on the Updates page, whose status block says it (and whose opening acknowledges it).
    fn update_banner(&self, entity: &Entity<Shell>) -> Option<Banner> {
        if matches!(self.settings.router().current().element(), Element::Updates) {
            return None;
        }
        let last = self
            .conn
            .update
            .as_ref()?
            .last()
            .filter(|last| last.wants_banner())?;
        let transaction_id = last.transaction_id.clone();
        let dismiss = entity.clone();
        let banner = Banner::new(
            "update-banner",
            BannerKind::Warning,
            words::banner_text(last),
        )
        .title(words::banner_title(last))
        .dismissible(move |_, cx| {
            let transaction_id = transaction_id.clone();
            dismiss.update(cx, |shell, cx| shell.dismiss_update(transaction_id, cx));
        });
        let details = entity.clone();
        Some(
            banner.child(
                Button::new("update-banner-details", "Details").on_click(move |_, cx| {
                    details.update(cx, |shell, cx| {
                        shell.navigate(Route::new(Element::Updates), cx)
                    })
                }),
            ),
        )
    }

    /// The fallback or the values set aside when the core read `gloof.toml`.
    fn config_load_banner(&self, entity: &Entity<Shell>) -> Option<Banner> {
        if self.config_load_dismissed {
            return None;
        }
        let notice = self.settings.config_load_notice()?;
        let kind = match notice.severity {
            ConfigLoadSeverity::Fallback => BannerKind::Danger,
            ConfigLoadSeverity::ReadOnly => BannerKind::Lock,
            ConfigLoadSeverity::SetAside => BannerKind::Warning,
        };
        let entity = entity.clone();
        Some(
            Banner::new("config-load-banner", kind, notice.text)
                .title(notice.title)
                .dismissible(move |_, cx| {
                    entity.update(cx, |shell, cx| {
                        shell.config_load_dismissed = true;
                        cx.notify();
                    })
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The narrowest column the header ever has: Carve's, which the minimum window of Settings
    /// reaches (the sidebar is added to it).
    const NARROWEST_COLUMN: f32 = 520.;
    /// The widest advance of a glyph of the title and of the button, as a share of their size. The
    /// font is not measured here (no window): this bound is above any Latin letter of the sans
    /// serif of the shell, so a label that fits with it fits.
    const GLYPH_BOUND: f32 = 0.7;
    /// The estimate of the old fold (`header_fit`) kept this margin for rounding and borders.
    const SLACK: f32 = 12.;

    fn text(label: &str, size: f32) -> f32 {
        label.chars().count() as f32 * size * GLYPH_BOUND
    }

    /// The longest page title has the line under the controls to itself: it fits the
    /// narrowest column with its margins, without abbreviating (the controls are `caption`'s, whose
    /// own tests hold their line).
    #[test]
    fn the_title_fits_the_narrowest_column_without_folding() {
        let t = loof_gpui_kit::tokens::Tokens::fallback();
        let title = nav::roots()
            .iter()
            .map(|root| text(root.label, t.typography.title))
            .fold(0., f32::max);
        let needed = 2. * t.spacing.page_padding + title + SLACK;
        assert!(
            needed <= NARROWEST_COLUMN,
            "{needed} px needed, {NARROWEST_COLUMN} px available"
        );
    }
}
