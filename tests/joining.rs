//! Carrying, Assembly and Disassembly stations and a Source's limit (ADR 0036, spec issue 235,
//! PR 1), tested at the run's interface: Init, advance, Reset, then read occurrences and state.

use crabsim::random_numbers::Distribution;
use crabsim::{
    Assembly, Disassembly, EventType, FailureProfile, ModelDescription, MuKind, ObjectState,
    Occurrence, OccurrenceKind, PartCount, PartEntry, PartsTime, Picture, ProcessState, Recording, RunError,
    RunState, Select, SessionOutput, SimTime, SimulationRun, Start, UnloadCount, UnloadEntry, UnloadSelect,
};

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

fn never_fails() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

fn object(state: &RunState, id: u32) -> &ObjectState {
    &state.objects[id as usize]
}

/// The model's run from Init to `until`, with every occurrence.
fn run_to(model: &ModelDescription, until: u64) -> (SimulationRun, Vec<Occurrence>) {
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(until)).unwrap());
    (run, occurrences)
}

/// When each MU moved from `from` to `to`, in seconds, with its id.
fn moves(occurrences: &[Occurrence], from: u32, to: u32) -> Vec<(u32, u64)> {
    occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::MuMoved {
                mu_id,
                from: f,
                to: t,
            } if f == from && t == to => Some((mu_id, o.time.as_secs())),
            _ => None,
        })
        .collect()
}

/// Each part loaded: its carrier, the part, its place and when, in seconds.
fn loaded(occurrences: &[Occurrence]) -> Vec<(u32, u32, u32, u64)> {
    occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::Loaded {
                carrier, mu, place, ..
            } => Some((carrier, mu, place, o.time.as_secs())),
            _ => None,
        })
        .collect()
}

/// A line joining frames and parts: frames (a kind of their own carrying `capacity`) from one
/// Source every `frame_every` seconds, parts from another every `part_every` seconds, into an
/// Assembly station taking a frame by class and `count` parts by entrance, then a Drain.
struct Line {
    model: ModelDescription,
    frames: u32,
    parts: u32,
    assembly: u32,
    out: u32,
}

#[allow(clippy::too_many_arguments)]
fn line(
    frame_every: u64,
    part_every: u64,
    count: u32,
    capacity: u32,
    process: u64,
    start: Start,
    time: PartsTime,
    part_time: Option<u64>,
) -> Line {
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(
        MuKind {
            length: 1.2,
            width: 0.8,
            booking_point: 0.5,
        },
        Vec::new(),
    );
    model.set_capacity(frame, capacity);
    let frames = model.add_source(secs(frame_every));
    model.set_mu_kind(frames, frame);
    let parts = model.add_source(secs(part_every));
    let assembly = model.add_assembly_station(
        secs(process),
        never_fails(),
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry { select: Select::From(parts), count: PartCount::Fixed(count), matching: None, process_time: part_time.map(secs) }],
            start,
            time,
        },
    );
    let out = model.add_drain();
    model.connect(frames, assembly);
    model.connect(parts, assembly);
    model.connect(assembly, out);
    Line {
        model,
        frames,
        parts,
        assembly,
        out,
    }
}

#[test]
fn an_assembly_station_loads_its_parts_onto_its_main_mu_and_works_once_all_are_in() {
    let l = line(20, 1, 2, 2, 5, Start::AllParts, PartsTime::Station, None);
    let (run, occurrences) = run_to(&l.model, 59);
    // The first frame comes in at 20 s; parts were ready since 1 s and waited upstream, so the
    // first two come in at once, and the station works for 5 s.
    let frames_in = moves(&occurrences, l.frames, l.assembly);
    assert_eq!(
        frames_in.iter().map(|&(_, at)| at).collect::<Vec<_>>(),
        vec![20, 40]
    );
    let first = frames_in[0].0;
    let on_first: Vec<(u32, u64)> = loaded(&occurrences)
        .iter()
        .filter(|l| l.0 == first)
        .map(|l| (l.2, l.3))
        .collect();
    assert_eq!(
        on_first,
        vec![(0, 20), (1, 21)],
        "the first part waited, the second came once the Source made it"
    );
    let left = moves(&occurrences, l.assembly, l.out);
    // Work starts once both parts are in, at 21 s; the second frame's parts come at 40 and 41 s.
    assert_eq!(left, vec![(first, 26), (frames_in[1].0, 46)]);
    // The parts never went to the Drain: they left on the frame, which deleted them with it.
    assert_eq!(
        object(&run.state(), l.out).statistics.mus_in,
        2,
        "the two frames alone"
    );
    for &(carrier, part, _, _) in loaded(&occurrences).iter().filter(|l| l.0 == first) {
        assert_eq!(
            run.location_of(part),
            None,
            "MU {part} on {carrier} left the run with it"
        );
    }
    // The Source of parts was blocked while no frame needed its part.
    assert!(object(&run.state(), l.parts).statistics.time_blocked > secs(30));
}

#[test]
fn a_part_waits_upstream_until_the_main_mu_is_in_and_its_load_is_in_the_state() {
    let l = line(20, 1, 2, 4, 30, Start::AllParts, PartsTime::Station, None);
    let (run, _) = run_to(&l.model, 25);
    let state = run.state();
    let frame = object(&state, l.assembly).contents[0];
    assert_eq!(object(&state, l.assembly).process, ProcessState::Processing);
    let load: Vec<(u32, u16)> = state
        .load_of(frame)
        .iter()
        .map(|carried| (carried.place, carried.kind))
        .collect();
    assert_eq!(load, vec![(0, 0), (1, 0)]);
    assert_eq!(
        object(&state, l.frames).contents.len(),
        1,
        "the next frame waits in its Source"
    );
    // A carried MU is where its carrier is.
    for carried in state.load_of(frame) {
        assert_eq!(run.location_of(carried.mu_id), Some(l.assembly));
    }
    let joining = object(&state, l.assembly).joining.as_ref().unwrap();
    assert!(joining.assembles);
    assert_eq!(joining.parts, 2);
    assert_eq!(joining.needed, vec![0]);
}

#[test]
fn waiting_for_parts_is_a_state_of_its_own_kept_as_idle_time() {
    // Parts every 10 s: the frame waits for them.
    let l = line(100, 10, 3, 3, 5, Start::AllParts, PartsTime::Station, None);
    let (run, occurrences) = run_to(&l.model, 135);
    // The frame is in at 100 s with one part waiting since 10 s; the next two come at 110 and 120 s.
    let frame = moves(&occurrences, l.frames, l.assembly)[0].0;
    assert_eq!(
        loaded(&occurrences)
            .iter()
            .filter(|l| l.0 == frame)
            .map(|l| l.3)
            .collect::<Vec<_>>(),
        vec![100, 110, 120]
    );
    assert_eq!(moves(&occurrences, l.assembly, l.out), vec![(frame, 125)]);
    assert!(occurrences.iter().any(|o| o.time == secs(100)
        && o.kind
            == OccurrenceKind::WaitingForParts {
                object_id: l.assembly
            }));
    let state = run.state();
    let station = object(&state, l.assembly);
    assert_eq!(
        station.joining.as_ref().unwrap().time_waiting_for_parts,
        secs(20)
    );
    // Idle before the frame, waiting 20 s, busy 5 s, idle again: the statistics keep waiting as idle.
    assert_eq!(station.statistics.time_busy, secs(5));
    assert_eq!(station.statistics.time_idle, secs(130));
    let (mut run, _) = run_to(&l.model, 105);
    assert_eq!(
        object(&run.state(), l.assembly).process,
        ProcessState::WaitingForParts
    );
    assert_eq!(
        object(&run.state(), l.assembly)
            .joining
            .as_ref()
            .unwrap()
            .needed,
        vec![2]
    );
    assert_eq!(
        object(&run.state(), l.assembly)
            .joining
            .as_ref()
            .unwrap()
            .time_waiting_for_parts,
        secs(5)
    );
    run.clear_statistics();
    run.advance_to(secs(108)).unwrap();
    assert_eq!(
        object(&run.state(), l.assembly)
            .joining
            .as_ref()
            .unwrap()
            .time_waiting_for_parts,
        secs(3)
    );
}

#[test]
fn with_the_sum_of_times_the_parts_own_times_are_added_to_the_stations() {
    let l = line(20, 1, 2, 2, 5, Start::AllParts, PartsTime::Sum, Some(3));
    let (_, occurrences) = run_to(&l.model, 40);
    let frame = moves(&occurrences, l.frames, l.assembly)[0].0;
    assert_eq!(
        moves(&occurrences, l.assembly, l.out),
        vec![(frame, 32)],
        "5 s + 2 × 3 s from 21 s"
    );
}

#[test]
fn each_part_starts_its_work_as_it_is_loaded_after_the_main_mus_own_work() {
    // Parts every 4 s, each worked on for 6 s, the frame's own work 5 s.
    let l = line(
        100,
        4,
        3,
        3,
        5,
        Start::EachPart,
        PartsTime::Station,
        Some(6),
    );
    let (_, occurrences) = run_to(&l.model, 140);
    let frame = moves(&occurrences, l.frames, l.assembly)[0].0;
    // The frame's own work runs 100 to 105 s; one part has waited since 4 s and comes in then, and
    // the Source makes each next one 4 s after the last left, at 109 and 113 s, while the parts
    // before are still worked on.
    assert_eq!(
        loaded(&occurrences)
            .iter()
            .filter(|l| l.0 == frame)
            .map(|l| l.3)
            .collect::<Vec<_>>(),
        vec![105, 109, 113]
    );
    assert_eq!(
        moves(&occurrences, l.assembly, l.out),
        vec![(frame, 119)],
        "the last part's work ends 6 s after it came"
    );
}

#[test]
fn each_part_takes_the_stations_load_time_before_it_is_on_the_main_mu() {
    let mut l = line(20, 1, 2, 2, 5, Start::AllParts, PartsTime::Station, None);
    l.model
        .set_handling_times(l.assembly, secs(2), SimTime::ZERO);
    let (_, occurrences) = run_to(&l.model, 40);
    let frame = moves(&occurrences, l.frames, l.assembly)[0].0;
    // The frame loads 20 to 22 s, the first part 22 to 24 s, the second 24 to 26 s, then 5 s work.
    assert_eq!(
        loaded(&occurrences)
            .iter()
            .filter(|l| l.0 == frame)
            .map(|l| l.3)
            .collect::<Vec<_>>(),
        vec![24, 26]
    );
    assert_eq!(moves(&occurrences, l.assembly, l.out), vec![(frame, 31)]);
}

#[test]
fn a_stop_freezes_a_part_being_loaded_and_waiting_goes_on_after_it() {
    let mut l = line(20, 1, 2, 2, 5, Start::AllParts, PartsTime::Station, None);
    l.model
        .set_handling_times(l.assembly, secs(2), SimTime::ZERO);
    let mut run = l.model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    // Stopped by hand from 23 to 30 s, while the first part loads.
    run.schedule_event(secs(23), EventType::StopOn, l.assembly)
        .unwrap();
    run.schedule_event(secs(30), EventType::StopOff, l.assembly)
        .unwrap();
    occurrences.extend(run.advance_to(secs(50)).unwrap());
    let frame = moves(&occurrences, l.frames, l.assembly)[0].0;
    assert_eq!(
        loaded(&occurrences)
            .iter()
            .filter(|l| l.0 == frame)
            .map(|l| l.3)
            .collect::<Vec<_>>(),
        vec![31, 33]
    );
    assert_eq!(moves(&occurrences, l.assembly, l.out), vec![(frame, 38)]);
}

#[test]
fn a_main_mu_too_small_for_its_parts_is_a_run_error_naming_both() {
    let l = line(20, 1, 3, 2, 5, Start::AllParts, PartsTime::Station, None);
    let mut run = l.model.build(0);
    run.init().unwrap();
    let error = run.advance_to(secs(30)).unwrap_err().error;
    let RunError::LoadTooBig {
        carrier,
        station,
        needed,
        free,
        time,
    } = error.clone()
    else {
        panic!("{error:?}")
    };
    assert_eq!((station, needed, free, time), (l.assembly, 3, 2, secs(20)));
    assert!(
        error.to_string().contains(&format!("MU {carrier}")),
        "{error}"
    );
}

/// A loop of `carriers` pallets: a Source with a limit into a Buffer, an Assembly station loading
/// `count` parts onto each, a Disassembly station sending the parts to a Drain by its exit 2 and
/// the pallet back to the Buffer by exit 1.
struct Loop {
    model: ModelDescription,
    pallets: u32,
    store: u32,
    assembly: u32,
    disassembly: u32,
    out: u32,
}

fn pallet_loop(carriers: u32, count: u32, unload: UnloadCount) -> Loop {
    let mut model = ModelDescription::new();
    let pallet = model.add_separate_mu_kind(
        MuKind {
            length: 1.2,
            width: 0.8,
            booking_point: 0.5,
        },
        Vec::new(),
    );
    model.set_capacity(pallet, 4);
    let product = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    let pallets = model.add_source(secs(1));
    model.set_mu_kind(pallets, pallet);
    model.set_source_limit(pallets, Some(carriers));
    let store = model.add_buffer(crabsim::Capacity::Unlimited);
    let parts = model.add_source(secs(2));
    model.set_mu_kind(parts, product);
    let assembly = model.add_assembly_station(
        secs(3),
        never_fails(),
        Assembly {
            main: Select::From(store),
            parts: vec![PartEntry { select: Select::Kinds(vec![product]), count: PartCount::Fixed(count), matching: None, process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let disassembly = model.add_disassembly_station(
        secs(4),
        never_fails(),
        Disassembly {
            unload: vec![UnloadEntry {
                select: UnloadSelect::Kinds(vec![product]),
                count: unload,
                exit: 1,
            }],
        },
    );
    let out = model.add_drain();
    model.connect(pallets, store);
    model.connect(store, assembly);
    model.connect(parts, assembly);
    model.connect(assembly, disassembly);
    model.connect(disassembly, store);
    model.connect(disassembly, out);
    Loop {
        model,
        pallets,
        store,
        assembly,
        disassembly,
        out,
    }
}

#[test]
fn a_loop_keeps_its_carriers_as_a_disassembly_station_sends_the_parts_on_and_the_carrier_back() {
    let l = pallet_loop(2, 2, UnloadCount::All);
    let (run, occurrences) = run_to(&l.model, 3600);
    let state = run.state();
    // Exactly two pallets: the Source made both, then stayed idle for good.
    let source = object(&state, l.pallets);
    assert_eq!(
        source.made.unwrap(),
        crabsim::SourceMade { made: 2, limit: 2 }
    );
    assert_eq!(source.process, ProcessState::Idle);
    let pallets: Vec<u32> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::MuCreated { mu_id, at, .. } if at == l.pallets => Some(mu_id),
            _ => None,
        })
        .collect();
    assert_eq!(pallets.len(), 2);
    // Every product reached the Drain, and only products: the pallets went back to the store.
    let into_drain = moves(&occurrences, l.disassembly, l.out);
    let back = moves(&occurrences, l.disassembly, l.store);
    assert!(into_drain.len() > 500, "{}", into_drain.len());
    assert!(
        back.iter().all(|(pallet, _)| pallets.contains(pallet)),
        "{back:?}"
    );
    assert_eq!(
        object(&state, l.out).statistics.mus_in as usize,
        into_drain.len()
    );
    // Every product loaded either reached the Drain or is on a pallet now.
    let carried_now: usize = state.loads.iter().map(|load| load.carried.len()).sum();
    assert_eq!(loaded(&occurrences).len(), into_drain.len() + carried_now);
    // Each product leaves before its pallet, which follows at the same instant.
    for &(pallet, at) in &back {
        let products: Vec<u32> = occurrences
            .iter()
            .filter(|o| o.time == secs(at) && matches!(o.kind, OccurrenceKind::Unloaded { carrier, .. } if carrier == pallet))
            .map(|o| match o.kind {
                OccurrenceKind::Unloaded { mu, .. } => mu,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(products.len(), 2, "pallet {pallet} at {at}");
    }
    // Every pallet still in the run: two, wherever they are.
    let pallets_held: usize = state
        .objects
        .iter()
        .map(|o| o.contents.iter().filter(|mu| pallets.contains(mu)).count())
        .sum();
    assert_eq!(pallets_held, 2);
}

#[test]
fn a_disassembly_station_takes_off_only_as_many_as_its_entry_says_and_the_rest_stay_on() {
    let l = pallet_loop(1, 3, UnloadCount::UpTo(1));
    let mut run = l.model.build(0);
    run.set_recording(Recording::ALL);
    run.init().unwrap();
    // The pallet is in at 1 s, three products at 2, 4 and 6 s, work 6 to 9 s, disassembly 9 to
    // 13 s, when one product leaves and the pallet goes back with the other two.
    let occurrences = run.advance_to(secs(12)).unwrap();
    assert_eq!(
        loaded(&occurrences).iter().map(|l| l.3).collect::<Vec<_>>(),
        vec![2, 4, 6]
    );
    let failure = run.advance_to(secs(60)).unwrap_err();
    let unloaded: Vec<u32> = failure
        .occurrences
        .iter()
        .filter(|o| matches!(o.kind, OccurrenceKind::Unloaded { .. }))
        .map(|o| o.time.as_secs() as u32)
        .collect();
    assert_eq!(unloaded, vec![13]);
    assert_eq!(moves(&failure.occurrences, l.disassembly, l.out).len(), 1);
    assert_eq!(moves(&failure.occurrences, l.disassembly, l.store).len(), 1);
    // Back at the Assembly station it has room for 4 and carries 2, so 3 more don't fit.
    let RunError::LoadTooBig {
        station,
        needed,
        free,
        time,
        ..
    } = failure.error
    else {
        panic!("{:?}", failure.error)
    };
    assert_eq!((station, needed, free, time), (l.assembly, 3, 2, secs(13)));
}

#[test]
fn a_disassembly_station_with_an_unload_time_hands_each_part_over_in_turn() {
    let mut l = pallet_loop(1, 2, UnloadCount::All);
    l.model
        .set_handling_times(l.disassembly, SimTime::ZERO, secs(1));
    let (_, occurrences) = run_to(&l.model, 30);
    // The pallet is in at 1 s, two products at 2 and 4 s, work 4 to 7 s, then disassembly 7 to
    // 11 s; each product takes 1 s, and the pallet another 1 s.
    let handling: Vec<(u64, u32)> = occurrences
        .iter()
        .filter_map(|o| match o.kind {
            OccurrenceKind::Handling {
                at,
                loading: false,
                mu_id,
                ..
            } if at == l.disassembly => Some((o.time.as_secs(), mu_id)),
            _ => None,
        })
        .collect();
    let first: Vec<u64> = handling.iter().take(3).map(|&(at, _)| at).collect();
    assert_eq!(first, vec![11, 12, 13]);
    assert_eq!(
        moves(&occurrences, l.disassembly, l.out)
            .iter()
            .take(2)
            .map(|&(_, at)| at)
            .collect::<Vec<_>>(),
        vec![12, 13]
    );
    assert_eq!(
        moves(&occurrences, l.disassembly, l.store)
            .first()
            .map(|&(_, at)| at),
        Some(14)
    );
}

#[test]
fn a_drain_deletes_a_carrier_with_its_whole_load_at_any_depth() {
    // Frames carrying boxes carrying parts: one Assembly station loads two parts onto a box, the
    // next loads the box onto a frame, and a Drain takes the frame.
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(
        MuKind {
            length: 1.2,
            width: 0.8,
            booking_point: 0.5,
        },
        Vec::new(),
    );
    let crate_kind = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(frame, 1);
    model.set_capacity(crate_kind, 2);
    let frames = model.add_source(secs(10));
    model.set_mu_kind(frames, frame);
    let crates = model.add_source(secs(10));
    model.set_mu_kind(crates, crate_kind);
    let parts = model.add_source(secs(1));
    let packing = model.add_assembly_station(
        secs(1),
        never_fails(),
        Assembly {
            main: Select::From(crates),
            parts: vec![PartEntry { select: Select::From(parts), count: PartCount::Fixed(2), matching: None, process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let mounting = model.add_assembly_station(
        secs(1),
        never_fails(),
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry { select: Select::Kinds(vec![crate_kind]), count: PartCount::Fixed(1), matching: None, process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let out = model.add_drain();
    model.connect(crates, packing);
    model.connect(parts, packing);
    model.connect(frames, mounting);
    model.connect(packing, mounting);
    model.connect(mounting, out);
    let (run, occurrences) = run_to(&model, 100);
    let state = run.state();
    assert!(object(&state, out).statistics.mus_in >= 8);
    // Only what is still upstream carries anything: the Drain deleted every load it took.
    let carriers_held: Vec<u32> = state
        .objects
        .iter()
        .flat_map(|o| o.contents.iter().copied())
        .collect();
    assert!(state
        .loads
        .iter()
        .all(|load| carriers_held.contains(&load.carrier)
            || state
                .loads
                .iter()
                .any(|outer| outer.carried.iter().any(|c| c.mu_id == load.carrier))));
    let deleted: Vec<u32> = loaded(&occurrences)
        .iter()
        .map(|l| l.1)
        .filter(|&mu| run.location_of(mu).is_none())
        .collect();
    assert!(deleted.len() >= 24, "{}", deleted.len());
}

#[test]
fn a_disassembly_station_finds_what_its_entries_name_at_any_depth() {
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(
        MuKind {
            length: 1.2,
            width: 0.8,
            booking_point: 0.5,
        },
        Vec::new(),
    );
    let crate_kind = model.add_separate_mu_kind(
        MuKind {
            length: 0.5,
            width: 0.5,
            booking_point: 0.5,
        },
        Vec::new(),
    );
    let part = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(frame, 1);
    model.set_capacity(crate_kind, 2);
    let frames = model.add_source(secs(10));
    model.set_mu_kind(frames, frame);
    let crates = model.add_source(secs(10));
    model.set_mu_kind(crates, crate_kind);
    let parts = model.add_source(secs(1));
    model.set_mu_kind(parts, part);
    let packing = model.add_assembly_station(
        secs(1),
        never_fails(),
        Assembly {
            main: Select::From(crates),
            parts: vec![PartEntry { select: Select::From(parts), count: PartCount::Fixed(2), matching: None, process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let mounting = model.add_assembly_station(
        secs(1),
        never_fails(),
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry { select: Select::Kinds(vec![crate_kind]), count: PartCount::Fixed(1), matching: None, process_time: None }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    // Takes one part off the crate on the frame, leaving the crate and its other part on.
    let picking = model.add_disassembly_station(
        secs(1),
        never_fails(),
        Disassembly {
            unload: vec![UnloadEntry {
                select: UnloadSelect::Kinds(vec![part]),
                count: UnloadCount::UpTo(1),
                exit: 1,
            }],
        },
    );
    let frames_out = model.add_drain();
    let parts_out = model.add_drain();
    model.connect(crates, packing);
    model.connect(parts, packing);
    model.connect(frames, mounting);
    model.connect(packing, mounting);
    model.connect(mounting, picking);
    model.connect(picking, frames_out);
    model.connect(picking, parts_out);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    let mut unloaded_from_crates = 0;
    while run.time() < secs(100) {
        let step = run.step().unwrap();
        for o in &step {
            if let OccurrenceKind::Unloaded { mu, at, .. } = o.kind {
                assert_eq!(at, picking);
                // The crate it was on is on a frame.
                let state = run.state();
                assert!(state
                    .loads
                    .iter()
                    .all(|load| load.carried.iter().all(|c| c.mu_id != mu)));
                unloaded_from_crates += 1;
            }
        }
        occurrences.extend(step);
    }
    assert!(unloaded_from_crates >= 8);
    let parts_in = object(&run.state(), parts_out).statistics.mus_in;
    let frames_in = object(&run.state(), frames_out).statistics.mus_in;
    assert_eq!(parts_in, frames_in, "one part each");
    // Each part came off a crate, never off a frame.
    for o in &occurrences {
        if let OccurrenceKind::Unloaded { carrier, .. } = o.kind {
            assert!(occurrences.iter().any(|created| matches!(created.kind, OccurrenceKind::MuCreated { mu_id, kind, .. } if mu_id == carrier && kind == crate_kind)));
        }
    }
}

#[test]
fn a_source_with_a_limit_makes_that_many_and_reset_starts_it_again() {
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(5));
    model.set_source_limit(source, Some(3));
    let out = model.add_drain();
    model.connect(source, out);
    let (mut run, occurrences) = run_to(&model, 100);
    assert_eq!(
        moves(&occurrences, source, out)
            .iter()
            .map(|&(_, at)| at)
            .collect::<Vec<_>>(),
        vec![5, 10, 15]
    );
    let state = run.state();
    assert_eq!(object(&state, source).process, ProcessState::Idle);
    assert_eq!(
        object(&state, source).made,
        Some(crabsim::SourceMade { made: 3, limit: 3 })
    );
    assert_eq!(run.next_event_time(), None, "nothing more to happen");
    run.reset();
    assert_eq!(
        object(&run.state(), source).made,
        Some(crabsim::SourceMade { made: 0, limit: 3 })
    );
    run.init().unwrap();
    run.advance_to(secs(100)).unwrap();
    assert_eq!(object(&run.state(), out).statistics.mus_in, 3);
    // No limit: no count either.
    let mut model = ModelDescription::new();
    let source = model.add_source(secs(5));
    let out = model.add_drain();
    model.connect(source, out);
    assert_eq!(object(&model.build(0).state(), source).made, None);
    // A limit of 0 makes nothing.
    model.set_source_limit(source, Some(0));
    let (run, _) = run_to(&model, 100);
    assert_eq!(object(&run.state(), out).statistics.mus_in, 0);
}

#[test]
fn reset_and_a_checkpoint_carry_the_loads_as_the_run_has_them() {
    let l = pallet_loop(2, 2, UnloadCount::All);
    let mut run = l.model.build(0);
    run.init().unwrap();
    run.advance_to(secs(500)).unwrap();
    let checkpoint = run.clone();
    run.advance_to(secs(1000)).unwrap();
    let mut again = checkpoint;
    again.advance_to(secs(1000)).unwrap();
    assert_eq!(again.state(), run.state());
    run.reset();
    assert!(run.state().loads.is_empty());
    assert_eq!(
        object(&run.state(), l.assembly)
            .joining
            .as_ref()
            .unwrap()
            .parts,
        0
    );
    run.init().unwrap();
    run.advance_to(secs(1000)).unwrap();
    assert_eq!(
        again.state(),
        run.state(),
        "a run after Reset is the same as the first"
    );
}

#[test]
fn the_picture_follows_loads_and_states_as_the_run_has_them() {
    let mut l = pallet_loop(2, 2, UnloadCount::All);
    l.model
        .set_handling_times(l.assembly, secs(1), SimTime::ZERO);
    l.model
        .set_handling_times(l.disassembly, SimTime::ZERO, secs(1));
    let mut run = l.model.build(0);
    run.set_recording(Recording::ALL);
    let occurrences = run.init().unwrap();
    let mut picture = Picture::new();
    picture.observe(&SessionOutput::Occurrences(occurrences));
    picture.observe(&SessionOutput::State(run.state()));
    while run.time() < secs(300) {
        let occurrences = run.step().unwrap();
        let now = run.time();
        picture.observe(&SessionOutput::Occurrences(occurrences));
        picture.observe(&SessionOutput::ShownTime(now));
        if run.next_event_time() == Some(now) {
            continue;
        }
        let state = run.state();
        for load in &state.loads {
            let pictured: Vec<(u32, u32)> =
                load.carried.iter().map(|c| (c.place, c.mu_id)).collect();
            assert_eq!(
                picture.load_of(load.carrier),
                pictured.as_slice(),
                "carrier {} at {now:?}",
                load.carrier
            );
        }
        for id in [l.assembly, l.disassembly] {
            let pictured = picture.object(id).unwrap();
            assert_eq!(
                pictured.process(),
                object(&state, id).process,
                "object {id} at {now:?}"
            );
            assert_eq!(
                pictured.contents(),
                object(&state, id).contents.as_slice(),
                "object {id} at {now:?}"
            );
        }
    }
}

/// Each MU created, with its kind, that is still in the run, carried or not.
fn alive_of_kinds(run: &SimulationRun, occurrences: &[Occurrence], kinds: &[u16]) -> u32 {
    occurrences
        .iter()
        .filter(|o| matches!(o.kind, OccurrenceKind::MuCreated { mu_id, kind, .. } if kinds.contains(&kind) && run.location_of(mu_id).is_some()))
        .count() as u32
}

#[test]
fn a_run_counts_the_mus_of_each_class_carried_ones_too_and_how_long_carriers_go_empty() {
    // Pallets are kind 1, products kind 2: classes of pallets, of products and of both.
    let l = pallet_loop(2, 2, UnloadCount::All);
    let mut run = l.model.build(0);
    run.set_recording(Recording::ALL);
    run.count_mu_classes(vec![vec![1], vec![2], vec![1, 2]]);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(3600)).unwrap());
    let classes = run.state().mu_classes;
    assert_eq!(classes.len(), 3);
    let (pallets, products, both) = (classes[0], classes[1], classes[2]);
    assert_eq!((pallets.mus, pallets.max_mus), (2, 2));
    assert!(pallets.mean_mus > 1.9 && pallets.mean_mus <= 2.0, "{pallets:?}");
    assert_eq!(products.mus, alive_of_kinds(&run, &occurrences, &[2]));
    assert!(products.mus > 0);
    assert_eq!(both.mus, pallets.mus + products.mus);
    assert!((both.mean_mus - pallets.mean_mus - products.mean_mus).abs() < 1e-6, "{classes:?}");
    // A pallet carries nothing while it waits for parts and goes back round: some of the time,
    // never all of it. Products carry nothing, so they have no share.
    let share = pallets.empty_share.unwrap();
    assert!(share > 0.0 && share < 1.0, "{share}");
    assert_eq!(products.empty_share, None);
    assert_eq!(both.empty_share, Some(share));
    // A checkpoint goes on as the run would; statistics starting afresh keep the MUs in the run.
    let mut checkpoint = run.clone();
    run.advance_to(secs(7200)).unwrap();
    checkpoint.advance_to(secs(7200)).unwrap();
    assert_eq!(run.state().mu_classes, checkpoint.state().mu_classes);
    run.clear_statistics();
    let cleared = run.state().mu_classes;
    assert_eq!(cleared[2].max_mus, cleared[2].mus);
    assert_eq!(cleared[0].mean_mus, 2.0);
    // Reset counts from nothing again, then the same as before.
    run.reset();
    assert!(run.state().mu_classes.iter().all(|class| class.mus == 0));
    run.init().unwrap();
    run.advance_to(secs(3600)).unwrap();
    assert_eq!(run.state().mu_classes, classes);
}

#[test]
fn class_averages_begin_when_statistics_do_also_between_two_events() {
    // An MU comes every 100 s and is worked on for 40 s, the next one waiting in the Source: from
    // 190 s on there is one MU until 200 s and two until 240 s.
    let build = |warm_up: Option<u64>| {
        let mut model = ModelDescription::new();
        let source = model.add_source(secs(100));
        let station = model.add_station(secs(40), never_fails());
        let drain = model.add_drain();
        model.connect(source, station);
        model.connect(station, drain);
        let mut run = model.build(0);
        run.count_mu_classes(vec![vec![0]]);
        run.set_warm_up(warm_up.map(secs));
        run.init().unwrap();
        run
    };
    let expected = (1.0 * 10.0 + 2.0 * 30.0) / 40.0;

    let mut cleared = build(None);
    cleared.advance_to(secs(190)).unwrap();
    cleared.clear_statistics();
    assert_eq!(cleared.state().mu_classes[0].mean_mus, 1.0, "nothing measured yet");
    cleared.advance_to(secs(230)).unwrap();
    assert_eq!(cleared.state().mu_classes[0].mean_mus, expected);

    let mut warmed_up = build(Some(190));
    warmed_up.advance_to(secs(230)).unwrap();
    assert_eq!(warmed_up.state().mu_classes[0].mean_mus, expected);
}

#[test]
fn a_drain_deleting_a_carrier_counts_its_whole_load_gone() {
    let l = pallet_loop(1, 2, UnloadCount::All);
    let mut model = l.model;
    // Everything leaves through the Drain: the pallet's way back goes nowhere.
    model.connect(l.assembly, l.out);
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    run.count_mu_classes(vec![vec![0, 1, 2]]);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(600)).unwrap());
    let all = run.state().mu_classes[0];
    assert_eq!(all.mus, alive_of_kinds(&run, &occurrences, &[0, 1, 2]));
}

#[test]
fn a_watch_counts_the_load_of_each_mu_entering() {
    use crabsim::rules::Compare;
    use crabsim::watch::{Watch, Watched};
    let l = pallet_loop(2, 2, UnloadCount::All);
    let load = |object: u32, kinds: Vec<u16>, compare: Compare, value: f64| Watch { object, watched: Watched::Load { kinds, compare, value }, inside: true };
    let mut run = l.model.build(0);
    run.watch(vec![
        // Every pallet comes into the Disassembly station carrying its 2 products (kind 2)...
        load(l.disassembly, vec![2], Compare::Equal, 2.0),
        // ... none of them pallets (kind 1) ...
        load(l.disassembly, vec![1], Compare::Equal, 0.0),
        // ... and every MU into the store carries nothing: each pallet goes back empty.
        load(l.store, Vec::new(), Compare::Equal, 0.0),
        // A limit of 1 on the way into the Disassembly station: every pallet breaks it.
        load(l.disassembly, Vec::new(), Compare::AtMost, 1.0),
    ]);
    run.init().unwrap();
    run.advance_to(secs(3600)).unwrap();
    let state = run.state();
    let breaks: Vec<u64> = state.watches.iter().map(|watch| watch.breaks).collect();
    assert_eq!(&breaks[..3], [0, 0, 0]);
    assert_eq!(breaks[3], object(&state, l.disassembly).statistics.mus_in, "{breaks:?}");
    assert!(breaks[3] > 100);
}

#[test]
fn a_carriers_places_are_arranged_as_given_or_near_square_for_a_capacity_alone() {
    let mut model = ModelDescription::new();
    let tray = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    let crate_kind = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_carrier_places(tray, 3, 2, 2);
    model.set_capacity(crate_kind, 5);
    assert_eq!(model.capacity(tray), 12);
    assert_eq!(model.carrier_places(tray), Some([3, 2, 2]));
    assert_eq!(model.carrier_places(crate_kind), Some([3, 2, 1]), "5 places: 3 along, 2 across");
    assert_eq!(model.carrier_places(0), None, "the built-in MU carries nothing");
}

#[test]
fn an_assembly_station_interrupted_while_receiving_its_final_part_resumes_work_when_back() {
    // Main MU arrives at 10 s; a part comes from a Station with a 5 s unload time, so the Assembly
    // station is Receiving from 10 s to 15 s. Interrupted mid-transfer from 12 s to 120 s (past
    // 15 s + 51 s = 66 s), work must wait frozen and finish at 120 s + 51 s = 171 s, never hang.
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(frame, 1);
    let frames = model.add_source(secs(10));
    model.set_mu_kind(frames, frame);
    model.set_source_limit(frames, Some(1));
    let parts = model.add_source(secs(1));
    model.set_source_limit(parts, Some(1));
    let feeder = model.add_station(secs(1), never_fails());
    model.set_handling_times(feeder, SimTime::ZERO, secs(5));
    let assembly = model.add_assembly_station(
        secs(51),
        never_fails(),
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry {
                select: Select::From(feeder),
                count: PartCount::Fixed(1),
                matching: None,
                process_time: None,
            }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let out = model.add_drain();
    model.connect(frames, assembly);
    model.connect(parts, feeder);
    model.connect(feeder, assembly);
    model.connect(assembly, out);

    // Long stop (repair after 15 + 51 = 66 s): previously hung forever in Processing.
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let init_occ = run.init().unwrap();
    let mut picture = Picture::new();
    picture.observe(&SessionOutput::Occurrences(init_occ));
    picture.observe(&SessionOutput::State(run.state()));
    run.schedule_event(secs(12), EventType::StopOn, assembly)
        .unwrap();
    run.schedule_event(secs(120), EventType::StopOff, assembly)
        .unwrap();
    let mut occurrences = Vec::new();
    while run.time() < secs(200) && run.next_event_time().is_some_and(|t| t <= secs(200)) {
        let step = run.step().unwrap();
        let now = run.time();
        picture.observe(&SessionOutput::Occurrences(step.clone()));
        picture.observe(&SessionOutput::ShownTime(now));
        occurrences.extend(step);
        if run.next_event_time() != Some(now) {
            let state = run.state();
            let pictured = picture.object(assembly).unwrap();
            assert_eq!(
                pictured.process(),
                object(&state, assembly).process,
                "picture process at {now:?}"
            );
            assert_eq!(
                pictured.contents(),
                object(&state, assembly).contents.as_slice(),
                "picture contents at {now:?}"
            );
        }
    }
    run.advance_to(secs(200)).unwrap();
    let left = moves(&occurrences, assembly, out);
    assert_eq!(left.len(), 1, "assembled MU must finish and leave: {left:?}");
    assert_eq!(left[0].1, 171, "51 s of work resuming at 120 s");
    let stats = object(&run.state(), assembly).statistics;
    assert_eq!(stats.time_busy, secs(51));
    assert_eq!(stats.mus_out, 1);

    // Short stop (repair at 25 s, before 15 + 51 = 66 s): work must not tick while stopped.
    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    run.schedule_event(secs(12), EventType::StopOn, assembly)
        .unwrap();
    run.schedule_event(secs(25), EventType::StopOff, assembly)
        .unwrap();
    occurrences.extend(run.advance_to(secs(100)).unwrap());
    let left = moves(&occurrences, assembly, out);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1, 76, "51 s of work resuming at 25 s");
    assert_eq!(object(&run.state(), assembly).statistics.time_busy, secs(51));
}

#[test]
fn a_disassembly_station_unloading_into_a_failing_assembly_station_never_hangs() {
    // Reproduces Trim unload (DisassemblyStation, unload_time = 5 s) feeding an AssemblyStation
    // (start = AllParts, process_time = 51 s, availability = 97 %, repair = 10 min) over 20 days.
    let mut model = ModelDescription::new();
    let carrier = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(carrier, 1);
    let trim = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    let frame = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(frame, 1);

    let carriers = model.add_source(secs(10));
    model.set_mu_kind(carriers, carrier);
    let trims = model.add_source(secs(10));
    model.set_mu_kind(trims, trim);
    let frames = model.add_source(secs(10));
    model.set_mu_kind(frames, frame);

    let trim_load = model.add_assembly_station(
        secs(10),
        never_fails(),
        Assembly {
            main: Select::Kinds(vec![carrier]),
            parts: vec![PartEntry {
                select: Select::Kinds(vec![trim]),
                count: PartCount::Fixed(1),
                matching: None,
                process_time: None,
            }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let trim_unload = model.add_disassembly_station(
        secs(10),
        never_fails(),
        Disassembly {
            unload: vec![UnloadEntry {
                select: UnloadSelect::Kinds(vec![trim]),
                count: UnloadCount::UpTo(1),
                exit: 1,
            }],
        },
    );
    model.set_handling_times(trim_unload, SimTime::ZERO, secs(5));

    let m01_failure = FailureProfile::new(
        0.97,
        Distribution::ERLANG {
            mean: 600_000.0,
            k: 1,
        },
        42,
    );
    let m01 = model.add_assembly_station(
        secs(51),
        m01_failure,
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry {
                select: Select::Kinds(vec![trim]),
                count: PartCount::Fixed(1),
                matching: None,
                process_time: None,
            }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let carrier_out = model.add_drain();
    let seat_out = model.add_drain();

    model.connect(carriers, trim_load);
    model.connect(trims, trim_load);
    model.connect(trim_load, trim_unload);
    model.connect(trim_unload, carrier_out); // exit 0: carrier
    model.connect(trim_unload, m01); // exit 1: trim part
    model.connect(frames, m01);
    model.connect(m01, seat_out);

    let mut run = model.build(7);
    run.init().unwrap();
    run.advance_to(secs(20 * 86_400)).unwrap();
    let state = run.state();
    let m01_state = object(&state, m01);
    let stats = m01_state.statistics;
    assert!(stats.failures > 50, "expected many failures over 20 days: {}", stats.failures);
    // Every completed MU took exactly 51 s of busy time; an in-progress MU took 51 s - remaining.
    let in_progress = match (m01_state.process.clone(), m01_state.remaining) {
        (ProcessState::Processing, Some(left)) => secs(51).saturating_sub(left),
        (ProcessState::Blocked, _) => secs(51),
        _ => SimTime::ZERO,
    };
    let expected_busy = secs(stats.mus_out * 51) + in_progress;
    assert_eq!(
        stats.time_busy, expected_busy,
        "M01 must have zero phantom working time (mus_out={}, time_busy={:?}, expected={:?})",
        stats.mus_out, stats.time_busy, expected_busy
    );
}

#[test]
fn an_assembly_station_interrupted_while_receiving_a_non_final_part_waits_for_the_rest_when_back() {
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(frame, 2);
    let frames = model.add_source(secs(10));
    model.set_mu_kind(frames, frame);
    model.set_source_limit(frames, Some(1));
    let parts = model.add_source(secs(1));
    model.set_source_limit(parts, Some(2));
    let feeder = model.add_station(secs(1), never_fails());
    model.set_handling_times(feeder, SimTime::ZERO, secs(5));
    let assembly = model.add_assembly_station(
        secs(10),
        never_fails(),
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![PartEntry {
                select: Select::From(feeder),
                count: PartCount::Fixed(2),
                matching: None,
                process_time: None,
            }],
            start: Start::AllParts,
            time: PartsTime::Station,
        },
    );
    let out = model.add_drain();
    model.connect(frames, assembly);
    model.connect(parts, feeder);
    model.connect(feeder, assembly);
    model.connect(assembly, out);

    let mut run = model.build(0);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    // Part 1 is reserved at 10 s and arrives at 15 s while assembly is stopped (12..40 s).
    // Part 2 finishes at feeder at 16 s and waits until assembly resumes at 40 s, then unloads
    // 40..45 s, and assembly works 45..55 s.
    run.schedule_event(secs(12), EventType::StopOn, assembly)
        .unwrap();
    run.schedule_event(secs(40), EventType::StopOff, assembly)
        .unwrap();
    occurrences.extend(run.advance_to(secs(80)).unwrap());
    let left = moves(&occurrences, assembly, out);
    assert_eq!(left.len(), 1, "assembled MU must finish: {left:?}");
    assert_eq!(left[0].1, 55, "part 2 arrives at 45 s, 10 s work -> 55 s");
    assert_eq!(object(&run.state(), assembly).statistics.time_busy, secs(10));
}

#[test]
fn each_part_interrupted_while_receiving_preserves_frozen_work_and_resumes_when_back() {
    // Part 1 starts 20 s of work at 15 s (finishing at 35 s). Part 2 comes from a feeder with
    // 5 s unload time, reserved at 17 s (arriving at 22 s). Assembly stops at 19 s (16 s of part 1
    // work left) until 100 s.
    // Case A: part 2 has 5 s work (< 16 s frozen) -> must finish at 100 + 16 = 116 s.
    // Case B: part 2 has 30 s work (> 16 s frozen) -> must finish at 100 + 30 = 130 s.
    for (part2_work, expected_finish) in [(5u64, 116u64), (30u64, 130u64)] {
        let mut model = ModelDescription::new();
        let frame = model.add_separate_mu_kind(MuKind::default(), Vec::new());
        model.set_capacity(frame, 2);
        let frames = model.add_source(secs(10));
        model.set_mu_kind(frames, frame);
        model.set_source_limit(frames, Some(1));
        let fast_parts = model.add_source(secs(15));
        model.set_source_limit(fast_parts, Some(1));
        let slow_parts = model.add_source(secs(16));
        model.set_source_limit(slow_parts, Some(1));
        let feeder = model.add_station(secs(1), never_fails());
        model.set_handling_times(feeder, SimTime::ZERO, secs(5));
        let assembly = model.add_assembly_station(
            secs(5),
            never_fails(),
            Assembly {
                main: Select::Kinds(vec![frame]),
                parts: vec![
                    PartEntry {
                        select: Select::From(fast_parts),
                        count: PartCount::Fixed(1),
                        matching: None,
                        process_time: Some(secs(20)),
                    },
                    PartEntry {
                        select: Select::From(feeder),
                        count: PartCount::Fixed(1),
                        matching: None,
                        process_time: Some(secs(part2_work)),
                    },
                ],
                start: Start::EachPart,
                time: PartsTime::Station,
            },
        );
        let out = model.add_drain();
        model.connect(frames, assembly);
        model.connect(fast_parts, assembly);
        model.connect(slow_parts, feeder);
        model.connect(feeder, assembly);
        model.connect(assembly, out);

        let mut run = model.build(0);
        run.set_recording(Recording::ALL);
        let mut occurrences = run.init().unwrap();
        // Main MU arrives at 10 s, finishes own work at 15 s. Part 1 arrives at 15 s (20 s work).
        // Part 2 leaves slow_parts at 16 s, finishes feeder at 17 s, reserves assembly (17..22 s).
        run.schedule_event(secs(19), EventType::StopOn, assembly)
            .unwrap();
        run.schedule_event(secs(100), EventType::StopOff, assembly)
            .unwrap();
        occurrences.extend(run.advance_to(secs(200)).unwrap());
        let left = moves(&occurrences, assembly, out);
        assert_eq!(
            left.len(),
            1,
            "part2_work={part2_work}: assembled MU must finish: {left:?}"
        );
        assert_eq!(
            left[0].1, expected_finish,
            "part2_work={part2_work}: wrong finish time"
        );
    }
}

#[test]
fn each_part_finishing_work_while_next_part_is_reserved_keeps_entrance_locked() {
    // Main MU finishes own work at 15 s. Part 1 arrives at 15 s (3 s work -> finishes at 18 s).
    // Part 2 is reserved from feeder at 17 s (5 s unload -> arrives at 22 s).
    // Part 3 from another source becomes ready at 19 s (while part 2 is still in flight!).
    // At 18 s when part 1's work finishes, assembly must stay locked (Receiving part 2) and NOT
    // let part 3 slip in before part 2 arrives at 22 s.
    let mut model = ModelDescription::new();
    let frame = model.add_separate_mu_kind(MuKind::default(), Vec::new());
    model.set_capacity(frame, 3);
    let frames = model.add_source(secs(10));
    model.set_mu_kind(frames, frame);
    model.set_source_limit(frames, Some(1));
    let p1_src = model.add_source(secs(15));
    model.set_source_limit(p1_src, Some(1));
    let p2_src = model.add_source(secs(16));
    model.set_source_limit(p2_src, Some(1));
    let feeder = model.add_station(secs(1), never_fails());
    model.set_handling_times(feeder, SimTime::ZERO, secs(5));
    let p3_src = model.add_source(secs(19));
    model.set_source_limit(p3_src, Some(1));
    let assembly = model.add_assembly_station(
        secs(5),
        never_fails(),
        Assembly {
            main: Select::Kinds(vec![frame]),
            parts: vec![
                PartEntry {
                    select: Select::From(p1_src),
                    count: PartCount::Fixed(1),
                    matching: None,
                    process_time: Some(secs(3)),
                },
                PartEntry {
                    select: Select::From(feeder),
                    count: PartCount::Fixed(1),
                    matching: None,
                    process_time: Some(secs(4)),
                },
                PartEntry {
                    select: Select::From(p3_src),
                    count: PartCount::Fixed(1),
                    matching: None,
                    process_time: Some(secs(4)),
                },
            ],
            start: Start::EachPart,
            time: PartsTime::Station,
        },
    );
    let out = model.add_drain();
    model.connect(frames, assembly);
    model.connect(p1_src, assembly);
    model.connect(p2_src, feeder);
    model.connect(feeder, assembly);
    model.connect(p3_src, assembly);
    model.connect(assembly, out);

    let (mut run, _) = run_to(&model, 20);
    assert_eq!(
        object(&run.state(), assembly).process,
        ProcessState::Receiving,
        "at 20 s, part 2 is still in flight so assembly must stay Receiving"
    );
    assert_eq!(
        object(&run.state(), p3_src).contents.len(),
        1,
        "part 3 must wait until part 2 has arrived"
    );
    let more = run.advance_to(secs(50)).unwrap();
    let left = moves(&more, assembly, out);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].1, 26, "part 2 and waiting part 3 both enter at 22 s, 4 s work -> 26 s");
}

