---
title: Conveyors (AI context)
for: architecture/conveyors.md
section: architecture
---

## Facts
- A conveyor (`Conveyor`, spec issue 133, ADR 0021 to 0024) has a length, width, speed, gap and `accumulating`; its MUs are front first, each with its front's position at a time and its speed (the conveyor's, 0 standing, or the slower of two conveyors'), so position later is a formula (ADR 0022)
- It queues only events at which something changes (`EventType::Conveyor`, `ConveyorStep`: `FrontAtEnd`, `Booked`, `CloseUp`, `Room`, `Wake`, `Straddle`, cross conveyor steps, rear steps for user code), all worked out again by `replan` on any change; older ones are voided by a plan count
- It takes an MU only knowing which (`accepts` with an `Offer`): from an object without geometry the booking point enters at the start (booking offset + gap free); from a conveyor the front enters (gap free)
- While predecessors wait in its line it takes an MU only from one answering its retry (`flows::waiting_ahead_of`, ADR 0018 as amended 2026-11-30): its room comes between events and its own `Room` event sends the retries
- The front MU reaching the end is offered; the successor taking it reserves a place (`reserve`) and the MU is handed over as its booking point crosses the end (`hand_over`, ADR 0023)
- Conveyor to conveyor: the second reserves the space under the front (`reserved_by`); the MU is the first's until its booking point crosses, at the slower speed, never into the second's last MU (`tail_lead`); then the second's with its rear on the first (`straddle_from`, `led_by`)
- Receiving: a Station, Buffer or Drain that has reserved a place for a conveyor's MU, doing nothing else (`ProcessState::Receiving`, `time_receiving`, `Reserved` occurrence); a Station of capacity 1 locks its entrance, the others count `incoming`
- A cross conveyor is a conveyor with a `Cross` part: four sides, one MU at a time, its exit chosen as the MU is let in (`decide_exit`), an MU no exit lists going straight across; a turning MU stops at the centre for `switch_time` and leaves sideways lying crosswise; `release_time` after a turned MU
- Statistics: busy in three parts (partly blocked, full, not full), a fill histogram, length taken and crossing times (`BeltKeeper`, `BeltStatistics`); a cross conveyor adds switching share and MUs out by side (`CrossStatistics`)

## Invariants
- A transfer once begun always finishes, even if the receiver is interrupted
- Interrupted, every MU stands and the conveyor takes and passes on none
- A conveyor fed by one predecessor gives the same results with or without the waiting-line rule

## Pitfalls
- `accepts` judges the MU offered: a too-wide MU waits for ever, but holds up no other predecessor, since a retry answered is accepted whoever waits
- A Conveyor is boxed in `ModelObject`, so it doesn't set every object's size

## Code locations
- `Conveyor`, `ConveyorStep`, `replan`, `settle`, `accepts`, `offer`, `hand_over`, `decide_exit` — `src/materialflow_objects/conveyor.rs`
- `Cross`, `Side`, `CrossStatistics` — `src/materialflow_objects/cross.rs`
- `Offer`, `waiting_ahead_of`, `try_to_reserve_successor` — `src/materialflow_objects/flows.rs`
- `BeltKeeper`, `BeltStatistics` — `src/statistics.rs`
