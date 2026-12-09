//! The window for user code: the Performance window's figures and a breakpoint halted at.

use std::time::Duration;

use crabsim::{HookFigures, SessionPerformance, SimTime};
use crabsim_ui::performance::PerformanceView;

fn report(events: u64, computed_s: u64, shown_s: u64, computing_ms: u64, code_ms: u64) -> SessionPerformance {
    let code = vec![HookFigures { function: "routing.every_nth".into(), object: Some(2), calls: events / 10, fuel: events, wall: Duration::from_millis(code_ms) }];
    SessionPerformance { events, computed_to: SimTime::from_secs(computed_s), shown: SimTime::from_secs(shown_s), computing: Duration::from_millis(computing_ms), code }
}

#[test]
fn rates_come_from_the_latest_stretch_and_code_is_apart_from_crabsim() {
    let mut view = PerformanceView::default();
    view.observe(&report(0, 0, 0, 0, 0), Duration::from_secs(10));
    assert!(view.rates().is_none(), "one report gives no rate");
    view.observe(&report(1_000_000, 3_600, 1_800, 500, 100), Duration::from_secs(11));
    let rates = view.rates().unwrap();
    assert_eq!(rates.events_per_second, 1_000_000.0);
    assert_eq!(rates.speed, 3_600.0);
    assert_eq!(rates.busy_share, 0.5);
    assert!((rates.code_share - 0.2).abs() < 1e-9);
    assert_eq!(view.ahead(), Some(SimTime::from_secs(1_800)));
    assert_eq!(view.functions()[0].function, "routing.every_nth");
}

#[test]
fn going_back_starts_the_stretch_afresh() {
    let mut view = PerformanceView::default();
    view.observe(&report(0, 0, 0, 0, 0), Duration::from_secs(0));
    view.observe(&report(1_000, 60, 60, 100, 10), Duration::from_secs(1));
    view.observe(&report(400, 20, 20, 150, 4), Duration::from_secs(2));
    assert!(view.rates().is_none(), "the earlier reports went with the future gone back over");
}

#[test]
fn the_view_knows_the_breakpoint_halted_at_until_the_run_goes_on() {
    use crabsim::hooks::{BreakHit, CallKind, HookCall};
    use crabsim::{SessionOutput, SessionStatus};
    let mut view = crabsim_ui::view::ViewState::new(&crabsim::demo::model());
    let hit = BreakHit { call: HookCall { function: 0, kind: CallKind::Timer { data: 1 } }, time: SimTime::from_secs(5), function: Some("routing.report".into()) };
    view.observe(&SessionOutput::Breakpoint(hit.clone()), Duration::ZERO);
    assert_eq!(view.break_hit(), Some(&hit));
    view.observe(&SessionOutput::Status(SessionStatus::Advancing), Duration::ZERO);
    assert_eq!(view.break_hit(), None, "going on leaves it");
}
