# Engine specialist's memory

## Direction

Marcus's. Agents propose changes in a PR or reply, and never edit this section themselves.

- crabsim exists to simulate long periods as fast as possible: up to 6,000 objects and tens of simulated years per run, with no fixed speed target.
- A feature a model doesn't use costs it nothing, or within about ±2% on the benchmark (decision record, carriers).
- An MU stays 16 bytes. Data for some MUs lives in side tables that only the models using it pay for (carriers and MU attributes round, 2026-12-10).
- User code runs as WebAssembly hooks that act only through crabsim, in a sandbox (ADR 0029).

## Decisions

- Objects live in one `Vec` of an enum (ADR 0005). Blocked predecessors wait by MU (ADR 0018). Every object is interruptible through one struct (ADR 0020). The live session reads ahead with checkpoints and replay (ADR 0002).
- Observers are rows, one attribute and one function each, called after the event with the old and new value, in the order objects changed (ADR 0038 as amended 2026-12-17, issue 338): occurrence order after an event, code's order after a call. Values cross as `Change<T>`, read during the call (interface addition 2).
- One `Type` in `src/types.rs` is every value's type (ADR 0044, issue 403, 2026-12-23), checked as a model is loaded or changed and never read by a run. What a parameter of code may be is `Parameter::read` in the code host, apart from what a type is.
- What a function gives back is declared in its module (interface addition 3), and a value crosses by an import, `give_int` or `give_float`, so a call's four numbers and its answer stay as they were (issue 403 T5, 2026-12-24).
- A process time by code is asked after the event, as every hook is, and replaces the time the MU entered with: objects never call code. That leaves the hot path alone and costs one stale exit an MU, only where it is used.

## Lessons

- In a cloud session a full debug build fills the disk: build with `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0`, and remove `target/debug` when it's full.
- Models without hooks ran 4 to 8% slower after user code's PR 1a, a cost spread over many small changes that profiling didn't pin down.
- Never run `cargo fmt --all`: the repo isn't rustfmt-formatted (wide lines, tabs in the object files), so it rewrites about 250 files. Format only new files, if at all.
- A cold path that calls the same monomorphization of a move function as a hot path (`retry_move_to_successor::<SingleStation>`, `try_to_move_to_successor_with_strategy` with `OnlySuccessor`) gives it a second caller, and LLVM stops inlining it into the hot event handler: +2% instructions on the demo in carriers' PR 1. Give the cold path a strategy type of its own (`Among`, `ByCode`) and compare per-function callgrind totals against `master`. It struck again in PR 2 (`Buffer::offer_next_match` calling `try_to_move_to_successor::<Buffer>`, +0.6% on the buffered line): check every new cold path in an object for calls to the move functions its hot path makes.
- User code's cost is usually its reads, not the call: building an object's whole `ObjectState` per read was about 58% of a polling model's run (2026-12-15). Profile a slow code model with callgrind before blaming wasmtime, and don't trust the Performance window's share when the run computes little: it times one call in 16 and scales it up.
- A boxed `Option` side state checked once per event in `process` (observers, ADR 0038) cost +0.13 to 0.23% instructions on the reference scenarios (callgrind, 2026-12-15): that is the floor for "costs nothing" on the per-event path, mostly layout, not the branch.
- Work done after every event for a set of objects grows with events times that set: the observers' first version read all 8 observed Stations after each event, a third of the seat line's instructions (2026-12-16). What an event changed is already in its occurrences, which every object records through one masked check it pays anyway: turn on the kinds you need and read the objects they name. Never narrow it by assuming what reaches what (Marcus: users' code can affect anything). A check in `OtherObjects::get_mut` cost models that don't use it 1.4%; even one `if` per event around the start cost 0.5%, and giving the feature's runs a cold event path of their own (`process_observed`) brought it to 0. Prove "every change has an occurrence" with a test-only feature over the whole suite (`check-reports`): it found the one gap, a cross conveyor turning busy unreported.
- The code host knows modules only by a bare name: `load_wasm` refuses a duplicate, and `bind` splits `<module>.<function>` at the first `.`, which also keys log lines and the Performance window. Loading two versions of one module needs crabsim-model to give each its own name. A stored run keeps `model_text` but nothing outside the model file (library classes, drafts), so a re-run that depends on those needs a hash or a frozen copy (review of ADR 0040, 2026-12-21).
- The order things changed in is already in the occurrences: to order what code changed, note the occurrence count when something no occurrence names happens (a process time set, an MU attribute's call) and merge by it after the call, rather than hooking every action (observer rows, 2026-12-21). Comparing a code model across builds, subtract a run of the same model without the feature: start-up compiles the module, which differs with the guest crate (80 M instructions on the seat line).
- A live session sends code's log lines as computed, ahead of shown time. Animated, `buffer_instants` bounds how far; a race has no such bound, only the state it sends every `RACE_STATE_INTERVAL`, which it skips while outputs are backlogged. Anything that keeps "what lies after shown time" must be judged for both (review of the Log tab fix, 2026-12-22).
- What ends at a time (a measuring period, a warm-up) ends only when a later event comes or an `advance_to` reaches it: after `step` or `advance_events` the clock can stand at that time with the end still pending. So "has it ended?" is never `time < end`: ask what the ending itself writes (`statistics_since`). Anything reporting a run in place, such as `request_state`'s shortcut, must `advance_to` its own time first (review of the scenario's warm-up, 2026-12-23).
