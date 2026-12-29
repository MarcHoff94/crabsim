//! How often the window draws: at most about 60 frames a second whatever asks for them, and a frame
//! egui asks for later only at that time, so a blinking cursor doesn't make the window spin.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crabsim_window::pace::{Alarm, FRAME_INTERVAL, Frames, Repaint, soonest};

#[test]
fn frames_asked_for_at_once_begin_a_frame_interval_apart() {
    let mut frames = Frames::default();
    let start = Instant::now();
    assert_eq!(frames.wait_before(start), Duration::ZERO, "the first frame begins at once");
    // A frame asked for 1 ms later waits out the rest of the interval, and so does the next.
    assert_eq!(frames.wait_before(start + Duration::from_millis(1)), FRAME_INTERVAL - Duration::from_millis(1));
    assert_eq!(frames.wait_before(start + FRAME_INTERVAL + Duration::from_millis(2)), FRAME_INTERVAL - Duration::from_millis(2));
}

#[test]
fn a_frame_after_an_idle_spell_begins_at_once() {
    let mut frames = Frames::default();
    let start = Instant::now();
    frames.wait_before(start);
    assert_eq!(frames.wait_before(start + Duration::from_secs(5)), Duration::ZERO);
    // And the one after it is paced from when that one began.
    assert_eq!(frames.wait_before(start + Duration::from_secs(5)), FRAME_INTERVAL);
}

#[test]
fn the_soonest_repaint_any_context_asks_for_is_kept() {
    assert_eq!(soonest([]), Repaint::Never);
    assert_eq!(soonest([Duration::MAX, Duration::MAX]), Repaint::Never);
    assert_eq!(soonest([Duration::MAX, Duration::from_millis(500), Duration::from_millis(80)]), Repaint::After(Duration::from_millis(80)));
    assert_eq!(soonest([Duration::from_millis(500), Duration::ZERO]), Repaint::Now);
}

/// An alarm whose waking counts, and says the window is still there.
fn counting() -> (Alarm, Arc<AtomicUsize>) {
    let woken = Arc::new(AtomicUsize::new(0));
    let count = woken.clone();
    let alarm = Alarm::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        true
    });
    (alarm, woken)
}

#[test]
fn the_alarm_wakes_the_window_once_at_the_time_asked() {
    let (alarm, woken) = counting();
    alarm.ask(Instant::now() + Duration::from_millis(150));
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(woken.load(Ordering::SeqCst), 0, "not before the time asked");
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(woken.load(Ordering::SeqCst), 1, "once at it, and not again");
}

#[test]
fn the_alarm_keeps_the_soonest_time_asked() {
    let (alarm, woken) = counting();
    let start = Instant::now();
    alarm.ask(start + Duration::from_secs(30));
    alarm.ask(start + Duration::from_millis(50));
    // A later time asked for while a sooner one waits changes nothing.
    alarm.ask(start + Duration::from_secs(20));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(woken.load(Ordering::SeqCst), 1, "woken at the soonest, the later ones dropped with it");
}

#[test]
fn the_alarm_ends_its_thread_once_the_window_has_gone() {
    let woken = Arc::new(AtomicUsize::new(0));
    let count = woken.clone();
    let alarm = Alarm::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        false
    });
    alarm.ask(Instant::now());
    std::thread::sleep(Duration::from_millis(100));
    alarm.ask(Instant::now());
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(woken.load(Ordering::SeqCst), 1, "nothing is woken once waking failed");
}
