//! The Keyboard language Bar Module: the layout the user types with, the installed ones to
//! switch to and, on request, Caps Lock and Num Lock.
//!
//! - Topic `language` ([`loof_ipc::language::LanguageState`]): event-driven, on the shell hook the
//!   core already runs for the Dock ([`loof_winsys::attention`], which receives `HSHELL_LANGUAGE`
//!   when the layout changes and every activation of a window, the layout being per thread). That
//!   hook adds no wake-up of its own: while no Bar declares the Module it ignores these messages
//!   altogether; while one does, it wakes the provider, which reads the layout of the window the
//!   user works in. Delivery of `HSHELL_LANGUAGE` for a switch made inside one window has not been
//!   verified on the machine of the spike (switching is not done in tests), so the provider also
//!   looks again at its own tick ([`TICK`], the beat at which it already looks at
//!   [`Publisher::has_subscribers`]): one `GetKeyboardLayout`, a few microseconds, only while a Bar
//!   declares the Module, and the net under any message Windows would not send.
//! - The installed layouts and their names are read when the list changes (a cache keyed by the list
//!   of handles), not at each look. Nothing in the user's list is ever changed from here.
//! - Caps Lock and Num Lock cost a raw keyboard input registration of the whole session, a wake-up
//!   per key press, so they are followed only after a Bar that declares `indicators` asks
//!   (`watch_locks`), and only while a Bar subscribes ([`system::LockWatch`]).
//! - Commands `module.language.<name>` ([`loof_ipc::language::command`]): `next` and `select` post
//!   `WM_INPUTLANGCHANGEREQUEST` to the application window the user works in, as the shortcut does,
//!   on the detail lane (never the UI thread of the host); `open` leads to Language & region.

use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::Duration;

use loof_ipc::language::{LanguageDetail, LanguageState, Layout, TOPIC, command as names};
use serde_json::{Value, json};

use crate::publisher::Publisher;
use crate::service_supervisor::{ServiceContext, ServiceSupervisor};

mod system;

/// How long the provider sleeps between two looks while a Bar declares the Module.
const TICK: Duration = Duration::from_secs(2);
/// The same without a Bar: nothing is read, it only looks at the subscribers.
const IDLE_TICK: Duration = Duration::from_secs(2);

// ── Wake ─────────────────────────────────────────────────────────────────────────────────────

/// What wakes the provider: the shell hook, a lock key, a command, the end of the core.
struct Wake {
    raised: Mutex<bool>,
    ring: Condvar,
}

impl Wake {
    fn signal(&self) {
        *self.raised.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.ring.notify_one();
    }

    /// Sleeps until [`Wake::signal`] or `timeout`.
    fn wait(&self, timeout: Duration) {
        let raised = self.raised.lock().unwrap_or_else(|e| e.into_inner());
        let (mut raised, _) = self
            .ring
            .wait_timeout_while(raised, timeout, |raised| !*raised)
            .unwrap_or_else(|e| e.into_inner());
        *raised = false;
    }
}

static WAKE: LazyLock<Arc<Wake>> = LazyLock::new(|| {
    Arc::new(Wake {
        raised: Mutex::new(false),
        ring: Condvar::new(),
    })
});

// ── Shared state ─────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Shared {
    state: LanguageState,
    /// A Bar asked to follow the locks.
    locks_requested: bool,
    /// The raw input that follows them is registered.
    locks_live: bool,
    publisher: Option<Arc<Publisher>>,
}

static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(|| Mutex::new(Shared::default()));

fn shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|poison| poison.into_inner())
}

// ── Pure logic ───────────────────────────────────────────────────────────────────────────────

/// An installed layout with the names Windows gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Described {
    hkl: isize,
    language: system::Language,
    /// The layout's own text (`US`), empty when Windows has none.
    text: String,
}

/// The `KLID` of a layout's registry key. `None` for a layout identified by an id of its own
/// (`0xFxxx`), which is looked up by that id and which the Module does not describe further.
fn klid_of(hkl: isize) -> Option<String> {
    let (low, high) = (hkl as u16, (hkl >> 16) as u16);
    if high == low {
        Some(format!("0000{low:04X}"))
    } else if high & 0xF000 == 0xF000 {
        None
    } else {
        Some(format!("{:08X}", hkl as u32))
    }
}

/// What a layout adds to its language's name: its own text, unless that is what the name already
/// says (`French` under `French (France)`).
fn layout_detail(language_name: &str, text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || language_name.starts_with(text) {
        String::new()
    } else {
        text.to_owned()
    }
}

/// The codes of the layouts, in order: the two-letter language in capitals, and the country after
/// a dash when another installed layout has the same language (`FR` and `FR-CH`).
fn codes(layouts: &[Described]) -> Vec<String> {
    let base = |layout: &Described| {
        let iso = layout.language.iso.to_uppercase();
        if iso.is_empty() { "??".to_owned() } else { iso }
    };
    layouts
        .iter()
        .map(|layout| {
            let code = base(layout);
            let shared = layouts.iter().filter(|other| base(other) == code).count() > 1;
            if shared && !layout.language.country.is_empty() {
                format!("{code}-{}", layout.language.country.to_uppercase())
            } else {
                code
            }
        })
        .collect()
}

/// The longest of `items` by characters, the first of equals: what a box must hold.
fn widest(items: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let mut widest = String::new();
    for item in items {
        if item.as_ref().chars().count() > widest.chars().count() {
            widest = item.as_ref().to_owned();
        }
    }
    widest
}

/// The index of the active layout among `installed`: the handle itself, else the first of the same
/// language (a layout the thread has and the list does not).
fn active_index(installed: &[isize], active: Option<isize>) -> Option<usize> {
    let active = active?;
    installed.iter().position(|hkl| *hkl == active).or_else(|| {
        installed
            .iter()
            .position(|hkl| *hkl as u16 == active as u16)
    })
}

/// The state the layouts, the active one and the locks describe; `rev` is the one published last.
fn describe_state(
    layouts: &[Described],
    active: Option<usize>,
    locks: Option<(bool, bool)>,
    rev: u64,
) -> LanguageState {
    let codes = codes(layouts);
    let (code, name) = active
        .map(|at| (codes[at].clone(), layouts[at].language.name.clone()))
        .unwrap_or_default();
    LanguageState {
        code,
        name,
        layouts: layouts.len() as u32,
        widest_code: widest(&codes),
        widest_name: widest(layouts.iter().map(|layout| layout.language.name.as_str())),
        locks: locks.is_some(),
        caps: locks.is_some_and(|(caps, _)| caps),
        num: locks.is_some_and(|(_, num)| num),
        rev,
    }
}

/// Whether two states say the same, their `rev` aside.
fn same_but_rev(a: &LanguageState, b: &LanguageState) -> bool {
    LanguageState {
        rev: b.rev,
        ..a.clone()
    } == *b
}

/// The layouts as the Flyout lists them.
fn layouts_for_detail(layouts: &[Described], active: Option<usize>) -> Vec<Layout> {
    let codes = codes(layouts);
    layouts
        .iter()
        .enumerate()
        .map(|(at, layout)| Layout {
            id: format!("{:x}", layout.hkl),
            code: codes[at].clone(),
            name: layout.language.name.clone(),
            detail: layout_detail(&layout.language.name, &layout.text),
            active: active == Some(at),
        })
        .collect()
}

/// The handle `select` names, if it is one of the `installed` ones: only a layout Windows listed
/// reaches the request.
fn parse_layout(params: &Value, installed: &[isize]) -> Result<isize, String> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.len() <= 16)
        .ok_or_else(|| "language select: id must be a layout id".to_owned())?;
    // The handle is printed as the pointer-sized value it is: an input method's, which Windows
    // sign-extends, is sixteen digits.
    let hkl = usize::from_str_radix(id, 16)
        .map_err(|_| "language select: id must be a layout id".to_owned())? as isize;
    installed
        .contains(&hkl)
        .then_some(hkl)
        .ok_or_else(|| "language select: not an installed layout".to_owned())
}

/// `on` of `watch_locks`.
fn parse_watch(params: &Value) -> Result<bool, String> {
    params
        .get("on")
        .and_then(Value::as_bool)
        .ok_or_else(|| "language watch_locks: on must be true or false".to_owned())
}

// ── Reading ──────────────────────────────────────────────────────────────────────────────────

/// The installed layouts with their names, read again only when the list of handles changed.
fn described() -> Vec<Described> {
    static CACHE: Mutex<Option<(Vec<isize>, Vec<Described>)>> = Mutex::new(None);
    let installed = system::installed();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((list, layouts)) = cache.as_ref()
        && *list == installed
    {
        return layouts.clone();
    }
    let layouts: Vec<Described> = installed
        .iter()
        .map(|&hkl| Described {
            hkl,
            language: system::language_of(hkl as u16),
            text: klid_of(hkl)
                .map(|klid| system::layout_text(&klid))
                .unwrap_or_default(),
        })
        .collect();
    *cache = Some((installed, layouts.clone()));
    layouts
}

// ── Provider ─────────────────────────────────────────────────────────────────────────────────

/// Starts what publishes the `language` topic.
pub(super) fn register(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    shared().publisher = Some(publisher.clone());
    loof_winsys::attention::set_input_listener(|_| WAKE.signal());
    let publisher = publisher.clone();
    supervisor.spawn("provider-language", move |context| {
        run(context, publisher.clone())
    });
}

/// Publishes what the system says now if it differs from the last state (or `force`).
fn refresh(force: bool) {
    let layouts = described();
    let installed: Vec<isize> = layouts.iter().map(|layout| layout.hkl).collect();
    let active = active_index(&installed, system::active());
    let mut shared = shared();
    let locks = shared.locks_live.then(system::locks);
    let mut next = describe_state(&layouts, active, locks, shared.state.rev);
    let changed = !same_but_rev(&shared.state, &next);
    if changed {
        next.rev += 1;
        shared.state = next;
    }
    if (changed || force)
        && let Some(publisher) = &shared.publisher
    {
        publisher.publish(
            TOPIC,
            serde_json::to_value(&shared.state).unwrap_or_else(|_| json!({})),
        );
    }
}

fn run(context: ServiceContext, publisher: Arc<Publisher>) -> Result<(), String> {
    // The end of the core wakes the provider at once.
    context.on_stop(|| WAKE.signal());
    let mut subscribed = false;
    let mut watch: Option<system::LockWatch> = None;
    loop {
        context.heartbeat();
        if context.is_stopping() {
            loof_winsys::attention::set_input_wanted(false);
            return Ok(());
        }
        let now = publisher.has_subscribers(TOPIC);
        let just_subscribed = now && !subscribed;
        if now != subscribed {
            // The shell hook ignores these messages until somebody is listening.
            loof_winsys::attention::set_input_wanted(now);
            subscribed = now;
        }
        if now {
            // The locks: followed only on request, and only while a Bar subscribes.
            let wanted = shared().locks_requested;
            if wanted && watch.is_none() {
                match system::LockWatch::start(Arc::new(|| WAKE.signal())) {
                    Ok(started) => {
                        watch = Some(started);
                        shared().locks_live = true;
                    }
                    Err(error) => {
                        eprintln!("[language] {error}");
                        shared().locks_requested = false;
                    }
                }
            } else if !wanted && watch.is_some() {
                watch = None;
                shared().locks_live = false;
            }
            refresh(just_subscribed);
        } else if watch.take().is_some() {
            // Nobody listens: the raw input is released, and a Bar that comes back asks again.
            let mut shared = shared();
            shared.locks_live = false;
            shared.locks_requested = false;
        }
        WAKE.wait(if now { TICK } else { IDLE_TICK });
    }
}

// ── Detail ───────────────────────────────────────────────────────────────────────────────────

/// What the Flyout reads (module doc), on the detail lane: the list is read from Windows now.
pub(super) fn detail() -> Result<Value, String> {
    let layouts = described();
    let installed: Vec<isize> = layouts.iter().map(|layout| layout.hkl).collect();
    let active = active_index(&installed, system::active());
    let (caps, num) = system::locks();
    let state = {
        let shared = shared();
        describe_state(
            &layouts,
            active,
            shared.locks_live.then_some((caps, num)),
            shared.state.rev,
        )
    };
    serde_json::to_value(LanguageDetail {
        state,
        layouts: layouts_for_detail(&layouts, active),
        caps,
        num,
    })
    .map_err(|error| format!("language detail unreadable: {error}"))
}

// ── Commands ─────────────────────────────────────────────────────────────────────────────────

/// The command `module.language.<name>`, on the detail lane of [`crate::system_worker`].
pub(super) fn command(name: &str, params: &Value) -> Result<Value, String> {
    match name {
        names::NEXT => system::request(None),
        names::SELECT => {
            let hkl = parse_layout(params, &system::installed())?;
            system::request(Some(hkl))
        }
        names::WATCH_LOCKS => {
            shared().locks_requested = parse_watch(params)?;
            WAKE.signal();
            Ok(())
        }
        names::OPEN => loof_winsys::shell::open_settings_uri("region_language"),
        other => return Err(super::unknown_command(TOPIC, other)),
    }
    .map(|()| json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use system::Language;

    fn layout(hkl: isize, iso: &str, country: &str, name: &str, text: &str) -> Described {
        Described {
            hkl,
            language: Language {
                iso: iso.to_owned(),
                country: country.to_owned(),
                name: name.to_owned(),
            },
            text: text.to_owned(),
        }
    }

    fn french() -> Described {
        layout(0x040c_040c, "fr", "FR", "French (France)", "French")
    }

    fn english() -> Described {
        layout(0x0409_0409, "en", "US", "English (United States)", "US")
    }

    #[test]
    fn a_layout_is_found_in_the_registry_by_its_klid() {
        // The default layout of a language: its handle repeats the language.
        assert_eq!(klid_of(0x040c_040c).as_deref(), Some("0000040C"));
        // A layout of its own: the handle is the klid.
        assert_eq!(klid_of(0x0002_0409).as_deref(), Some("00020409"));
        // An input method editor.
        assert_eq!(
            klid_of(0xe001_0411_u32 as isize).as_deref(),
            Some("E0010411")
        );
        // A layout known by an id of its own is not looked up.
        assert_eq!(klid_of(0xf0a3_040c_u32 as isize), None);
    }

    #[test]
    fn a_layout_says_more_than_its_language_only_when_it_does() {
        assert_eq!(layout_detail("French (France)", "French"), "");
        assert_eq!(layout_detail("English (United States)", "US"), "US");
        assert_eq!(layout_detail("English (United States)", " "), "");
        assert_eq!(
            layout_detail("Japanese (Japan)", "Microsoft IME"),
            "Microsoft IME"
        );
    }

    #[test]
    fn the_region_is_in_the_code_only_when_two_layouts_share_a_language() {
        let layouts = vec![french(), english()];
        assert_eq!(codes(&layouts), ["FR", "EN"]);
        let swiss = layout(
            0x100c_100c,
            "fr",
            "CH",
            "French (Switzerland)",
            "Swiss French",
        );
        let layouts = vec![french(), english(), swiss];
        assert_eq!(codes(&layouts), ["FR-FR", "EN", "FR-CH"]);
        // A language Windows does not name.
        assert_eq!(codes(&[layout(1, "", "", "", "")]), ["??"]);
    }

    #[test]
    fn the_box_holds_the_longest_code_and_name() {
        assert_eq!(widest(["FR", "FR-CH", "EN"]), "FR-CH");
        // The first of equals.
        assert_eq!(widest(["FR", "EN"]), "FR");
        assert_eq!(widest(Vec::<String>::new()), "");
    }

    #[test]
    fn the_active_layout_is_its_handle_or_else_the_first_of_its_language() {
        let list = [0x040c_040c, 0x0409_0409, 0x0002_0409];
        assert_eq!(active_index(&list, Some(0x0409_0409)), Some(1));
        // A handle the list does not have, of a language it does.
        assert_eq!(active_index(&list, Some(0xf0a3_0409_u32 as isize)), Some(1));
        assert_eq!(active_index(&list, Some(0x0411_0411)), None);
        assert_eq!(active_index(&list, None), None);
        assert_eq!(active_index(&[], Some(1)), None);
    }

    #[test]
    fn the_state_names_the_active_layout_and_what_the_box_holds() {
        let layouts = vec![french(), english()];
        let state = describe_state(&layouts, Some(0), None, 3);
        assert_eq!(
            (state.code.as_str(), state.name.as_str()),
            ("FR", "French (France)")
        );
        assert_eq!(state.layouts, 2);
        assert_eq!(state.widest_name, "English (United States)");
        assert!(!state.locks && !state.caps && !state.num);
        assert_eq!(state.rev, 3);
        // Without an active layout there is nothing to say.
        assert!(describe_state(&layouts, None, None, 0).code.is_empty());
        // The locks are only meaningful once they are followed.
        let followed = describe_state(&layouts, Some(1), Some((true, false)), 0);
        assert!(followed.locks && followed.caps && !followed.num);
    }

    #[test]
    fn a_state_is_published_only_when_it_changes() {
        let layouts = vec![french(), english()];
        let state = describe_state(&layouts, Some(0), None, 1);
        assert!(same_but_rev(
            &state,
            &describe_state(&layouts, Some(0), None, 9)
        ));
        assert!(!same_but_rev(
            &state,
            &describe_state(&layouts, Some(1), None, 1)
        ));
    }

    #[test]
    fn the_flyout_lists_the_layouts_with_the_active_one_marked() {
        let listed = layouts_for_detail(&[french(), english()], Some(1));
        assert_eq!(listed[0].id, "40c040c");
        assert_eq!((listed[0].active, listed[1].active), (false, true));
        assert_eq!(listed[0].detail, "");
        assert_eq!(listed[1].detail, "US");
        assert_eq!(listed[1].code, "EN");
    }

    #[test]
    fn only_an_installed_layout_can_be_selected() {
        let installed = [0x040c_040c, 0x0409_0409];
        assert_eq!(
            parse_layout(&json!({ "id": "4090408" }), &installed),
            Err("language select: not an installed layout".to_owned())
        );
        assert_eq!(
            parse_layout(&json!({ "id": "4090409" }), &installed),
            Ok(0x0409_0409)
        );
        // An input method's handle, sign-extended by Windows, makes the round trip through its id.
        let ime = 0xffff_ffff_e001_0411_u64 as isize;
        let id = format!("{ime:x}");
        assert_eq!(id.len(), 16);
        assert_eq!(parse_layout(&json!({ "id": id }), &[ime]), Ok(ime));
        for refused in [
            json!({}),
            json!({ "id": "" }),
            json!({ "id": "zz" }),
            json!({ "id": 5 }),
            json!({ "id": "0".repeat(17) }),
        ] {
            assert!(parse_layout(&refused, &installed).is_err(), "{refused}");
        }
    }

    #[test]
    fn the_commands_are_validated_before_any_request() {
        assert_eq!(parse_watch(&json!({ "on": true })), Ok(true));
        assert!(parse_watch(&json!({})).is_err());
        assert!(parse_watch(&json!({ "on": 1 })).is_err());
        let error = command("nothing_yet", &json!({})).unwrap_err();
        assert!(error.contains("language"), "{error}");
        assert!(command(names::SELECT, &json!({ "id": "not hex" })).is_err());
        assert!(command(names::WATCH_LOCKS, &json!({})).is_err());
    }

    /// One reading of the real layouts: what this machine answers (run once, by hand). Read only:
    /// no switch is requested.
    #[test]
    #[ignore = "reads the real keyboard layouts and the foreground window"]
    fn spike_real_layouts() {
        let installed = system::installed();
        println!("installed: {installed:x?}");
        let layouts = described();
        for layout in &layouts {
            println!("  {:x} -> {:?}", layout.hkl, layout);
        }
        println!("codes: {:?}", codes(&layouts));
        println!("active (foreground app window): {:x?}", system::active());
        println!("locks (caps, num): {:?}", system::locks());
        println!("detail: {:?}", detail());
    }
}
