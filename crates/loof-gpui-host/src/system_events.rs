//! Sleep, session and display, received by the surfaces' procedure and delivered
//! without polling: lock, sign-out or sleep suspend the glass capture; their end
//! resumes it; a display change puts each surface back on its target screen. Each signal
//! wakes the tasks waiting for it.

use std::cell::RefCell;
use std::task::{Poll, Waker};

/// What changed: the session (capture to resume) or the display (surfaces to replace).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Session,
    Display,
}

#[derive(Default)]
struct Channel {
    generation: u64,
    wakers: Vec<Waker>,
}

thread_local! {
    static SESSION: RefCell<Channel> = RefCell::new(Channel::default());
    static DISPLAY: RefCell<Channel> = RefCell::new(Channel::default());
}

fn channel(change: Change) -> &'static std::thread::LocalKey<RefCell<Channel>> {
    match change {
        Change::Session => &SESSION,
        Change::Display => &DISPLAY,
    }
}

/// Signals a change: the tasks waiting for it are woken.
pub fn signal(change: Change) {
    if change == Change::Display {
        loof_shell_native::glass_log::line("display change signalled");
        // The refresh rate of a screen may have changed with its mode.
        loof_shell_native::capture::display_changed();
    }
    let wakers = channel(change).with_borrow_mut(|channel| {
        channel.generation += 1;
        std::mem::take(&mut channel.wakers)
    });
    wakers.into_iter().for_each(Waker::wake);
}

/// Current generation of a change.
pub fn generation(change: Change) -> u64 {
    channel(change).with_borrow(|channel| channel.generation)
}

/// Waits for a change after the `seen` generation and returns the new one.
pub fn changed(change: Change, seen: u64) -> impl std::future::Future<Output = u64> {
    std::future::poll_fn(move |cx| {
        channel(change).with_borrow_mut(|channel| {
            if channel.generation != seen {
                Poll::Ready(channel.generation)
            } else {
                channel.wakers.push(cx.waker().clone());
                Poll::Pending
            }
        })
    })
}

/// Current generations of the session and of the display.
pub fn generations() -> (u64, u64) {
    (generation(Change::Session), generation(Change::Display))
}

/// Waits for a session or display change after `seen` and returns the generations.
pub fn any_changed(seen: (u64, u64)) -> impl std::future::Future<Output = (u64, u64)> {
    std::future::poll_fn(move |cx| {
        let current = generations();
        if current != seen {
            return Poll::Ready(current);
        }
        for change in [Change::Session, Change::Display] {
            channel(change).with_borrow_mut(|channel| channel.wakers.push(cx.waker().clone()));
        }
        Poll::Pending
    })
}

/// Sleep or end of session: the capture stops at once; none restarts before
/// [`resume`] (see `materials`).
pub fn suspend(reason: &str) {
    crate::capture::system_suspend(reason);
}

/// Session or sleep return: the capture can restart, on a recreated device.
pub fn resume(reason: &str) {
    if crate::capture::system_resume(reason) {
        signal(Change::Session);
    }
    crate::foreground::recheck(reason);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::task::Context;

    #[test]
    fn each_change_wakes_only_its_own_waiters() {
        let mut context = Context::from_waker(Waker::noop());
        let session = generation(Change::Session);
        let display = generation(Change::Display);
        let mut waiting_session = Box::pin(changed(Change::Session, session));
        let mut waiting_display = Box::pin(changed(Change::Display, display));
        assert!(waiting_session.as_mut().poll(&mut context).is_pending());
        assert!(waiting_display.as_mut().poll(&mut context).is_pending());
        let mut waiting_any = Box::pin(any_changed(generations()));
        assert!(waiting_any.as_mut().poll(&mut context).is_pending());
        signal(Change::Display);
        assert!(waiting_session.as_mut().poll(&mut context).is_pending());
        assert!(waiting_any.as_mut().poll(&mut context).is_ready());
        assert_eq!(
            waiting_display.as_mut().poll(&mut context),
            Poll::Ready(display + 1)
        );
    }
}
