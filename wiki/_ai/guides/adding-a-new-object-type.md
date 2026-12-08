---
title: Adding a New Object Type (AI context)
for: guides/adding-a-new-object-type.md
section: guides
---

## Facts
- Struct: `BaseObject`, ids for successors, `Distributing`, `blockedlist: Vec<Waiting>`, `Interruptions`, `StatisticsKeeper`, default-state fields; must be `Clone` (checkpoints); keep `ModelObject` at 592 bytes by boxing what is large or rare
- Implement `EventInterface` (`execute_event` returns `Result<(), RunTimeError>` and schedules through `context.schedule`; incl. `reset`, `report`, `clear_statistics`), `Interruptible` (`interruption_parts`, `stop_began`, `stop_ended`; `handle_interruption` provided), `MaterialFlow` (incl. `add_blocked(id, since, answering_retry)`, `relist_blocked`, `notify_blocked_predecessors(context)`; geometry adds `accepts`, `arriving`, `reserve`, `wake_on_listing`), and `SuccessorContainer` if it has successors
- Wire in: `materialflow_objects/mod.rs`, `ModelObject` variant + `on_the_object!` (+ `take_out` for user code), `ObjectKind` + `ModelDescription::kind/successors` + `Dimensions::default_for`, an `add_` method, `connect`; then the model file, figures, results store and window

## Invariants
- Call `update_statistics` after every event; record occurrences via `context.record`; moves via `context.moved`; MU ids via `context.new_mu_id()`
- Reach others only through `OtherObjects`
- Send retries whenever room frees up; on `BlockedRetry` act only if exit allowed and holding an MU, offering only `from`
- Uncancellable events must be recognisable as stale (like `ExitTicket`)

## Pitfalls
- Check the agreed design first: Station capacity is a setting, not a new type (ADR 0001); a cross conveyor is a conveyor with a `Cross` part
- Reset tests are required; same-seed replay can't catch leftover events

## Code locations
- `src/materialflow_objects/flows.rs`, `interruptions.rs`, `model_object.rs`, `src/model.rs`; examples: `station.rs`, `conveyor.rs`
