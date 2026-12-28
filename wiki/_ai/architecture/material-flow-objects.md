---
title: Material Flow Objects (AI context)
for: architecture/material-flow-objects.md
section: architecture
---

## Facts
- `enum ModelObject { Source, Station(SingleStation), MultiStation, Buffer, Drain, Conveyor(Box<Conveyor>), #[cfg(test)] RecordsThenFails }`; traits dispatched by `on_the_object!`; every entry 592 bytes (a size test, ADR 0005 amended)
- Traits: `EventInterface` (init, execute_event scheduling through `context.schedule`, reset, report, clear_statistics, ids, seed), `MaterialFlow` (entrance/exit allowed, `accepts` an `Offer`, `arriving`, `reserve`, `process_mu_entrance`, the waiting line, `wake_on_listing`), `Interruptible` (every type, ADR 0020), `SuccessorContainer` (Source, Station, Buffer, Conveyor: successors as ids, distribution, `take_content(now)`, what it offers, `statistics_mut`)
- Station: capacity 1 is a `SingleStation`, above 1 a `MultiStation` (individual or batch start); its time is its plan step's, else its time rules', else its own
- Interruptions: failures of named profiles, stops by hand (`StopOn`/`StopOff`), pauses (`PauseOn`/`PauseOff`), kept by `Interruptions`; first freezes work, last to end resumes; completion time = entry + process time + time interrupted, overlaps once
- `state()` reports the most serious as `interrupted` (Failed > Stopped > Paused) and all of them, with since when, in `interruptions`
- `FailureProfile::new(availability, mttr_distribution, seed)`; an object has a list of them, each with its stream and time basis; time between failures `TimeBetweenFailures` (ADR 0032): exponential by default with mean mttr_mean / (1/availability - 1), constant or Erlang with that mean, or `Given` (availability follows); 1.0 = never fails
- Source creates the first MU at Init, ready after one interval, the next once one moves; never takes MUs; interrupted, its interval freezes; `set_source_orders`: works off an order list (a table's rows, `src/orders.rs`), Idle while no order has begun, woken by `OrderDue` at a start or when the list changes
- A successor taking a conveyor's MU reserves a place and is Receiving until it arrives (see Conveyors)
- Drain: entrance open unless interrupted, records `MuLeft` and exit statistics, keeps no MU

## Invariants
- Every object calls `update_statistics` at the end of everything it handles
- Every object implements `reset` fully, incl. starting MUs; new fields need reset tests
- Random failures carry on under a stop by hand

## Pitfalls
- Buffer: `VecDeque` of MUs in entry order with each one's ready time; `Capacity::Limited(n)` or `Unlimited` (ADR 0019); `dwelling_time`; `ExitStrategy` picks the offered MU (`offered`), so movement code never knows it; one `MUExit` per MU at the end of its dwelling; `pass_on` moves every ready MU until refused, then blocked; retries to its own waiting predecessors after any MU left; reports `Idle` empty, `Processing` holding, `Blocked`; starting MUs; interrupted, it takes and releases nothing, its dwelling running on unless `stop_freezes_dwelling`

## Code locations
- `src/materialflow_objects/model_object.rs`, `flows.rs`, `interruptions.rs`, `source.rs`, `station.rs`, `multi_station.rs`, `buffer.rs`, `drain.rs`, `conveyor.rs`, `cross.rs`
- `src/random_numbers.rs`, `src/statistics.rs`
