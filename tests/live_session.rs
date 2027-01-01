//! Behaviour of a live session, tested at its seam: commands in, outputs out.
//!
//! Nearly every test uses a fake clock with `sync`, so what it sees follows from its commands.
//! Real time still plays a part in a few places. The catch-up tests expect a command to land
//! before a very large catch-up finishes, and one test runs on the real clock. Deadlines turn
//! a hang into a failure, so an extremely overloaded machine could fail a test that is fine.

use crabsim::{
    Clock, FailureProfile, ActiveInterruption, LiveSession, Picture, ModelDescription, SessionOutput, Occurrence, OccurrenceKind, Recording, RunState,
    EventType, RunError, SessionError, SessionSettings, SessionStatus, SimTime, SimulationRun, Interruption,
    TimeMode, WallClock, OUTPUT_BACKLOG_LIMIT, ZERO_TIME_EVENT_LIMIT,
};
use crabsim::random_numbers::Distribution;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering::SeqCst},
        mpsc::channel,
        Arc, Mutex, Once,
    },
    thread,
    time::{Duration, Instant},
};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn wall_secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

/// A model with nothing in it.
fn empty_model() -> SimulationRun {
    ModelDescription::new().build(0)
}

#[derive(Clone, Default)]
struct FakeClock(Arc<Mutex<Duration>>);

impl FakeClock {
    fn set(&self, elapsed: Duration) {
        *self.0.lock().unwrap() = elapsed;
    }
}

impl Clock for FakeClock {
    fn elapsed(&self) -> Duration {
        *self.0.lock().unwrap()
    }
}

/// A session with its fake clock, and everything seen since the last look.
struct Watched {
    session: LiveSession,
    clock: FakeClock,
    state: Option<RunState>,
    shown: SimTime,
    unread: Seen,
    /// Everything observed, in order, as a UI would see it.
    picture: Picture,
    /// Whether full states reach the picture. Off once a test asks for states only to compare.
    picture_takes_states: bool,
}

#[derive(Default)]
struct Seen {
    occurrences: Vec<Occurrence>,
    /// The decision record's decisions, sent beside the occurrences that stand for them.
    decisions: Vec<crabsim::RecordedDecision>,
    states: usize,
    shown_times: usize,
    statuses: Vec<SessionStatus>,
    errors: Vec<SessionError>,
    /// Each answer to `locate_step_back`: shown time, and where stepping back would go.
    step_back_targets: Vec<(SimTime, Option<SimTime>)>,
}

impl Watched {
    fn new(build: impl FnOnce() -> SimulationRun + Send + 'static) -> Watched {
        Watched::with_settings(build, SessionSettings::default())
    }

    fn with_settings(build: impl FnOnce() -> SimulationRun + Send + 'static, settings: SessionSettings) -> Watched {
        arm_watchdog();
        let clock = FakeClock::default();
        let session = LiveSession::with_settings(build, clock.clone(), settings);
        Watched {
            session,
            clock,
            state: None,
            shown: SimTime::ZERO,
            unread: Seen::default(),
            picture: Picture::new(),
            picture_takes_states: true,
        }
    }

    /// Moves the clock, once the session has handled every command given so far. A command
    /// reads the clock when the session gets to it, not when it was given.
    fn at(&mut self, elapsed_secs: u64) {
        self.settle();
        self.clock.set(wall_secs(elapsed_secs));
    }

    /// Waits for the session to catch up, reading whatever it needs read to get there.
    fn settle(&mut self) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            match self.session.sync() {
                Ok(()) => return,
                Err(SessionError::Backlogged) => {
                    assert!(Instant::now() < deadline, "the session never caught up");
                    self.collect();
                }
                Err(error) => panic!("sync failed: {error}"),
            }
        }
    }

    fn collect(&mut self) {
        for output in self.session.outputs().try_iter() {
            if self.picture_takes_states || !matches!(output, SessionOutput::State(_)) {
                self.picture.observe(&output);
            }
            match output {
                // A session keeps the decision record, the built-in strategies' too (spec issue
                // 253), which a run recording `ALL` to compare with leaves out.
                SessionOutput::Occurrences(new) => self.unread.occurrences.extend(new.into_iter().filter(|o| !matches!(o.kind, OccurrenceKind::Decided { .. }))),
                SessionOutput::Decisions(new) => self.unread.decisions.extend(new),
                SessionOutput::LogLines(_) | SessionOutput::Files(_) | SessionOutput::FutureDropped(_) | SessionOutput::Performance(_) | SessionOutput::Breakpoint(_) => {}
                SessionOutput::ShownTime(shown) => {
                    self.unread.shown_times += 1;
                    self.shown = shown;
                }
                SessionOutput::State(state) => {
                    self.unread.states += 1;
                    self.shown = state.time;
                    self.state = Some(state);
                }
                SessionOutput::Status(status) => self.unread.statuses.push(status),
                SessionOutput::Error(error) => self.unread.errors.push(error),
                SessionOutput::StepBackTarget { shown, to } => self.unread.step_back_targets.push((shown, to)),
            }
        }
    }

    /// Waits for the session to catch up, then hands over what it reported.
    fn look(&mut self) -> Seen {
        self.settle();
        self.collect();
        std::mem::take(&mut self.unread)
    }

    fn look_without_errors(&mut self) -> Vec<Occurrence> {
        let seen = self.look();
        assert_eq!(seen.errors, vec![]);
        seen.occurrences
    }

    fn time(&mut self) -> SimTime {
        let seen = self.look();
        assert_eq!(seen.errors, vec![]);
        self.shown
    }

    /// The full state at shown time, asked for.
    fn state_now(&mut self) -> RunState {
        self.session.request_state().unwrap();
        self.look();
        self.state.clone().expect("the session should have reported state")
    }

    /// Waits until the session reports an occurrence after t=0, which it only does part way
    /// through a catch-up that is too big for one slice.
    fn wait_for_catch_up_to_begin(&self) {
        wait_for_occurrence(&self.session, |o| o.time > SimTime::ZERO);
    }
}

/// How long a test waits for something that must happen, far longer than it ever takes.
/// Only a broken session runs into this, so no test depends on timing.
const PATIENCE: Duration = Duration::from_secs(30);

/// How long this whole test binary may take. `sync` and a dropped session's join have no
/// timeout of their own, so a broken session could otherwise hang the run instead of failing it.
const WHOLE_BINARY_PATIENCE: Duration = Duration::from_secs(120);

/// The most rounds a pattern of controls gets to reach the common time.
const MAX_ROUNDS: usize = 10_000;

fn arm_watchdog() {
    static ARMED: Once = Once::new();
    ARMED.call_once(|| {
        thread::spawn(|| {
            thread::sleep(WHOLE_BINARY_PATIENCE);
            eprintln!("tests/live_session.rs is still running after {WHOLE_BINARY_PATIENCE:?}: something hangs");
            std::process::exit(101);
        });
    });
}

/// A session on a fake clock or any other, with the hang protection every test needs.
fn session_on<C: Clock>(build: impl FnOnce() -> SimulationRun + Send + 'static, clock: C) -> LiveSession {
    arm_watchdog();
    LiveSession::new(build, clock)
}

/// Waits for an output, giving up at a deadline even if others keep arriving.
fn wait_for_output<T>(session: &LiveSession, mut wanted: impl FnMut(SessionOutput) -> Option<T>) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let output = session.outputs().recv_timeout(left).expect("the awaited output never came");
        if let Some(found) = wanted(output) {
            return found;
        }
    }
}

fn wait_for_occurrence(session: &LiveSession, wanted: impl Fn(&Occurrence) -> bool) {
    wait_for_output(session, |output| match output {
        SessionOutput::Occurrences(occurrences) if occurrences.iter().any(&wanted) => Some(()),
        _ => None,
    });
}

/// More events than the session handles between looks at its commands, by far.
const HEAVY_CATCH_UP: u64 = 2_000_000;

fn finishes(what: &str, work: impl FnOnce() + Send + 'static) {
    let (done, wait) = channel();
    thread::spawn(move || {
        work();
        let _ = done.send(());
    });
    wait.recv_timeout(PATIENCE).unwrap_or_else(|_| panic!("{what} did not finish"));
}

fn source_every(interval: SimTime) -> ModelDescription {
    let mut model = ModelDescription::new();
    let src = model.add_source(interval);
    let dr = model.add_drain();
    model.connect(src, dr);
    model
}

/// Source (one MU every 10s) -> Drain.
fn source_into_drain() -> SimulationRun {
    source_every(secs(10)).build(0)
}

/// Source (one MU every second) -> Drain, for catching up on many events.
fn busy_source() -> SimulationRun {
    source_every(secs(1)).build(0)
}

/// A Source that creates its next MU in no time: simulation time never moves.
fn zero_time_loop() -> SimulationRun {
    source_every(SimTime::ZERO).build(0)
}

/// A model that fails at t=25 of its first run, because a Source can't handle a failure.
/// Init is what schedules the failure, so a run after Reset goes on past t=25.
fn fails_at_25() -> SimulationRun {
    let mut run = source_into_drain();
    run.init().unwrap();
    run.schedule_event(secs(25), EventType::StartFailure(0), 0).unwrap();
    run
}

/// Source -> Drain with an MU every second, and an edge into a Source that panics at t=1000.
/// User code that panics at its first call, as any fault might while a run computes.
#[derive(Clone)]
struct Panics(&'static str);

impl crabsim::Hooks for Panics {
    fn call(&mut self, _: &crabsim::HookCall, _: &mut crabsim::simulation_run::HookRun<'_>) -> Result<Option<crabsim::Decision>, crabsim::HookError> {
        panic!("{}", self.0)
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn crabsim::Hooks> {
        Box::new(self.clone())
    }
}

/// Adds to `model` a Source of `interval` into a Drain whose hook on entry panics with
/// `message`, so the run panics as the first MU arrives there, at `interval`.
fn panicking_at(model: &mut ModelDescription, interval: SimTime, message: &'static str) {
    let source = model.add_source(interval);
    let drain = model.add_drain();
    model.connect(source, drain);
    model.set_object_hooks(drain, crabsim::ObjectHooks { on_entry: Some(crabsim::Hook::new(0)), ..crabsim::ObjectHooks::default() });
    model.set_hooks(Box::new(Panics(message)));
}

fn panics_at_1000() -> SimulationRun {
    let mut model = source_every(secs(1));
    panicking_at(&mut model, secs(1000), "the hook panics");
    model.build(0)
}

/// Source -> Station with random failures -> Drain.
fn line_with_random_failures() -> SimulationRun {
    let failures = FailureProfile::new(0.8, Distribution::ERLANG { mean: 20_000.0, k: 2 }, 0);
    let mut model = ModelDescription::new();
    let src = model.add_source(secs(10));
    let st = model.add_station(secs(8), failures);
    let dr = model.add_drain();
    model.connect(src, st);
    model.connect(st, dr);
    model.build(7)
}

// ---------- Start ----------

#[test]
fn start_from_the_default_state_does_init() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    let seen = watched.look();
    assert_eq!(seen.occurrences[0].kind, OccurrenceKind::RunInitialised);
    assert!(watched.state.unwrap().initialised);
}

#[test]
fn nothing_happens_before_start() {
    let mut watched = Watched::new(source_into_drain);
    watched.at(100);
    let seen = watched.look();
    assert!(seen.occurrences.is_empty());
    assert_eq!(seen.states, 0);
}

#[test]
fn simulation_time_follows_the_clock() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.look();
    watched.at(25);
    let seen = watched.look();
    assert_eq!(watched.shown, secs(25));
    let moved: Vec<_> = seen
        .occurrences
        .iter()
        .filter(|o| matches!(o.kind, OccurrenceKind::MuMoved { .. }))
        .map(|o| o.time)
        .collect();
    assert_eq!(moved, vec![secs(10), secs(20)]);
}

#[test]
fn time_on_the_clock_before_start_does_not_count() {
    let mut watched = Watched::new(source_into_drain);
    watched.at(100);
    watched.session.start().unwrap();
    assert_eq!(watched.time(), SimTime::ZERO);
    watched.at(105);
    assert_eq!(watched.time(), secs(5));
}

// ---------- Speed ----------

#[test]
fn simulation_time_follows_the_clock_times_the_speed() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.set_speed(4.0).unwrap();
    watched.session.start().unwrap();
    watched.at(5);
    assert_eq!(watched.time(), secs(20));
}

/// A clock that moves on a little every time it is read, as a real clock does between two
/// readings.
#[derive(Clone, Default)]
struct SteppingClock(Arc<AtomicU64>);

/// Long enough for several instants of `source_every(secs(1))` at 1,000 times real time to fall
/// due between two readings, which is what exposed shown time falling behind.
const STEP_MICROS: u64 = 5_000;

impl SteppingClock {
    /// What the clock says now, without moving it.
    fn peek(&self) -> Duration {
        Duration::from_micros(self.0.load(SeqCst))
    }
}

impl Clock for SteppingClock {
    fn elapsed(&self) -> Duration {
        Duration::from_micros(self.0.fetch_add(STEP_MICROS, SeqCst))
    }
}

#[test]
fn shown_time_keeps_up_with_a_clock_that_moves_between_readings() {
    // An instant every simulated second, and at 1,000 times real time each reading of the clock
    // passes five. The run is far ahead, so instants that fall due while shown time is being
    // released are already computed, and shown time must not wait for them.
    let clock = SteppingClock::default();
    let session = session_on(|| source_every(secs(1)).build(0), clock.clone());
    session.set_speed(1_000.0).unwrap();
    session.start().unwrap();
    let wanted = secs(1_000);
    let mut shown = SimTime::ZERO;
    let deadline = Instant::now() + PATIENCE;
    while shown < wanted && Instant::now() < deadline {
        for output in session.outputs().try_iter() {
            if let SessionOutput::ShownTime(time) = output {
                shown = time;
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    // The clock may have moved on since that report, so this bounds how far behind shown time is.
    let clock_calls_for = clock.peek().as_secs_f64() * 1_000.0;
    let kept_up = shown.as_secs_f64() / clock_calls_for;
    assert!(
        kept_up > 0.9,
        "shown time reached {:.0}s while the clock called for {clock_calls_for:.0}s ({:.1}%)",
        shown.as_secs_f64(),
        kept_up * 100.0
    );
}

#[test]
fn a_speed_below_one_slows_simulation_time_down() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.set_speed(0.5).unwrap();
    watched.session.start().unwrap();
    watched.at(30);
    assert_eq!(watched.time(), secs(15));
}

#[test]
fn changing_speed_does_not_make_simulation_time_jump() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(100);
    assert_eq!(watched.time(), secs(100));

    watched.session.set_speed(10.0).unwrap();
    assert_eq!(watched.time(), secs(100), "the new speed only applies from now on");
    watched.at(103);
    assert_eq!(watched.time(), secs(130));

    watched.session.set_speed(1.0).unwrap();
    assert_eq!(watched.time(), secs(130));
    watched.at(105);
    assert_eq!(watched.time(), secs(132));
}

#[test]
fn time_since_the_last_look_counts_at_the_old_speed() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.look();
    watched.at(10);
    watched.session.set_speed(5.0).unwrap();
    assert_eq!(watched.time(), secs(10));
}

#[test]
fn an_invalid_speed_is_an_error_and_changes_nothing() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.set_speed(2.0).unwrap();
    for speed in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        match watched.session.set_speed(speed) {
            Err(SessionError::InvalidSpeed(_)) => {}
            other => panic!("speed {speed} gave {other:?}"),
        }
    }
    watched.session.start().unwrap();
    watched.at(10);
    assert_eq!(watched.time(), secs(20), "the last valid speed still applies");
}

#[test]
fn an_enormous_speed_does_not_panic() {
    let mut watched = Watched::new(empty_model);
    watched.session.set_speed(f64::MAX).unwrap();
    watched.session.start().unwrap();
    watched.at(1_000_000);
    assert_eq!(watched.time(), SimTime::MAX, "an empty model has nothing to slow it down");
}

// ---------- Halt ----------

#[test]
fn halt_freezes_simulation_time_while_the_clock_moves() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(15);
    assert_eq!(watched.time(), secs(15));
    watched.session.halt().unwrap();
    watched.look();

    watched.at(1_000);
    let seen = watched.look();
    assert!(seen.occurrences.is_empty());
    assert_eq!(seen.shown_times, 0);
    assert_eq!(watched.shown, secs(15));
}

#[test]
fn halt_takes_effect_at_the_clock_time_it_is_given() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(15);
    watched.session.halt().unwrap();
    assert_eq!(watched.time(), secs(15));
}

#[test]
fn start_continues_from_where_halt_left_off_without_counting_the_halted_time() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(15);
    watched.look();
    watched.session.halt().unwrap();
    watched.at(1_000);
    watched.look();

    watched.session.start().unwrap();
    let seen = watched.look();
    assert!(
        !seen.occurrences.iter().any(|o| o.kind == OccurrenceKind::RunInitialised),
        "continuing must not repeat Init"
    );
    assert_eq!(watched.shown, secs(15));
    watched.at(1_010);
    assert_eq!(watched.time(), secs(25));
}

#[test]
fn a_speed_set_during_halt_applies_after_start() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(10);
    watched.look();
    watched.session.halt().unwrap();
    watched.session.set_speed(3.0).unwrap();
    watched.at(20);
    assert_eq!(watched.time(), secs(10));
    watched.session.start().unwrap();
    watched.at(30);
    assert_eq!(watched.time(), secs(40));
}

#[test]
fn starting_twice_and_halting_twice_change_nothing() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.halt().unwrap();
    watched.session.start().unwrap();
    watched.at(10);
    watched.session.start().unwrap();
    assert_eq!(watched.time(), secs(10));
    watched.at(20);
    assert_eq!(watched.time(), secs(20));
    watched.session.halt().unwrap();
    watched.session.halt().unwrap();
    watched.at(30);
    assert_eq!(watched.time(), secs(20));
}

// ---------- Reset ----------

#[test]
fn reset_returns_to_the_default_state_and_stays_there() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.reset().unwrap();
    watched.look();
    let default_state = watched.state.clone().unwrap();

    watched.session.start().unwrap();
    watched.at(25);
    watched.look();
    watched.session.reset().unwrap();
    watched.look();
    assert_eq!(watched.state.as_ref().unwrap(), &default_state);

    watched.at(500);
    let seen = watched.look();
    assert!(seen.occurrences.is_empty(), "after Reset nothing runs until Start");
    assert_eq!(seen.shown_times, 0);
}

#[test]
fn reset_while_running_then_start_replays_the_run() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(25);
    let first = watched.look().occurrences;
    assert!(first.len() > 1);

    watched.session.reset().unwrap();
    watched.at(100);
    watched.look();
    watched.session.start().unwrap();
    watched.at(125);
    assert_eq!(watched.look().occurrences, first);
}

#[test]
fn reset_during_halt_works_and_start_replays() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(25);
    let first = watched.look().occurrences;
    watched.session.halt().unwrap();
    watched.session.reset().unwrap();
    watched.session.start().unwrap();
    watched.at(50);
    assert_eq!(watched.look().occurrences, first);
}

#[test]
fn reset_keeps_the_speed() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.set_speed(2.0).unwrap();
    watched.session.start().unwrap();
    watched.at(10);
    watched.look();
    watched.session.reset().unwrap();
    watched.session.start().unwrap();
    watched.at(20);
    assert_eq!(watched.time(), secs(20));
}

// ---------- Outputs ----------

#[test]
fn a_state_on_request_reflects_shown_time() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(25);
    watched.look();
    let state = watched.state_now();
    let drain = state.objects.iter().find(|o| o.id == 1).unwrap();
    assert_eq!(drain.statistics.mus_in, 2);
}

#[test]
fn the_real_clock_advances_a_run_without_anyone_asking() {
    let session = session_on(source_into_drain, WallClock::new());
    session.set_speed(1_000.0).unwrap();
    session.start().unwrap();
    wait_for_occurrence(&session, |o| matches!(o.kind, OccurrenceKind::MuLeft { .. }));
}

// ---------- Status ----------

#[test]
fn a_new_session_reports_no_status_until_it_changes() {
    let mut watched = Watched::new(source_into_drain);
    assert_eq!(watched.look().statuses, vec![]);
}

#[test]
fn start_and_halt_report_the_status_they_change() {
    use SessionStatus::{Advancing, Halted};
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    assert_eq!(watched.look().statuses, vec![Advancing]);
    watched.session.halt().unwrap();
    assert_eq!(watched.look().statuses, vec![Halted]);
    watched.session.start().unwrap();
    assert_eq!(watched.look().statuses, vec![Advancing]);
}

#[test]
fn controls_that_change_nothing_report_no_status() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.halt().unwrap();
    watched.session.reset().unwrap();
    assert_eq!(watched.look().statuses, vec![], "it was already halted");

    watched.session.start().unwrap();
    watched.look();
    watched.session.start().unwrap();
    watched.session.set_speed(2.0).unwrap();
    assert_eq!(watched.look().statuses, vec![], "it was already advancing");
}

#[test]
fn the_status_comes_after_what_start_reports() {
    let watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.session.sync().unwrap();
    let outputs: Vec<SessionOutput> = watched.session.outputs().try_iter().collect();
    assert_eq!(outputs.last(), Some(&SessionOutput::Status(SessionStatus::Advancing)));
}

#[test]
fn reset_while_advancing_reports_halted() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(25);
    watched.look();
    watched.session.reset().unwrap();
    assert_eq!(watched.look().statuses, vec![SessionStatus::Halted]);
}

#[test]
fn a_run_error_reports_failed_and_only_reset_changes_that() {
    use SessionStatus::{Advancing, Failed, Halted};
    let mut watched = Watched::new(fails_at_25);
    watched.session.start().unwrap();
    assert_eq!(watched.look().statuses, vec![Advancing]);
    watched.at(30);
    assert_eq!(watched.look().statuses, vec![Failed]);

    watched.session.halt().unwrap();
    watched.session.start().unwrap();
    assert_eq!(watched.look().statuses, vec![], "still failed");

    watched.session.reset().unwrap();
    assert_eq!(watched.look().statuses, vec![Halted]);
    watched.session.start().unwrap();
    assert_eq!(watched.look().statuses, vec![Advancing]);
}

// ---------- Errors ----------

#[test]
fn a_zero_time_loop_arrives_as_an_error_rather_than_a_freeze() {
    let mut watched = Watched::new(zero_time_loop);
    watched.session.start().unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![SessionError::Run(RunError::ZeroTimeLoop { time: SimTime::ZERO })]);
    assert!(seen.occurrences.len() as u64 > ZERO_TIME_EVENT_LIMIT, "what happened before it still arrives");
}

#[test]
fn a_run_error_halts_the_session_and_reports_what_came_before_it_first() {
    let mut watched = Watched::new(fails_at_25);
    watched.session.start().unwrap();
    watched.at(30);
    watched.session.sync().unwrap();
    let outputs: Vec<SessionOutput> = watched.session.outputs().try_iter().collect();

    let moved: Vec<_> = outputs
        .iter()
        .filter_map(|o| if let SessionOutput::Occurrences(occurrences) = o { Some(occurrences) } else { None })
        .flatten()
        .filter(|o| matches!(o.kind, OccurrenceKind::MuMoved { .. }))
        .map(|o| o.time)
        .collect();
    assert_eq!(moved, vec![secs(10), secs(20)]);
    assert_eq!(
        outputs.last(),
        Some(&SessionOutput::Error(SessionError::Run(RunError::ObjectFailed { object_id: 0, time: secs(25) })))
    );

    watched.at(100);
    let seen = watched.look();
    assert!(seen.occurrences.is_empty(), "a session stays halted after an error");
    assert_eq!(seen.shown_times, 0);
}

#[test]
fn start_after_a_run_error_is_an_error_until_reset() {
    let mut watched = Watched::new(zero_time_loop);
    watched.session.start().unwrap();
    watched.look();

    watched.session.start().unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![SessionError::ResetRequired]);
    assert!(seen.occurrences.is_empty());
}

#[test]
fn reset_works_after_a_run_error_and_start_replays() {
    let mut watched = Watched::new(zero_time_loop);
    watched.session.start().unwrap();
    let first = watched.look();
    assert_eq!(first.errors.len(), 1);

    watched.session.reset().unwrap();
    let after_reset = watched.look();
    assert_eq!(after_reset.errors, vec![]);
    assert!(!watched.state.as_ref().unwrap().initialised);

    watched.session.start().unwrap();
    let second = watched.look();
    assert_eq!(second.occurrences, first.occurrences);
    assert_eq!(second.errors, first.errors);
}

#[test]
fn a_run_goes_on_past_where_it_failed_after_reset() {
    let mut watched = Watched::new(fails_at_25);
    watched.session.start().unwrap();
    watched.at(30);
    assert_eq!(watched.look().errors.len(), 1);
    watched.session.reset().unwrap();
    watched.session.start().unwrap();
    watched.at(130);
    assert_eq!(watched.time(), secs(100));
}

// ---------- Staying responsive ----------

#[test]
fn halt_takes_effect_part_way_through_a_catch_up() {
    let mut watched = Watched::new(busy_source);
    watched.session.start().unwrap();
    watched.at(HEAVY_CATCH_UP);
    watched.wait_for_catch_up_to_begin();
    watched.session.halt().unwrap();
    let reached = watched.time();
    assert!(reached < secs(HEAVY_CATCH_UP), "halted at {reached:?}, after all the work was done");

    watched.at(HEAVY_CATCH_UP * 2);
    assert_eq!(watched.look().shown_times, 0, "it stays halted");
    assert_eq!(watched.shown, reached);
}

#[test]
fn a_new_speed_drops_the_catch_up_rather_than_finishing_it() {
    let mut watched = Watched::new(busy_source);
    watched.session.start().unwrap();
    watched.at(HEAVY_CATCH_UP);
    watched.wait_for_catch_up_to_begin();
    watched.session.set_speed(0.5).unwrap();
    let reached = watched.time();
    assert!(reached < secs(HEAVY_CATCH_UP), "reached {reached:?}, after all the work was done");

    watched.at(HEAVY_CATCH_UP + 10);
    assert_eq!(watched.time(), reached + secs(5), "and it carries on from there at the new speed");
}

#[test]
fn reset_takes_effect_part_way_through_a_catch_up() {
    let mut watched = Watched::new(busy_source);
    watched.session.start().unwrap();
    watched.at(HEAVY_CATCH_UP);
    watched.wait_for_catch_up_to_begin();
    watched.session.reset().unwrap();
    assert_eq!(watched.time(), SimTime::ZERO);
}

#[test]
fn halting_before_shown_time_reaches_an_error_keeps_it_from_showing() {
    let mut watched = Watched::new(fails_at_25);
    watched.session.start().unwrap();
    watched.at(10);
    watched.session.halt().unwrap();
    assert_eq!(watched.look().errors, vec![], "the run has computed past it, but nobody has seen that yet");
    watched.session.start().unwrap();
    watched.at(30);
    assert_eq!(watched.look().errors.len(), 1, "it still comes when shown time gets there");
}

// ---------- Backpressure ----------

/// The most outputs a session can have reported once it refuses to go further: a full
/// channel, the rest of the slice that filled it, and the status from one command.
const MOST_UNREAD: usize = OUTPUT_BACKLOG_LIMIT + 3;

/// Gives a session `ticks` separate advances, without reading anything, until it says it has
/// stopped. Fails if it never does.
fn tick_until_backlogged(watched: &Watched, ticks: u64) -> u64 {
    // Start reads the clock when the session gets to it, so it has to get there first.
    watched.session.sync().unwrap();
    for tick in 1..=ticks {
        watched.clock.set(wall_secs(tick));
        match watched.session.sync() {
            Ok(()) => {}
            Err(SessionError::Backlogged) => return tick,
            Err(error) => panic!("sync failed: {error}"),
        }
    }
    panic!("{ticks} advances without a reader did not stop the session");
}

#[test]
fn sync_returns_at_an_enormous_speed_with_a_recurring_source() {
    finishes("sync at an enormous speed", || {
        let session = session_on(busy_source, WallClock::new());
        session.set_speed(f64::MAX).unwrap();
        session.start().unwrap();
        // The goal saturates and is never reached, and nobody can be reading during a sync.
        assert_eq!(session.sync(), Err(SessionError::Backlogged));
        assert_eq!(session.sync(), Err(SessionError::Backlogged));

        session.halt().unwrap();
        let deadline = Instant::now() + PATIENCE;
        while session.sync() != Ok(()) {
            assert!(Instant::now() < deadline, "a halted session should settle once read");
            session.outputs().try_iter().for_each(drop);
        }
    });
}

#[test]
fn a_session_nobody_reads_stops_advancing() {
    let mut watched = Watched::new(busy_source);
    watched.session.start().unwrap();
    watched.at(HEAVY_CATCH_UP);
    assert_eq!(watched.session.sync(), Err(SessionError::Backlogged));
    assert_eq!(watched.session.sync(), Err(SessionError::Backlogged), "and it stays that way");

    watched.session.halt().unwrap();
    assert_eq!(watched.session.sync(), Err(SessionError::Backlogged));
    let outputs: Vec<SessionOutput> = watched.session.outputs().try_iter().collect();
    assert!(outputs.len() <= MOST_UNREAD, "{} outputs were waiting", outputs.len());
    let last_shown = outputs
        .iter()
        .rev()
        .find_map(|o| if let SessionOutput::ShownTime(shown) = o { Some(*shown) } else { None })
        .expect("it should have reported shown time");
    assert!(last_shown < secs(HEAVY_CATCH_UP), "it advanced to {last_shown:?}");
}

#[test]
fn an_idle_running_session_does_not_flood_a_reader_that_is_not_there() {
    let mut watched = Watched::new(empty_model);
    watched.session.start().unwrap();
    let limit = OUTPUT_BACKLOG_LIMIT as u64;
    let stopped_at = tick_until_backlogged(&watched, 2 * limit);
    assert!(stopped_at <= limit, "an advance reports one shown time, so it stopped too late: {stopped_at}");

    // The clock moves on, but the session has stopped: neither this sync nor Halt advances it.
    watched.clock.set(wall_secs(5 * limit));
    assert_eq!(watched.session.sync(), Err(SessionError::Backlogged));
    watched.session.halt().unwrap();
    assert_eq!(watched.session.sync(), Err(SessionError::Backlogged));

    let seen = watched.look();
    assert!(seen.shown_times <= MOST_UNREAD, "{} shown times were waiting", seen.shown_times);
    assert_eq!(watched.shown, secs(stopped_at), "it went no further while unread");
}

#[test]
fn a_session_continues_towards_the_clock_once_read() {
    let mut watched = Watched::new(empty_model);
    watched.session.start().unwrap();
    let stopped_at = tick_until_backlogged(&watched, 2 * OUTPUT_BACKLOG_LIMIT as u64);
    watched.clock.set(wall_secs(stopped_at + 100));
    assert_eq!(watched.time(), secs(stopped_at + 100), "time it spent stopped still counts");
}

#[test]
fn commands_are_handled_while_a_session_waits_for_a_reader() {
    let mut watched = Watched::new(busy_source);
    watched.session.start().unwrap();
    watched.at(HEAVY_CATCH_UP);
    assert_eq!(watched.session.sync(), Err(SessionError::Backlogged));

    assert_eq!(watched.session.set_speed(-1.0), Err(SessionError::InvalidSpeed(-1.0)));
    watched.session.set_speed(2.0).unwrap();
    watched.session.reset().unwrap();
    assert_eq!(watched.session.sync(), Err(SessionError::Backlogged), "reset was handled, nothing got dropped");

    let seen = watched.look();
    assert_eq!(seen.statuses, vec![SessionStatus::Advancing, SessionStatus::Halted], "in order, after what came before");
    let state = watched.state.as_ref().unwrap();
    assert_eq!(state.time, SimTime::ZERO);
    assert!(!state.initialised);

    watched.at(HEAVY_CATCH_UP + 100);
    watched.session.start().unwrap();
    watched.at(HEAVY_CATCH_UP + 105);
    assert_eq!(watched.time(), secs(10), "the speed set during the wait applies");
}

#[test]
fn a_panic_with_every_slot_taken_is_still_reported_in_order_after_everything_else() {
    let watched = Watched::new(panics_at_1000);
    watched.session.start().unwrap();
    let stopped_at = tick_until_backlogged(&watched, 2 * OUTPUT_BACKLOG_LIMIT as u64);
    assert!(stopped_at < 1000, "the panic should not have come yet");
    watched.clock.set(wall_secs(1000));

    // Read one at a time, so that the slice which panics finds the channel full again.
    let mut read = Vec::new();
    let deadline = Instant::now() + PATIENCE;
    while watched.session.sync() != Err(SessionError::Ended) {
        assert!(Instant::now() < deadline, "the session never reached its panic");
        read.push(watched.session.outputs().recv_timeout(PATIENCE).unwrap());
    }
    read.extend(watched.session.outputs().try_iter());
    let deadline = Instant::now() + PATIENCE;
    while !matches!(read.last(), Some(SessionOutput::Error(SessionError::Panicked(_)))) {
        let left = deadline.saturating_duration_since(Instant::now());
        read.push(watched.session.outputs().recv_timeout(left).expect("the panic was never reported"));
    }
    finishes("dropping a session after reporting its panic", move || drop(watched.session));
}

#[test]
fn dropping_a_session_whose_panic_nobody_read_does_not_hang() {
    let watched = Watched::new(panics_at_1000);
    watched.session.start().unwrap();
    tick_until_backlogged(&watched, 2 * OUTPUT_BACKLOG_LIMIT as u64);
    watched.clock.set(wall_secs(1000));
    let deadline = Instant::now() + PATIENCE;
    while watched.session.sync() != Err(SessionError::Ended) {
        assert!(Instant::now() < deadline, "the session never reached its panic");
        watched.session.outputs().recv_timeout(PATIENCE).unwrap();
    }
    finishes("dropping a session whose panic is unread", move || drop(watched.session));
}

#[test]
fn dropping_a_session_nobody_reads_does_not_hang() {
    let mut watched = Watched::new(busy_source);
    watched.session.start().unwrap();
    watched.at(HEAVY_CATCH_UP);
    assert_eq!(watched.session.sync(), Err(SessionError::Backlogged));
    finishes("dropping a session waiting for a reader", move || drop(watched.session));
}

// ---------- The deadline on sync ----------

#[test]
fn sync_gives_up_at_its_deadline_on_a_session_that_is_not_getting_anywhere() {
    let (release, blocked) = channel::<()>();
    let session = session_on(
        move || {
            let _ = blocked.recv();
            empty_model()
        },
        FakeClock::default(),
    );
    assert_eq!(session.sync_within(Duration::from_millis(20)), Err(SessionError::SyncTimedOut));

    drop(release);
    assert_eq!(session.sync(), Ok(()), "the session can be used once it is going again");
}

// ---------- Same seed, same outcome ----------

const COMMON_TIME: u64 = 20_000;

fn expected_occurrences() -> Vec<Occurrence> {
    let mut run = line_with_random_failures();
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(COMMON_TIME)).unwrap());
    let stops = occurrences.iter().filter(|o| matches!(o.kind, OccurrenceKind::InterruptionBegan { .. })).count();
    assert!(stops > 10, "the model should depend on its random failures, had {stops} stops");
    assert!(occurrences.len() > 3_000, "the model should take more than one slice");
    occurrences
}

/// Plays a pattern of controls, then checks what the session reported up to the common time.
fn assert_watching_like_this_changes_nothing(pattern: impl FnOnce(&mut Watched, &mut Vec<Occurrence>)) {
    let mut watched = Watched::new(line_with_random_failures);
    let mut occurrences = Vec::new();
    pattern(&mut watched, &mut occurrences);
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    occurrences.extend(seen.occurrences);
    assert!(watched.shown >= secs(COMMON_TIME), "the pattern should reach the common time");

    occurrences.retain(|o| o.time <= secs(COMMON_TIME));
    let expected = expected_occurrences();
    assert_eq!(occurrences.len(), expected.len());
    assert_eq!(occurrences, expected);
}

#[test]
fn the_same_seed_gives_the_same_occurrences_at_any_speed() {
    for speed in [0.25, 1.0, 7.5, 1_000.0] {
        assert_watching_like_this_changes_nothing(|watched, _| {
            watched.session.set_speed(speed).unwrap();
            watched.session.start().unwrap();
            watched.at((COMMON_TIME as f64 / speed).ceil() as u64);
        });
    }
}

#[test]
fn the_same_seed_gives_the_same_occurrences_in_many_small_steps() {
    assert_watching_like_this_changes_nothing(|watched, occurrences| {
        watched.session.start().unwrap();
        for wall in (7..=COMMON_TIME).step_by(7).chain([COMMON_TIME]) {
            watched.at(wall);
            occurrences.extend(watched.look_without_errors());
        }
    });
}

#[test]
fn the_same_seed_gives_the_same_occurrences_however_it_is_halted_and_sped_up() {
    assert_watching_like_this_changes_nothing(|watched, occurrences| {
        let mut wall = 0;
        let speeds = [1.0, 40.0, 0.5, 3.0];
        for (round, speed) in speeds.iter().cycle().take(MAX_ROUNDS).enumerate() {
            watched.session.set_speed(*speed).unwrap();
            watched.session.start().unwrap();
            wall += 20 + round as u64;
            watched.at(wall);
            occurrences.extend(watched.look_without_errors());
            watched.session.halt().unwrap();
            wall += 1_000;
            watched.at(wall);
            if watched.shown >= secs(COMMON_TIME) {
                return;
            }
        }
        panic!("the pattern never reached the common time");
    });
}

#[test]
fn the_same_seed_gives_the_same_occurrences_when_read_only_after_a_long_wait() {
    assert_watching_like_this_changes_nothing(|watched, _| {
        watched.session.start().unwrap();
        // Small advances report often, so nobody reading holds the session up early on.
        let held_up_at = tick_until_backlogged(watched, 2 * OUTPUT_BACKLOG_LIMIT as u64);
        assert!(held_up_at < COMMON_TIME);
        watched.collect();
        watched.clock.set(wall_secs(COMMON_TIME));
    });
}

#[test]
fn the_same_seed_gives_the_same_occurrences_when_halted_part_way_through_catching_up() {
    assert_watching_like_this_changes_nothing(|watched, occurrences| {
        let mut wall = 0;
        watched.session.set_speed(1_000.0).unwrap();
        for _ in 0..MAX_ROUNDS {
            watched.session.start().unwrap();
            watched.at(wall + 25);
            // No waiting here, so Halt lands wherever the session has got to.
            watched.session.halt().unwrap();
            wall += 1_000;
            occurrences.extend(watched.look_without_errors());
            watched.at(wall);
            if watched.shown >= secs(COMMON_TIME) {
                return;
            }
        }
        panic!("the pattern never reached the common time");
    });
}

// ---------- Shutting down ----------

#[test]
fn a_session_can_be_handed_to_another_thread_and_dropped_there() {
    fn must_be_send<T: Send>(_: &T) {}
    let session = session_on(source_into_drain, FakeClock::default());
    must_be_send(&session);
    finishes("dropping an idle session", move || drop(session));
}

#[test]
fn dropping_a_running_session_does_not_hang() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(25);
    finishes("dropping a running session", move || drop(watched.session));
}

#[test]
fn dropping_a_session_part_way_through_a_catch_up_does_not_hang() {
    let mut watched = Watched::new(busy_source);
    watched.session.start().unwrap();
    watched.at(HEAVY_CATCH_UP);
    watched.wait_for_catch_up_to_begin();
    finishes("dropping a session that is catching up", move || drop(watched.session));
}

#[test]
fn dropping_a_session_after_an_error_does_not_hang() {
    let mut watched = Watched::new(zero_time_loop);
    watched.session.start().unwrap();
    assert_eq!(watched.look().errors.len(), 1);
    finishes("dropping a session after an error", move || drop(watched.session));
}

fn wait_for_panic_report(session: &LiveSession) -> String {
    wait_for_output(session, |output| match output {
        SessionOutput::Error(SessionError::Panicked(message)) => Some(message),
        _ => None,
    })
}

#[test]
fn a_panic_while_building_the_run_is_reported_and_hangs_nothing() {
    let session = session_on(|| panic!("this model cannot be built"), FakeClock::default());
    assert_eq!(wait_for_panic_report(&session), "this model cannot be built");
    assert_eq!(session.sync(), Err(SessionError::Ended));
    assert_eq!(session.start(), Err(SessionError::Ended));
    finishes("dropping a session whose thread panicked", move || drop(session));
}

#[test]
fn a_panic_during_a_run_is_reported_and_hangs_nothing() {
    // User code panics as the first MU reaches the Drain.
    let mut watched = Watched::new(|| {
        let mut model = ModelDescription::new();
        panicking_at(&mut model, secs(1), "the hook panics");
        model.build(0)
    });
    watched.session.start().unwrap();
    watched.at(5);
    assert_eq!(wait_for_panic_report(&watched.session), "the hook panics");
    assert_eq!(watched.session.sync(), Err(SessionError::Ended));
    finishes("dropping a session whose thread panicked", move || drop(watched.session));
}

// ---------- Reading ahead ----------

/// What a direct run gives at `t`: same seed, with `done` applied at its times.
enum Done {
    Pause(u32),
    Resume(u32),
    Clear,
    SetProcessTime(u32, SimTime),
    Stop(u32),
    EndStop(u32),
}

fn direct_state(done: &[(u64, Done)], t: u64) -> RunState {
    direct(done, t).1
}

fn direct(done: &[(u64, Done)], t: u64) -> (Vec<Occurrence>, RunState) {
    direct_at(done, secs(t))
}

/// The same run without a session, with what was done up to `t` done to it directly.
fn direct_at(done: &[(u64, Done)], t: SimTime) -> (Vec<Occurrence>, RunState) {
    let mut run = line_with_random_failures();
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    for (at, what) in done.iter().filter(|(at, _)| secs(*at) <= t) {
        occurrences.extend(run.advance_to(secs(*at)).unwrap());
        match what {
            Done::Pause(id) => run.schedule_event(secs(*at), EventType::PauseOn, *id).unwrap(),
            Done::Resume(id) => run.schedule_event(secs(*at), EventType::PauseOff, *id).unwrap(),
            Done::Clear => run.clear_statistics(),
            Done::SetProcessTime(id, time) => run.set_process_time(*id, *time).unwrap(),
            Done::Stop(id) => run.schedule_event(secs(*at), EventType::StopOn, *id).unwrap(),
            Done::EndStop(id) => run.schedule_event(secs(*at), EventType::StopOff, *id).unwrap(),
        }
    }
    occurrences.extend(run.advance_to(t).unwrap());
    (occurrences, run.state())
}

/// Every instant up to `t`, with t=0 as the earliest, from a direct run.
fn instants_until(done: &[(u64, Done)], t: u64) -> Vec<SimTime> {
    let mut times: Vec<SimTime> = std::iter::once(SimTime::ZERO).chain(direct(done, t).0.iter().map(|o| o.time)).collect();
    times.dedup();
    times
}

/// The Station in `line_with_random_failures`.
const STATION: u32 = 1;

#[test]
fn nothing_past_shown_time_is_shown() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(500);
    let seen = watched.look();
    assert!(!seen.occurrences.is_empty());
    assert!(seen.occurrences.iter().all(|o| o.time <= secs(500)), "the run has computed well past this");
}

#[test]
fn a_full_state_comes_only_at_init_after_reset_after_going_back_and_on_request() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    assert_eq!(watched.look().states, 1, "Init");
    watched.at(100);
    assert_eq!(watched.look().states, 0);
    watched.session.request_state().unwrap();
    assert_eq!(watched.look().states, 1, "on request");
    watched.session.go_back(secs(50)).unwrap();
    assert_eq!(watched.look().states, 1, "after going back");
    watched.session.reset().unwrap();
    assert_eq!(watched.look().states, 1, "after Reset");
}

#[test]
fn a_state_on_request_is_at_shown_time_rather_than_computed_time() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(3_000);
    watched.look();
    assert_eq!(watched.state_now(), direct_state(&[], 3_000), "statistics included");
}

#[test]
fn a_state_asked_for_straight_after_an_intervention_includes_it() {
    // A Pause takes effect as an event at shown time, so a state asked for before the run has
    // handled that event must not be read off the run as it stands.
    let mut watched = Watched::new(reliable_line);
    watched.session.start().unwrap();
    watched.at(100);
    watched.session.halt().unwrap();
    watched.look();
    watched.session.pause(STATION).unwrap();
    let state = watched.state_now();
    let station = &state.objects[STATION as usize];
    assert_eq!(station.interrupted, Some(Interruption::Paused));
    assert_eq!(station.statistics.pauses, 1);
}

#[test]
fn asking_for_a_state_changes_nothing() {
    assert_watching_like_this_changes_nothing(|watched, occurrences| {
        watched.session.start().unwrap();
        for wall in (500..=COMMON_TIME).step_by(500) {
            watched.at(wall);
            occurrences.extend(watched.look_without_errors());
            watched.session.request_state().unwrap();
        }
    });
}

// ---------- Going back ----------

#[test]
fn going_back_gives_the_state_there_and_halts() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(5_000);
    watched.look();

    watched.session.go_back(secs(1_234)).unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!(seen.statuses, vec![SessionStatus::Halted]);
    assert_eq!(watched.state.as_ref().unwrap(), &direct_state(&[], 1_234));
    assert_eq!(watched.shown, secs(1_234));

    watched.at(6_000);
    assert_eq!(watched.look().shown_times, 0, "it stays there until Start");
}

#[test]
fn start_after_going_back_gives_the_same_future() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(COMMON_TIME);
    let all = watched.look().occurrences;

    watched.session.go_back(secs(7_000)).unwrap();
    watched.look();
    watched.session.start().unwrap();
    watched.at(COMMON_TIME + 13_000);
    let again = watched.look().occurrences;
    let expected: Vec<Occurrence> = all.into_iter().filter(|o| o.time > secs(7_000)).collect();
    assert_eq!(again, expected);
}

#[test]
fn going_back_works_however_far_with_any_checkpoint_settings() {
    for (spacing, budget) in [(1_000, 256_000_000), (100_000, 256_000_000), (500, 40_000), (500, 1)] {
        let settings = SessionSettings { checkpoint_spacing: spacing, checkpoint_budget_bytes: budget, ..SessionSettings::default() };
        let mut watched = Watched::with_settings(line_with_random_failures, settings);
        watched.session.start().unwrap();
        watched.at(COMMON_TIME);
        watched.look();
        for t in [15_000, 9_999, 3_000, 2_999, 0] {
            watched.session.go_back(secs(t)).unwrap();
            watched.look();
            assert_eq!(watched.state.as_ref().unwrap(), &direct_state(&[], t), "spacing {spacing}, budget {budget}, t={t}");
        }
    }
}

#[test]
fn going_back_to_a_time_after_shown_time_is_refused() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(25);
    watched.look();
    watched.session.go_back(secs(26)).unwrap();
    assert_eq!(watched.look().errors, vec![SessionError::NotInThePast { to: secs(26), shown: secs(25) }]);
    assert_eq!(watched.time(), secs(25), "and it carries on");
}

#[test]
fn going_back_before_init_is_an_error() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.go_back(SimTime::ZERO).unwrap();
    assert_eq!(watched.look().errors, vec![SessionError::Run(RunError::NotInitialised)]);
}

#[test]
fn reset_during_going_back_wins() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(COMMON_TIME);
    watched.look();
    watched.session.go_back(secs(100)).unwrap();
    watched.session.reset().unwrap();
    let seen = watched.look();
    assert!(!watched.state.as_ref().unwrap().initialised);
    assert_eq!(seen.errors, vec![]);
}

#[test]
fn commands_given_during_going_back_are_handled_in_order_after_it() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(COMMON_TIME);
    watched.look();
    watched.session.go_back(secs(100)).unwrap();
    watched.session.go_back(secs(50)).unwrap();
    watched.session.step_forward().unwrap();
    watched.look();
    assert!(watched.shown > secs(50), "it stepped on from the second one");
}

#[test]
fn going_back_gets_a_session_out_of_a_run_error() {
    let mut watched = Watched::new(fails_at_25);
    watched.session.start().unwrap();
    watched.at(30);
    assert_eq!(watched.look().statuses, vec![SessionStatus::Advancing, SessionStatus::Failed]);

    watched.session.go_back(secs(15)).unwrap();
    let seen = watched.look();
    assert_eq!(seen.statuses, vec![SessionStatus::Halted]);
    assert_eq!(watched.shown, secs(15));

    // The error is part of this model's future, so it comes again.
    watched.session.start().unwrap();
    watched.at(50);
    assert_eq!(watched.look().errors, vec![SessionError::Run(RunError::ObjectFailed { object_id: 0, time: secs(25) })]);
}

#[test]
fn start_is_still_refused_after_a_run_error_without_going_back() {
    let mut watched = Watched::new(fails_at_25);
    watched.session.start().unwrap();
    watched.at(30);
    watched.look();
    watched.session.start().unwrap();
    assert_eq!(watched.look().errors, vec![SessionError::ResetRequired]);
}

// ---------- Stepping forward ----------

#[test]
fn stepping_forward_shows_one_instant_and_stays_halted() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.step_forward().unwrap();
    let seen = watched.look();
    assert_eq!(seen.occurrences[0].kind, OccurrenceKind::RunInitialised, "the first step is Init");
    assert_eq!(seen.statuses, vec![]);

    let mut times = Vec::new();
    for _ in 0..3 {
        watched.session.step_forward().unwrap();
        let seen = watched.look();
        assert!(seen.occurrences.iter().all(|o| o.time == seen.occurrences[0].time), "one instant");
        times.push(seen.occurrences[0].time);
        assert_eq!(watched.shown, seen.occurrences[0].time);
    }
    assert_eq!(times, vec![secs(10), secs(20), secs(30)]);
}

#[test]
fn stepping_gives_the_same_occurrences_as_running() {
    let (expected, _) = direct(&[], 500);
    let mut watched = Watched::new(line_with_random_failures);
    let mut occurrences = Vec::new();
    while watched.shown < secs(500) {
        watched.session.step_forward().unwrap();
        occurrences.extend(watched.look_without_errors());
    }
    occurrences.retain(|o| o.time <= secs(500));
    assert_eq!(occurrences, expected);
}

#[test]
fn stepping_back_and_forward_again_is_exact() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.halt().unwrap();
    watched.session.go_back(secs(400)).unwrap();
    watched.look();
    watched.session.step_forward().unwrap();
    let forward = watched.look().occurrences;
    let expected_time = forward[0].time;
    assert!(expected_time > secs(400));

    let (all, _) = direct(&[], expected_time.as_secs() + 1);
    let expected: Vec<Occurrence> = all.into_iter().filter(|o| o.time == expected_time).collect();
    assert_eq!(forward, expected);
}

#[test]
fn stepping_forward_does_nothing_while_advancing() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.look();
    watched.session.step_forward().unwrap();
    assert!(watched.look().occurrences.is_empty());
    assert_eq!(watched.shown, SimTime::ZERO);
}

#[test]
fn stepping_forward_with_no_next_instant_does_nothing() {
    let mut watched = Watched::new(empty_model);
    watched.session.step_forward().unwrap();
    watched.look();
    watched.session.step_forward().unwrap();
    let seen = watched.look();
    assert!(seen.occurrences.is_empty());
    assert_eq!(seen.errors, vec![]);
}

#[test]
fn stepping_forward_into_a_run_error_reports_it() {
    let mut watched = Watched::new(fails_at_25);
    for _ in 0..3 {
        watched.session.step_forward().unwrap();
    }
    assert_eq!(watched.look().errors, vec![SessionError::Run(RunError::ObjectFailed { object_id: 0, time: secs(25) })]);
    assert_eq!(watched.shown, secs(25));
}

// ---------- Interventions ----------

#[test]
fn a_pause_takes_effect_at_shown_time_without_a_halt() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();

    watched.session.pause(STATION).unwrap();
    let seen = watched.look();
    assert_eq!(seen.statuses, vec![], "still advancing");
    let paused = Occurrence { time: secs(1_000), kind: OccurrenceKind::InterruptionBegan { object_id: STATION, cause: Interruption::Paused, profile: None } };
    assert!(seen.occurrences.contains(&paused), "{:?}", seen.occurrences);

    watched.at(1_100);
    watched.look();
    let state = watched.state_now();
    assert_eq!(state, direct_state(&[(1_000, Done::Pause(STATION))], 1_100));
}

#[test]
fn a_pause_while_halted_shows_at_once() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.session.halt().unwrap();
    watched.look();
    watched.session.pause(STATION).unwrap();
    let seen = watched.look();
    assert!(seen.occurrences.iter().any(|o| o.kind == OccurrenceKind::InterruptionBegan { object_id: STATION, cause: Interruption::Paused, profile: None }));
    assert_eq!(watched.shown, secs(1_000));
}

#[test]
fn the_same_seed_and_the_same_interventions_give_the_same_result() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    let mut occurrences = Vec::new();
    for (wall, act) in [(1_000, true), (1_500, false), (4_000, true), (4_200, false)] {
        watched.at(wall);
        occurrences.extend(watched.look_without_errors());
        if act {
            watched.session.pause(STATION).unwrap();
        } else {
            watched.session.resume(STATION).unwrap();
        }
    }
    watched.at(COMMON_TIME);
    occurrences.extend(watched.look_without_errors());
    let done = [(1_000, Done::Pause(STATION)), (1_500, Done::Resume(STATION)), (4_000, Done::Pause(STATION)), (4_200, Done::Resume(STATION))];
    let (expected, state) = direct(&done, COMMON_TIME);
    assert_eq!(occurrences.len(), expected.len());
    assert!(occurrences == expected);
    assert_eq!(watched.state_now(), state);
}

#[test]
fn replay_applies_an_intervention_it_passes() {
    // With checkpoints this far apart, the one to restore comes from before the pause.
    let settings = SessionSettings { checkpoint_spacing: 1_000_000, ..SessionSettings::default() };
    let mut watched = Watched::with_settings(line_with_random_failures, settings);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.at(5_000);
    watched.look();
    watched.session.go_back(secs(3_000)).unwrap();
    watched.look();
    assert_eq!(watched.state.as_ref().unwrap(), &direct_state(&[(1_000, Done::Pause(STATION))], 3_000));
}

#[test]
fn going_back_behind_an_intervention_removes_it() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.at(2_000);
    watched.look();
    watched.session.go_back(secs(500)).unwrap();
    watched.look();
    watched.session.start().unwrap();
    watched.at(3_000);
    watched.look();
    // Start counts from its own wall time, so shown time went from 500 by 1,000 more.
    assert_eq!(watched.state_now(), direct_state(&[], 1_500), "as if it had never been paused");
}

#[test]
fn pausing_what_is_already_paused_does_nothing() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.at(1_100);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.session.resume(STATION).unwrap();
    watched.session.resume(STATION).unwrap();
    assert_eq!(watched.look().errors, vec![]);
    let done = [(1_000, Done::Pause(STATION)), (1_100, Done::Resume(STATION))];
    assert_eq!(watched.state_now(), direct_state(&done, 1_100));
}

#[test]
fn every_object_can_be_paused_and_only_an_unknown_one_is_refused() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.look();
    watched.session.pause(0).unwrap();
    watched.session.pause(2).unwrap();
    watched.session.resume(0).unwrap();
    watched.session.pause(99).unwrap();
    assert_eq!(watched.look().errors, vec![SessionError::Run(RunError::UnknownObject(99))]);
}

#[test]
fn a_process_time_change_takes_effect_at_shown_time_and_replays() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.set_process_time(STATION, secs(3)).unwrap();
    watched.at(2_000);
    watched.look_without_errors();
    let done = [(1_000, Done::SetProcessTime(STATION, secs(3)))];
    assert_eq!(watched.state_now(), direct_state(&done, 2_000));

    // Going back past the change replays it from the log.
    watched.session.go_back(secs(1_500)).unwrap();
    watched.look_without_errors();
    assert_eq!(watched.state_now(), direct_state(&done, 1_500));

    // Going back before it removes it.
    watched.session.go_back(secs(500)).unwrap();
    watched.look_without_errors();
    assert_eq!(watched.state_now(), direct_state(&[], 500));
}

#[test]
fn a_stop_by_hand_takes_effect_at_shown_time_and_replays() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.stop_object(STATION).unwrap();
    let seen = watched.look();
    let forced = Occurrence { time: secs(1_000), kind: OccurrenceKind::InterruptionBegan { object_id: STATION, cause: Interruption::Stopped, profile: None } };
    assert!(seen.occurrences.contains(&forced), "{:?}", seen.occurrences);
    watched.at(1_500);
    watched.look();
    watched.session.end_stop(STATION).unwrap();
    watched.at(2_000);
    watched.look_without_errors();
    let done = [(1_000, Done::Stop(STATION)), (1_500, Done::EndStop(STATION))];
    assert_eq!(watched.state_now(), direct_state(&done, 2_000));

    watched.session.go_back(secs(1_200)).unwrap();
    watched.look_without_errors();
    assert_eq!(watched.state_now(), direct_state(&done[..1], 1_200));
}

#[test]
fn stopping_what_is_already_stopped_does_nothing_in_a_session() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.end_stop(STATION).unwrap();
    watched.session.stop_object(STATION).unwrap();
    watched.session.stop_object(STATION).unwrap();
    watched.at(1_100);
    watched.look_without_errors();
    assert_eq!(watched.state_now(), direct_state(&[(1_000, Done::Stop(STATION))], 1_100));
}

#[test]
fn every_object_can_be_stopped_by_hand_and_only_an_unknown_one_is_refused() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.look();
    watched.session.stop_object(0).unwrap();
    watched.session.end_stop(2).unwrap();
    watched.session.stop_object(99).unwrap();
    assert_eq!(watched.look().errors, vec![SessionError::Run(RunError::UnknownObject(99))]);
}

#[test]
fn only_a_station_has_a_process_time_to_change_in_a_session() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.look();
    watched.session.set_process_time(0, secs(3)).unwrap();
    watched.session.set_process_time(2, secs(3)).unwrap();
    watched.session.set_process_time(99, secs(3)).unwrap();
    assert_eq!(
        watched.look().errors,
        vec![SessionError::NotAStation(0), SessionError::NotAStation(2), SessionError::Run(RunError::UnknownObject(99))]
    );
}

// ---------- Objects' own attributes ----------

/// The line whose Station has a limit of 5 and a colour, `blue`.
fn line_with_attributes() -> SimulationRun {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let station = model.add_station(secs(8), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let drain = model.add_drain();
    model.connect(source, station);
    model.connect(station, drain);
    model.set_texts(vec!["blue".to_string()]);
    model.set_object_attributes(station, vec![(0, 5.0), (1, 0.0)]);
    model.build(7)
}

#[test]
fn an_objects_own_attribute_is_changed_and_going_back_undoes_it() {
    let mut watched = Watched::new(line_with_attributes);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.set_object_value(STATION, 0, 9.0.into()).unwrap();
    watched.at(1_100);
    watched.look_without_errors();
    watched.session.set_object_value(STATION, 1, "red".into()).unwrap();
    watched.at(1_200);
    watched.look_without_errors();
    let state = watched.state_now();
    assert_eq!((state.object_attributes[0].values.clone(), state.added_texts), (vec![(0, 9.0), (1, 1.0)], vec!["red".to_string()]));
    // Back between the two, the first stays; before both, neither.
    watched.session.go_back(secs(1_050)).unwrap();
    watched.look_without_errors();
    let state = watched.state_now();
    assert_eq!((state.object_attributes[0].values.clone(), state.added_texts), (vec![(0, 9.0), (1, 0.0)], Vec::new()));
    watched.session.go_back(secs(500)).unwrap();
    watched.look_without_errors();
    assert_eq!(watched.state_now().object_attributes[0].values, [(0, 5.0), (1, 0.0)]);
}

#[test]
fn an_attribute_an_object_lacks_or_a_value_it_cant_have_is_refused_in_a_session() {
    let mut watched = Watched::new(line_with_attributes);
    watched.session.start().unwrap();
    watched.look();
    watched.session.set_object_value(0, 0, 1.0.into()).unwrap();
    watched.session.set_object_value(STATION, 0, f64::NAN.into()).unwrap();
    watched.session.set_object_value(99, 0, 1.0.into()).unwrap();
    let refused = [RunError::NoAttribute { object: 0, attribute: 0 }, RunError::BadValue { object: STATION, attribute: 0 }, RunError::UnknownObject(99)];
    assert_eq!(watched.look().errors, refused.map(SessionError::Run));
}

#[test]
fn reset_puts_an_objects_own_attribute_back_or_keeps_it() {
    for keep in [false, true] {
        let mut watched = Watched::new(line_with_attributes);
        watched.session.set_reset_keeps_changes(keep).unwrap();
        watched.session.start().unwrap();
        watched.at(1_000);
        watched.look();
        watched.session.set_object_value(STATION, 0, 9.0.into()).unwrap();
        watched.session.set_object_value(STATION, 0, 7.0.into()).unwrap();
        watched.session.set_object_value(STATION, 1, "red".into()).unwrap();
        watched.at(1_100);
        watched.look_without_errors();
        watched.session.reset().unwrap();
        watched.look_without_errors();
        let expected = if keep { [(0, 7.0), (1, 1.0)] } else { [(0, 5.0), (1, 0.0)] };
        assert_eq!(watched.state.as_ref().unwrap().object_attributes[0].values, expected);
    }
}

// ---------- Reset keeping changes ----------

#[test]
fn reset_returns_to_the_configured_process_time_by_default() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.set_process_time(STATION, secs(3)).unwrap();
    watched.at(1_100);
    watched.look_without_errors();
    watched.session.reset().unwrap();
    watched.look_without_errors();
    assert_eq!(watched.state.as_ref().unwrap().objects[STATION as usize].process_time, Some(secs(8)));
}

#[test]
fn reset_can_keep_a_changed_process_time_and_drops_the_rest() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.set_reset_keeps_changes(true).unwrap();
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.set_process_time(STATION, secs(3)).unwrap();
    watched.session.pause(STATION).unwrap();
    watched.session.stop_object(STATION).unwrap();
    watched.at(1_100);
    watched.look_without_errors();
    watched.session.reset().unwrap();
    watched.look_without_errors();
    let state = watched.state.clone().unwrap();
    assert_eq!(state.time, SimTime::ZERO);
    let station = &state.objects[STATION as usize];
    assert_eq!((station.process_time, station.configured_process_time), (Some(secs(3)), Some(secs(3))));
    assert_eq!(station.interruptions, vec![]);

    // A second Reset with the setting off keeps the new default.
    watched.session.set_reset_keeps_changes(false).unwrap();
    watched.session.start().unwrap();
    watched.at(1_200);
    watched.look_without_errors();
    watched.session.reset().unwrap();
    watched.look_without_errors();
    assert_eq!(watched.state.as_ref().unwrap().objects[STATION as usize].process_time, Some(secs(3)));
}

#[test]
fn a_change_dropped_by_going_back_is_not_kept() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.set_reset_keeps_changes(true).unwrap();
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.set_process_time(STATION, secs(3)).unwrap();
    watched.at(1_100);
    watched.look_without_errors();
    watched.session.go_back(secs(500)).unwrap();
    watched.session.reset().unwrap();
    watched.look_without_errors();
    assert_eq!(watched.state.as_ref().unwrap().objects[STATION as usize].process_time, Some(secs(8)));
}

// ---------- Stepping back ----------

#[test]
fn stepping_back_goes_to_the_instant_before_the_one_shown() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(600);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.halt().unwrap();
    watched.look_without_errors();
    let done = [(600, Done::Pause(STATION))];
    let instants = instants_until(&done, 1_000);
    // The last instant at or before shown time is the one on screen, so the first step goes to
    // the one before it.
    for &expected in instants.iter().rev().skip(1).take(8) {
        watched.session.step_back().unwrap();
        watched.look_without_errors();
        assert_eq!(watched.shown, expected);
        assert_eq!(watched.state.clone().unwrap(), direct_at(&done, expected).1, "after stepping back to {expected}");
    }
}

#[test]
fn stepping_back_from_a_checkpoint_uses_an_earlier_one() {
    // A session computes in slices of 1,000 events and checks for a checkpoint after each, so
    // with a spacing that small, one lands at the end of every slice. Going back to where the
    // first slice ended puts shown time on a checkpoint, from which no earlier instant can be
    // seen, so stepping back has to use Init's.
    let mut direct_run = line_with_random_failures();
    direct_run.init().unwrap();
    direct_run.advance_events(1_000).unwrap();
    let checkpoint_time = direct_run.time();
    let after = checkpoint_time.as_secs() + 1_000;

    let settings = SessionSettings { checkpoint_spacing: 1, ..SessionSettings::default() };
    let mut watched = Watched::with_settings(line_with_random_failures, settings);
    watched.session.start().unwrap();
    watched.at(after);
    watched.session.halt().unwrap();
    watched.look_without_errors();
    watched.session.go_back(checkpoint_time).unwrap();
    watched.look_without_errors();

    let instants: Vec<SimTime> = instants_until(&[], after).into_iter().filter(|&t| t <= checkpoint_time).collect();
    for &expected in instants.iter().rev().skip(1).take(3) {
        watched.session.step_back().unwrap();
        watched.look_without_errors();
        assert_eq!(watched.shown, expected);
        assert_eq!(watched.state.clone().unwrap(), direct_at(&[], expected).1);
    }
}

#[test]
fn stepping_back_while_advancing_halts() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(500);
    watched.look();
    watched.session.step_back().unwrap();
    let seen = watched.look();
    assert_eq!(seen.statuses, vec![SessionStatus::Halted]);
    assert!(watched.shown < secs(500));
}

#[test]
fn locating_a_step_back_says_where_it_would_go_and_moves_nothing() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(600);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.halt().unwrap();
    watched.look_without_errors();
    let done = [(600, Done::Pause(STATION))];
    let instants = instants_until(&done, 1_000);
    for &expected in instants.iter().rev().skip(1).take(8) {
        let shown = watched.shown;
        watched.session.locate_step_back().unwrap();
        let seen = watched.look();
        assert_eq!(seen.errors, vec![]);
        assert_eq!(seen.step_back_targets, vec![(shown, Some(expected))]);
        assert_eq!((seen.states, watched.shown), (0, shown), "locating moves nothing");
        watched.session.step_back().unwrap();
        watched.look_without_errors();
        assert_eq!(watched.shown, expected, "stepping back goes where it was located");
    }
}

#[test]
fn locating_a_step_back_from_the_first_instant_finds_nowhere_to_go() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.session.halt().unwrap();
    watched.look();
    watched.session.locate_step_back().unwrap();
    assert_eq!(watched.look().step_back_targets, vec![(SimTime::ZERO, None)]);
}

#[test]
fn locating_a_step_back_before_init_is_an_error() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.locate_step_back().unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![SessionError::Run(RunError::NotInitialised)]);
    assert_eq!(seen.step_back_targets, vec![]);
}

#[test]
fn stepping_back_from_the_first_instant_does_nothing() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.session.halt().unwrap();
    watched.look();
    watched.session.step_back().unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!(watched.shown, SimTime::ZERO);
}

#[test]
fn an_intervention_before_init_or_after_a_run_error_is_refused() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.clear_statistics().unwrap();
    assert_eq!(watched.look().errors, vec![SessionError::Run(RunError::NotInitialised)]);

    let mut watched = Watched::new(fails_at_25);
    watched.session.start().unwrap();
    watched.at(30);
    watched.look();
    watched.session.clear_statistics().unwrap();
    assert_eq!(watched.look().errors, vec![SessionError::ResetRequired]);
}

#[test]
fn reset_removes_interventions() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.look();
    watched.session.reset().unwrap();
    watched.at(1_001);
    watched.session.start().unwrap();
    watched.at(1_501);
    watched.look();
    assert_eq!(watched.state_now(), direct_state(&[], 500));
}

#[test]
fn a_warm_up_is_remembered_like_an_intervention() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.clear_statistics().unwrap();
    watched.at(3_000);
    watched.look();
    assert_eq!(watched.state_now(), direct_state(&[(1_000, Done::Clear)], 3_000));
    assert_eq!(watched.state.as_ref().unwrap().statistics_since, secs(1_000));

    // Going back to after it keeps it, and going back behind it removes it.
    watched.session.go_back(secs(2_000)).unwrap();
    watched.look();
    assert_eq!(watched.state.as_ref().unwrap(), &direct_state(&[(1_000, Done::Clear)], 2_000));
    watched.session.go_back(secs(500)).unwrap();
    watched.look();
    assert_eq!(watched.state.as_ref().unwrap().statistics_since, SimTime::ZERO);
    assert_eq!(watched.state.as_ref().unwrap(), &direct_state(&[], 500));
}

// ---------- Time modes ----------

/// Source (one MU every 1,000s) -> Drain, for gaps long enough to skip.
fn slow_source() -> SimulationRun {
    source_every(secs(1_000)).build(0)
}

const SKIPPING: TimeMode = TimeMode::Skipping { longest_gap: Duration::from_secs(1) };

#[test]
fn skipping_keeps_a_long_gap_to_the_longest_allowed() {
    let settings = SessionSettings { time_mode: SKIPPING, ..SessionSettings::default() };
    let mut watched = Watched::with_settings(slow_source, settings);
    watched.session.start().unwrap();
    watched.look();
    assert_eq!(watched.shown, secs(999), "it has jumped to 1s before the next instant");
    // At speed 1 this gap would take 1,000s. It takes 1s, and shown time jumps over the rest.
    watched.at(1);
    let seen = watched.look();
    assert!(seen.occurrences.iter().any(|o| o.time == secs(1_000)), "{:?}", seen.occurrences);
    assert_eq!(watched.shown, secs(1_999), "and over the next gap as soon as that instant is out");
    watched.at(2);
    assert!(watched.look().occurrences.iter().any(|o| o.time == secs(2_000)));
}

#[test]
fn skipping_starts_with_a_longest_gap_of_a_quarter_of_a_second() {
    assert_eq!(TimeMode::SKIPPING, TimeMode::Skipping { longest_gap: Duration::from_millis(250) });
}

#[test]
fn skipping_leaves_short_gaps_at_the_speed() {
    let settings = SessionSettings { time_mode: SKIPPING, ..SessionSettings::default() };
    let mut watched = Watched::with_settings(source_into_drain, settings);
    watched.session.set_speed(100.0).unwrap();
    watched.session.start().unwrap();
    watched.look();
    // A 10s gap takes 0.1s at this speed, under the longest allowed, so it keeps its proportion.
    watched.clock.set(Duration::from_millis(50));
    watched.look();
    assert_eq!(watched.shown, secs(5));
    watched.clock.set(Duration::from_millis(100));
    let seen = watched.look();
    assert_eq!(watched.shown, secs(10));
    assert!(seen.occurrences.iter().any(|o| o.time == secs(10)));
}

#[test]
fn the_time_mode_can_change_at_any_time() {
    let mut watched = Watched::new(slow_source);
    watched.session.start().unwrap();
    watched.at(100);
    assert_eq!(watched.time(), secs(100));
    watched.session.set_time_mode(SKIPPING).unwrap();
    watched.at(101);
    assert_eq!(watched.time(), secs(1_999));
    watched.session.set_time_mode(TimeMode::Continuous).unwrap();
    watched.at(151);
    assert_eq!(watched.time(), secs(2_049), "back to the speed, with no more jumps");
}

#[test]
fn the_time_mode_changes_no_results() {
    let settings = SessionSettings { time_mode: TimeMode::Skipping { longest_gap: Duration::from_millis(1) }, ..SessionSettings::default() };
    let mut watched = Watched::with_settings(line_with_random_failures, settings);
    let mut occurrences = Vec::new();
    watched.session.start().unwrap();
    for wall in 1..=100_000 {
        if watched.shown >= secs(COMMON_TIME) {
            break;
        }
        watched.at(wall);
        occurrences.extend(watched.look_without_errors());
    }
    assert!(watched.shown >= secs(COMMON_TIME));
    occurrences.retain(|o| o.time <= secs(COMMON_TIME));
    assert_eq!(occurrences, expected_occurrences());
}

// ---------- What it takes to rebuild the picture ----------

/// What a UI needs to draw an object, which the picture rebuilds from one full state and
/// occurrences.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    contents: Vec<u32>,
    process: crabsim::ProcessState,
    interruptions: Vec<ActiveInterruption>,
    remaining: Option<SimTime>,
    successors: Vec<u32>,
}

/// Which interruption a picture test switches on and off.
#[derive(Clone, Copy)]
enum Toggle {
    Pause,
    Stopped,
}

/// Plays a session through `steps`, with the picture fed from everything it reports but the
/// states asked for here, and compares the picture with the run's own state at each step.
/// Each action switches `toggle` on or off in turn.
fn assert_picture_rebuilds(build: fn() -> SimulationRun, steps: &[u64], actions: &[(u64, u32)], toggle: Toggle) {
    let mut watched = Watched::new(build);
    watched.session.start().unwrap();
    watched.look();
    assert!(watched.picture.has_state(), "the picture takes the state from Init");
    watched.picture_takes_states = false;

    let mut compared = 0;
    let mut pending = actions.iter();
    let mut paused = false;
    let mut next_action = pending.next();
    for &step in steps {
        while let Some(&(at, id)) = next_action.filter(|(at, _)| *at <= step) {
            watched.at(at);
            watched.look();
            match (toggle, paused) {
                (Toggle::Pause, false) => watched.session.pause(id).unwrap(),
                (Toggle::Pause, true) => watched.session.resume(id).unwrap(),
                (Toggle::Stopped, false) => watched.session.stop_object(id).unwrap(),
                (Toggle::Stopped, true) => watched.session.end_stop(id).unwrap(),
            }
            paused = !paused;
            next_action = pending.next();
        }
        watched.at(step);
        watched.look();
        let now = secs(step);
        assert_eq!(watched.picture.shown(), now);
        let pictured: Vec<(u32, crabsim::ObjectKind, Drawn)> = watched
            .picture
            .objects()
            .iter()
            .map(|object| {
                let drawn = Drawn {
                    contents: object.contents().to_vec(),
                    process: object.process(),
                    interruptions: object.interruptions(),
                    remaining: object.remaining(now),
                    successors: object.successors().to_vec(),
                };
                (object.id(), object.kind(), drawn)
            })
            .collect();
        let state = watched.state_now();
        assert_eq!(state.time, now);
        assert_eq!(pictured.len(), state.objects.len());
        for ((id, kind, drawn), own) in pictured.into_iter().zip(&state.objects) {
            let expected = Drawn {
                contents: own.contents.clone(),
                process: own.process.clone(),
                interruptions: own.interruptions.clone(),
                remaining: own.remaining,
                successors: own.successors.clone(),
            };
            assert_eq!((id, kind), (own.id, own.kind));
            assert_eq!(drawn, expected, "object {} at t={step}", own.id);
            compared += 1;
        }
    }
    assert!(compared >= steps.len());
}

#[test]
fn the_picture_rebuilds_from_occurrences_with_random_failures() {
    assert_picture_rebuilds(line_with_random_failures, &[1, 9, 10, 18, 77, 500, 1_234, 5_000, 12_345, 20_000], &[], Toggle::Pause);
}

#[test]
fn the_picture_rebuilds_from_occurrences_with_pauses_overlapping_failures() {
    assert_picture_rebuilds(
        line_with_random_failures,
        &[100, 300, 700, 1_000, 1_001, 2_500, 4_000, 8_000],
        &[(200, STATION), (250, STATION), (600, STATION), (1_500, STATION), (3_000, STATION), (6_000, STATION)],
        Toggle::Pause,
    );
}

#[test]
fn the_picture_rebuilds_from_occurrences_with_stops_by_hand_overlapping_random_ones() {
    assert_picture_rebuilds(
        line_with_random_failures,
        &[100, 300, 700, 1_000, 1_001, 2_500, 4_000, 8_000],
        &[(200, STATION), (250, STATION), (600, STATION), (1_500, STATION), (3_000, STATION), (6_000, STATION)],
        Toggle::Stopped,
    );
}

/// Source every 10 s -> Station of 8 s that never fails -> Drain.
fn reliable_line() -> SimulationRun {
    let mut model = ModelDescription::new();
    let src = model.add_source(secs(10));
    let st = model.add_station(secs(8), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let dr = model.add_drain();
    model.connect(src, st);
    model.connect(st, dr);
    model.build(0)
}

#[test]
fn a_picture_taken_while_interruptions_overlap_keeps_them_all() {
    // Going back lands where a stop by hand and a pause overlap. The state reports the
    // failure as its stop, but the picture must know about the pause too.
    let mut watched = Watched::new(reliable_line);
    watched.session.start().unwrap();
    watched.at(100);
    watched.look();
    watched.session.stop_object(STATION).unwrap();
    watched.at(110);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.at(130);
    watched.look();
    watched.session.halt().unwrap();
    watched.session.go_back(secs(120)).unwrap();
    watched.look_without_errors();
    // The picture now comes from a full state, which still says when each began.
    assert_eq!(
        watched.picture.object(STATION).unwrap().interruptions(),
        vec![
            ActiveInterruption { cause: Interruption::Stopped, since: secs(100) },
            ActiveInterruption { cause: Interruption::Paused, since: secs(110) },
        ]
    );

    watched.session.end_stop(STATION).unwrap();
    watched.look_without_errors();
    let pictured = watched.picture.object(STATION).unwrap().interrupted();
    assert_eq!(pictured, Some(Interruption::Paused));
    assert_eq!(watched.state_now().objects[STATION as usize].interrupted, Some(Interruption::Paused));
}

/// A blocking model: Source -> slow Station -> slower Station -> Drain, all with failures.
fn blocking_line() -> SimulationRun {
    let failures = FailureProfile::new(0.8, Distribution::ERLANG { mean: 20_000.0, k: 2 }, 0);
    let mut model = ModelDescription::new();
    let src = model.add_source(secs(2));
    let a = model.add_station(secs(5), failures.clone());
    let b = model.add_station(secs(9), failures);
    let dr = model.add_drain();
    model.connect(src, a);
    model.connect(a, b);
    model.connect(b, dr);
    model.build(11)
}

#[test]
fn the_picture_rebuilds_from_occurrences_with_blocking() {
    assert_picture_rebuilds(blocking_line, &[1, 2, 5, 11, 40, 333, 1_000, 2_500, 7_777], &[], Toggle::Pause);
}

/// Source -> a small last in, first out Buffer -> Station -> a Buffer with a dwelling time, which
/// starts with two MUs -> a slow Station with failures -> an unlimited Buffer where MUs only
/// dwell -> Drain. The first two Buffers fill and block, and the last is holding or empty.
fn buffered_line() -> SimulationRun {
    let failures = FailureProfile::new(0.8, Distribution::ERLANG { mean: 20_000.0, k: 2 }, 0);
    let mut model = ModelDescription::new();
    let src = model.add_source(secs(2));
    let stack = model.add_buffer(crabsim::Capacity::Limited(3));
    model.set_exit_strategy(stack, crabsim::ExitStrategy::LastInFirstOut);
    let a = model.add_station(secs(3), failures.clone());
    let cooling = model.add_buffer(crabsim::Capacity::Limited(4));
    model.set_dwelling_time(cooling, secs(6));
    model.set_starting_mus(cooling, &[1, 2]);
    let b = model.add_station(secs(4), failures);
    let resting = model.add_buffer(crabsim::Capacity::Unlimited);
    model.set_dwelling_time(resting, secs(3));
    let dr = model.add_drain();
    for (from, to) in [(src, stack), (stack, a), (a, cooling), (cooling, b), (b, resting), (resting, dr)] {
        model.connect(from, to);
    }
    model.build(5)
}

#[test]
fn the_picture_rebuilds_from_occurrences_with_buffers() {
    assert_picture_rebuilds(buffered_line, &[1, 2, 6, 7, 11, 40, 333, 1_000, 2_500, 7_777], &[], Toggle::Pause);
}

#[test]
fn the_picture_rebuilds_from_occurrences_on_the_demo_model() {
    // Branches, several predecessors and a Station that often blocks, paused along the way.
    assert_picture_rebuilds(
        || crabsim::demo::build_model(3),
        &[1, 7, 60, 301, 1_000, 3_600, 3_601, 10_000, 40_000],
        &[(500, 3), (900, 3), (3_000, 3), (20_000, 3)],
        Toggle::Pause,
    );
}

#[test]
fn a_checkpoint_knows_which_interventions_it_already_holds() {
    // Checkpoints land well after the warm-up, so going back from one of those must not clear
    // statistics again. A slice is about 3,000 simulated seconds on this model.
    let settings = SessionSettings { checkpoint_spacing: 300, ..SessionSettings::default() };
    let mut watched = Watched::with_settings(line_with_random_failures, settings);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.clear_statistics().unwrap();
    watched.at(20_000);
    watched.look();
    watched.session.go_back(secs(15_000)).unwrap();
    watched.look();
    let state = watched.state.as_ref().unwrap();
    assert_eq!(state, &direct_state(&[(1_000, Done::Clear)], 15_000));
    assert_eq!(state.statistics_since, secs(1_000));
}

#[test]
fn going_back_to_the_very_time_of_an_intervention_keeps_it() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.pause(STATION).unwrap();
    watched.at(1_500);
    watched.look();
    watched.session.go_back(secs(1_000)).unwrap();
    watched.look();
    assert_eq!(watched.state.as_ref().unwrap(), &direct_state(&[(1_000, Done::Pause(STATION))], 1_000));
    assert_eq!(object_stop(watched.state.as_ref().unwrap()), Some(Interruption::Paused));
}

fn object_stop(state: &RunState) -> Option<Interruption> {
    state.objects.iter().find(|o| o.id == STATION).unwrap().interrupted
}

// ---------- End time ----------

/// The state a headless run of the same model has at `t`, for comparing.
fn headless_at(build: fn() -> SimulationRun, t: SimTime) -> RunState {
    let mut run = build();
    run.init().unwrap();
    run.advance_to(t).unwrap();
    run.state()
}

/// A session on `build` with `end` set, started, and given far more wall time than it needs.
fn run_to_the_end(build: fn() -> SimulationRun, end: SimTime, speed: f64, mode: TimeMode) -> Watched {
    let mut watched = Watched::with_settings(build, SessionSettings { time_mode: mode, ..SessionSettings::default() });
    watched.session.set_speed(speed).unwrap();
    watched.session.set_end_time(Some(end)).unwrap();
    watched.session.start().unwrap();
    watched.at(1_000_000);
    watched
}

#[test]
fn the_run_halts_exactly_at_the_end_time_with_everything_at_it_done() {
    // Events every 10 s, so 30 s falls on an instant and 35 s between two.
    for end in [secs(30), secs(35)] {
        let mut watched = run_to_the_end(source_into_drain, end, 1.0, TimeMode::Continuous);
        let seen = watched.look();
        assert_eq!(seen.errors, vec![]);
        assert_eq!(watched.shown, end, "shown time stops exactly at the end time");
        assert_eq!(seen.statuses, vec![SessionStatus::Advancing, SessionStatus::ReachedEnd]);
        assert!(seen.occurrences.iter().all(|o| o.time <= end), "nothing after the end time is released");
        assert_eq!(watched.state_now(), headless_at(source_into_drain, end), "every event at the end time is done, and none after");
    }
}

#[test]
fn the_end_time_is_reached_exactly_at_every_speed_and_in_either_time_mode() {
    let end = secs(5_000);
    let expected = headless_at(line_with_random_failures, end);
    for speed in [1.0, 60.0, 1_000_000.0] {
        for mode in [TimeMode::Continuous, TimeMode::SKIPPING] {
            let mut watched = run_to_the_end(line_with_random_failures, end, speed, mode);
            let seen = watched.look();
            assert_eq!(seen.errors, vec![], "at {speed}x in {mode:?}");
            assert_eq!(watched.shown, end, "at {speed}x in {mode:?}");
            assert_eq!(seen.statuses.last(), Some(&SessionStatus::ReachedEnd), "at {speed}x in {mode:?}");
            assert_eq!(watched.state_now(), expected, "at {speed}x in {mode:?}");
        }
    }
}

#[test]
fn start_and_step_forward_at_the_end_time_are_refused() {
    let mut watched = run_to_the_end(source_into_drain, secs(35), 1.0, TimeMode::Continuous);
    watched.look();
    watched.session.start().unwrap();
    watched.session.step_forward().unwrap();
    watched.at(2_000_000);
    let seen = watched.look();
    assert_eq!(seen.errors, vec![SessionError::AtEndTime(secs(35)), SessionError::AtEndTime(secs(35))]);
    assert_eq!(seen.occurrences, vec![]);
    assert_eq!(watched.shown, secs(35));
}

#[test]
fn stepping_forward_goes_no_further_than_the_end_time() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.set_end_time(Some(secs(35))).unwrap();
    watched.session.start().unwrap();
    watched.at(30);
    watched.session.halt().unwrap();
    assert_eq!(watched.time(), secs(30));
    // The next instant is at 40 s, past the end time, so a step goes to the end time.
    watched.session.step_forward().unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!(seen.occurrences, vec![]);
    assert_eq!(watched.shown, secs(35));
    assert_eq!(seen.statuses, vec![SessionStatus::ReachedEnd]);

    // The same when the session has already computed past an end time set later.
    let mut watched = Watched::new(source_into_drain);
    watched.session.start().unwrap();
    watched.at(30);
    watched.session.halt().unwrap();
    assert_eq!(watched.time(), secs(30));
    watched.session.set_end_time(Some(secs(35))).unwrap();
    watched.session.step_forward().unwrap();
    let seen = watched.look();
    assert_eq!((seen.errors, seen.occurrences), (vec![], vec![]));
    assert_eq!(watched.shown, secs(35), "the instant at 40 s was computed, but isn't shown");
}

#[test]
fn moving_the_end_time_later_or_clearing_it_lets_the_run_go_on() {
    let mut watched = run_to_the_end(source_into_drain, secs(35), 1.0, TimeMode::Continuous);
    watched.look();
    watched.session.set_end_time(Some(secs(65))).unwrap();
    let seen = watched.look();
    assert_eq!(seen.statuses, vec![SessionStatus::Halted], "no longer at the end time");
    watched.session.start().unwrap();
    watched.at(3_000_000);
    assert_eq!(watched.time(), secs(65));
    assert_eq!(watched.state_now(), headless_at(source_into_drain, secs(65)));

    watched.session.set_end_time(None).unwrap();
    watched.session.start().unwrap();
    watched.at(3_000_100);
    assert_eq!(watched.time(), secs(165), "with no end time, the clock alone decides");
}

#[test]
fn an_end_time_not_after_shown_time_is_refused() {
    let mut watched = Watched::new(source_into_drain);
    watched.session.set_end_time(Some(SimTime::ZERO)).unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![SessionError::EndNotAhead { end: SimTime::ZERO, shown: SimTime::ZERO }]);

    watched.session.start().unwrap();
    watched.at(50);
    watched.session.halt().unwrap();
    assert_eq!(watched.time(), secs(50));
    for end in [secs(40), secs(50)] {
        watched.session.set_end_time(Some(end)).unwrap();
        let seen = watched.look();
        assert_eq!(seen.errors, vec![SessionError::EndNotAhead { end, shown: secs(50) }]);
    }
    // A refused end time changes nothing: the run still goes on past 50.
    watched.session.start().unwrap();
    watched.at(80);
    assert_eq!(watched.time(), secs(80));
}

#[test]
fn reset_and_going_back_keep_the_end_time() {
    let mut watched = run_to_the_end(source_into_drain, secs(35), 1.0, TimeMode::Continuous);
    watched.look();
    watched.session.reset().unwrap();
    watched.session.start().unwrap();
    watched.at(2_000_000);
    assert_eq!(watched.time(), secs(35), "Reset keeps the end time");

    watched.session.go_back(secs(10)).unwrap();
    assert_eq!(watched.time(), secs(10));
    watched.session.start().unwrap();
    watched.at(3_000_000);
    assert_eq!(watched.time(), secs(35), "going back keeps the end time");
}

#[test]
fn an_end_time_before_what_was_computed_ahead_still_stops_the_run_there() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(10);
    assert_eq!(watched.time(), secs(10));
    // The session has computed well past 10 s by now. An end time inside that stops it there.
    watched.session.set_end_time(Some(secs(25))).unwrap();
    watched.at(1_000);
    assert_eq!(watched.time(), secs(25));
    assert_eq!(watched.state_now(), headless_at(line_with_random_failures, secs(25)));

    // What was computed beyond it is released once the end moves on, and nothing is lost.
    watched.session.set_end_time(Some(secs(4_000))).unwrap();
    watched.session.start().unwrap();
    watched.at(100_000);
    assert_eq!(watched.time(), secs(4_000));
    assert_eq!(watched.state_now(), headless_at(line_with_random_failures, secs(4_000)));
}

// ---------- Without animation, and going to a later time ----------

/// A session on `build` with animation off.
fn without_animation(build: fn() -> SimulationRun) -> Watched {
    let watched = Watched::new(build);
    watched.session.set_animation(false).unwrap();
    watched
}

#[test]
fn without_animation_a_run_reaches_its_end_time_with_no_wall_time_and_the_same_result() {
    let end = secs(50_000);
    let mut watched = without_animation(line_with_random_failures);
    watched.session.set_end_time(Some(end)).unwrap();
    watched.session.start().unwrap();
    // The clock never moves: animated, at speed 1, nothing would happen.
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert!(seen.occurrences.iter().all(|o| o.time == SimTime::ZERO), "nothing after Init is recorded or sent");
    assert_eq!(seen.statuses, vec![SessionStatus::Advancing, SessionStatus::ReachedEnd]);
    assert_eq!(watched.shown, end);
    let expected = headless_at(line_with_random_failures, end);
    assert_eq!(watched.state.clone(), Some(expected.clone()), "the last state sent is the one at the end");
    assert_eq!(watched.state_now(), expected);
}

#[test]
fn halting_a_run_without_animation_leaves_it_at_a_whole_instant() {
    let mut watched = without_animation(line_with_random_failures);
    watched.session.start().unwrap();
    wait_for_output(&watched.session, |output| matches!(output, SessionOutput::State(state) if state.time > secs(1_000)).then_some(()));
    watched.session.halt().unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!(seen.statuses.last(), Some(&SessionStatus::Halted));
    let shown = watched.shown;
    assert!(shown > secs(1_000));
    assert_eq!(watched.state_now(), headless_at(line_with_random_failures, shown), "everything at shown time is done, and nothing after");
}

#[test]
fn going_back_and_stepping_after_a_run_without_animation_work_as_after_one_with_it() {
    let mut watched = without_animation(line_with_random_failures);
    watched.session.set_end_time(Some(secs(50_000))).unwrap();
    watched.session.start().unwrap();
    watched.look();
    watched.session.go_back(secs(20_000)).unwrap();
    assert_eq!(watched.time(), secs(20_000));
    assert_eq!(watched.state_now(), headless_at(line_with_random_failures, secs(20_000)));
    watched.session.step_forward().unwrap();
    let seen = watched.look();
    assert!(!seen.occurrences.is_empty(), "a step records again");
    let ahead = watched.shown;
    assert!(ahead > secs(20_000));
    watched.session.step_back().unwrap();
    assert!(watched.time() < ahead);
}

#[test]
fn going_to_a_later_time_halts_there_animated_at_the_speed_or_at_once_without_animation() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.set_speed(10.0).unwrap();
    watched.session.go_to(secs(300)).unwrap();
    watched.at(10);
    assert_eq!(watched.time(), secs(100), "animated, it takes as long as the speed says");
    watched.at(60);
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!(watched.shown, secs(300), "and halts at the time gone to");
    assert_eq!(seen.statuses, vec![SessionStatus::Halted], "halted, not at an end time");
    assert!(!seen.occurrences.is_empty());
    assert_eq!(watched.state_now(), headless_at(line_with_random_failures, secs(300)));

    watched.session.set_animation(false).unwrap();
    watched.session.go_to(secs(40_000)).unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!(watched.shown, secs(40_000), "without animation, at once");
    assert_eq!(seen.statuses, vec![SessionStatus::Advancing, SessionStatus::Halted]);
    assert_eq!(watched.state_now(), headless_at(line_with_random_failures, secs(40_000)));

    watched.session.go_to(secs(1_000)).unwrap();
    assert_eq!(watched.time(), secs(1_000), "an earlier time goes back");
    assert_eq!(watched.state_now(), headless_at(line_with_random_failures, secs(1_000)));
}

#[test]
fn going_to_a_time_past_the_end_time_stops_at_the_end_time() {
    let mut watched = without_animation(source_into_drain);
    watched.session.set_end_time(Some(secs(35))).unwrap();
    watched.session.go_to(secs(100)).unwrap();
    let seen = watched.look();
    assert_eq!(watched.shown, secs(35));
    assert_eq!(seen.statuses.last(), Some(&SessionStatus::ReachedEnd));
}

#[test]
fn turning_animation_off_while_running_races_on_and_on_again_animates_from_there() {
    let mut watched = Watched::new(busy_source);
    watched.session.set_end_time(Some(secs(10_000))).unwrap();
    watched.session.start().unwrap();
    watched.at(5);
    assert_eq!(watched.time(), secs(5));
    watched.session.set_animation(false).unwrap();
    let seen = watched.look();
    assert_eq!(watched.shown, secs(10_000));
    assert_eq!(seen.statuses.last(), Some(&SessionStatus::ReachedEnd));
    assert_eq!(watched.state_now(), headless_at(busy_source, secs(10_000)));

    watched.session.set_end_time(None).unwrap();
    watched.session.set_animation(true).unwrap();
    watched.session.start().unwrap();
    watched.at(8);
    let seen = watched.look();
    assert_eq!(watched.shown, secs(10_003), "animated again at speed 1");
    assert!(!seen.occurrences.is_empty() && seen.occurrences.iter().all(|o| o.time > secs(10_000)));
}

// ---------- Measuring periods ----------

/// The demo, measuring in hour-long periods, as the window builds it.
fn demo_measured() -> SimulationRun {
    let mut run = crabsim::demo::model().build(3);
    run.set_measuring_period(Some(secs(3_600)));
    run
}

/// The demo as a scenario plays it: its figures begin after a warm-up of two hours.
fn demo_warmed_up() -> SimulationRun {
    let mut run = demo_measured();
    run.set_warm_up(Some(secs(7_200)));
    run
}

#[test]
fn a_warm_up_ends_at_its_time_animated_raced_and_after_going_back_behind_it() {
    let settings = SessionSettings { checkpoint_spacing: 2_000, ..SessionSettings::default() };
    let mut watched = Watched::with_settings(demo_warmed_up, settings);
    watched.session.set_speed(3_600.0).unwrap();
    watched.session.start().unwrap();
    watched.at(5);
    watched.look();
    watched.session.halt().unwrap();
    let animated = watched.state_now();
    assert_eq!(animated, headless_at(demo_warmed_up, secs(5 * 3_600)));
    assert_eq!((animated.statistics_since, animated.periods.as_ref().unwrap().complete), (secs(7_200), 3));

    watched.session.go_back(secs(3_600)).unwrap();
    let back = watched.state_now();
    assert_eq!(back, headless_at(demo_warmed_up, secs(3_600)));
    assert_eq!((back.statistics_since, back.periods), (SimTime::ZERO, None), "warming up again");

    watched.session.set_animation(false).unwrap();
    watched.session.go_to(secs(20 * 3_600 + 600)).unwrap();
    assert_eq!(watched.state_now(), headless_at(demo_warmed_up, secs(20 * 3_600 + 600)));

    watched.session.reset().unwrap();
    watched.session.go_to(secs(3 * 3_600)).unwrap();
    assert_eq!(watched.state_now(), headless_at(demo_warmed_up, secs(3 * 3_600)), "Reset keeps the setting");
}

/// Three MUs, one every 10 s, the last as the warm-up of 30 s ends.
fn three_mus_warmed_up() -> SimulationRun {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let drain = model.add_drain();
    model.connect(source, drain);
    model.set_source_limit(source, Some(3));
    let mut run = model.build(0);
    run.set_warm_up(Some(secs(30)));
    run
}

#[test]
fn a_warm_up_ending_at_the_runs_last_event_has_ended_in_the_state_there() {
    let mut watched = Watched::new(three_mus_warmed_up);
    while watched.state_now().time < secs(30) {
        watched.session.step_forward().unwrap();
        watched.look();
    }
    let state = watched.state_now();
    assert_eq!(state.statistics_since, secs(30));
    assert_eq!(state, headless_at(three_mus_warmed_up, secs(30)));
}

#[test]
fn a_session_measures_the_same_periods_as_a_headless_run_however_it_gets_there() {
    // Checkpoints close together, so going back restores one and replays across period ends.
    let settings = SessionSettings { checkpoint_spacing: 2_000, ..SessionSettings::default() };
    let mut watched = Watched::with_settings(demo_measured, settings);
    watched.session.set_speed(3_600.0).unwrap();
    watched.session.start().unwrap();
    watched.at(5);
    watched.look();
    watched.session.halt().unwrap();
    let animated = watched.state_now();
    assert_eq!(animated.time, secs(5 * 3_600));
    assert_eq!(animated, headless_at(demo_measured, secs(5 * 3_600)));
    assert_eq!(animated.periods.as_ref().unwrap().complete, 5);

    watched.session.go_back(secs(9_000)).unwrap();
    let back = watched.state_now();
    assert_eq!(back, headless_at(demo_measured, secs(9_000)));
    assert_eq!(back.periods.as_ref().unwrap().complete, 2, "the periods after 2:30 are gone with the future");

    watched.session.set_animation(false).unwrap();
    watched.session.go_to(secs(20 * 3_600 + 600)).unwrap();
    let raced = watched.state_now();
    assert_eq!(raced, headless_at(demo_measured, secs(20 * 3_600 + 600)));
    assert_eq!(raced.periods.as_ref().unwrap().complete, 20);

    watched.session.reset().unwrap();
    watched.session.go_to(secs(3 * 3_600)).unwrap();
    assert_eq!(watched.state_now(), headless_at(demo_measured, secs(3 * 3_600)), "Reset keeps the setting");
}

#[test]
fn clearing_statistics_in_a_session_starts_its_periods_afresh() {
    let mut watched = Watched::new(demo_measured);
    watched.session.set_animation(false).unwrap();
    watched.session.go_to(secs(5_400)).unwrap();
    watched.look();
    watched.session.clear_statistics().unwrap();
    watched.session.go_to(secs(5 * 3_600)).unwrap();
    let state = watched.state_now();
    assert_eq!(state.statistics_since, secs(5_400));
    assert_eq!(state.periods.as_ref().unwrap().complete, 3, "periods end at 2:30, 3:30 and 4:30");
}

#[test]
fn work_left_follows_a_stop_by_hand_begun_and_ended_while_halted_in_any_order_of_outputs() {
    for (ask_between, ask_after) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut watched = Watched::new(line_with_random_failures);
        watched.session.start().unwrap();
        // A moment the Station is working, with a few seconds left.
        let mut at = 1_000;
        loop {
            watched.at(at);
            watched.look();
            if watched.state_now().objects[STATION as usize].remaining.is_some_and(|left| left > secs(2)) {
                break;
            }
            at += 1;
        }
        watched.session.halt().unwrap();
        watched.look();
        watched.session.stop_object(STATION).unwrap();
        if ask_between {
            watched.session.request_state().unwrap();
        }
        watched.look();
        watched.session.end_stop(STATION).unwrap();
        if ask_after {
            watched.session.request_state().unwrap();
        }
        watched.look_without_errors();
        let shown = watched.picture.shown();
        let pictured = watched.picture.objects()[STATION as usize].remaining(shown);
        let state = watched.state_now();
        let own = state.objects[STATION as usize].remaining;
        assert!(own.is_some(), "the Station is working");
        assert_eq!(pictured, own, "asked between {ask_between}, after {ask_after}, at {shown:?}");
        watched.session.start().unwrap();
        watched.at(at + 1);
        watched.look_without_errors();
        let shown = watched.picture.shown();
        let pictured = watched.picture.objects()[STATION as usize].remaining(shown);
        let own = watched.state_now().objects[STATION as usize].remaining;
        assert_eq!(pictured, own, "going on, asked between {ask_between}, after {ask_after}, at {shown:?}");
    }
}

#[test]
fn the_picture_of_a_cross_conveyor_is_busy_while_it_holds_an_mu_switching_or_moving_and_blocked_only_when_the_run_says() {
    let mut watched = Watched::new(|| crabsim::demo::cross_line().build(0));
    watched.session.start().unwrap();
    watched.look();
    watched.picture_takes_states = false;
    let crosses: Vec<u32> = watched.picture.objects().iter().filter(|object| object.kind() == crabsim::ObjectKind::CrossConveyor).map(|object| object.id()).collect();
    assert_eq!(crosses.len(), 3);
    // Every object after a cross conveyor stops by hand for a while, so they are seen blocked.
    let after: Vec<u32> = crosses.iter().flat_map(|&id| watched.picture.object(id).unwrap().successors().to_vec()).collect();
    let (mut switching, mut blocked, mut coming_in) = (0, 0, 0);
    for step in 1..=400 {
        watched.at(step);
        watched.look();
        let state = watched.state_now();
        for &id in &crosses {
            let pictured = watched.picture.object(id).unwrap().process();
            let own = &state.objects[id as usize];
            if own.contents.is_empty() {
                // Busy with a conveyor's MU coming in, which it reserved the place for, shows busy;
                // releasing, or with its MU's rear still over it, shows idle.
                if pictured == crabsim::ProcessState::Processing {
                    assert_eq!(own.process, crabsim::ProcessState::Processing, "cross conveyor {id} at t={step}");
                    coming_in += 1;
                } else {
                    assert_eq!(pictured, crabsim::ProcessState::Idle, "cross conveyor {id} at t={step}");
                }
                continue;
            }
            assert_eq!(pictured, own.process, "cross conveyor {id} at t={step}");
            match own.process {
                crabsim::ProcessState::Processing if own.positions.iter().all(|position| position.speed == 0.0) => switching += 1,
                crabsim::ProcessState::Blocked => blocked += 1,
                _ => {}
            }
        }
        for &id in &after {
            match step {
                100 => watched.session.stop_object(id).unwrap(),
                200 => watched.session.end_stop(id).unwrap(),
                _ => {}
            }
        }
    }
    assert!(switching > 0, "an MU was seen switching");
    assert!(blocked > 0, "a cross conveyor was seen blocked");
    assert!(coming_in > 0, "a cross conveyor was seen taking in a conveyor's MU");
}

/// A Source every 10 s, a Split sending an MU to B while A, working 25 s, holds one, else to A.
fn split_by_rules() -> (ModelDescription, u32, u32) {
    use crabsim::figures::Figure;
    use crabsim::rules::{Action, Compare, Condition, Operand, Reading, RuleLine, RuleScope, Rules};
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(10));
    let split = model.add_station(SimTime::ZERO, FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let a = model.add_station(secs(25), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let b = model.add_station(secs(1), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let drain = model.add_drain();
    model.connect(source, split);
    model.connect(split, a);
    model.connect(split, b);
    model.connect(a, drain);
    model.connect(b, drain);
    let a_busy = Condition::Compare { left: Reading { object: a, figure: Figure::Mus, scope: RuleScope::Now }, compare: Compare::AtLeast, right: Operand::Number(1.0) };
    model.set_rules(split, Rules { lines: vec![RuleLine { when: vec![vec![a_busy]], then: Action::To(1) }, RuleLine { when: Vec::new(), then: Action::To(0) }] });
    (model, split, a)
}

#[test]
fn the_picture_keeps_each_mus_decisions_while_it_is_in_the_run() {
    let (model, split, a) = split_by_rules();
    let mut watched = Watched::new(move || model.build(0));
    watched.session.start().unwrap();
    watched.at(15);
    watched.look();
    let first = watched.picture.object(a).unwrap().contents()[0];
    let made: Vec<_> = watched.picture.decisions_of(first).iter().filter(|made| made.decision.by != crabsim::DecidedBy::Builtin).cloned().collect();
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!((made[0].time, made[0].decision.object, &made[0].decision.answer, made[0].went_to), (secs(10), split, &crabsim::Answer::Offered(vec![a]), Some(a)));

    // A state asked for keeps them, and so does going back to a time after them.
    let by_rules = |watched: &Watched| watched.picture.decisions_of(first).iter().filter(|made| made.decision.by != crabsim::DecidedBy::Builtin).count();
    watched.session.request_state().unwrap();
    watched.look();
    assert_eq!(by_rules(&watched), 1);
    watched.session.go_back(secs(12)).unwrap();
    watched.look();
    assert_eq!(by_rules(&watched), 1);

    // Gone once the MU has left the run, at 35 s: shown time is 43 s now.
    watched.session.start().unwrap();
    watched.at(46);
    watched.look();
    assert!(watched.picture.decisions_of(first).is_empty());
    let later = watched.picture.object(a).unwrap().contents().to_vec();
    assert!(!later.is_empty(), "the MU of 40 s");
    assert!(later.iter().all(|&mu| !watched.picture.decisions_of(mu).is_empty()), "the MUs A holds now");
    watched.session.reset().unwrap();
    watched.look();
    assert!(later.iter().all(|&mu| watched.picture.decisions_of(mu).is_empty()), "Reset drops every one");
}

// ---------- What shown time has reached, and what lies past where a race stops ----------

/// A session halted at 1,000 s with animation off, its run computed hours past that.
fn halted_with_the_run_far_ahead() -> Watched {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(1_000);
    watched.look();
    watched.session.halt().unwrap();
    watched.look();
    watched.session.set_animation(false).unwrap();
    watched
}

#[test]
fn without_animation_going_to_a_time_already_computed_past_lands_there() {
    for to in [1_003, 1_021, 5_000] {
        let mut watched = halted_with_the_run_far_ahead();
        watched.session.go_to(secs(to)).unwrap();
        let seen = watched.look();
        assert_eq!(seen.errors, vec![]);
        assert_eq!(seen.statuses, vec![SessionStatus::Advancing, SessionStatus::Halted]);
        assert_eq!(watched.shown, secs(to));
        let expected = headless_at(line_with_random_failures, secs(to));
        assert_eq!(watched.state.clone(), Some(expected.clone()), "the state sent on landing is the one there");
        assert_eq!(watched.state_now(), expected);

        watched.session.go_to(secs(60_000)).unwrap();
        watched.look();
        assert_eq!(watched.state_now(), headless_at(line_with_random_failures, secs(60_000)), "and it races on from there");
    }
}

#[test]
fn without_animation_a_run_stops_at_an_end_time_already_computed_past() {
    let mut watched = halted_with_the_run_far_ahead();
    watched.session.set_end_time(Some(secs(1_015))).unwrap();
    watched.session.start().unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!(seen.statuses, vec![SessionStatus::Advancing, SessionStatus::ReachedEnd]);
    assert_eq!(watched.state.clone(), Some(headless_at(line_with_random_failures, secs(1_015))));
}

#[test]
fn turning_animation_off_on_the_way_to_a_time_lands_there() {
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.go_to(secs(1_015)).unwrap();
    watched.at(500);
    watched.look();
    watched.session.set_animation(false).unwrap();
    watched.look();
    assert_eq!(watched.state.clone(), Some(headless_at(line_with_random_failures, secs(1_015))));

    // With the goal given only once the run is far ahead.
    let mut watched = Watched::new(line_with_random_failures);
    watched.session.start().unwrap();
    watched.at(500);
    watched.look();
    watched.session.go_to(secs(1_015)).unwrap();
    watched.look();
    watched.session.set_animation(false).unwrap();
    watched.look();
    assert_eq!(watched.state.clone(), Some(headless_at(line_with_random_failures, secs(1_015))));
}

#[test]
fn without_animation_an_error_computed_past_the_time_gone_to_isnt_reported_there() {
    let mut watched = Watched::new(fails_at_25);
    watched.session.start().unwrap();
    watched.at(12);
    watched.look();
    watched.session.halt().unwrap();
    watched.session.set_animation(false).unwrap();
    watched.session.go_to(secs(20)).unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!((watched.shown, seen.statuses.last()), (secs(20), Some(&SessionStatus::Halted)));
    watched.session.start().unwrap();
    let seen = watched.look();
    assert_eq!((watched.shown, seen.errors.len()), (secs(25), 1), "it comes when the run gets there");
}

/// A session given a run past Init computes ahead before its first command, here up to the run's
/// error, which `settle` makes sure of.
fn computed_ahead_before_the_first_command() -> Watched {
    let mut watched = Watched::new(fails_at_25);
    watched.settle();
    watched
}

#[test]
fn a_run_given_past_init_and_computed_ahead_at_once_reports_its_state_before_start() {
    let mut watched = computed_ahead_before_the_first_command();
    let state = watched.state_now();
    assert_eq!((state.time, state.initialised), (SimTime::ZERO, true));
}

#[test]
fn a_run_given_past_init_and_computed_ahead_at_once_goes_back_to_where_it_was_given() {
    let mut watched = computed_ahead_before_the_first_command();
    watched.session.start().unwrap();
    watched.at(12);
    assert_eq!(watched.time(), secs(12));
    watched.session.go_back(SimTime::ZERO).unwrap();
    assert_eq!(watched.time(), SimTime::ZERO);
}

#[test]
fn a_run_given_past_init_and_computed_ahead_at_once_races_to_a_time_before_its_error() {
    let mut watched = computed_ahead_before_the_first_command();
    watched.session.set_animation(false).unwrap();
    watched.session.go_to(secs(20)).unwrap();
    let seen = watched.look();
    assert_eq!(seen.errors, vec![]);
    assert_eq!((watched.shown, seen.statuses.last()), (secs(20), Some(&SessionStatus::Halted)));
}

/// Code that says in the log which MU called it.
#[derive(Clone)]
struct LogsEachCall;

impl crabsim::Hooks for LogsEachCall {
    fn call(&mut self, call: &crabsim::HookCall, run: &mut crabsim::simulation_run::HookRun<'_>) -> Result<Option<crabsim::Decision>, crabsim::HookError> {
        run.log(None, "logs", &format!("{:?}", call.kind));
        Ok(None)
    }
    fn clear(&mut self) {}
    fn clone_hooks(&self) -> Box<dyn crabsim::Hooks> {
        Box::new(self.clone())
    }
}

/// Two lines (objects 0 and 1, 2 and 3) moving an MU every 10 s at the same instants, with code at
/// each Drain, and a third line apart from them (4 and 5).
fn two_lines_at_the_same_instants() -> SimulationRun {
    let mut model = ModelDescription::new();
    for _ in 0..2 {
        let source = model.add_source(secs(10));
        let drain = model.add_drain();
        model.connect(source, drain);
        model.set_object_hooks(drain, crabsim::ObjectHooks { on_entry: Some(crabsim::Hook::new(0)), ..crabsim::ObjectHooks::default() });
    }
    let source = model.add_source(secs(100_000));
    let drain = model.add_drain();
    model.connect(source, drain);
    model.set_hooks(Box::new(LogsEachCall));
    model.build(0)
}

/// Every occurrence and log line a session sent, in order.
fn everything_sent(watched: &mut Watched) -> (Vec<Occurrence>, Vec<String>) {
    watched.settle();
    let (mut occurrences, mut lines) = (Vec::new(), Vec::new());
    for output in watched.session.outputs().try_iter() {
        match output {
            SessionOutput::Occurrences(new) => occurrences.extend(new.into_iter().filter(|o| !matches!(o.kind, OccurrenceKind::Decided { .. }))),
            SessionOutput::LogLines(new) => lines.extend(new.into_iter().map(|line| format!("{} {}", line.time, line.message))),
            SessionOutput::FutureDropped(to) => assert_eq!(to, secs(20)),
            SessionOutput::Error(error) => panic!("{error}"),
            _ => {}
        }
    }
    (occurrences, lines)
}

/// The occurrences and log lines at 20 s of a session that halts there at the first line's code,
/// where `then` is done, before it goes on.
fn at_20s_with_a_breakpoint_there(then: impl FnOnce(&LiveSession)) -> (Vec<OccurrenceKind>, Vec<String>) {
    let mut watched = Watched::new(two_lines_at_the_same_instants);
    watched.session.set_breakpoints(vec![crabsim::Breakpoint { object: Some(1), nth: Some(2), ..Default::default() }]).unwrap();
    watched.session.start().unwrap();
    watched.at(45);
    let (mut occurrences, mut lines) = everything_sent(&mut watched);
    assert_eq!(occurrences.last().unwrap().time, secs(20), "halted at the breakpoint");
    then(&watched.session);
    watched.session.set_breakpoints(Vec::new()).unwrap();
    // Nothing past 20 s is computed, so every line is sent once.
    watched.session.set_end_time(Some(secs(21))).unwrap();
    watched.session.start().unwrap();
    watched.at(80);
    let (more, more_lines) = everything_sent(&mut watched);
    occurrences.extend(more);
    lines.extend(more_lines);
    lines.retain(|line| line.starts_with(&secs(20).to_string()));
    (occurrences.into_iter().filter(|o| o.time == secs(20)).map(|o| o.kind).collect(), lines)
}

#[test]
fn intervening_at_a_breakpoint_loses_nothing_of_its_instant() {
    let (undisturbed, lines) = at_20s_with_a_breakpoint_there(|_| {});
    assert_eq!((undisturbed.len(), lines.len()), (6, 2), "each line moves an MU, with a line in the log");

    let paused = |object_id| OccurrenceKind::InterruptionBegan { object_id, cause: Interruption::Paused, profile: None };
    let (kinds, logged) = at_20s_with_a_breakpoint_there(|session| session.pause(5).unwrap());
    assert_eq!(kinds, [undisturbed.clone(), vec![paused(5)]].concat(), "the pause comes after everything of its instant");
    assert_eq!(logged, lines);

    let (kinds, logged) = at_20s_with_a_breakpoint_there(|session| {
        session.pause(5).unwrap();
        session.pause(4).unwrap();
    });
    assert_eq!(kinds, [undisturbed.clone(), vec![paused(5), paused(4)]].concat(), "and so does each of two");
    assert_eq!(logged, lines);

    let (_, logged) = at_20s_with_a_breakpoint_there(|session| session.go_to(secs(20)).unwrap());
    assert_eq!(logged, lines, "going to the time halted at keeps its log lines, too");
}

#[test]
fn two_interventions_given_at_once_are_both_seen() {
    let mut watched = Watched::new(two_lines_at_the_same_instants);
    watched.session.start().unwrap();
    watched.at(45);
    watched.look();
    watched.session.pause(1).unwrap();
    watched.session.pause(3).unwrap();
    let began: Vec<_> = watched.look().occurrences.into_iter().filter(|o| matches!(o.kind, OccurrenceKind::InterruptionBegan { .. })).collect();
    assert_eq!(began.len(), 2, "{began:?}");
}
