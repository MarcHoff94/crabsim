---
title: Conveyors
section: architecture
related:
  - moveable-units
  - material-flow-objects
  - blocked-retry
  - event-types
---

# Conveyors

## Why they are different

Every other object holds its MUs without saying where they are, so an MU moves from one to the next in an instant. A conveyor has a length, a width and a speed, and its MUs take room on it. So geometry decides what fits and when an MU passes on (ADR 0021 to ADR 0024, spec issue 133), and each MU has a footprint (see [Moveable Units](../concepts/moveable-units.md)).

Moving MUs in small time steps would cost events for nothing, so a conveyor plans their motion in closed form instead (ADR 0022). Each MU on it has its front's position at a time and its speed: the conveyor's, 0 while it stands, or the slower of two conveyors' speeds while it is on both. Its position later is a formula. The conveyor queues only the events at which something changes, at most a few at once, and works them out again whenever anything about it changes (`replan`). Older events are voided by a plan count, as `MUExit` is by `stop_count`.

The full design, and what each choice cost, is in `docs/design/conveyor.md`.

## What it does

- **Taking an MU in.** A conveyor takes an MU only once it knows which one, since an MU may be too wide or too long for it (`accepts`, given an `Offer` with the MU's kind). From an object without geometry, the MU enters with its booking point at the start, so that length plus the gap must be free there. From another conveyor, it enters front first and needs only the gap.
- **The waiting line.** A refused predecessor waits in the conveyor's line, as for any object ([Blocked Retry Semantics](../concepts/blocked-retry.md)), and listing it wakes the conveyor so it can work out when room will come (`wake_on_listing`). Room comes as its MUs move, between events, so the conveyor schedules its own `Room` event, which sends the retries, longest waiting first. While anyone waits, it takes an MU only from a predecessor answering its retry (`flows::waiting_ahead_of`, ADR 0018 as amended). Otherwise the MU close behind one that just went in would reach the end of its own conveyor at that very instant and take the room ahead of the line.
- **Moving.** Accumulating, the default: an MU that can't go on stops, and those behind close up and stop while the rest still move. Non-accumulating: every MU moves as one, at the slowest speed any is held to.
- **Passing an MU on.** When the front MU's front reaches the end, it is offered to the successors. The one that takes it reserves a place (`MaterialFlow::reserve`), and the MU is handed over when its booking point crosses the end (`hand_over`), the booking point deciding every transfer (ADR 0023).
- **Conveyor to conveyor.** The second conveyor reserves the space under the MU's front when the front touches its start (`reserved_by`). The MU stays the first conveyor's until its booking point crosses the end, moving at the slower of the two speeds and never into the second's last MU (`tail_lead`). After that it belongs to the second, with its rear still on the first (`straddle_from`, `led_by`), and the first's MUs behind close up to that rear. Each conveyor wakes the other only when its own MUs start moving differently.
- **Interrupted,** every MU on it stands, and it takes and passes on none. A transfer once begun always finishes.

## Receiving

A Station, Buffer or Drain that has reserved a place for an MU a conveyor is handing over is **Receiving** until the MU's booking point arrives, while it does nothing else: a state of its own (`ProcessState::Receiving`), with its own share of time in the statistics (`time_receiving`) and its own `Reserved` occurrence. A Station of capacity 1 locks its entrance while it receives. A Station with capacity, a Buffer and a Drain count the places they have reserved (`incoming`). An MU being received arrives even if the receiver is interrupted meanwhile. A Station then holds it with its work frozen.

## Cross conveyors

A cross conveyor (spec issue 148) is a conveyor with a `Cross` part, so handover, straddling and waking neighbours are the same code. It has four sides. Each predecessor comes in at a side, and each exit leaves from one, listing the destinations it takes. It holds one MU at a time, on a leg across it from the side the MU came in by.

- **Choosing the exit** happens as an MU is let in (`decide_exit`). Among the exits whose lists take the MU's next destination, straight across included, its own strategy picks the first whose successor would take the MU now, otherwise the first in order, which the MU then waits for. An MU no exit lists goes straight across.
- **Turning.** An MU leaving sideways stops at the centre, stands for the switch time (`switch_time`) and leaves sideways keeping its orientation, so it lies crosswise on what comes next (its width along its way). After a turned MU, the cross conveyor takes no MU for the release time (`release_time`). Interrupted, both times freeze.

## Statistics

A conveyor's busy time has a Station's three parts:
- **partly blocked,** while the MU at its end waits and others still move;
- **full,** while its start is taken so that no MU could enter;
- **not full,** with room at its start.

It also keeps a Buffer's fill histogram, the share of its length its MUs take, and their crossing times from booking point to booking point. A cross conveyor adds its switching share and how many MUs left by each side.

## Code references

- `Conveyor`, `ConveyorStep`, `ConveyorTicket`, `replan`, `settle`, `accepts`, `offer`, `hand_over` — `src/materialflow_objects/conveyor.rs`
- `Cross`, `Side`, `decide_exit` — `src/materialflow_objects/cross.rs`, `src/materialflow_objects/conveyor.rs`
- `Offer`, `waiting_ahead_of`, `try_to_reserve_successor`, `MaterialFlow::reserve` — `src/materialflow_objects/flows.rs`
- `MuKind`, `add_conveyor`, `add_cross_conveyor`, `connect_at`, `set_exit_destinations` — `src/model.rs`
- `BeltKeeper`, `BeltStatistics`, `CrossStatistics` — `src/statistics.rs`, `src/materialflow_objects/cross.rs`
- Tests: `tests/conveyor.rs`, `tests/cross_conveyor.rs`, and the merge tests in `tests/simulation_run.rs`
