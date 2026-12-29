//! An Indexing table in the view (ADR 0034, spec issue 256, PR 2): its ring and places, and each
//! MU drawn on the place it is on, with a real session on a fake clock and no window.

mod common;

use common::{FakeClock, Watched};
use crabsim::random_numbers::Distribution;
use crabsim::{FailureProfile, Indexing, LiveSession, ModelDescription, Position, SimTime};
use crabsim_window::camera::Camera;
use crabsim_window::view::{PlaceRole, Point, ViewState, MU_MIN_PIXELS_PER_METRE};

const TABLE: u32 = 1;

/// In (an MU every second) -> Rotor (four places, the second working 10 s and the third 5 s,
/// indexing in 2 s, its centre at x = 10) -> Out. It indexes at 1 s, 13 s and 25 s.
fn model() -> ModelDescription {
    let mut model = ModelDescription::new();
    let source = model.add_source(SimTime::from_secs(1));
    let secs = SimTime::from_secs;
    let table = model.add_indexing_table(Indexing::new(vec![secs(0), secs(10), secs(5), secs(0)], 0, 3, secs(2)), FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0));
    let out = model.add_drain();
    for (id, name, x) in [(source, "In", 6.0), (table, "Rotor", 10.0), (out, "Out", 14.0)] {
        model.set_name(id, name);
        model.set_position(id, Position { x, y: 0.0, z: 0.0 });
    }
    model.connect(source, table);
    model.connect(table, out);
    model
}

fn halted_at(millis: u64) -> Watched {
    let model = model();
    let view = ViewState::new(&model);
    let clock = FakeClock::default();
    let session = LiveSession::new(move || model.build(0), clock.clone());
    let mut watched = Watched { session, clock, view };
    watched.session.start().unwrap();
    watched.session.sync().unwrap();
    watched.clock.set(std::time::Duration::from_millis(millis));
    watched.frame();
    watched.session.halt().unwrap();
    watched.frame();
    watched
}

#[test]
fn a_table_is_drawn_as_a_ring_with_its_places_round_it_place_1_at_the_left() {
    let view = ViewState::new(&model());
    let rings = view.top().table_rings();
    assert_eq!(rings.len(), 1);
    assert_eq!(rings[0].0, Point { x: 10.0, y: 0.0 });
    let places = view.top().table_places();
    let roles: Vec<PlaceRole> = places.iter().map(|&(_, _, role)| role).collect();
    assert_eq!(roles, [PlaceRole::Load, PlaceRole::Work, PlaceRole::Work, PlaceRole::Unload]);
    let first = places[0].0;
    assert!(first.x < 10.0 && first.y.abs() < 1e-9, "place 1 at the left: {first:?}");
    // Clockwise: place 2 at the top, seen from above.
    assert!(places[1].0.y > 0.0 && (places[1].0.x - 10.0).abs() < 1e-9, "{:?}", places[1].0);
    assert!(places.iter().all(|&(at, radius, _)| ((at.x - 10.0).powi(2) + at.y.powi(2)).sqrt() + radius <= rings[0].1 + 1e-9), "every place inside the ring");
    assert!(view.objects()[0].table.is_none(), "only a table has places");
}

#[test]
fn each_mu_on_a_table_is_drawn_on_its_place() {
    // At 20 s the first MU is on the third place, the second on the second, the third on the first.
    let watched = halted_at(20_000);
    let camera = Camera { centre: Point { x: 10.0, y: 0.0 }, pixels_per_metre: MU_MIN_PIXELS_PER_METRE * 2.0 };
    let markers: Vec<_> = watched.view.mu_markers(&camera).into_iter().filter(|marker| marker.holder == TABLE).collect();
    let places = watched.view.top().table_places();
    let on = |mu: u32| markers.iter().find(|marker| marker.mu == mu).map(|marker| marker.at);
    assert_eq!(markers.len(), 3, "{markers:?}");
    assert_eq!(on(1), Some(places[2].0));
    assert_eq!(on(2), Some(places[1].0));
    assert_eq!(on(3), Some(places[0].0));
}
