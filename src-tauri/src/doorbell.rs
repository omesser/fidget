//! Ends the frame loop's idle wait early. A resting sprite sleeps the loop to
//! its next deadline, so anything that can change the frame sooner rings here:
//! an input listener, a Harness reply, a chat line, a tool call, a menu pick.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::Duration;

static RUNG: Mutex<bool> = Mutex::new(false);
static BELL: Condvar = Condvar::new();

/// Wake the loop's current or next idle wait.
pub fn ring() {
    if let Ok(mut rung) = RUNG.lock() {
        *rung = true;
        BELL.notify_all();
    }
}

/// Block until a ring or `timeout`. A ring since the last wait returns at once,
/// so a message sent while the loop was busy is not slept through.
pub fn wait(timeout: Duration) {
    let Ok(rung) = RUNG.lock() else {
        thread::sleep(timeout);
        return;
    };
    if let Ok((mut rung, _)) = BELL.wait_timeout_while(rung, timeout, |rung| !*rung) {
        *rung = false;
    }
}

/// A receiver that rings for every message `from` delivers. The relay thread
/// blocks on `from`, so it costs no wakeups of its own, and it ends when either
/// side hangs up.
pub fn relay<T: Send + 'static>(from: Receiver<T>) -> Receiver<T> {
    let (to, relayed) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("doorbell-relay".into())
        .spawn(move || {
            for message in from {
                if to.send(message).is_err() {
                    break;
                }
                ring();
            }
        });
    relayed
}

#[cfg(test)]
mod tests;
