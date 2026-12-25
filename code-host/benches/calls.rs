//! What user code costs a run (spec issue 156, PR 2): the demo model with a distribution hook at
//! every object with more than one successor, as WebAssembly and natively, against the same
//! model without code. `pass` answers default, so its run gives exactly the model's own results
//! and the difference is the call alone; `cycle` is round robin written as code. `own_time` is a
//! process time by code (ADR 0044) at every Station, giving the Station's own, so its run is the
//! model's own as well and the difference is one call an MU and the work begun twice.
//!
//! `cargo bench -p crabsim-code --bench calls`, with `-- --days N` for another length.

use crabsim::hooks::ObjectHooks;
use crabsim::{demo, ModelDescription, ObjectKind, SimTime};
use crabsim_code::{Code, Library, Options};
use std::sync::Arc;
use std::time::Instant;

fn forks(model: &ModelDescription) -> Vec<u32> {
    (0..model.object_count()).filter(|&id| model.successors(id).len() > 1).collect()
}

fn stations(model: &ModelDescription) -> Vec<u32> {
    (0..model.object_count()).filter(|&id| model.kind(id) == ObjectKind::Station).collect()
}

/// The demo model with the function as a distribution at every fork, or as the process time of
/// every Station.
fn with_code(library: Library, function: &str, hooked: Hooked) -> ModelDescription {
    let mut model = demo::model();
    let binding = library.bind(function, &serde_json::Map::new(), &|_| None).expect("the function has no parameters");
    let code = Code::new(Arc::new(library), vec![binding], &model, Options::default()).expect("the module runs");
    model.set_hooks(Box::new(code));
    for id in hooked.objects(&model) {
        let hooks = match hooked {
            Hooked::Forks => ObjectHooks { distribution: Some(0), ..ObjectHooks::default() },
            Hooked::Stations => ObjectHooks { process_time: Some(0), ..ObjectHooks::default() },
        };
        model.set_object_hooks(id, hooks);
    }
    model
}

#[derive(Clone, Copy)]
enum Hooked {
    Forks,
    Stations,
}

impl Hooked {
    fn objects(self, model: &ModelDescription) -> Vec<u32> {
        match self {
            Hooked::Forks => forks(model),
            Hooked::Stations => stations(model),
        }
    }
}

struct Measured {
    events: u64,
    calls: u64,
    wall: f64,
    hash: u64,
}

fn measure(model: &ModelDescription, hooked: Hooked, length: SimTime) -> Measured {
    let mut run = model.build(0);
    let start = Instant::now();
    run.init().unwrap();
    run.advance_to(length).unwrap();
    let wall = start.elapsed().as_secs_f64();
    let state = run.state();
    // One for each MU a fork passes on, or a Station takes.
    let calls = hooked
        .objects(model)
        .iter()
        .map(|&id| &state.objects[id as usize].statistics)
        .map(|statistics| match hooked {
            Hooked::Forks => statistics.mus_out,
            Hooked::Stations => statistics.mus_in,
        })
        .sum();
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{state:?}").hash(&mut hasher);
    Measured { events: run.events_processed(), calls, wall, hash: hasher.finish() }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let days = args.iter().position(|arg| arg == "--days").and_then(|at| args.get(at + 1)).and_then(|days| days.parse().ok()).unwrap_or(30u64);
    let length = SimTime::from_secs(days * 86_400);
    let wasm = std::fs::read(crabsim_code::testing::routing()).expect("the example module builds");
    let library = || {
        let mut library = Library::new();
        library.load_wasm("routing", &wasm).unwrap();
        library
    };
    let native = || {
        let mut library = Library::new();
        library.add_native(crabsim_guest::native_module!("routing", [routing::pass, routing::cycle, routing::own_time])).unwrap();
        library
    };
    // `cargo test --all-targets` runs this without `--bench`: then it only checks that a hook
    // answering default, or a Station's own time, changes nothing, both ways.
    if !args.iter().any(|arg| arg == "--bench") {
        let day = SimTime::from_secs(86_400);
        for (function, hooked) in [("routing.pass", Hooked::Forks), ("routing.own_time", Hooked::Stations)] {
            let without = measure(&demo::model(), hooked, day).hash;
            assert_eq!(measure(&with_code(library(), function, hooked), hooked, day).hash, without, "{function} in WebAssembly changes nothing");
            assert_eq!(measure(&with_code(native(), function, hooked), hooked, day).hash, without, "{function} natively changes nothing");
        }
        println!("calls: a hook answering default, or the Station's own time, changes nothing, in WebAssembly and natively");
        return;
    }
    let (forked, timed) = (Hooked::Forks, Hooked::Stations);
    let scenarios: Vec<(&str, Hooked, ModelDescription)> = vec![
        ("without code", forked, demo::model()),
        ("pass, WebAssembly", forked, with_code(library(), "routing.pass", forked)),
        ("pass, native", forked, with_code(native(), "routing.pass", forked)),
        ("cycle, WebAssembly", forked, with_code(library(), "routing.cycle", forked)),
        ("cycle, native", forked, with_code(native(), "routing.cycle", forked)),
        ("own_time, WebAssembly", timed, with_code(library(), "routing.own_time", timed)),
        ("own_time, native", timed, with_code(native(), "routing.own_time", timed)),
    ];
    println!("The demo model for {days} days, a distribution hook at each of its {} forks, or a process time by code at each of its {} Stations\n", forks(&demo::model()).len(), stations(&demo::model()).len());
    println!("{:<22} {:>12} {:>12} {:>14} {:>14} {:>12}", "scenario", "events/s", "sim s/wall s", "calls", "calls/s", "ns a call");
    let mut baseline: Option<(f64, u64)> = None;
    for (name, hooked, model) in &scenarios {
        // The best of three, after one to warm up.
        measure(model, *hooked, SimTime::from_secs(86_400));
        let best = (0..3).map(|_| measure(model, *hooked, length)).min_by(|a, b| a.wall.total_cmp(&b.wall)).unwrap();
        let (base_wall, base_hash) = *baseline.get_or_insert((best.wall, best.hash));
        let per_call = if best.calls > 0 && *name != "without code" { format!("{:.0}", (best.wall - base_wall) * 1e9 / best.calls as f64) } else { "-".to_string() };
        println!(
            "{:<22} {:>11.2}M {:>12.0} {:>14} {:>13.2}M {:>12}{}",
            name,
            best.events as f64 / best.wall / 1e6,
            length.as_secs_f64() / best.wall,
            best.calls,
            best.calls as f64 / best.wall / 1e6,
            per_call,
            if (name.starts_with("pass") || name.starts_with("own_time")) && best.hash != base_hash { "  (results differ!)" } else { "" }
        );
    }
}
