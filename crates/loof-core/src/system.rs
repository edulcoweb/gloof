//! Global shell commands available from every surface.

use loof_ipc::system::{OPEN_SETTINGS_TOPIC, OpenSettings};
use loof_ipc::{RpcError, SurfaceId, ToUi};
use loof_winsys::shell::SystemAction;
use serde_json::{Value, json};

use crate::publisher::Publisher;

fn action_for_method(method: &str) -> Option<SystemAction> {
    use loof_ipc::system::method as m;
    match method {
        m::LOCK => Some(SystemAction::Lock),
        m::SLEEP => Some(SystemAction::Sleep),
        m::SIGN_OUT => Some(SystemAction::SignOut),
        m::RESTART => Some(SystemAction::Restart),
        m::SHUTDOWN => Some(SystemAction::Shutdown),
        _ => None,
    }
}

/// `system.open_settings` ([`OpenSettings`]): opens Settings, optionally on a page.
///
/// Two things happen, so that every state of Settings ends on the page:
///
/// - the request is sent as an event to the Settings connection, if there is one. A running
///   Settings navigates in place and does the action, with its draft untouched;
/// - Settings is launched with the request as arguments. When none runs it opens on the page and
///   does the action once its first snapshot is in; when one runs, the new process hands the
///   request to it and exits (`loof-settings` single instance).
///
/// A Carve request (`presentation`) takes the second path alone, cold and warm alike: the process
/// is the one channel that carries the place (`--anchor`, `--avoid`) and the page together, and a
/// running Settings gets them from its second instance, so the event would only race it.
///
/// The core does not need to know whether a Settings is connected, so there is no state to keep
/// and no race between "is it running?" and the launch. The only gap is a Settings that is up but
/// not yet connected (starting, or reconnecting to a restarted core): it is brought forward and
/// stays where it is. Invalid parts of the request are dropped with a log line and never refuse
/// the command.
fn open_settings(
    params: &Value,
    relay: impl FnOnce(&ToUi),
    launch: impl FnOnce(&[String]) -> Result<(), String>,
) -> Result<Value, RpcError> {
    let (request, ignored) = OpenSettings::from_params(params);
    for reason in &ignored {
        eprintln!("[loof-core] system.open_settings: {reason}");
    }
    if !request.is_empty() && request.presentation.is_none() {
        relay(&ToUi::event(OPEN_SETTINGS_TOPIC, 0, request.payload()));
    }
    launch(&request.arguments())
        .map(|()| json!({ "opened": true }))
        .map_err(|message| RpcError {
            code: -32040,
            message,
        })
}

/// `system.open_settings` for a connection of the WebSocket server: the event goes to the Settings
/// connection (see [`open_settings`]).
pub fn open_settings_command(params: &Value, publisher: &Publisher) -> Result<Value, RpcError> {
    open_settings_with_launcher(params, publisher, crate::control_tray::open_settings_with)
}

/// [`open_settings_command`] with the process launch replaced, so that tests never start Settings.
pub(crate) fn open_settings_with_launcher(
    params: &Value,
    publisher: &Publisher,
    launch: impl FnOnce(&[String]) -> Result<(), String>,
) -> Result<Value, RpcError> {
    open_settings(
        params,
        |event| publisher.broadcast_to_surface(&SurfaceId::internal_settings(), event),
        launch,
    )
}

/// The Volume Flyout's commands: `{ "accepted": true }`, or the refusal of Windows.
fn audio_command(method: &str, params: &Value) -> Option<Result<Value, RpcError>> {
    use loof_ipc::system::method as m;
    let outcome = match method {
        m::SET_VOLUME => match params.get("pct").and_then(Value::as_f64) {
            Some(pct) => crate::audio_control::set_volume(pct),
            None => Err("set_volume: pct is required".to_owned()),
        },
        m::SET_MUTE => match params.get("muted").and_then(Value::as_bool) {
            Some(muted) => crate::audio_control::set_mute(muted),
            None => Err("set_mute: muted is required".to_owned()),
        },
        m::SET_OUTPUT => match loof_ipc::module_detail::endpoint_id(params) {
            Some(id) => crate::audio_control::set_output(id),
            None => Err("set_output: id is required".to_owned()),
        },
        _ => return None,
    };
    Some(
        outcome
            .map(|()| json!({ "accepted": true }))
            .map_err(|message| RpcError {
                code: -32042,
                message,
            }),
    )
}

pub fn handle_command(method: &str, params: &Value) -> Result<Value, RpcError> {
    use loof_ipc::system::method as m;
    if method == m::MODULE_DETAIL {
        return crate::module_detail::handle(params);
    }
    // The Bar Modules (`module.<type>.<name>`), routed here by the detail lane.
    if loof_ipc::bar_modules::is_module_command(method) {
        return crate::bar_modules::handle_command(method, params);
    }
    if let Some(outcome) = audio_command(method, params) {
        return outcome;
    }
    let shell_result = match method {
        m::NETWORK_SETTINGS => Some(loof_winsys::shell::open_settings_uri("network")),
        m::AVAILABLE_NETWORKS => Some(loof_winsys::shell::open_settings_uri("available_networks")),
        m::SOUND_SETTINGS => Some(loof_winsys::shell::open_settings_uri("sound")),
        m::VOLUME_MIXER => Some(loof_winsys::shell::open_settings_uri("volume_mixer")),
        m::DATETIME_SETTINGS => Some(loof_winsys::shell::open_settings_uri("datetime")),
        m::OPEN_DRIVE => Some(
            params
                .get("root")
                .and_then(Value::as_str)
                .filter(|root| loof_ipc::module_detail::is_drive_root(root))
                .ok_or_else(|| "open_drive: root must be a drive root such as D:\\".to_owned())
                .and_then(loof_winsys::shell::open_drive),
        ),
        m::START_MENU => Some(loof_winsys::shell::open_start_menu()),
        m::QUICK_SETTINGS => Some(loof_winsys::shell::open_quick_settings()),
        m::VOLUME_UP => Some(loof_winsys::shell::adjust_volume(true)),
        m::VOLUME_DOWN => Some(loof_winsys::shell::adjust_volume(false)),
        m::TASK_MANAGER => Some(loof_winsys::shell::open_performance_manager(
            params
                .get("manager")
                .and_then(Value::as_str)
                .unwrap_or("task_manager"),
        )),
        m::STORAGE_SETTINGS => Some(loof_winsys::shell::open_settings_uri("storage")),
        m::BATTERY_SETTINGS => Some(loof_winsys::shell::open_settings_uri("battery")),
        m::NOTIFICATIONS_SETTINGS => {
            // The user is about to flip the access: the core re-checks it quickly, without a
            // restart.
            crate::notifications::watch_access();
            Some(loof_winsys::shell::open_settings_uri("notifications"))
        }
        _ => None,
    };
    if let Some(result) = shell_result {
        return result
            .map(|()| json!({ "opened": true }))
            .map_err(|message| RpcError {
                code: -32040,
                message,
            });
    }
    let Some(action) = action_for_method(method) else {
        return Err(RpcError {
            code: -32601,
            message: format!("unknown system method: {method}"),
        });
    };
    loof_winsys::shell::execute_system_action(action)
        .map(|()| json!({ "accepted": true }))
        .map_err(|message| RpcError {
            code: -32041,
            message,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(params: Value) -> (Result<Value, RpcError>, Vec<ToUi>, Vec<Vec<String>>) {
        let (mut events, mut launches) = (Vec::new(), Vec::new());
        let outcome = open_settings(
            &params,
            |event| events.push(event.clone()),
            |arguments| {
                launches.push(arguments.to_vec());
                Ok(())
            },
        );
        (outcome, events, launches)
    }

    #[test]
    fn open_settings_without_params_only_launches_settings_as_before() {
        for params in [json!(null), json!({})] {
            let (outcome, events, launches) = run(params);
            assert_eq!(outcome.unwrap(), json!({ "opened": true }));
            assert!(events.is_empty(), "no event for a Settings that stays put");
            assert_eq!(launches, vec![Vec::<String>::new()]);
        }
    }

    #[test]
    fn open_settings_with_a_page_sends_the_event_and_launches_with_the_arguments() {
        let route = "objects/docks/main-dock/modules";
        let (outcome, events, launches) =
            run(json!({ "route": route, "action": "manage-applications" }));
        assert_eq!(outcome.unwrap(), json!({ "opened": true }));
        assert_eq!(
            events,
            vec![ToUi::event(
                OPEN_SETTINGS_TOPIC,
                0,
                json!({ "route": route, "action": "manage-applications" })
            )]
        );
        // One argument for the route, one for the action: nothing is split or joined.
        assert_eq!(
            launches,
            vec![vec![
                format!("--route={route}"),
                "--action=manage-applications".to_owned()
            ]]
        );
    }

    #[test]
    fn open_settings_drops_what_is_invalid_and_still_opens() {
        // An invalid route never reaches a command line, with or without a valid action.
        let (outcome, events, launches) =
            run(json!({ "route": "advanced --uninstall", "action": "manage-applications" }));
        assert_eq!(outcome.unwrap(), json!({ "opened": true }));
        assert!(events.is_empty());
        assert_eq!(launches, vec![Vec::<String>::new()]);
        // An unknown action leaves the page.
        let (_, events, launches) = run(json!({ "route": "advanced", "action": "reboot" }));
        assert_eq!(events.len(), 1);
        assert_eq!(launches, vec![vec!["--route=advanced".to_owned()]]);
        // Too long.
        let long = "a/".repeat(200);
        let (_, events, launches) = run(json!({ "route": long }));
        assert!(events.is_empty());
        assert_eq!(launches, vec![Vec::<String>::new()]);
    }

    #[test]
    fn open_settings_carve_launches_with_carve_args_and_relays_nothing() {
        let route = "objects/docks/main-dock/appearance";
        let (outcome, events, launches) = run(json!({
            "route": route,
            "presentation": "carve",
            "anchor": { "x": 960, "y": 1040 },
            "avoid": [600, 1010, 1320, 1080],
        }));
        assert_eq!(outcome.unwrap(), json!({ "opened": true }));
        assert!(events.is_empty(), "one path: the command line");
        assert_eq!(
            launches,
            vec![vec![
                "--carve".to_owned(),
                format!("--route={route}"),
                "--anchor=960,1040".to_owned(),
                "--avoid=600,1010,1320,1080".to_owned(),
            ]]
        );
        // Carve alone is what the notification-area icon asks: the same line as before.
        let (_, events, launches) = run(json!({ "presentation": "carve" }));
        assert!(events.is_empty());
        assert_eq!(
            launches,
            vec![vec![loof_profile::install::SETTINGS_CARVE_ARG.to_owned()]]
        );
    }

    #[test]
    fn open_settings_carve_drops_what_is_invalid_and_still_opens() {
        // A bad anchor never reaches a command line; the editor still opens, and so does the page.
        let (outcome, events, launches) = run(json!({
            "route": "advanced",
            "presentation": "carve",
            "anchor": { "x": "left", "y": 0 },
            "avoid": [0, 0, 0, 0],
        }));
        assert_eq!(outcome.unwrap(), json!({ "opened": true }));
        assert!(events.is_empty());
        assert_eq!(
            launches,
            vec![vec!["--carve".to_owned(), "--route=advanced".to_owned()]]
        );
        // An unknown presentation is full Settings: the page travels as an event, as before.
        let (_, events, launches) = run(json!({ "route": "advanced", "presentation": "wide" }));
        assert_eq!(events.len(), 1);
        assert_eq!(launches, vec![vec!["--route=advanced".to_owned()]]);
    }

    #[test]
    fn open_settings_reports_a_failed_launch() {
        let outcome = open_settings(&json!({}), |_| {}, |_| Err("no such file".to_owned()));
        let error = outcome.unwrap_err();
        assert_eq!(error.code, -32040);
        assert_eq!(error.message, "no such file");
    }

    #[test]
    fn unknown_system_method_is_rejected() {
        let error = handle_command("system.unknown", &json!({})).unwrap_err();
        assert_eq!(error.code, -32601);
    }

    #[test]
    fn flyout_commands_refuse_missing_or_unsafe_params_before_any_call() {
        use loof_ipc::system::method as m;
        for (method, params) in [
            (m::SET_VOLUME, json!({})),
            (m::SET_VOLUME, json!({ "pct": "50" })),
            (m::SET_MUTE, json!({ "muted": 1 })),
            (m::SET_OUTPUT, json!({ "id": "" })),
        ] {
            let error = handle_command(method, &params).unwrap_err();
            assert_eq!(error.code, -32042, "{method} {params}");
        }
        for root in ["C:", "C:\\Windows", "\\\\server\\share", "calc.exe"] {
            let error = handle_command(m::OPEN_DRIVE, &json!({ "root": root })).unwrap_err();
            assert_eq!(error.code, -32040, "{root}");
        }
        let error = handle_command(m::MODULE_DETAIL, &json!({})).unwrap_err();
        assert_eq!(error.code, -32602);
    }

    #[test]
    fn action_methods_map_to_the_closed_native_vocabulary_without_executing_them() {
        use loof_ipc::system::method as m;
        assert_eq!(action_for_method(m::LOCK), Some(SystemAction::Lock));
        assert_eq!(action_for_method(m::SLEEP), Some(SystemAction::Sleep));
        assert_eq!(action_for_method(m::SIGN_OUT), Some(SystemAction::SignOut));
        assert_eq!(action_for_method(m::RESTART), Some(SystemAction::Restart));
        assert_eq!(action_for_method(m::SHUTDOWN), Some(SystemAction::Shutdown));
        assert_eq!(action_for_method(m::START_MENU), None);
        assert_eq!(action_for_method(m::OPEN_SETTINGS), None);
        assert_eq!(action_for_method(m::QUICK_SETTINGS), None);
        assert_eq!(action_for_method(m::VOLUME_UP), None);
        assert_eq!(action_for_method(m::VOLUME_DOWN), None);
        assert_eq!(action_for_method(m::TASK_MANAGER), None);
        assert_eq!(action_for_method(m::STORAGE_SETTINGS), None);
        assert_eq!(action_for_method(m::BATTERY_SETTINGS), None);
        assert_eq!(action_for_method(m::NOTIFICATIONS_SETTINGS), None);
        assert_eq!(action_for_method(m::DATETIME_SETTINGS), None);
    }
}
