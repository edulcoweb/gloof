//! A panic in what GPUI runs from a window procedure (a view, a task, an input, a timer)
//! ends the process with the exit code of a panic, which the supervisor counts as a crash, instead
//! of the fail-fast of a panic that cannot unwind. Proved in a child process: this test executable
//! itself, running only the ignored test below.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CHILD: &str = "LOOF_PANIC_GUARD_CHILD";
const CHILD_TEST: &str = "panic_guard_tests::child_panics_in_a_foreground_task";

#[test]
fn a_panic_in_a_foreground_task_ends_the_process_with_the_panic_code() {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([CHILD_TEST, "--exact", "--ignored", "--test-threads=1"])
        .env(CHILD, "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the child neither panicked nor ended");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // Without the guard: 0xC0000409, the fail-fast of a panic that cannot unwind.
    assert_eq!(status.code(), Some(101), "{status:?}");
    assert!(loof_profile::crashes::is_crash(101));
}

/// Run by the test above only: GPUI dispatches its foreground tasks from the window procedure
/// of its platform window.
#[test]
#[ignore = "child process of a_panic_in_a_foreground_task_ends_the_process_with_the_panic_code"]
fn child_panics_in_a_foreground_task() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    gpui::Application::new().run(|cx| {
        cx.spawn(async move |_| {
            if std::hint::black_box(true) {
                panic!("a panic in a foreground task (test)");
            }
        })
        .detach();
    });
}
