---
title: Simulation Run
section: architecture
related:
  - discrete-event-simulation
  - material-flow-objects
  - event-types
---

# Simulation Run

`SimulationRun` in `src/simulation_run.rs` is one execution of a model, from its Init until it is reset or discarded. It is the engine's public interface, and it knows nothing about views or pacing.

## What it holds

```rust
pub struct SimulationRun {
    objects: Vec<ModelObject>,        // indexed by object id
    queue: BinaryHeap<ScheduledEvent>,
    time: SimTime,
    next_seq: u64,                    // FIFO order within one time
    counted_time: SimTime,            // for the zero-time loop guard
    events_at_this_time: u64,
    seed: u64,
    streams: Vec<u64>,                // each object's stream (ADR 0012)
    rules: Vec<DistributionRule>,     // each object's distribution strategy (ADR 0016)
    routing: Arc<Routing>,            // work plans and destinations
    initialised: bool,
    recording: Recording,
    statistics_since: SimTime,
    hooks: Option<Box<dyn Hooks>>,    // user code, or none (ADR 0029)
    period_end: SimTime,              // measuring periods: one comparison an event
    stretch_next: SimTime,            // rules' `last` stretches: one comparison an event
    context: EventContext,
    // and more: the hook table, measuring periods, watches, time rules, MU locations
}
```

A `ScheduledEvent` is 32 bytes (time, seq, object id, event type), because it is on the per-event path. Build a run through `ModelDescription::build(seed)`, which guarantees each object's id matches its place in the `Vec`.

## Controls

| Method | What it does |
|---|---|
| `init` | Sets t=0, gives each object its own seed, calls each object's `init` in id order and queues the first events without processing them, even those due at t=0. Only allowed from the default state |
| `step` | Processes one event |
| `advance_to(t)` | Processes events up to and including `t`, then leaves the clock at `t` |
| `advance_bounded(t, n)` | The same for at most `n` events. If events are still due, it reports not having reached `t`, and the clock stays at the last event |
| `advance_events(n)` | At most `n` events, however far apart, leaving the clock at the last |
| `reset` | Returns every object to its default state. Objects stay in the model, and configured starting MUs come back as fresh copies |
| `state` | The full typed `RunState`, including each object's statistics |
| `schedule_event` | Queues an event from outside, such as a Pause |
| `set_process_time` | Changes a Station's process time from the next MU on, scheduling nothing |
| `set_object_value` | Changes an object's own attribute (ADR 0044) from now on, scheduling nothing |
| `edit_table` | Changes a table by hand (ADR 0044): a cell, a row, all rows, or back to its class's, scheduling nothing but a look at it by the Sources waiting for an order of it. Unlike a change by code, it stays over Reset |
| `keep_tables` | Makes every table's rows as they are now what Reset puts back |
| `keep_changes_as_default` | Makes changed process times and own attributes the default state, so Reset keeps them |
| `clear_statistics` | Starts every object's statistics afresh, such as after a warm-up, and changes nothing else |
| `set_measuring_period` | Measures in periods from when statistics begin, each period's figures one sample, reported in `RunState::periods` |
| `watch` | Which MUs watched objects may take (ADR 0030), a setting Reset keeps; only runs judging expectations use it |
| `location_of` | The object holding an MU, from a table every move writes (`src/locations.rs`) |
| `take_decisions` | The decisions recorded since last taken, when the recording names them |
| `set_recording` | Which occurrence kinds to keep from now on: `Recording::NOTHING` (the default), `ALL` (every occurrence of the material flow) or `only(&[...])`, and `with` one kind more, such as `Recording::ALL.with(OccurrenceType::Decided)` for the decision record, which `ALL` leaves out |

Advancing before Init, or Init twice, returns an error rather than panicking. Splitting an advance up gives exactly the same result as advancing at once.

## Processing an event

1. Close a measuring period if the next event lies beyond it. Count events at the next event's time. Past `ZERO_TIME_EVENT_LIMIT` the run returns `RunError::ZeroTimeLoop` and leaves the event queued, so it keeps refusing until Reset; beyond `flows::TIME_LIMIT` (about 8,900 years) it returns `RunError::BeyondTimeLimit`.
2. Pop the event. Roll the rules' stretches if it reaches the next boundary. The clock moves to its time.
3. Split the objects around the one named, and call its `execute_event` with the `EventContext` and `OtherObjects`. The object schedules what follows through `EventContext::schedule`.
4. Move the events scheduled into the queue at `now + exec_time`, each with the next `seq`. The list is handed back emptied, so scheduling allocates nothing once it has grown.
5. If the event noted calls of user code, make them now, first noted first, each counting toward `ZERO_TIME_EVENT_LIMIT`.

A `Timer` of user code is queued for no object and found by the same check. Any other event for an id not in the model returns `RunError::UnknownObject`, and an error from an object becomes `RunError::ObjectFailed`. An advance that fails returns `AdvanceFailure`, holding the error and everything recorded before it, so no caller loses occurrences.

## Order at one time

`ScheduledEvent::cmp` orders by time, then puts `BlockedRetry` before everything else, then by `seq`. `BinaryHeap` is a max-heap, so the comparisons are reversed. Preserve `seq` assignment when changing scheduling: the same seed on the same version must always give identical results.

## Results

- **Occurrences** come back from each advance, only for the kinds being recorded. Objects record them through `EventContext::record`, which costs one predictable check when nothing is recorded.
- **Decisions** (ADR 0030's decision record, `src/decisions.rs`), kept only when the recording names them: each decision by rules, a Station's process-time lines or code's distribution hook leaves a small `Decided` occurrence, and the run keeps the decision itself beside the occurrences, in the same order (`take_decisions`), with the MU, what it read with the values it found, the line that held and the answer, so no occurrence owns anything on the heap. Where the MU went is its next `MuMoved` out of the deciding object (`decisions::moved`, `made`). They are made on rules' and code's cold path, so a model without either pays nothing.
- **State** comes from `state()` at any time, including after an error: each object's `ObjectState`, with contents, process state, stop and every active interruption, remaining time, waiting predecessors, successors, capacity, process times and fixed-size `ObjectStatistics`.

A headless run records nothing, so its memory stays flat however long it runs.

## Stale exits

The heap can't cancel events. A Station's `MUExit` carries an `ExitTicket` with the MU's id and the Station's `stop_count` when it was scheduled. A stop bumps `stop_count`, so the queued exit is ignored as stale when it fires, and resuming schedules a new exit for the remaining process time.

## Code references

- `SimulationRun`, `HookRun`, `ZERO_TIME_EVENT_LIMIT` — `src/simulation_run.rs`
- `MuLocations` — `src/locations.rs`
- `ScheduledEvent`, `EventContext`, `ExitTicket` — `src/event.rs`
- `RunState`, `ObjectState`, `Recording` — `src/report.rs`
- `RunError`, `AdvanceFailure` — `src/error.rs`
