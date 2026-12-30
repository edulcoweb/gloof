//! A Bar Module whose provider runs in its own process: a crash in what it calls
//! (a Windows API, a third-party COM server) costs that Module, not the shell.
//!
//! - **Auxiliary**: `gloof-core.exe --module-host <type>`, recognised first thing in `main`
//!   ([`serve_if_requested`]), before anything that touches the shell. It runs the Module's provider
//!   and answers its detail and its commands, one JSON line per message on the standard pipes.
//! - **Core**: one supervised service per isolated Module ([`register`]) starts the auxiliary while a
//!   surface subscribes to the Module's topic, stops it when none does, starts it again when it dies
//!   (1 s doubled up to 60 s) and records each unexpected death in `shell-incidents.jsonl`. The
//!   auxiliary sits in a kill-on-close Job: it never outlives the core. [`detail`] and [`command`]
//!   relay a request and wait at most [`REQUEST_TIMEOUT`].
//!
//! Protocol, core → auxiliary: `{"id":n,"detail":true}`, `{"id":n,"command":"<name>","params":{…}}`;
//! auxiliary → core: `{"publish":<topic value>}`, `{"id":n,"ok":<value>}`, `{"id":n,"err":"<message>"}`.
//! A line is at most [`MAX_LINE_BYTES`]; a longer or unreadable one is dropped and logged.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use loof_ipc::module_detail::DetailModule;
use serde_json::{Value, json};

use crate::kill_job::KillJob;
use crate::publisher::Publisher;
use crate::service_supervisor::{ServiceContext, ServiceSupervisor};

const ARGUMENT: &str = "--module-host";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// The longest message line either side accepts.
const MAX_LINE_BYTES: usize = 1024 * 1024;
/// How long [`detail`] and [`command`] wait for the auxiliary.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
/// How often the service looks at the subscribers and at the auxiliary.
const TICK: Duration = Duration::from_millis(500);
const BACKOFF_INITIAL: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// An auxiliary that lived this long had settled: its next death starts the backoff over.
const SETTLED: Duration = Duration::from_secs(60);
/// After this many deaths in a row, the Module publishes its empty state rather than a frozen one.
const DEATHS_BEFORE_EMPTY: u32 = 3;
/// How long a stopped auxiliary has to leave on its own once its input is closed.
const STOP_GRACE: Duration = Duration::from_secs(1);

// ── Messages ─────────────────────────────────────────────────────────────────────────────────

/// What the core asks.
#[derive(Debug, PartialEq)]
enum Request {
    Detail,
    Command { name: String, params: Value },
}

fn request_line(id: u64, request: &Request) -> String {
    match request {
        Request::Detail => json!({ "id": id, "detail": true }),
        Request::Command { name, params } => {
            json!({ "id": id, "command": name, "params": params })
        }
    }
    .to_string()
}

fn parse_request(line: &[u8]) -> Option<(u64, Request)> {
    let value: Value = serde_json::from_slice(line).ok()?;
    let id = value.get("id")?.as_u64()?;
    if value.get("detail") == Some(&Value::Bool(true)) {
        return Some((id, Request::Detail));
    }
    let name = value.get("command")?.as_str()?.to_owned();
    let params = value.get("params").cloned().unwrap_or_else(|| json!({}));
    Some((id, Request::Command { name, params }))
}

/// What the auxiliary says.
#[derive(Debug, PartialEq)]
enum Report {
    Publish(Value),
    Answer(u64, Result<Value, String>),
}

fn parse_report(line: &[u8]) -> Option<Report> {
    let mut value: Value = serde_json::from_slice(line).ok()?;
    let object = value.as_object_mut()?;
    if let Some(published) = object.remove("publish") {
        return Some(Report::Publish(published));
    }
    let id = object.get("id")?.as_u64()?;
    if let Some(ok) = object.remove("ok") {
        return Some(Report::Answer(id, Ok(ok)));
    }
    let err = object.get("err")?.as_str()?.to_owned();
    Some(Report::Answer(id, Err(err)))
}

/// One line of `reader`, without its end; `Ok(None)` at the end of the stream. A line longer than
/// `max` is read to its end and returned as `Err` so that the next one starts clean.
fn read_line(
    reader: &mut impl BufRead,
    max: usize,
) -> std::io::Result<Option<Result<Vec<u8>, usize>>> {
    let mut line = Vec::new();
    let read = reader
        .by_ref()
        .take(max as u64 + 1)
        .read_until(b'\n', &mut line)?;
    if read == 0 {
        return Ok(None);
    }
    if line.last() == Some(&b'\n') {
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        return Ok(Some(Ok(line)));
    }
    if line.len() <= max {
        // The stream ended without a newline: the last line.
        return Ok(Some(Ok(line)));
    }
    let mut skipped = line.len();
    let mut rest = Vec::new();
    loop {
        rest.clear();
        let read = reader
            .by_ref()
            .take(64 * 1024)
            .read_until(b'\n', &mut rest)?;
        skipped += read;
        if read == 0 || rest.last() == Some(&b'\n') {
            return Ok(Some(Err(skipped)));
        }
    }
}

// ── Auxiliary side ───────────────────────────────────────────────────────────────────────────

/// The Module of a `--module-host <type>` launch, read from the process arguments.
fn requested_module(args: &[String]) -> Option<Result<DetailModule, String>> {
    let at = args.iter().position(|arg| arg == ARGUMENT)?;
    let Some(slug) = args.get(at + 1) else {
        return Some(Err(format!("{ARGUMENT} needs a module type")));
    };
    Some(
        DetailModule::from_slug(slug)
            .filter(|module| crate::bar_modules::is_isolated(*module))
            .ok_or_else(|| format!("{ARGUMENT}: {slug} is not an isolated module")),
    )
}

/// Runs the auxiliary when this process was launched as one, and returns its exit code; `None`
/// for any other launch. Nothing here touches the shell: no taskbar hook, no instance, no update.
pub fn serve_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let module = match requested_module(&args)? {
        Ok(module) => module,
        Err(error) => {
            eprintln!("[module-host] {error}");
            return Some(2);
        }
    };
    loof_profile::logs::install_panic_hook("gloof-core --module-host", env!("CARGO_PKG_VERSION"));
    Some(serve(module))
}

/// Writes one line on the standard output, which belongs to the protocol alone.
fn say(out: &Mutex<std::io::Stdout>, value: &Value) {
    let mut line = value.to_string();
    line.push('\n');
    let mut out = out.lock().unwrap_or_else(|e| e.into_inner());
    // The core gone, nobody listens: the closed input ends this process anyway.
    let _ = out.write_all(line.as_bytes()).and_then(|()| out.flush());
}

fn serve(module: DetailModule) -> i32 {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let provider = {
        let out = out.clone();
        std::thread::Builder::new()
            .name(format!("loof-module-{}", module.slug()))
            .spawn(move || {
                let publish = |value: Value| say(&out, &json!({ "publish": value }));
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    crate::bar_modules::serve_provider(module, &publish)
                }));
                // The provider never returns while it works: whatever ended it, the core starts a
                // fresh auxiliary.
                let code = match outcome {
                    Ok(Ok(())) => 3,
                    Ok(Err(error)) => {
                        eprintln!("[module-host] {}: {error}", module.slug());
                        4
                    }
                    Err(_) => 101,
                };
                std::process::exit(code);
            })
    };
    if let Err(error) = provider {
        eprintln!(
            "[module-host] {}: provider not started ({error})",
            module.slug()
        );
        return 5;
    }
    // Requests are answered one at a time, in order, on their own thread: the provider's thread
    // keeps publishing meanwhile.
    let (requests, queue) = mpsc::channel::<(u64, Request)>();
    let answers = {
        let out = out.clone();
        std::thread::Builder::new()
            .name(format!("loof-module-{}-requests", module.slug()))
            .spawn(move || {
                for (id, request) in queue {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        match &request {
                            Request::Detail => crate::bar_modules::local_detail(module),
                            Request::Command { name, params } => {
                                crate::bar_modules::local_command(module, name, params)
                            }
                        }
                    }))
                    .unwrap_or_else(|_| Err(format!("{}: the request panicked", module.slug())));
                    let answer = match outcome {
                        Ok(value) => json!({ "id": id, "ok": value }),
                        Err(message) => json!({ "id": id, "err": message }),
                    };
                    say(&out, &answer);
                }
            })
    };
    if let Err(error) = answers {
        eprintln!(
            "[module-host] {}: requests not served ({error})",
            module.slug()
        );
        return 5;
    }
    let mut input = BufReader::new(std::io::stdin().lock());
    loop {
        match read_line(&mut input, MAX_LINE_BYTES) {
            Ok(Some(Ok(line))) => match parse_request(&line) {
                Some(request) => {
                    if requests.send(request).is_err() {
                        return 5;
                    }
                }
                None => eprintln!(
                    "[module-host] {}: unreadable request ignored",
                    module.slug()
                ),
            },
            Ok(Some(Err(length))) => eprintln!(
                "[module-host] {}: request of {length} bytes ignored",
                module.slug()
            ),
            // The core closed the input (no surface shows the Module, or it is leaving), or the
            // pipe broke with it: the process ends, and Windows drops its media handlers with it.
            Ok(None) | Err(_) => return 0,
        }
    }
}

// ── Core side ────────────────────────────────────────────────────────────────────────────────

type Pending = Arc<Mutex<HashMap<u64, mpsc::Sender<Result<Value, String>>>>>;

/// The auxiliary of one Module while it runs.
struct Running {
    child: Child,
    job: KillJob,
    input: ChildStdin,
    pending: Pending,
    started: Instant,
}

/// One isolated Module, as the core sees it.
struct Bridge {
    module: DetailModule,
    running: Mutex<Option<Running>>,
    next_id: AtomicU64,
}

static BRIDGES: LazyLock<Vec<Bridge>> = LazyLock::new(|| {
    DetailModule::BAR_MODULES
        .into_iter()
        .filter(|module| crate::bar_modules::is_isolated(*module))
        .map(|module| Bridge {
            module,
            running: Mutex::new(None),
            next_id: AtomicU64::new(1),
        })
        .collect()
});

fn bridge(module: DetailModule) -> Result<&'static Bridge, String> {
    BRIDGES
        .iter()
        .find(|bridge| bridge.module == module)
        .ok_or_else(|| format!("{}: not an isolated module", module.slug()))
}

impl Bridge {
    fn start(&self, publisher: &Arc<Publisher>) -> std::io::Result<()> {
        let exe = std::env::current_exe()?;
        let job = KillJob::new()?;
        let mut child = Command::new(exe)
            .args([ARGUMENT, self.module.slug()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(auxiliary_stderr())
            .spawn()?;
        if let Err(error) = job.assign(&child) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            job.terminate();
            let _ = child.wait();
            return Err(std::io::Error::other("auxiliary pipes unavailable"));
        };
        let pending: Pending = Arc::default();
        {
            let pending = pending.clone();
            let publisher = publisher.clone();
            let module = self.module;
            std::thread::Builder::new()
                .name(format!("loof-module-{}-reader", module.slug()))
                .spawn(move || read_reports(module, output, &publisher, &pending))?;
        }
        *self.running.lock().unwrap_or_else(|e| e.into_inner()) = Some(Running {
            child,
            job,
            input,
            pending,
            started: Instant::now(),
        });
        Ok(())
    }
}

/// Where the auxiliary's own messages go: next to the UI host's in `ui-host.log` for a release
/// (no console), the core's console in a debug build.
fn auxiliary_stderr() -> Stdio {
    if cfg!(debug_assertions) {
        return Stdio::inherit();
    }
    crate::diagnostics::open_ui_host_stderr().map_or_else(|_| Stdio::null(), Stdio::from)
}

impl Bridge {
    /// The exit status and the lifetime of an auxiliary that ended on its own, removed.
    fn reap(&self) -> Option<(ExitStatus, Duration)> {
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        let status = running.as_mut()?.child.try_wait().ok()??;
        let ended = running.take()?;
        fail_pending(&ended.pending, self.module);
        Some((status, ended.started.elapsed()))
    }

    fn is_running(&self) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// Closes the auxiliary's input, lets it leave, and ends it if it does not.
    fn stop(&self) {
        let Some(running) = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        else {
            return;
        };
        let Running {
            mut child,
            job,
            input,
            pending,
            ..
        } = running;
        drop(input);
        let deadline = Instant::now() + STOP_GRACE;
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        job.terminate();
        let _ = child.wait();
        fail_pending(&pending, self.module);
    }

    fn request(&self, request: &Request) -> Result<Value, String> {
        let slug = self.module.slug();
        let (sender, answer) = mpsc::channel();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            let running = running
                .as_mut()
                .ok_or_else(|| format!("{slug}: the module is not running, try again"))?;
            running
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, sender);
            let mut line = request_line(id, request);
            line.push('\n');
            if let Err(error) = running
                .input
                .write_all(line.as_bytes())
                .and_then(|()| running.input.flush())
            {
                running
                    .pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                return Err(format!(
                    "{slug}: the module did not take the request ({error})"
                ));
            }
        }
        answer
            .recv_timeout(REQUEST_TIMEOUT)
            .unwrap_or_else(|_| Err(format!("{slug}: the module did not answer in time")))
    }
}

fn fail_pending(pending: &Pending, module: DetailModule) {
    for (_, waiting) in pending.lock().unwrap_or_else(|e| e.into_inner()).drain() {
        let _ = waiting.send(Err(format!("{}: the module stopped", module.slug())));
    }
}

fn read_reports(
    module: DetailModule,
    output: std::process::ChildStdout,
    publisher: &Publisher,
    pending: &Pending,
) {
    let mut output = BufReader::new(output);
    loop {
        match read_line(&mut output, MAX_LINE_BYTES) {
            Ok(Some(Ok(line))) => match parse_report(&line) {
                Some(Report::Publish(value)) => publisher.publish(module.slug(), value),
                Some(Report::Answer(id, outcome)) => {
                    if let Some(waiting) = pending
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id)
                    {
                        let _ = waiting.send(outcome);
                    }
                }
                None => eprintln!(
                    "[loof-core] module {}: unreadable report ignored",
                    module.slug()
                ),
            },
            Ok(Some(Err(length))) => eprintln!(
                "[loof-core] module {}: report of {length} bytes ignored",
                module.slug()
            ),
            Ok(None) | Err(_) => break,
        }
    }
    fail_pending(pending, module);
}

/// The delay before the next start, after a death of an auxiliary that lived `lived`.
fn next_backoff(current: Duration, lived: Duration) -> Duration {
    if lived >= SETTLED {
        BACKOFF_INITIAL
    } else {
        (current * 2).min(BACKOFF_MAX)
    }
}

/// An exit code as Windows writes it (`0xC0000374`), for the logs.
fn exit_code(status: ExitStatus) -> String {
    status.code().map_or_else(
        || "none".to_owned(),
        |code| format!("{:#010X}", code as u32),
    )
}

/// Starts the service that keeps `module`'s auxiliary while a surface shows it.
pub fn register(
    supervisor: &mut ServiceSupervisor,
    publisher: &Arc<Publisher>,
    module: DetailModule,
) {
    let publisher = publisher.clone();
    supervisor.spawn(format!("provider-{}", module.slug()), move |context| {
        keep(&context, &publisher, module)
    });
}

fn keep(
    context: &ServiceContext,
    publisher: &Arc<Publisher>,
    module: DetailModule,
) -> Result<(), String> {
    let bridge = bridge(module)?;
    let slug = module.slug();
    let mut backoff = BACKOFF_INITIAL;
    let mut next_start = Instant::now();
    let mut deaths = 0u32;
    loop {
        context.heartbeat();
        if context.is_stopping() {
            bridge.stop();
            return Ok(());
        }
        if let Some((status, lived)) = bridge.reap() {
            if lived >= SETTLED {
                deaths = 0;
            }
            backoff = if deaths == 0 {
                BACKOFF_INITIAL
            } else {
                next_backoff(backoff, lived)
            };
            deaths += 1;
            next_start = Instant::now() + backoff;
            let code = exit_code(status);
            eprintln!(
                "[loof-core] module {slug}: its process ended ({code}) after {lived:?} -> started again in {backoff:?}"
            );
            crate::diagnostics::record(
                "module_host_exited",
                json!({
                    "module": slug,
                    "exit_code": code,
                    "lived_ms": lived.as_millis() as u64,
                    "deaths_in_a_row": deaths,
                    "restart_in_ms": backoff.as_millis() as u64,
                }),
            );
            if deaths == DEATHS_BEFORE_EMPTY {
                publisher.publish(slug, crate::bar_modules::empty_state(module));
            }
        }
        let wanted = publisher.has_subscribers(slug);
        if wanted && !bridge.is_running() && Instant::now() >= next_start {
            if let Err(error) = bridge.start(publisher) {
                backoff = (backoff * 2).min(BACKOFF_MAX);
                next_start = Instant::now() + backoff;
                eprintln!(
                    "[loof-core] module {slug}: process not started ({error}), retried in {backoff:?}"
                );
            }
        } else if !wanted && bridge.is_running() {
            bridge.stop();
            deaths = 0;
            backoff = BACKOFF_INITIAL;
        }
        context.wait(TICK);
    }
}

/// The detail of an isolated Module's Flyout, from its auxiliary.
pub fn detail(module: DetailModule) -> Result<Value, String> {
    bridge(module)?.request(&Request::Detail)
}

/// A command of an isolated Module, run by its auxiliary.
pub fn command(module: DetailModule, name: &str, params: &Value) -> Result<Value, String> {
    bridge(module)?.request(&Request::Command {
        name: name.to_owned(),
        params: params.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn only_an_isolated_module_is_served() {
        assert_eq!(requested_module(&strings(&["gloof-core.exe"])), None);
        assert_eq!(
            requested_module(&strings(&["gloof-core.exe", "--module-host", "media"])),
            Some(Ok(DetailModule::Media))
        );
        assert_eq!(
            requested_module(&strings(&["gloof-core.exe", "--module-host", "bluetooth"])),
            Some(Ok(DetailModule::Bluetooth))
        );
        assert!(matches!(
            requested_module(&strings(&["gloof-core.exe", "--module-host"])),
            Some(Err(_))
        ));
        assert!(matches!(
            requested_module(&strings(&["gloof-core.exe", "--module-host", "toaster"])),
            Some(Err(_))
        ));
        // A known module that stays in the core is refused as well.
        assert!(matches!(
            requested_module(&strings(&["gloof-core.exe", "--module-host", "cpu"])),
            Some(Err(_))
        ));
    }

    #[test]
    fn a_request_goes_through_its_line_and_back() {
        for request in [
            Request::Detail,
            Request::Command {
                name: "select_session".into(),
                params: json!({ "id": "Spotify.exe" }),
            },
        ] {
            let line = request_line(7, &request);
            assert!(!line.contains('\n'));
            assert_eq!(parse_request(line.as_bytes()), Some((7, request)));
        }
        // A command without parameters gets an empty object; garbage is nothing.
        assert_eq!(
            parse_request(br#"{"id":1,"command":"next"}"#),
            Some((
                1,
                Request::Command {
                    name: "next".into(),
                    params: json!({})
                }
            ))
        );
        for garbage in [
            &b"{"[..],
            b"[]",
            br#"{"detail":true}"#,
            br#"{"id":"1","detail":true}"#,
        ] {
            assert_eq!(parse_request(garbage), None);
        }
    }

    #[test]
    fn a_report_is_a_publication_or_an_answer() {
        assert_eq!(
            parse_report(br#"{"publish":{"present":false}}"#),
            Some(Report::Publish(json!({ "present": false })))
        );
        assert_eq!(
            parse_report(br#"{"id":3,"ok":{}}"#),
            Some(Report::Answer(3, Ok(json!({}))))
        );
        assert_eq!(
            parse_report(br#"{"id":4,"err":"media next: no session"}"#),
            Some(Report::Answer(4, Err("media next: no session".into())))
        );
        for garbage in [&b"oops"[..], br#"{"id":4}"#, br#"{"ok":1}"#, b"3"] {
            assert_eq!(parse_report(garbage), None);
        }
    }

    #[test]
    fn lines_are_bounded_and_an_oversized_one_does_not_spill_into_the_next() {
        let long = "x".repeat(40);
        let text = format!("first\r\n{long}\nthird\nlast");
        let mut reader = BufReader::with_capacity(8, text.as_bytes());
        let mut lines = Vec::new();
        while let Some(line) = read_line(&mut reader, 16).unwrap() {
            lines.push(line.map(|bytes| String::from_utf8(bytes).unwrap()));
        }
        assert_eq!(
            lines,
            vec![
                Ok("first".to_owned()),
                Err(41),
                Ok("third".to_owned()),
                Ok("last".to_owned()),
            ]
        );
    }

    #[test]
    fn the_backoff_doubles_up_to_a_minute_and_starts_over_after_a_settled_run() {
        let quick = Duration::from_secs(2);
        let mut backoff = BACKOFF_INITIAL;
        let mut seen = Vec::new();
        for _ in 0..8 {
            backoff = next_backoff(backoff, quick);
            seen.push(backoff.as_secs());
        }
        assert_eq!(seen, [2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(next_backoff(BACKOFF_MAX, SETTLED), BACKOFF_INITIAL);
    }

    #[test]
    fn an_exit_code_reads_as_windows_writes_it() {
        use std::os::windows::process::ExitStatusExt;
        assert_eq!(exit_code(ExitStatus::from_raw(0xC000_0374)), "0xC0000374");
        assert_eq!(exit_code(ExitStatus::from_raw(0)), "0x00000000");
    }
}
