//! The slow `system.*` commands of the Flyouts, off the read thread of the connection.
//!
//! A connection's read thread answers every command of its surface in turn. Process enumeration,
//! a disk query that wakes a sleeping drive, the Windows audio endpoints or the switch of the
//! default output can each take a while, and a volume drag sends 25 commands per second: run on
//! that thread they would hold back the Bar's other commands. They go to two workers instead, each
//! answering through the publisher, so the reply is the same message, only later:
//!
//! - the audio lane: `system.set_volume`, `system.set_mute`, `system.set_output`, the Volume
//!   `system.module_detail`, and the Microphone Module: its `module.mic.*` commands and its
//!   detail, whose meter is sampled at the Flyout's cadence. Its thread keeps the multithreaded
//!   apartment and the device enumerator of [`crate::audio_control`]. A `set_volume` (or a
//!   `module.mic.set_level`) still waiting when a newer one arrives is dropped and its reply goes
//!   with the newer one, which answers both once applied;
//! - the detail lane: the other `system.module_detail` (processes, memory, network, disks, and the
//!   Bar Modules) and every other command of the `module.<type>.<name>` namespace
//!   ([`crate::bar_modules`]).

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use loof_ipc::RpcError;
use loof_ipc::bar_modules::is_module_command;
use loof_ipc::module_detail::DetailModule;
use loof_ipc::system::method as m;
use serde_json::Value;

use crate::publisher::Publisher;

/// Commands waiting in one lane; a flood beyond this is refused instead of piling up.
const PENDING_LIMIT: usize = 64;

/// A command waiting for a lane, with everyone who expects its answer.
#[derive(Debug, PartialEq)]
struct Job<R> {
    method: String,
    params: Value,
    replies: Vec<R>,
}

/// The commands waiting in a lane, in arrival order.
#[derive(Debug)]
struct Queue<R> {
    jobs: VecDeque<Job<R>>,
}

impl<R> Queue<R> {
    fn new() -> Self {
        Self {
            jobs: VecDeque::new(),
        }
    }

    /// Adds `job` at the end. A `set_volume` (or a `module.mic.set_level`) replaces the one of its
    /// kind still waiting: only the latest value is applied, and the replies of both are answered
    /// by that application. A full queue gives the job back.
    fn push(&mut self, mut job: Job<R>) -> Result<(), Job<R>> {
        if is_level_drag(&job.method) {
            if let Some(at) = self
                .jobs
                .iter()
                .position(|waiting| waiting.method == job.method)
                && let Some(superseded) = self.jobs.remove(at)
            {
                let mut replies = superseded.replies;
                replies.append(&mut job.replies);
                job.replies = replies;
            }
        } else if self.jobs.len() >= PENDING_LIMIT {
            return Err(job);
        }
        self.jobs.push_back(job);
        Ok(())
    }

    fn pop(&mut self) -> Option<Job<R>> {
        self.jobs.pop_front()
    }
}

/// A command a slider drag repeats: only the latest one still waiting matters.
fn is_level_drag(method: &str) -> bool {
    method == m::SET_VOLUME || method == MIC_SET_LEVEL
}

/// `module.mic.set_level`, the level of the Microphone Module.
const MIC_SET_LEVEL: &str = loof_ipc::mic::method::SET_LEVEL;

/// Whether `method` is a command of the Microphone Module, which has the audio lane.
fn is_mic_command(method: &str) -> bool {
    method
        .strip_prefix(loof_ipc::bar_modules::MODULE_COMMAND_PREFIX)
        .and_then(|rest| rest.strip_prefix(loof_ipc::mic::TOPIC))
        .is_some_and(|rest| rest.starts_with('.'))
}

/// Who gets the answer of a command.
struct Reply {
    publisher: Arc<Publisher>,
    conn_id: u64,
    id: u64,
}

struct Lane {
    queue: Mutex<Queue<Reply>>,
    ready: Condvar,
}

static AUDIO: OnceLock<&'static Lane> = OnceLock::new();
static DETAIL: OnceLock<&'static Lane> = OnceLock::new();

/// The lane of `name`, with its thread started on first use.
fn lane(cell: &'static OnceLock<&'static Lane>, name: &'static str) -> &'static Lane {
    cell.get_or_init(|| {
        let lane: &'static Lane = Box::leak(Box::new(Lane {
            queue: Mutex::new(Queue::new()),
            ready: Condvar::new(),
        }));
        let spawned = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || run(lane));
        if let Err(error) = spawned {
            eprintln!("[loof-core] {name} thread unavailable ({error})");
        }
        lane
    })
}

/// Which lane runs `method`, `None` for a command that stays on the connection's thread.
fn lane_for(method: &str, params: &Value) -> Option<&'static OnceLock<&'static Lane>> {
    match method {
        m::SET_VOLUME | m::SET_MUTE | m::SET_OUTPUT => Some(&AUDIO),
        m::MODULE_DETAIL => Some(
            if matches!(
                DetailModule::from_params(params),
                Some(DetailModule::Vol | DetailModule::Mic)
            ) {
                &AUDIO
            } else {
                &DETAIL
            },
        ),
        _ if is_mic_command(method) => Some(&AUDIO),
        _ if is_module_command(method) => Some(&DETAIL),
        _ => None,
    }
}

/// Whether [`submit`] takes `method`.
pub fn is_offloaded(method: &str) -> bool {
    matches!(
        method,
        m::SET_VOLUME | m::SET_MUTE | m::SET_OUTPUT | m::MODULE_DETAIL
    ) || is_module_command(method)
}

/// Queues the command; the worker answers `id` on `conn_id` through `publisher`.
pub fn submit(publisher: &Arc<Publisher>, conn_id: u64, id: u64, method: String, params: Value) {
    let Some(cell) = lane_for(&method, &params) else {
        return;
    };
    let name = if std::ptr::eq(cell, &AUDIO) {
        "loof-audio-commands"
    } else {
        "loof-module-detail"
    };
    let lane = lane(cell, name);
    let job = Job {
        method,
        params,
        replies: vec![Reply {
            publisher: publisher.clone(),
            conn_id,
            id,
        }],
    };
    let refused = lane
        .queue
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .push(job);
    match refused {
        Ok(()) => lane.ready.notify_one(),
        Err(job) => answer(
            &job.replies,
            &job.method,
            Err(RpcError {
                code: -32000,
                message: "too many commands waiting".to_owned(),
            }),
        ),
    }
}

fn answer(replies: &[Reply], method: &str, outcome: Result<Value, RpcError>) {
    if let Err(error) = &outcome {
        for reply in replies {
            eprintln!(
                "[loof-core] ws #{} command '{method}' → {}",
                reply.conn_id, error.message
            );
        }
    }
    for reply in replies {
        reply.publisher.send_to(
            reply.conn_id,
            &crate::dock::command_response(reply.id, outcome.clone()),
        );
    }
}

fn run(lane: &'static Lane) {
    loop {
        let job = {
            let mut queue = lane
                .queue
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            loop {
                if let Some(job) = queue.pop() {
                    break job;
                }
                queue = lane
                    .ready
                    .wait(queue)
                    .unwrap_or_else(|poison| poison.into_inner());
            }
        };
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            crate::system::handle_command(&job.method, &job.params)
        }))
        .unwrap_or_else(|_| {
            Err(RpcError {
                code: -32603,
                message: format!("{} failed unexpectedly", job.method),
            })
        });
        answer(&job.replies, &job.method, outcome);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn job(method: &str, params: Value, reply: u32) -> Job<u32> {
        Job {
            method: method.to_owned(),
            params,
            replies: vec![reply],
        }
    }

    #[test]
    fn a_waiting_volume_gives_way_to_the_newer_one_and_both_are_answered() {
        let mut queue = Queue::new();
        queue
            .push(job(m::SET_VOLUME, json!({ "pct": 10 }), 1))
            .unwrap();
        queue
            .push(job(m::SET_MUTE, json!({ "muted": true }), 2))
            .unwrap();
        queue
            .push(job(m::SET_VOLUME, json!({ "pct": 20 }), 3))
            .unwrap();
        queue
            .push(job(m::SET_VOLUME, json!({ "pct": 30 }), 4))
            .unwrap();

        let mute = queue.pop().unwrap();
        assert_eq!((mute.method.as_str(), mute.replies), (m::SET_MUTE, vec![2]));
        let volume = queue.pop().unwrap();
        assert_eq!(volume.params, json!({ "pct": 30 }));
        assert_eq!(volume.replies, vec![1, 3, 4]);
        assert!(queue.pop().is_none());
    }

    #[test]
    fn other_commands_keep_their_order_and_their_own_reply() {
        let mut queue = Queue::new();
        queue
            .push(job(m::SET_OUTPUT, json!({ "id": "a" }), 1))
            .unwrap();
        queue
            .push(job(m::SET_OUTPUT, json!({ "id": "b" }), 2))
            .unwrap();
        assert_eq!(queue.pop().unwrap().replies, vec![1]);
        assert_eq!(queue.pop().unwrap().replies, vec![2]);
    }

    #[test]
    fn a_full_queue_refuses_but_never_drops_the_latest_volume() {
        let mut queue = Queue::new();
        for n in 0..PENDING_LIMIT as u32 {
            queue.push(job(m::MODULE_DETAIL, json!({}), n)).unwrap();
        }
        let refused = queue
            .push(job(m::MODULE_DETAIL, json!({}), 99))
            .unwrap_err();
        assert_eq!(refused.replies, vec![99]);
        queue
            .push(job(m::SET_VOLUME, json!({ "pct": 5 }), 100))
            .unwrap();
    }

    #[test]
    fn only_the_slow_commands_are_offloaded() {
        for method in [m::SET_VOLUME, m::SET_MUTE, m::SET_OUTPUT, m::MODULE_DETAIL] {
            assert!(is_offloaded(method), "{method}");
            assert!(lane_for(method, &json!({})).is_some(), "{method}");
        }
        for method in [m::OPEN_DRIVE, m::LOCK, m::VOLUME_UP, m::OPEN_SETTINGS] {
            assert!(!is_offloaded(method), "{method}");
        }
        let audio = lane_for(m::MODULE_DETAIL, &json!({ "module": "vol" })).unwrap();
        let detail = lane_for(m::MODULE_DETAIL, &json!({ "module": "cpu" })).unwrap();
        assert!(std::ptr::eq(audio, &AUDIO));
        assert!(std::ptr::eq(detail, &DETAIL));
    }

    #[test]
    fn the_bar_module_namespace_goes_to_the_detail_lane() {
        // Unknown types too: the lane answers their refusal, never the read thread.
        for method in ["module.weather.refresh", "module.toaster.open"] {
            assert!(is_offloaded(method), "{method}");
            let lane = lane_for(method, &json!({})).unwrap();
            assert!(std::ptr::eq(lane, &DETAIL), "{method}");
        }
        let weather = lane_for(m::MODULE_DETAIL, &json!({ "module": "weather" })).unwrap();
        assert!(std::ptr::eq(weather, &DETAIL));
    }

    #[test]
    fn the_microphone_module_has_the_audio_lane() {
        for method in [
            "module.mic.toggle_mute",
            MIC_SET_LEVEL,
            "module.mic.nothing",
        ] {
            assert!(is_offloaded(method), "{method}");
            assert!(
                std::ptr::eq(lane_for(method, &json!({})).unwrap(), &AUDIO),
                "{method}"
            );
        }
        let detail = lane_for(m::MODULE_DETAIL, &json!({ "module": "mic" })).unwrap();
        assert!(std::ptr::eq(detail, &AUDIO));
        // A type that merely starts with `mic` is not the Module.
        assert!(!is_mic_command("module.microwave.open"));
        let other = lane_for("module.microwave.open", &json!({})).unwrap();
        assert!(std::ptr::eq(other, &DETAIL));
    }

    #[test]
    fn a_waiting_microphone_level_gives_way_to_the_newer_one_only() {
        let mut queue = Queue::new();
        queue
            .push(job(MIC_SET_LEVEL, json!({ "pct": 10 }), 1))
            .unwrap();
        queue
            .push(job(m::SET_VOLUME, json!({ "pct": 70 }), 2))
            .unwrap();
        queue
            .push(job("module.mic.adjust_level", json!({ "delta": 2 }), 3))
            .unwrap();
        queue
            .push(job(MIC_SET_LEVEL, json!({ "pct": 20 }), 4))
            .unwrap();

        // The speakers' volume and the microphone's level are two sliders: neither replaces the
        // other, and a relative step is never merged.
        let volume = queue.pop().unwrap();
        assert_eq!(
            (volume.method.as_str(), volume.replies),
            (m::SET_VOLUME, vec![2])
        );
        let step = queue.pop().unwrap();
        assert_eq!(step.replies, vec![3]);
        let level = queue.pop().unwrap();
        assert_eq!(level.params, json!({ "pct": 20 }));
        assert_eq!(level.replies, vec![1, 4]);
        assert!(queue.pop().is_none());
    }
}
