//! "Attention requests" adapter: plugs the native [`loof_winsys::attention`] (shell hook
//! `HSHELL_FLASH`) into the IPC topic [`loof_ipc::attention`].
//!
//! A dedicated thread initializes COM (identity resolution needs it), listens to the flashes and
//! publishes a complete `Snapshot` of the app_keys requesting attention on the `attention` topic.
//! The dock subscribes to it and marks `.item.attention`. Independent of UI restarts (like
//! systray/dock).
//!
//! The same shell hook window receives `HSHELL_WINDOWCREATED`: the first window of a process
//! that has just been born is handed to [`crate::dock::note_window_created`], which tells the Docks
//! that the application is starting. Nothing is resolved while no Dock listens to `windows`.

use std::sync::Arc;

use loof_ipc::attention::{self as ipc, AttentionEvent};
use loof_winsys::attention as sys;
use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;

use crate::publisher::Publisher;
use crate::service_supervisor::{ComApartment, ServiceContext, ServiceSupervisor};

/// Starts the attention provider (dedicated thread). Publishes on `attention` on every
/// flash/activation; the [`Publisher`] replays the last snapshot when the dock subscribes.
///
/// `exclude_pids`: the core's processes, whose windows are never an application's.
pub fn register_attention_publisher(
    supervisor: &mut ServiceSupervisor,
    publisher: Arc<Publisher>,
    exclude_pids: Vec<u32>,
) {
    supervisor.spawn("attention", move |context| {
        run_attention_publisher(context, publisher.clone(), exclude_pids.clone())
    });
}

fn run_attention_publisher(
    context: ServiceContext,
    publisher: Arc<Publisher>,
    exclude_pids: Vec<u32>,
) -> Result<(), String> {
    // SAFETY: COM (STA) required by the identity resolution (`SHGetPropertyStoreForWindow`),
    // like the systray. The shell hook has its own message pump.
    let _com = ComApartment::initialize(COINIT_APARTMENTTHREADED)?;
    // Initial snapshot (empty) → a dock that subscribes immediately receives a state.
    publisher.publish(
        ipc::TOPIC_ATTENTION,
        AttentionEvent::Snapshot { apps: Vec::new() }.to_payload(),
    );

    let pubc = publisher.clone();
    let wanted = publisher.clone();
    let stop_context = context.clone();
    let heartbeat_context = context.clone();
    sys::run(
        move |apps| {
            pubc.publish(
                ipc::TOPIC_ATTENTION,
                AttentionEvent::Snapshot { apps }.to_payload(),
            );
        },
        |created| crate::dock::note_window_created(&created),
        move || crate::dock::starts_wanted(&wanted),
        exclude_pids,
        move || stop_context.is_stopping(),
        move || heartbeat_context.heartbeat(),
    );
    Ok(())
}
