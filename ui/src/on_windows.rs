//! What a program without a terminal of its own needs on Windows (spec issue 478, F12): its words in
//! the terminal it was started from, if any, and why it ended when it broke off, since a window
//! that never comes, or goes without a word, tells its user nothing.

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{Mutex, PoisonError};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(process: u32) -> i32;
}

/// Windows' number for the process that started this one.
const PARENT: u32 = u32::MAX;

/// Has `--help` and what goes wrong at the start written to the terminal crabsim was started from.
/// Started by a double-click there is none, and nothing happens.
pub fn write_to_the_terminal() {
    // SAFETY: it takes a number and gives one, and this process has no console yet.
    unsafe { AttachConsole(PARENT) };
}

/// The last panic, in words. It is kept as it happens, on whichever thread, since what reaches the
/// main thread may not say it any more.
static LAST: Mutex<Option<String>> = Mutex::new(None);

/// Runs the window, and if it breaks off says why in a dialog before the program ends.
pub fn say_why_it_ended(run: impl FnOnce()) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        *LAST.lock().unwrap_or_else(PoisonError::into_inner) = Some(info.to_string());
        before(info);
    }));
    let Err(broke) = catch_unwind(AssertUnwindSafe(run)) else { return };
    let why = LAST.lock().unwrap_or_else(PoisonError::into_inner).take().unwrap_or_default();
    say(&format!("crabsim broke off and has to close. Every change saved until now is in your file.\n\n{why}"));
    resume_unwind(broke);
}

/// Says that something went wrong where there is no window to say it in.
pub fn say(what: &str) {
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("crabsim").set_description(what).show();
}
