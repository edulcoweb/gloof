//! The built-in Bar Modules ([`DetailModule::BAR_MODULES`]) and the timer of the Date &
//! time Module: one file each, holding its provider, the detail its Flyout reads and its
//! commands. This file only dispatches, so that each Module is written in its own file alone.
//!
//! - Topic: the Module's config type (`windows_update`). The Bar subscribes to it only while it
//!   declares the Module, so a provider polls only while [`Publisher::has_subscribers`] says so.
//! - Detail: `system.module_detail` with `{ "module": "<type>" }`, answered by [`detail`] on the
//!   detail lane of [`crate::system_worker`].
//! - Commands: `module.<type>.<name>` ([`loof_ipc::bar_modules`]), answered by [`handle_command`]
//!   on that same lane, never on a connection's read thread.
//! - Isolated: a Module of [`is_isolated`] runs its provider, its detail and its commands
//!   in its own process ([`crate::module_host`]); the core relays. [`serve_provider`],
//!   [`local_detail`] and [`local_command`] are what that process runs.

use std::sync::Arc;

use loof_ipc::RpcError;
use loof_ipc::module_detail::DetailModule;
use serde_json::Value;

use crate::publisher::Publisher;
use crate::service_supervisor::ServiceSupervisor;

mod bluetooth;
mod brightness;
mod datetime;
mod gpu;
mod language;
mod media;
mod mic;
mod privacy;
mod weather;
mod windows_update;

/// Whether `module` runs in its own process: what it calls can crash it.
pub fn is_isolated(module: DetailModule) -> bool {
    matches!(module, DetailModule::Media | DetailModule::Bluetooth)
}

/// Starts the provider of each Module, or the service that keeps its process.
pub fn register_all(supervisor: &mut ServiceSupervisor, publisher: &Arc<Publisher>) {
    crate::module_host::register(supervisor, publisher, DetailModule::Media);
    crate::module_host::register(supervisor, publisher, DetailModule::Bluetooth);
    windows_update::register(supervisor, publisher);
    privacy::register(supervisor, publisher);
    language::register(supervisor, publisher);
    mic::register(supervisor, publisher);
    gpu::register(supervisor, publisher);
    brightness::register(supervisor, publisher);
    weather::register(supervisor, publisher);
    datetime::register(supervisor, publisher);
}

/// The detail of `module`'s Flyout; `None` for a module that is not one of these.
pub fn detail(module: DetailModule) -> Option<Result<Value, RpcError>> {
    let outcome = match module {
        DetailModule::Media => crate::module_host::detail(module),
        DetailModule::WindowsUpdate => windows_update::detail(),
        DetailModule::Privacy => privacy::detail(),
        DetailModule::Language => language::detail(),
        DetailModule::Mic => mic::detail(),
        DetailModule::Gpu => gpu::detail(),
        DetailModule::Bluetooth => crate::module_host::detail(module),
        DetailModule::Brightness => brightness::detail(),
        DetailModule::Weather => weather::detail(),
        DetailModule::Datetime => datetime::detail(),
        DetailModule::Cpu
        | DetailModule::Ram
        | DetailModule::Net
        | DetailModule::Disk
        | DetailModule::Vol => return None,
    };
    Some(outcome.map_err(|message| RpcError {
        code: -32042,
        message,
    }))
}

/// Answers a `module.<type>.<name>` command. A method outside the namespace, an unknown type or a
/// malformed name is an unknown method; a Module's own refusal keeps its message.
pub fn handle_command(method: &str, params: &Value) -> Result<Value, RpcError> {
    let Some((module, name)) = loof_ipc::bar_modules::parse_module_command(method) else {
        return Err(RpcError {
            code: -32601,
            message: format!("unknown module method: {method}"),
        });
    };
    let outcome = match module {
        DetailModule::Media => crate::module_host::command(module, name, params),
        DetailModule::WindowsUpdate => windows_update::command(name, params),
        DetailModule::Privacy => privacy::command(name, params),
        DetailModule::Language => language::command(name, params),
        DetailModule::Mic => mic::command(name, params),
        DetailModule::Gpu => gpu::command(name, params),
        DetailModule::Bluetooth => crate::module_host::command(module, name, params),
        DetailModule::Brightness => brightness::command(name, params),
        DetailModule::Weather => weather::command(name, params),
        DetailModule::Datetime => datetime::command(name, params),
        // `parse_module_command` only reads the Bar Modules.
        DetailModule::Cpu
        | DetailModule::Ram
        | DetailModule::Net
        | DetailModule::Disk
        | DetailModule::Vol => Err(unknown_command(module.slug(), name)),
    };
    outcome.map_err(|message| RpcError {
        code: -32043,
        message,
    })
}

/// The provider of an isolated Module, in its process: it publishes the topic through `publish` and
/// does not return while it works.
pub fn serve_provider(module: DetailModule, publish: &dyn Fn(Value)) -> Result<(), String> {
    match module {
        DetailModule::Media => media::serve(publish),
        DetailModule::Bluetooth => bluetooth::serve(publish),
        other => Err(format!("{}: not an isolated module", other.slug())),
    }
}

/// The detail of an isolated Module, read in its process.
pub fn local_detail(module: DetailModule) -> Result<Value, String> {
    match module {
        DetailModule::Media => media::detail(),
        DetailModule::Bluetooth => bluetooth::detail(),
        other => Err(format!("{}: not an isolated module", other.slug())),
    }
}

/// A command of an isolated Module, run in its process.
pub fn local_command(module: DetailModule, name: &str, params: &Value) -> Result<Value, String> {
    match module {
        DetailModule::Media => media::command(name, params),
        DetailModule::Bluetooth => bluetooth::command(name, params),
        other => Err(format!("{}: not an isolated module", other.slug())),
    }
}

/// What an isolated Module's topic says when its process keeps dying.
pub fn empty_state(module: DetailModule) -> Value {
    match module {
        DetailModule::Media => media::empty_state(),
        DetailModule::Bluetooth => bluetooth::empty_state(),
        _ => serde_json::json!({}),
    }
}

/// The refusal of a command name a Module does not know.
fn unknown_command(type_: &str, name: &str) -> String {
    format!("{type_}: unknown command {name}")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_bar_module_answers_its_detail_and_only_those() {
        for module in DetailModule::ALL {
            assert_eq!(
                detail(module).is_some(),
                module.is_bar_module(),
                "{module:?}"
            );
        }
    }

    #[test]
    fn a_command_reaches_its_module_and_an_unknown_method_is_refused() {
        for module in DetailModule::BAR_MODULES {
            let method = loof_ipc::bar_modules::module_command(module.slug(), "nothing_yet");
            let error = handle_command(&method, &json!({})).unwrap_err();
            assert_eq!(error.code, -32043, "{method}");
            assert!(error.message.contains(module.slug()), "{}", error.message);
        }
        for method in ["module.toaster.open", "module.cpu.open", "system.lock"] {
            assert_eq!(
                handle_command(method, &json!({})).unwrap_err().code,
                -32601,
                "{method}"
            );
        }
    }
}
