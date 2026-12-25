---
title: Material Flow Model
section: concepts
related:
  - moveable-units
  - blocked-retry
  - material-flow-objects
---

# Material Flow Model

## Objects

A model is made of material-flow objects, each standing for a real thing. MUs flow through them:

| Object | Role | State |
|---|---|---|
| Source | Creates an MU of its MU class every interval and pushes it on | `SingleStation` aside, every type below can fail, be stopped by hand or be paused |
| Station | Works on an MU for its process time, then pushes it on. With a capacity above 1 it works on several at once (`MultiStation`), starting each on entry or all once full | |
| Buffer | Holds MUs up to a capacity or without limit, each for a dwelling time, and passes them on first in, first out or last in, first out | |
| Drain | Takes MUs out of the model and keeps exit statistics | |
| Conveyor | Carries MUs along its path at its speed, accumulating or not; its MUs take room on it, so a successor reserves a place and is Receiving until one arrives | |
| Cross conveyor | A conveyor of four sides that lets one MU in at a time and turns it out at the side its next destination lists | |

Every type can be interrupted (ADR 0020): random failures from its failure profiles, stops by hand and pauses. See [Material Flow Objects](../architecture/material-flow-objects.md) and [Conveyors](../architecture/conveyors.md).

## Building a model

Models are built through `ModelDescription`:

```rust
let mut model = ModelDescription::new();
let source = model.add_source(SimTime::from_secs(5));
let station = model.add_station(SimTime::from_secs(10), failures);
// also add_buffer, add_conveyor, add_cross_conveyor, set_station_capacity, ...
let drain = model.add_drain();
model.connect(source, station);
model.connect(station, drain);
let mut run = model.build(seed);
```

- Each `add_` returns the new object's id. Ids follow the order objects are added, which is also the order Init visits them.
- `connect(from, to)` adds `to` as the next successor of `from`. Successors are tried in the order they were connected.
- One description builds any number of runs, each with its own seed.
- `add_table` adds a table, an object without connections that lines and code read by index (ADR 0044); `set_table` gives it its rows later, once what they name is in the model.
- It also holds each object's name, position and dimensions, for views. `build` leaves them behind, so they can't change a result.
- It holds the model's MU kinds (an MU's footprint and booking point) and work plans, and each object's distribution strategy, rules and hooks.
- `connect` refuses, panicking as it is made, a successor on a Drain, an edge into a Source, a self-loop and an id not in the model. It doesn't validate the rest of a model's connections; model files are checked by `crabsim-model` before they are built.

## Topology

The topology is a static directed graph. Objects know only their successors, as ids. A successor learns about a predecessor only when that predecessor is refused and lists itself as waiting (see [Blocked Retry Semantics](blocked-retry.md)).

```
Source → Station 1 → Station 2 → Station 3 → ... → Drain
                              ↘ Station 5 → ... ↗
```

## Moves

crabsim uses **push**: when an object is done with its MU, it offers it to its successors. `try_to_move_to_successor` tries them in the order its **distribution strategy** gives (ADR 0016): round robin from `succ_pointer` by default, which moves to one past the chosen successor after a move; weighted, ranking the successors by a weight; by destination, only the successors from which the MU's next destination can be reached (ADR 0025); when/then rules (ADR 0030); or user code's distribution hook (ADR 0029). If every successor refuses, the object becomes `Blocked` and keeps its MU.

A move between objects without geometry takes no simulation time: the MU is in its new object at once. Onto or off a conveyor, the MU travels, and the object taking it reserves a place and is Receiving meanwhile (ADR 0023).

A Buffer's exit strategy picks which MU leaves. Pull, set on the receiving object, isn't built.

## Code references

- `ModelDescription` — `src/model.rs`
- `try_to_move_to_successor`, `Distributing`, `DistributionStrategy`, `RoundRobinStrategy` — `src/materialflow_objects/flows.rs`
- `DistributionRule`, rankings — `src/distribution.rs`; rules — `src/rules.rs`
- `Source`, `SingleStation`, `MultiStation`, `Buffer`, `Drain`, `Conveyor` — `src/materialflow_objects/`
- The demo model — `src/demo.rs`
