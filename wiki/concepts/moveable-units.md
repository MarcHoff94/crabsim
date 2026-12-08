---
title: Moveable Units
section: concepts
related:
  - material-flow-model
  - conveyors
  - blocked-retry
  - event-types
---

# Moveable Units

## What an MU is

A moveable unit (MU) is whatever travels through the model, such as a part, a tote or a pallet. A run handles millions of them, so an MU is a small value of 16 bytes (ADR 0027):

```rust
pub struct MoveableUnit {
    pub id: u32,
    /// The work plan step it is on its way to, or none (ADR 0026).
    pub(crate) step: u16,
    /// The destination a Station's detour sends it to first, or none.
    pub(crate) detour: DestinationId,
    /// When it left its Source in the low 48 bits, as milliseconds, and its kind in the high 16.
    packed: u64,
}
```

`left_source()` and `kind()` read the packed word. 48 bits of milliseconds are about 8,900 years, so a run refuses to go further (`RunError::BeyondTimeLimit`).

## MU classes and kinds

An MU has a footprint, which matters wherever geometry does: on a conveyor (ADR 0021). An MU class in a model file gives it `length`, `width` and `booking_point`, a share of its length from its front, 0 at the front and 1 at the rear. The booking point is where the MU passes from one object to the next (ADR 0023). The built-in class `MU` is a tote of 0.6 by 0.4 m, booked at its centre.

The engine knows only **MU kinds** (`MuKind`), held by the `ModelDescription` (`add_mu_kind`, `set_mu_kind` for a Source), the built-in MU's first. A Source makes every MU of its kind, and each MU carries its kind's `MuKindId`. A kind can have a **work plan**, steps naming destinations, each with an optional process time (`add_mu_kind_with_plan`, ADR 0026). A Source gives each MU its kind's first step, and an MU reaching the destination its step names moves on to the next. Two MU classes alike in every value still get two kinds (`add_separate_mu_kind`), so rules and expectations can tell their MUs apart by class.

## Identity

MU ids are unique across the whole run. The run hands them out through `EventContext::new_mu_id`, starting above the highest id of any configured starting MU. Because a Source creates MUs in order, a lower id from one Source also means an earlier MU.

## Where an MU lives

- **Source:** holds the MU it has created until that MU moves on. It creates its first MU at Init, ready to leave after one interval.
- **Station:** of capacity 1, holds at most one MU, its entrance locked while it does. Of a capacity above 1 (a `MultiStation`), it holds up to that many, in entry order. Starting MUs are part of its default state, worked on from Init and back as fresh copies after Reset.
- **Buffer:** holds MUs in entry order, up to its capacity or without a limit, each for its dwelling time.
- **Conveyor:** holds the MUs on its belt, front first, each where its motion puts it (see [Conveyors](../architecture/conveyors.md)). An MU handed from one conveyor to the next can lie on both.
- **Drain:** keeps none. It counts each MU and records `MuLeft` with its lead time.

## Lifecycle

1. A Source creates the MU with a new id and records `MuCreated`, with its kind.
2. `try_to_move_to_successor` takes it from its holder (`take_content`), records `MuMoved` and hands it to the successor, which works out where its plan stands as it enters (`ModelObject::enter`). A conveyor passes its front MU on by reserving a place at the successor first, which is then Receiving until the MU's booking point arrives.
3. A Station records `WorkStarted`, and `WorkFinished` when its time is up: the plan step's, its time rules', or its own.
4. A Drain records `MuLeft` with the lead time, from leaving its Source to entering the Drain.

## Per-MU data

Nothing is kept per MU that has left unless the run records occurrences (ADR 0004). For the MUs still in it, the run keeps which object holds each (`MuLocations`, `location_of`), a window over the ids from the oldest still in the run, so its memory follows the MUs in the model rather than the run's length. A headless run records nothing by default, so its memory stays flat however long it runs. Tests that check order read `MuLeft` occurrences from a run with recording on.

## Code references

- `MoveableUnit`, `MuKindId` — `src/materialflow_objects/flows.rs`
- `MuKind`, `add_mu_kind`, `add_mu_kind_with_plan`, `add_separate_mu_kind`, `set_mu_kind` — `src/model.rs`
- `Routing`, `PlanStep` — `src/routing.rs`
- `Source::create_mu` — `src/materialflow_objects/source.rs`
- `EventContext::new_mu_id` — `src/event.rs`
- `MuLocations` — `src/locations.rs`
- `Drain::process_mu_entrance` — `src/materialflow_objects/drain.rs`
