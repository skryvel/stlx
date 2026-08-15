//! Stopping when Steam says stop.
//!
//! **Why this is needed at all.** Steam expands `%command%` to the *whole*
//! launch, `steam-launch-wrapper -- reaper SteamLaunch AppId=… -- …`, so
//! `stlx %command%` puts stlx **outside** the reaper — it is the outermost
//! process of the launch, and everything Steam normally stops a game through
//! is downstream of a window that has not closed yet. Press Stop while the
//! inspector is open and there is no reaper to signal and no game to kill.
//!
//! Once stlx `exec`s, it *becomes* that chain and the ordinary machinery works
//! again. The gap is exactly the window.
//!
//! **A signal means do not launch.** Steam asking a game to stop is an
//! instruction, like clicking Cancel — not a failure — so it is not a
//! violation of spec §9's rule that failures still launch.
//!
//! ## Installed only when a window will open
//!
//! Handlers are deliberately NOT installed for the silent `snap` path. The
//! default disposition of `SIGTERM` is to terminate, which is already the
//! right answer for a process that runs for a few milliseconds; installing a
//! handler there would *stop* it being killed and could leave a game starting
//! after Steam believed it had stopped it. Less machinery, better behaviour.

use std::sync::atomic::{AtomicI32, Ordering};

/// The signal received, or 0. Read by the UI loops and before `exec`.
static RECEIVED: AtomicI32 = AtomicI32::new(0);

/// Async-signal-safe by construction: one atomic store and nothing else. No
/// allocation, no locks, no formatting — everything else happens later, on the
/// ordinary control path that notices this.
extern "C" fn handler(sig: libc::c_int) {
    RECEIVED.store(sig, Ordering::SeqCst);
}

/// Catch the three signals a supervisor uses to ask for a stop.
///
/// `SIGHUP` is included because a session ending should not leave a window
/// holding a launch open. `SIGKILL` is deliberately absent — it cannot be
/// caught, and that is correct: something that refuses to die on `SIGTERM`
/// should not be able to refuse `SIGKILL` either.
pub fn install() {
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // Through a function POINTER, not the function item: casting the item
        // straight to an integer is what `function_casts_as_integer` warns
        // about, and the pointer is what `sighandler_t` actually is.
        let f: extern "C" fn(libc::c_int) = handler;
        // SAFETY: `handler` does nothing but store to an atomic, which is
        // permitted in a signal handler.
        unsafe {
            libc::signal(sig, f as libc::sighandler_t);
        }
    }
}

/// Has a stop been asked for?
pub fn received() -> Option<i32> {
    match RECEIVED.load(Ordering::SeqCst) {
        0 => None,
        sig => Some(sig),
    }
}

/// Die the way the signal would have, so the parent sees what happened.
///
/// Restoring the default and re-raising, rather than `exit(1)`: a supervisor
/// that sent `SIGTERM` learns the process died of `SIGTERM`, which is what it
/// is waiting to hear. An invented exit status would look like a crash.
pub fn die(sig: i32) -> ! {
    // SAFETY: restoring the default disposition and re-raising is the standard
    // way to report a caught signal onward.
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::raise(sig);
    }
    // Only reachable if the signal was somehow blocked.
    std::process::exit(128 + sig);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both halves in one test, deliberately.
    ///
    /// They share a process-wide atomic, so as separate tests they raced: one
    /// asserts nothing has been received while the other is busy delivering a
    /// signal, and which of those runs first is up to the scheduler. It
    /// passed for months and then failed the day a test was added elsewhere,
    /// which is the worst way for a flake to introduce itself.
    #[test]
    fn a_delivered_signal_is_seen_and_nothing_is_seen_before_it() {
        // The launch path checks this before `exec`, so a false positive
        // would mean games silently not starting.
        assert_eq!(RECEIVED.load(Ordering::SeqCst), 0);
        assert!(received().is_none());

        // Through the real handler, not by writing the atomic directly — the
        // thing worth testing is that installation works.
        install();
        // SAFETY: raising SIGINT with our handler installed.
        unsafe { libc::raise(libc::SIGINT) };

        // Signal delivery is not instantaneous, but `raise` is synchronous for
        // the calling thread, so by the time it returns the handler has run.
        assert_eq!(received(), Some(libc::SIGINT));

        RECEIVED.store(0, Ordering::SeqCst);
        for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            unsafe { libc::signal(sig, libc::SIG_DFL) };
        }
    }
}
