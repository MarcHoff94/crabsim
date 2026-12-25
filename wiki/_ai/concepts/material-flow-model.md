---
title: Material Flow Model (AI context)
for: concepts/material-flow-model.md
section: concepts
---

## Facts
- Object types: Source (an MU of its MU class every interval), Station (capacity 1 a `SingleStation`, above 1 a `MultiStation`), Buffer (capacity or unlimited, dwelling time, FIFO or LIFO), Drain (takes MUs out, exit statistics), Conveyor (geometry, ADR 0021 to 0024), cross conveyor (a conveyor with a `Cross` part)
- Every type can be interrupted (ADR 0020): failures, stops by hand, pauses
- Built through `ModelDescription`: `add_source/add_station/add_station_holding/add_buffer/add_drain/add_conveyor/add_cross_conveyor` return ids (= Init order), `connect(from, to)` appends a successor, `connect_at` names a cross conveyor's side, `build(seed)` gives a run; one description builds many runs
- `add_table` adds a table (an object, no connections, read by index in lines and code, ADR 0044), `set_table` gives it its rows later, `add_inner_table` one inside a cell or attribute
- It also holds MU kinds, work plans, distribution strategies, rules and hooks; names, positions, dimensions are for views and dropped by `build`
- Topology is static; objects know only successor ids; predecessors appear only in `blockedlist`
- Push: `try_to_move_to_successor` tries successors in the order the distribution strategy gives: round robin from `succ_pointer` (default), weighted (ADR 0016), by destination (ADR 0025), rules (ADR 0030) or code (ADR 0029); all refuse → `Blocked`
- A move between objects without geometry takes no time; onto or off a conveyor the taker reserves a place and is Receiving

## Invariants
- Round robin tries successors in the order connected, from `succ_pointer`

## Pitfalls
- `connect` panics as it is made on a successor on a Drain, an edge into a Source, a self-loop or an unknown id; the rest of a model's connections are checked only by `crabsim-model`
- Pull isn't built

## Code locations
- `ModelDescription` — `src/model.rs`
- `try_to_move_to_successor`, `Distributing`, `DistributionStrategy` — `src/materialflow_objects/flows.rs`
- `DistributionRule` — `src/distribution.rs`; rules — `src/rules.rs`
- Demo model — `src/demo.rs`
