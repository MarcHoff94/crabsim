---
title: Event Types
section: reference
related:
  - discrete-event-simulation
  - blocked-retry
  - conveyors
  - simulation-run
---

# Event Types

Defined in `src/event.rs` as `pub enum EventType`. Events are engine internals: views never see them, only the occurrences objects record.

### MUExit(ExitTicket)

**Fires when** an object is done with an MU: a Source's interval, a Station's work or a Buffer's dwelling time is over.

**Scheduled by** a Source as it creates an MU, a Station as its work starts or resumes after an interruption, for the time left, and a Buffer for each MU as it enters.

**On dispatch:** ignored if the ticket is stale, its `stop_count` older than the object's, or it names an MU the object no longer works on. Otherwise the object tries to pass its MU on (`try_to_move_to_successor`), and a Buffer or a Station with capacity passes on every MU that may leave until one is refused. Moved, it sends retries to those waiting for it; refused everywhere, it is Blocked.

`ExitTicket { mu_id, stop_count }` exists because the heap can't cancel events.

### BlockedRetry { from }

**Fires when** the successor `from` has room, at the same time, ahead of every other event at that time.

**Scheduled by** `retries_for_blocked`: one per waiting predecessor, longest-waiting first.

**On dispatch:** the predecessor offers its MU to `from` only (`retry_move_to_successor`). Refused, it is back in the place it had in the line; found interrupted, it keeps its place too.

### StartFailure(ProfileIndex) and EndFailure(ProfileIndex)

A random failure of the object's failure profile at that place in its list (ADR 0020). Any object can have profiles, each independent, with its own stream and time basis.

- `StartFailure`: queued by `init` and after each repair, at the earliest the failure could come. If the profile's time basis (working or processing time) counted too little by then, it is queued again for the rest. Otherwise the failure begins and `EndFailure` is queued after a sampled repair time.
- `EndFailure`: ends that profile's failure and queues its next `StartFailure`. The object resumes once no other interruption is active.

### StopOn and StopOff

A stop by hand, scheduled from outside the model (`schedule_event`), which the live session does. It counts as a failure in statistics, and random failures carry on underneath it.

### PauseOn and PauseOff

A planned interruption, scheduled from outside the model. It doesn't count against availability.

Overlapping interruptions make one interruption of the object. Only the first freezes its work, and only the last to end resumes it.

### Conveyor(ConveyorTicket)

A conveyor's own event, for the plan it was queued in: stale when the conveyor has worked out its events again since. Its `ConveyorStep`:
- `FrontAtEnd`: the front MU reaches the end and is offered.
- `Booked`: its booking point crosses the end, so it goes to the successor that took it.
- `CloseUp`: an MU catches up with the one ahead.
- `Room`: room at the start, so retries go to those waiting.
- `Wake`: something changed from outside; work the events out again.
- `Straddle`: an MU on two conveyors passed a point.
- `Centre`, `Switched`, `Released` and `Decide`: a cross conveyor's turning and choosing.
- `RearIn` and `RearOff`: an MU's rear crossing, for user code.

See [Conveyors](../architecture/conveyors.md).

### Decided

User code answered which successor gets an object's MU (ADR 0029). The run hands it to the object at once, never through the queue.

### Timer { function, data }

A timer user code started. It is queued for no object (`NO_OBJECT`), and the run calls `function` with `data`.

## EventTemplate

```rust
pub struct EventTemplate {
    pub eventtype: EventType,
    pub exec_time: SimTime,  // from now
    pub object_id: u32,      // who gets it
}
```

Objects queue them through `EventContext::schedule`, in the order ties should run.

## ScheduledEvent

```rust
pub struct ScheduledEvent {   // 32 bytes, on the per-event path
    pub time: SimTime,        // now + exec_time
    pub seq: u64,             // assigned by the run, for FIFO order
    pub object_id: u32,
    pub eventtype: EventType,
}
```

Order: earliest time first; at one time, `BlockedRetry` first; then lowest `seq`.

## Code references

- `EventType`, `EventTemplate`, `ScheduledEvent`, `ExitTicket`, `ProfileIndex`, `NO_OBJECT` — `src/event.rs`
- `ConveyorStep`, `ConveyorTicket` — `src/materialflow_objects/conveyor.rs`
- `Interruptions`, `Interruptible` — `src/materialflow_objects/interruptions.rs`
- `retries_for_blocked`, `retry_move_to_successor` — `src/materialflow_objects/flows.rs`
