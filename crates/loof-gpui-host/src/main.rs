// `windows` subsystem (no console), in debug as in release, like the former web host: a
// debug host started by a core without a console opens no terminal window of its own.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
//! loof-gpui-host — GPUI host of the shell.
//!
//! Sole host of the shell: the core launches it with the list of surfaces, the port and
//! the WS generation, the tokens in the environment. Each surface opens a connection to the core,
//! announces itself at `hello`, beats at a one-second rhythm and receives config, typed style and
//! events.

mod args;
mod bar;
mod bar_applications;
mod bar_border;
mod bar_liquid;
mod bar_net;
mod bar_theme;
mod bar_update;
mod calendar;
mod carve_focus;
mod carve_menu;
mod carve_sample;
mod carve_sweep;
mod click_through;
mod content_bridge;
mod core_link;
mod datetime;
mod dock;
mod dock_drop;
mod dock_folder;
mod dock_follow;
mod dock_group;
mod dock_handle;
mod dock_launch;
mod dock_liquid;
mod dock_response;
mod dock_theme;
mod dock_unpin;
mod entrance;
mod fit_text;
mod foreground;
mod frame_trace;
mod fullscreen;
mod glass;
mod gloofy;
mod glyphs;
mod host_texture;
mod icon_filter;
mod icon_idle;
mod image_release;
mod incidents;
mod launcher;
mod liquid_skin;
mod material_fade;
mod menu_rank;
mod module_flyout;
mod module_presence;
mod monitor;
mod native;
mod pick;
mod pick_drag;
mod pick_layer;
mod pick_veil;
mod popup;
mod popup_theme;
mod presence;
mod presentation;
mod preview;
mod sample_placeholder;
mod scratchpad;
mod seating;
mod startup_phases;
mod style_reader;
mod surface;
mod system_events;
mod system_menu;
mod systray;
mod thumbnail_source;
mod tray_info;
mod tween;
mod wind_lean;

fn main() {
    // A panic leaves its cause in crash.log of the log folder.
    loof_profile::logs::install_panic_hook(env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"));
    loof_profile::install::leave_release_dir();
    if let Err(error) = run() {
        eprintln!("[loof-gpui-host] failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Profile inherited from the core: invalid, the host refuses before any window.
    let profile = loof_profile::Profile::current()?;
    presentation::install_logger();
    let args = args::Args::from_env()?;
    eprintln!(
        "[loof-gpui-host] session {} — {} surface(s), profile {}, candidate {}",
        args.session,
        args.surfaces.len(),
        profile.name().unwrap_or("default"),
        profile.is_candidate()
    );
    if let Some(core_pid) = args.core_pid {
        startup_phases::begin(core_pid);
        startup_phases::mark("started");
        native::set_core_pid(core_pid);
        native::exit_with_core(core_pid);
    }
    gpui::Application::new().run(move |cx: &mut gpui::App| {
        startup_phases::mark("gpui running");
        // Without a provider, the patched renderer refuses any window; it lives as long as the app.
        match presentation::register() {
            Ok(registration) => std::mem::forget(registration),
            Err(error) => {
                eprintln!("[loof-gpui-host] presentation provider rejected: {error}");
                cx.quit();
                return;
            }
        }
        frame_trace::install_message_census();
        frame_trace::report_ui_thread(cx, |cx| {
            let mut counts = vec![
                ("windows", cx.windows().len()),
                ("presented", presentation::surface_count()),
                ("auto-hide docks", dock::auto_hide_count()),
                ("auto-hide bars", bar::auto_hide_count()),
                ("winevent hooks", foreground::hook_count()),
                ("swept boxes", carve_sweep::tracked_count()),
            ];
            counts.extend(native::census());
            counts
        });
        // Glass log (session, device, captures), apart from stderr: glass.log of the log folder.
        if let Some(root) = loof_profile::logs::dir() {
            loof_shell_native::glass_log::open(root.join("glass.log"));
        }
        foreground::set_saving(args.fullscreen_saving);
        carve_menu::set_modifier(args.customize_modifier);
        foreground::watch_saving();
        // Hidden popups: their capture follows full screen.
        cx.spawn(async move |_| {
            let mut seen = foreground::generation();
            let mut last = foreground::saving();
            loop {
                seen = foreground::changed(seen).await;
                let saving = foreground::saving();
                if saving != last {
                    last = saving;
                    popup::follow_saving();
                }
            }
        })
        .detach();
        // Session return or resume from sleep, display change: all the windows redraw and their
        // glass resumes its capture. WGC may refuse the first attempts after a resume: two bounded
        // retries, then nothing until the next signal.
        cx.spawn(async move |cx| {
            let mut seen = system_events::generations();
            loop {
                seen = system_events::any_changed(seen).await;
                loof_shell_native::glass_log::line("redrawing all windows (0, 2, 6 s)");
                for delay in [0, 2_000, 6_000] {
                    gpui::Timer::after(std::time::Duration::from_millis(delay)).await;
                    frame_trace::wake("session or display");
                    if cx.update(|cx| cx.refresh_windows()).is_err() {
                        return;
                    }
                }
            }
        })
        .detach();
        // Click-through of all the surfaces, at the pace of the product scheduler; at rest as long
        // as a full-screen application covers each of them.
        cx.spawn(async move |cx| {
            loop {
                if native::click_through_idle() {
                    // A sample held for the editor yields to the fullscreen application as well:
                    // the tick that would see it sleeps until the next change.
                    let _ = cx.update(|cx| {
                        carve_sample::poll(cx);
                        popup::poll(cx);
                    });
                    foreground::changed(foreground::generation()).await;
                    continue;
                }
                // Full cadence near the surfaces, slower the farther the cursor.
                let period = click_through::period_ms(native::pointer_distance_to_surfaces());
                // A thread-pool timer, not `gpui::Timer`: the async-io reactor wakes twice for each
                // one (registration, then due time), so at this pace its thread never slept.
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(period))
                    .await;
                frame_trace::wake("cursor tracking");
                let _span = frame_trace::span("cursor tick");
                frame_trace::measured("· click-through", native::tick_click_through);
                // Auto-hide of the Docks on the same turn and the same cursor.
                let _ = frame_trace::measured("· auto-hide", || {
                    cx.update(|cx| {
                        dock::tick_auto_hide(cx);
                        bar::tick_auto_hide(cx);
                    })
                });
                frame_trace::measured("· reactivation", native::poll_reactivation);
                // Bands Explorer lost without telling: every 2 s, not on every tick. At
                // rest under a full-screen application, like the rest of the tick: the bands it
                // covers have nothing to show until it goes.
                frame_trace::measured("· work area", native::poll_work_area);
                // The previews' grace period, then the closings it and the rest requested.
                frame_trace::measured("· previews", preview::poll);
                frame_trace::measured("· menu rank", menu_rank::poll);
                let _ = frame_trace::measured("· popups", || cx.update(popup::poll));
            }
        })
        .detach();
        // Connection of the internal popup: menus, flyout and panels act through it.
        let (popup_events, popup_link, popup_signal) = core_link::connect(
            &args.endpoint,
            loof_ipc::SurfaceId::internal_popup(),
            Vec::new(),
            false,
        );
        popup::set_link(popup_link);
        // Its typed style (Popup slice) dresses the popups; the rest of its traffic is ignored. The
        // task sleeps until the next message.
        cx.spawn(async move |cx| {
            loop {
                popup_signal.signal.wait().await;
                frame_trace::wake("popup link");
                loop {
                    match popup_events.try_recv() {
                        // The popup window and its material get ready as soon as the style is
                        // known.
                        // `immediate` is read later.
                        Ok(core_link::Incoming::Style {
                            style,
                            immediate: _,
                        }) => {
                            popup_theme::set_style(&style);
                            let _ = cx.update(popup::prewarm);
                            popup::follow_theme();
                            let _ = cx.update(popup::repaint_shown);
                            let _ = cx.update(scratchpad::refresh);
                        }
                        // Settings toggles the Scratchpad, appends a copied key to it, or closes it by
                        // closing itself.
                        Ok(core_link::Incoming::Event { topic, payload })
                            if topic == loof_ipc::settings::SCRATCHPAD_TOPIC =>
                        {
                            let action = payload["action"].as_str().unwrap_or_default();
                            if action == loof_ipc::settings::SCRATCHPAD_CLOSE_ACTION {
                                let _ = cx.update(scratchpad::close);
                            } else if action == loof_ipc::settings::SCRATCHPAD_APPEND_ACTION {
                                // A copied key: an open Scratchpad appends it, a closed one
                                // ignores it (nothing opens).
                                if let Some(text) = payload["text"].as_str() {
                                    let _ = cx.update(|cx| scratchpad::append(cx, text));
                                }
                            } else {
                                let _ = cx.update(scratchpad::toggle);
                            }
                        }
                        // The core announces the `fullscreen_saving` the shell shows: Settings' preview,
                        // a Save, or the mode of a host that has just connected.
                        Ok(core_link::Incoming::Event { topic, payload })
                            if topic == loof_ipc::live_config::FULLSCREEN_SAVING_TOPIC =>
                        {
                            if let Some(mode) =
                                payload["mode"].as_str().and_then(foreground::Saving::parse)
                            {
                                foreground::change_saving(mode);
                            }
                        }
                        // Likewise the key of a module's Customize menu.
                        Ok(core_link::Incoming::Event { topic, payload })
                            if topic == loof_ipc::live_config::CUSTOMIZE_MODIFIER_TOPIC =>
                        {
                            if let Some(modifier) = payload["modifier"]
                                .as_str()
                                .and_then(carve_menu::Modifier::parse)
                            {
                                carve_menu::set_modifier(modifier);
                            }
                        }
                        // The core opens, toggles or closes the Launcher (shortcut, `start` Module).
                        Ok(core_link::Incoming::Event { topic, payload })
                            if topic == loof_ipc::launcher::LAUNCHER_TOPIC =>
                        {
                            let _ = cx.update(|cx| launcher::on_event(cx, &payload));
                        }
                        // The core handled the taskbar: the bands are reserved in one pass, then
                        // the Bars and the Docks enter. The core stops or relaunches the host: they
                        // play their exit, then the host answers. An unknown phase is
                        // ignored.
                        Ok(core_link::Incoming::Event { topic, payload })
                            if topic == loof_ipc::shell::TOPIC =>
                        {
                            match loof_ipc::shell::ShellEvent::parse(&payload) {
                                Some(loof_ipc::shell::ShellEvent::Enter { stale }) => {
                                    let _ = cx.update(|cx| entrance::enter(cx, &stale));
                                }
                                Some(loof_ipc::shell::ShellEvent::Leave { release }) => {
                                    let _ = cx.update(|cx| surface::leave_all(cx, release));
                                }
                                // A preview of Settings brings a surface, or no longer does.
                                Some(loof_ipc::shell::ShellEvent::Open { surface }) => {
                                    let _ = cx.update(|cx| surface::arrive(cx, surface));
                                }
                                Some(loof_ipc::shell::ShellEvent::Close { name }) => {
                                    let _ = cx.update(|cx| surface::depart(cx, &name));
                                }
                                None => {}
                            }
                        }
                        // The layer of Place (Carve's `Add` sheet) is this connection's:
                        // its windows open on `layer` and close with Pick, with Settings or with the link.
                        // So is the sample a page of the editor holds open: a popup of a
                        // module or the Launcher, let go with Settings or with the link.
                        Ok(incoming)
                            if pick_layer::concerns(&incoming)
                                || carve_sample::concerns(&incoming) =>
                        {
                            let _ = cx.update(|cx| {
                                carve_sample::on_incoming(cx, &incoming);
                                pick_layer::on_incoming(cx, &incoming);
                            });
                        }
                        Ok(_) => {}
                        Err(std::sync::mpsc::TryRecvError::Empty) => break,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                    }
                }
            }
        })
        .detach();
        // Presence of the surfaces according to the connected screens, evaluated once all are
        // placed then at each display change.
        presence::expect(
            args.surfaces.len(),
            presence::fallback_target(
                args.surfaces
                    .iter()
                    .map(|spec| (spec.kind.as_str(), spec.monitor.as_str())),
            ),
        );
        // The bands of the Bars and the Docks wait for the shell's entrance, never past a deadline.
        entrance::begin(args.session, cx);
        cx.spawn(async move |_| {
            use system_events::{Change, changed, generation};
            let mut seen = generation(Change::Display);
            loop {
                seen = changed(Change::Display, seen).await;
                presence::apply();
            }
        })
        .detach();
        // The names of the Bars and the Docks in their right-click menus, as Settings says them.
        carve_menu::set_objects(&args.surfaces);
        surface::set_launch(surface::Launch {
            endpoint: args.endpoint.clone(),
            preview_port: args.preview_port,
            preview_token: args.preview_token.clone(),
            specs: args.surfaces.clone(),
        });
        for spec in &args.surfaces {
            surface::launch(cx, spec);
        }
    });
    Ok(())
}
use loof_shell_native::{capture, material_geometry, material_surface, system_material};
mod materials;
#[cfg(test)]
mod panic_guard_tests;
#[cfg(test)]
mod theme_captures;

#[cfg(test)]
mod binary_name_tests {
    /// The core launches this binary by the name of `loof_profile::install`.
    #[test]
    fn this_binary_has_the_name_of_loof_profile() {
        assert_eq!(
            format!("{}.exe", env!("CARGO_BIN_NAME")),
            loof_profile::install::GPUI_HOST_EXE
        );
    }
}
