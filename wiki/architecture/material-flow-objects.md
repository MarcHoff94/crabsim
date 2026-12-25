---
title: Material Flow Objects
section: architecture
related:
  - material-flow-model
  - blocked-retry
  - moveable-units
  - conveyors
---

# Material Flow Objects

## Storage

A run holds its objects as one `Vec<ModelObject>`, indexed by id (ADR 0005):

```rust
pub enum ModelObject {
    Source(Source),
    Station(SingleStation),       // a Station of capacity 1, the cheaper path
    MultiStation(MultiStation),   // a Station with a capacity above 1
    Buffer(Buffer),
    Drain(Drain),
    Conveyor(Box<Conveyor>),      // a conveyor or cross conveyor, boxed: every entry takes the largest's size
    #[cfg(test)]
    RecordsThenFails(RecordsThenFails),  // only tests fail part way through an event
}
```

Every entry is 592 bytes, which a size test keeps it at (ADR 0005, amended).

`ModelObject` implements every trait by dispatching with a `match` (the `on_the_object!` macro), so there are no trait objects and no downcasts. Objects refer to each other by id only: `succ` and `blockedlist` hold ids. While one object handles an event it reaches the others through `OtherObjects`, which the run builds by splitting the `Vec` around it.

## Traits

```
EventInterface
  init(context) → first events
  execute_event(context, eventtype, others)   schedules what follows through context.schedule
  reset()                     back to the default state
  report(now) → ObjectState    state and statistics
  clear_statistics(now)
  get/set_object_id, set_random_seed

MaterialFlow : EventInterface
  is_entrance_allowed, is_exit_allowed
  accepts(offer, now)         for an object whose geometry counts: does this MU fit now
  arriving, reserve           a conveyor's handover: who hands it, and a place reserved for it
  process_mu_entrance(mu, arrival, context) → maybe an event
  add_blocked, relist_blocked, notify_blocked_predecessors, wake_on_listing

Interruptible                every type: failures, stops by hand and pauses (ADR 0020)
  interruption_parts, stop_began, stop_ended, handle_interruption

SuccessorContainer            Source, Station, Buffer and Conveyor
  successors() → &[u32], distribution_mut, succ_pointer, succ_pointer_mut
  take_content(now), offered_since, offered_kind, offered_mu, clear_content_and_idle, statistics_mut
```

`SuccessorContainer` is what `try_to_move_to_successor` works on, so it needs no concrete type. `Interruptions` keeps an object's interruptions and failure profiles in one place, and the type only says what stopping and resuming mean for it.

Every object must:
- tell its `StatisticsKeeper` what it ended up doing, at the end of everything it handles (`update_statistics`),
- return to its default state in `reset`, including configured starting MUs. A new field needs resetting, and a reset test in `tests/simulation_run.rs`.

## Source

- Creates an MU every interval (`proc_time`), the first at Init, recording `MuCreated` with its kind, and schedules its `MUExit` for when the interval is over.
- On `MUExit` it passes the MU on, and once it has moved, creates the next. Refused everywhere, it is `Blocked` and waits in line; it answers a retry only once its MU's interval is over.
- It never takes an MU. Interrupted, its interval freezes, so its next MU comes later by the interruption's length.
- With a limit it stays `Idle` for good once it has made that many. With an order list (`set_source_orders`, ADR 0044, `src/orders.rs`) it works off a table's rows in order, each row's count of its MU class from its start on, and is `Idle` while no order has begun. Its limit is then 0, so a Source without a list pays nothing for them.

## Station (`SingleStation` and `MultiStation`)

A Station of capacity 1 is a `SingleStation`, the cheaper path; one with a capacity above 1 is a `MultiStation`: one machine working on several MUs at once, starting each on entry or all once full (`StartMode`).

- **Its time** for an MU is its plan step's own time when the MU is on plan there, else its time rules' (ADR 0030), else its own (`proc_time`, which an intervention can change during a run).
- **Entrance** is open only when it has room and isn't interrupted; a Station of capacity 1 also closes it while receiving. **Exit** is allowed when an MU's work is finished and it isn't interrupted.
- **Work:** an MU entering starts work: `WorkStarted`, then an `MUExit` when its time is up. On it the Station records `WorkFinished` and passes the MU on. Moved, it sends retries to those waiting; refused everywhere, it is Blocked. Work outranks blocking: a `MultiStation` is Blocked only with nothing in work.
- **Interruptions** (ADR 0020): random failures of its failure profiles, stops by hand (`StopOn`, `StopOff`) and pauses (`PauseOn`, `PauseOff`), kept by its `Interruptions`. Overlapping ones make one interruption: only the first freezes the work (the time left saved, `stop_count` bumped so queued exits go stale), and only the last to end resumes it. So completion time is entry plus process time plus time interrupted, overlaps counted once. A stop by hand counts as a failure in statistics; a pause doesn't count against availability.
- `state()` reports the most serious active interruption as `interrupted` (failed, then stopped, then paused) and lists every active one, with when it began, in `interruptions`.

### FailureProfile

```rust
FailureProfile::new(
    availability: f32,               // in (0.0, 1.0); 1.0 = never fails
    distribution_mttr: Distribution, // repair time; the time between failures is derived
    seed: u64,
)
```

An object has a list of named, independent profiles (`set_failure_profiles`), each with its own stream and a time basis: simulation, working or processing time, checked lazily. The time between failures has a distribution of its own (`TimeBetweenFailures`, ADR 0032): exponential by default, with the mean `mttr_mean / (1/availability - 1)`, a constant or Erlang shape with that mean, or a `Given` distribution from whose mean the availability follows. `availability = 1.0` makes the profile inactive. Each object's random numbers come from the run's seed and its stream (ADR 0012), and `reseed` keeps each sampler's shape. Distributions are `CONSTANT`, `UNIFORM`, `NORMAL`, `ERLANG` and `EXPONENTIAL`. The demo uses availability 0.9 with an Erlang repair time (mean 60 s, k = 2).

## Buffer

Holds MUs, up to its `Capacity` or without limit (ADR 0019), each for the `dwelling_time` from its own entry, and passes on one at a time.

- **Contents:** a `VecDeque` of MUs in entry order, each with the time its dwelling ends. One dwelling time for all means that is also the order they become ready in.
- **Exit strategy:** `offered` picks the MU to pass on among those whose dwelling time is over: the first in, or the last in. `take_content` and `offered_since` go through it, so the code that moves MUs never knows the strategy.
- **Events:** every MU that enters schedules one `MUExit` for the end of its dwelling time. On it, the Buffer passes on every MU that may leave until one is refused (`pass_on`), and then it is blocked. A blocked Buffer ignores further exits: it already waits in line. On a `BlockedRetry` it does the same, offering only the successor that sent it.
- **Room again:** after any MU has left, it sends retries to the predecessors waiting for it.
- **States:** `Idle` when empty, `Processing` while holding MUs, `Blocked` when an MU that may leave can't. Holding time is kept as busy time.
- **Starting MUs** count as entered at Init, in their order, and Reset brings them back.
- **Interrupted,** it takes and releases nothing. Its dwelling time runs on, unless `stop_freezes_dwelling` freezes it.

## Conveyor

A conveyor has geometry: its MUs take room along it, and the booking point decides when one passes on, so a successor taking one from it reserves a place and is **Receiving** until the MU arrives. See [Conveyors](conveyors.md).

## Drain

- Its entrance is open unless it is interrupted, and predecessors that waited then get retries.
- On entry it counts the exit in its statistics (lead time, exit intervals) and records `MuLeft`. It keeps no MU.
- It handles no events of its own.

## Code references

- `ModelObject`, `OtherObjects`, `on_the_object!` — `src/materialflow_objects/model_object.rs`
- Traits, `MoveableUnit`, `FailureProfile`, `TimeBetweenFailures`, `ProcessState` — `src/materialflow_objects/flows.rs`
- `Interruptions`, `Interruptible` — `src/materialflow_objects/interruptions.rs`
- `MultiStation` — `src/materialflow_objects/multi_station.rs`
- `Conveyor`, `Cross` — `src/materialflow_objects/conveyor.rs`, `cross.rs`
- `Source` — `src/materialflow_objects/source.rs`
- `SingleStation` — `src/materialflow_objects/station.rs`
- `Buffer` — `src/materialflow_objects/buffer.rs`
- `Drain` — `src/materialflow_objects/drain.rs`
- `Distribution`, `DistributionSampler` — `src/random_numbers.rs`
- `StatisticsKeeper` — `src/statistics.rs`
