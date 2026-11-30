---
title: Event Types (AI context)
for: reference/event-types.md
section: reference
---

## Facts
- `MUExit(ExitTicket)`: a Source's interval, a Station's work or a Buffer's dwelling time is over; ignored if stale (`stop_count`) or for an MU no longer worked on, else the object passes its MU on
- `BlockedRetry { from }`: successor `from` has room; offered to `from` only; runs first at its time
- `StartFailure(ProfileIndex)`/`EndFailure(ProfileIndex)`: random failures of the profile at that place in the object's list; checked lazily against its time basis, requeued for the rest if too little counted
- `StopOn`/`StopOff`: a stop by hand, counts as a failure; `PauseOn`/`PauseOff`: planned, not against availability; both scheduled from outside (`schedule_event`), on any object
- `Conveyor(ConveyorTicket)`: a conveyor's own step (`FrontAtEnd`, `Booked`, `CloseUp`, `Room`, `Wake`, `Straddle`, cross conveyor steps, rear steps for user code), stale once it replans
- `Decided`: user code's answer, handed to the object at once, never queued; `Timer { function, data }`: user code's timer, queued for `NO_OBJECT`
- `EventTemplate { eventtype, exec_time, object_id }` (relative); `ScheduledEvent { time, seq, object_id, eventtype }` (32 bytes)

## Invariants
- Order: earliest time; at one time `BlockedRetry` first; then lowest `seq`
- Events are engine internals; views see only occurrences
- A queue entry stays 32 bytes, which is why `ProfileIndex` is a `u8` and a `ConveyorStep` a plain byte in its ticket

## Code locations
- `src/event.rs`; `ConveyorStep` in `src/materialflow_objects/conveyor.rs`; interruptions in `src/materialflow_objects/interruptions.rs`
