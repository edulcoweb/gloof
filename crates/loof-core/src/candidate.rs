//! Candidate session policy: a session running next to the active shell owns no
//! system effect. It never hides the taskbar, reserves screen space, captures the notification area
//! or acts on the user's windows and applications; the GPUI host draws a blue frame around its
//! surfaces.

use loof_ipc::dock::method as dock;

/// Whether this core may act on the shell. The profile was validated when the instance guard was
/// acquired, so an unreadable profile here only happens in tests and keeps the historical owner.
pub fn owns_system_effects() -> bool {
    loof_profile::Profile::current().map_or(true, loof_profile::Profile::owns_system_effects)
}

/// Commands a candidate still serves: its own Settings (theme preview included), persisted Dock state,
/// previews drawn by its host, and read-only jump lists. Everything else — windows, launches,
/// jump-list execution, notification area, notifications and system controls — acts outside the
/// session and is refused. The list is closed: an unknown method is refused too.
pub fn allows_command(method: &str) -> bool {
    // The Launcher registers a global shortcut and starts applications: a candidate has none of
    // it, not even the Settings side that checks a shortcut or clears the history.
    (method.starts_with("settings.") && !method.starts_with("settings.launcher."))
        || [
            loof_ipc::system::method::OPEN_SETTINGS,
            // Pick only tells Settings what lies under the pointer, what was clicked
            // and where a module was dropped or placed, which free edge was clicked or that a
            // placement was cancelled: the draft is Settings' own.
            loof_ipc::pick::method::HOVER,
            loof_ipc::pick::method::SELECT,
            loof_ipc::pick::method::DROP,
            loof_ipc::pick::method::PLACED,
            loof_ipc::pick::method::EDGE_PLACED,
            loof_ipc::pick::method::WALK,
            loof_ipc::pick::method::CANCEL,
            // Whether the shell can hold a sample popup open while its page is edited.
            loof_ipc::pick::method::SAMPLED,
            dock::REORDER,
            dock::PIN,
            // Where the icons are: kept, never acted on in a candidate session.
            dock::ICONS,
            dock::PREVIEW_SHOW,
            dock::PREVIEW_MOVE,
            dock::PREVIEW_HIDE,
            dock::JUMPLIST,
            // The host's surfaces are painted, or played their exit: nothing leaves the
            // session; a candidate core never hides the taskbar and its host reserves no band.
            loof_ipc::shell::method::READY,
            loof_ipc::shell::method::LEFT,
        ]
        .contains(&method)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_serves_only_session_local_commands() {
        for method in [
            "settings.save",
            loof_ipc::settings::method::THEME_PREVIEW,
            loof_ipc::settings::method::THEME_PREVIEW_END,
            loof_ipc::settings::method::EFFECTS_PREVIEW,
            loof_ipc::settings::method::EFFECTS_PREVIEW_END,
            loof_ipc::settings::method::CONFIG_PREVIEW,
            loof_ipc::settings::method::CONFIG_PREVIEW_END,
            // A candidate keeps the activity log of its own profile, so these two are its own.
            loof_ipc::settings::method::ACTIVITY_RECORD,
            loof_ipc::settings::method::ACTIVITY_READ,
            loof_ipc::system::method::OPEN_SETTINGS,
            loof_ipc::pick::method::HOVER,
            loof_ipc::pick::method::SELECT,
            loof_ipc::pick::method::DROP,
            loof_ipc::pick::method::PLACED,
            loof_ipc::pick::method::EDGE_PLACED,
            loof_ipc::pick::method::WALK,
            loof_ipc::pick::method::CANCEL,
            loof_ipc::pick::method::SAMPLED,
            dock::REORDER,
            dock::PIN,
            // Where the icons are: kept, never acted on in a candidate session.
            dock::ICONS,
            dock::PREVIEW_SHOW,
            dock::PREVIEW_MOVE,
            dock::PREVIEW_HIDE,
            dock::JUMPLIST,
        ] {
            assert!(allows_command(method), "{method} refused");
        }
        for method in [
            dock::FOCUS,
            dock::MINIMIZE,
            dock::RESTORE,
            dock::MAXIMIZE,
            dock::CLOSE,
            dock::LAUNCH,
            dock::JUMPLIST_EXEC,
            "systray.click",
            "settings.launcher.status",
            "settings.launcher.check_shortcut",
            "settings.launcher.history.clear",
            "launcher.home",
            "launcher.query",
            "launcher.icons",
            "launcher.activate",
            "launcher.favorite",
            "launcher.toggle",
            "notifications.dismiss",
            "system.power",
            "unknown.method",
            "",
        ] {
            assert!(!allows_command(method), "{method} allowed");
        }
    }

    #[test]
    fn tests_run_as_the_historical_owner() {
        assert!(owns_system_effects());
    }
}
