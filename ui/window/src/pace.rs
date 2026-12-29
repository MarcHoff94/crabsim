//! How often the window draws, with no Bevy types: at most about 60 frames a second whatever asks
//! for them, and a frame egui asks for later only at that time.
//!
//! bevy_egui 0.43 turns any repaint egui asks for into a redraw at once, a delayed one too, such as
//! a text field's blinking cursor, and Bevy's event loop draws a redraw asked for at once. With
//! vsync not capping frames on the owner's PC, a window with the cursor in the chat drew thousands
//! of frames a second, Bevy's change ticks wrapping in about half an hour (spec issue 174's
//! trials). The window drops those redraws unless egui wants one now, and wakes itself with an
//! `Alarm` when egui wants one later (`main.rs`, `honour_egui_repaints`), and no two frames begin
//! less than `FRAME_INTERVAL` apart (`cap_frames`).

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The least time between two frames' beginnings, and the longest wait between frames while
/// anything can change: about 60 frames a second.
pub const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

/// How long crabsim's spinner shows each step of its turn: a frame it asks for later, as a blinking
/// cursor does, where egui's own spinner asks for 60 frames a second while an agent works.
pub const SPINNER_FRAME: Duration = Duration::from_millis(100);

/// When frames began, so the next begins no sooner than `FRAME_INTERVAL` after the last.
#[derive(Debug, Default)]
pub struct Frames {
    last: Option<Instant>,
}

impl Frames {
    /// How long a frame asked for at `now` waits before it begins: nothing after an idle spell,
    /// otherwise the rest of the interval since the last frame began.
    pub fn wait_before(&mut self, now: Instant) -> Duration {
        let begins = self.last.map_or(now, |last| now.max(last + FRAME_INTERVAL));
        self.last = Some(begins);
        begins - now
    }
}

/// When the egui contexts want their next frame, after one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repaint {
    /// At once: an animation, a spinner, or something that changed.
    Now,
    /// After this long, such as a text cursor's next blink or a tooltip's delay.
    After(Duration),
    /// Only when something happens.
    #[default]
    Never,
}

/// The soonest of the repaint delays the egui contexts ask for, `Duration::MAX` asking for none,
/// as egui's `ViewportOutput::repaint_delay` has it.
pub fn soonest(delays: impl IntoIterator<Item = Duration>) -> Repaint {
    match delays.into_iter().min() {
        None | Some(Duration::MAX) => Repaint::Never,
        Some(Duration::ZERO) => Repaint::Now,
        Some(delay) => Repaint::After(delay),
    }
}

#[derive(Default)]
struct Asked {
    /// The soonest time asked for and not yet woken for.
    at: Option<Instant>,
    /// The alarm was dropped.
    ended: bool,
}

/// A thread that wakes the window once at the soonest time asked for, which bevy_egui doesn't do
/// for a repaint egui wants later.
pub struct Alarm {
    asked: Arc<(Mutex<Asked>, Condvar)>,
}

impl Alarm {
    /// Starts the thread, which calls `wake` at each time asked for. `wake` says whether the
    /// window is still there: once it isn't, the thread ends.
    pub fn new(wake: impl Fn() -> bool + Send + 'static) -> Alarm {
        let asked = Arc::new((Mutex::new(Asked::default()), Condvar::new()));
        let shared = asked.clone();
        std::thread::spawn(move || {
            let (lock, changed) = &*shared;
            let mut asked = lock.lock().expect("the alarm's lock is never poisoned");
            loop {
                if asked.ended {
                    return;
                }
                match asked.at {
                    None => asked = changed.wait(asked).expect("the alarm's lock is never poisoned"),
                    Some(at) => {
                        let now = Instant::now();
                        if at <= now {
                            asked.at = None;
                            drop(asked);
                            if !wake() {
                                return;
                            }
                            asked = lock.lock().expect("the alarm's lock is never poisoned");
                        } else {
                            asked = changed.wait_timeout(asked, at - now).expect("the alarm's lock is never poisoned").0;
                        }
                    }
                }
            }
        });
        Alarm { asked }
    }

    /// Wakes the window at `at`, unless it is woken sooner already.
    pub fn ask(&self, at: Instant) {
        let (lock, changed) = &*self.asked;
        let mut asked = lock.lock().expect("the alarm's lock is never poisoned");
        if asked.at.is_none_or(|soonest| at < soonest) {
            asked.at = Some(at);
            changed.notify_one();
        }
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        let (lock, changed) = &*self.asked;
        lock.lock().expect("the alarm's lock is never poisoned").ended = true;
        changed.notify_one();
    }
}
