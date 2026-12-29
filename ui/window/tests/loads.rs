//! Loads drawn on their carriers and listed in the object window (ADR 0036, spec issue 235 PR 4),
//! with a real session on a fake clock and no window.

mod common;

use common::{FakeClock, Watched};
use crabsim::random_numbers::Distribution;
use crabsim::{Assembly, FailureProfile, LiveSession, ModelDescription, MuKind, PartCount, PartEntry, PartsTime, Position, Select, SimTime, Start};
use crabsim_window::camera::Camera;
use crabsim_window::view::{Point, ViewState, MU_MIN_PIXELS_PER_METRE};

const ASSEMBLY: u32 = 2;

fn close() -> Camera {
    Camera { centre: Point { x: 0.0, y: 0.0 }, pixels_per_metre: MU_MIN_PIXELS_PER_METRE * 2.0 }
}

/// Frames (1.2 by 0.8 m, two places along and one across) every 20 s and parts every 1 s into an
/// Assembly station loading two parts onto each frame, then working 30 s, halted at 25 s with the
/// first frame and its two parts in it.
fn halted_at_25(places: [u32; 3]) -> Watched {
    let never = || FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0);
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(MuKind { length: 1.2, width: 0.8, booking_point: 0.5 }, Vec::new());
    model.set_carrier_places(frame, places[0], places[1], places[2]);
    let frames = model.add_source(SimTime::from_secs(20));
    model.set_mu_kind(frames, frame);
    let parts = model.add_source(SimTime::from_secs(1));
    let assembly = model.add_assembly_station(
        SimTime::from_secs(30),
        never(),
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry { select: Select::From(parts), count: PartCount::Fixed(2), matching: None, process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    assert_eq!(assembly, ASSEMBLY);
    let out = model.add_drain();
    for (place, (id, name)) in [(frames, "Frames"), (parts, "Parts"), (assembly, "Assembly"), (out, "Out")].into_iter().enumerate() {
        model.set_name(id, name);
        model.set_position(id, Position { x: 4.0 * place as f64, y: 0.0, z: 0.0 });
    }
    for (from, to) in [(frames, assembly), (parts, assembly), (assembly, out)] {
        model.connect(from, to);
    }
    let view = ViewState::new(&model);
    let clock = FakeClock::default();
    let session = LiveSession::new(move || model.build(0), clock.clone());
    let mut watched = Watched { session, clock, view };
    watched.session.start().unwrap();
    watched.at(25);
    watched.session.halt().unwrap();
    watched.frame();
    watched
}

#[test]
fn a_carriers_load_is_drawn_on_it_one_place_along_the_other_and_above_it() {
    let watched = halted_at_25([2, 1, 1]);
    let view = &watched.view;
    let frame = view.picture().object(ASSEMBLY).unwrap().contents()[0];
    let load: Vec<u32> = view.picture().load_of(frame).iter().map(|&(_, mu)| mu).collect();
    assert_eq!(load.len(), 2, "both parts are on the frame");
    let markers = view.mu_markers(&close());
    let carrier = markers.iter().find(|marker| marker.mu == frame).unwrap();
    assert_eq!(carrier.depth, 0);
    let carried: Vec<_> = load.iter().map(|mu| markers.iter().find(|marker| marker.mu == *mu).expect("a carried MU is drawn")).collect();
    for marker in &carried {
        assert_eq!(marker.depth, 1, "on the frame, above it");
        assert_eq!(marker.holder, ASSEMBLY);
        assert!(marker.length <= carrier.length / 2.0 && marker.width <= carrier.width, "each fits its place");
        assert!((marker.at.y - carrier.at.y).abs() < 1e-9, "one place across: on the frame's middle line");
    }
    // Place 0 at the frame's rear half, place 1 at its front half, a quarter of its length from
    // its centre each way.
    let quarter = carrier.length / 4.0;
    assert!((carried[0].at.x - (carrier.at.x - quarter)).abs() < 1e-9, "{:?} {:?}", carried[0].at, carrier.at);
    assert!((carried[1].at.x - (carrier.at.x + quarter)).abs() < 1e-9);
}

#[test]
fn a_later_layer_is_drawn_on_the_same_spot_above_the_one_before() {
    // One place a layer, two layers: the second part lies on the first.
    let watched = halted_at_25([1, 1, 2]);
    let view = &watched.view;
    let frame = view.picture().object(ASSEMBLY).unwrap().contents()[0];
    let load: Vec<u32> = view.picture().load_of(frame).iter().map(|&(_, mu)| mu).collect();
    let markers = view.mu_markers(&close());
    let drawn = |mu: u32| *markers.iter().find(|marker| marker.mu == mu).unwrap();
    assert_eq!(drawn(load[0]).at, drawn(load[1]).at);
    assert_eq!((drawn(load[0]).depth, drawn(load[1]).depth), (1, 2));
}

#[test]
fn the_object_window_lists_what_each_mu_held_carries() {
    let mut watched = halted_at_25([2, 1, 1]);
    watched.view.select(Some(ASSEMBLY));
    let inspection = watched.view.inspection().unwrap();
    let frame = inspection.contents[0];
    let load: Vec<u32> = watched.view.picture().load_of(frame).iter().map(|&(_, mu)| mu).collect();
    assert_eq!(inspection.loads, vec![(frame, load)]);
}

#[test]
fn a_model_where_nothing_carries_lists_no_loads() {
    let mut watched = Watched::demo();
    watched.session.start().unwrap();
    watched.at(12);
    watched.view.select(Some(1));
    assert!(watched.view.inspection().unwrap().loads.is_empty());
    assert!(watched.view.mu_markers(&close()).iter().all(|marker| marker.depth == 0));
}
