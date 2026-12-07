---
title: Adding a New Object Type
section: guides
related:
  - material-flow-objects
  - blocked-retry
  - writing-tests
---

# Adding a New Object Type

How to add a new kind of material-flow object, such as a lift. Read [Material Flow Objects](../architecture/material-flow-objects.md) and, for an object with geometry, [Conveyors](../architecture/conveyors.md) first, and check the agreed design in `docs/agents/handoff.md`: Station capacity, for example, is a setting on Station rather than a new type (ADR 0001), and a cross conveyor is a conveyor with a `Cross` part rather than a type of its own.

## 1. The struct

Hold a `BaseObject`, everything the object does, and what Reset returns it to. Successors and waiting predecessors are ids. It must be `Clone`, because a clone of a run is a checkpoint. Keep it small: every `ModelObject` takes the size of the largest (592 bytes, ADR 0005), so box what is large or rare, as `Conveyor` is boxed.

```rust
#[derive(Clone)]
pub struct Lift {
    pub base: BaseObject,
    pub succ: Vec<u32>,
    pub succ_pointer: usize,
    distribution: Distributing,      // its distribution strategy's state
    blockedlist: Vec<Waiting>,       // predecessors waiting, in order (ADR 0018)
    interruptions: Interruptions,    // failures, stops by hand and pauses (ADR 0020)
    statistics: StatisticsKeeper,
    // ...
}
```

## 2. EventInterface

```rust
impl EventInterface for Lift {
    fn init(&mut self, context: &mut EventContext) -> Result<Vec<EventTemplate>, InitError> { ... }
    fn execute_event(
        &mut self,
        context: &mut EventContext,
        eventtype: &EventType,
        others: &mut OtherObjects<'_>,
    ) -> Result<(), RunTimeError> {
        if let Some(outcome) = self.handle_interruption(eventtype, context, others) {
            self.update_statistics(context.time);
            return outcome;
        }
        let outcome = self.handle_event(context, eventtype, others);   // schedules through context.schedule
        self.update_statistics(context.time);   // after everything it handles
        outcome
    }
    fn reset(&mut self) { ... }                  // every field back to the default state
    fn report(&self, now: SimTime) -> ObjectState { ... }
    fn clear_statistics(&mut self, now: SimTime) { ... }
    fn get_object_id(&self) -> &u32 { &self.base.object_id }
    fn set_object_id(&mut self, id: u32) { self.base.object_id = id; }
    fn set_random_seed(&mut self, seed: u64) { self.base.random_seed = seed; }
}
```

- Schedule what follows through `context.schedule(EventTemplate { .. })`, in the order the queue should take them.
- Record what happens through `context.record(OccurrenceKind::...)`, and get new MU ids from `context.new_mu_id()`. A move goes through `context.moved`, which also writes where the MU is and notes user code's hooks.
- Reach other objects only through `others.get(id)` and `others.get_mut(id)`.
- Return an error for an event the object doesn't handle.

## 3. Interruptible and MaterialFlow

Every type is `Interruptible` (ADR 0020): it gives its `Interruptions`, statistics and id through `interruption_parts`, and says what stopping and resuming mean for it in `stop_began` and `stop_ended`; the provided `handle_interruption` does the rest. For `MaterialFlow`:

```rust
impl MaterialFlow for Lift {
    fn is_entrance_allowed(&self) -> bool { ... }
    fn is_exit_allowed(&self) -> bool { ... }
    fn process_mu_entrance(&mut self, mu: MoveableUnit, arrival: Arrival, context: &mut EventContext)
        -> Result<Option<EventTemplate>, MaterialflowError> { ... }
    fn add_blocked(&mut self, id: u32, since: SimTime, answering_retry: bool) {
        list_blocked(&mut self.blockedlist, id, since, answering_retry);
    }
    fn relist_blocked(&mut self, id: u32, next: Option<SimTime>) {
        relist_blocked(&mut self.blockedlist, id, next);
    }
    fn notify_blocked_predecessors(&mut self, context: &mut EventContext) -> Result<(), MaterialflowError> {
        retries_for_blocked(&mut self.blockedlist, self.base.object_id, context);
        Ok(())
    }
}
```

An object whose geometry counts also implements `accepts` (does this MU fit now), `arriving`, `reserve` (a place for an MU a conveyor hands over, Receiving meanwhile, ADR 0023) and `wake_on_listing`. An MU enters through `ModelObject::enter`, which works out its `Arrival` against its work plan.

## 4. SuccessorContainer, if it has successors

So that `try_to_move_to_successor` and `retry_move_to_successor` can move its MUs: `successors`, `distribution_mut`, `succ_pointer`, `succ_pointer_mut`, `take_content(now)`, `offered_since`, `offered_kind`, `offered_mu`, `clear_content_and_idle` and `statistics_mut`.

## 5. Wire it in

1. Expose it in `src/materialflow_objects/mod.rs`.
2. Add a variant to `ModelObject` and to the `on_the_object!` macro in `src/materialflow_objects/model_object.rs`, and to `take_out` if user code may move MUs out of it.
3. Add an `ObjectKind` variant, and handle it in `ModelDescription::kind` and `successors`, and in `Dimensions::default_for`.
4. Add an `add_` method to `ModelDescription`, and include its successors in `connect` if it has any.
5. Beyond the engine: its class in the model file (`crabsim-model`: reading, checking, saving, the schema and the format document), its figures (`src/figures.rs`), the results store, and how the window draws it.

## Rules to keep

- Send retries whenever the object frees up room, or waiting predecessors are never woken.
- On `BlockedRetry`, do nothing unless `is_exit_allowed()` and there is an MU to move, then offer it only to `from` with `retry_move_to_successor`.
- An event the heap can't cancel must be recognisable as stale when it fires, as `ExitTicket` does for Stations.
- Keep the per-event path cheap: no allocation where it can be avoided, and measure with the benchmark.
- Add reset tests in `tests/simulation_run.rs`. A same-seed replay can't catch leftover events, because they land on the replay's own event times.

## Code references

- Traits and helpers — `src/materialflow_objects/flows.rs`
- `ModelObject`, `on_the_object!` — `src/materialflow_objects/model_object.rs`
- `ModelDescription` — `src/model.rs`
- A full example — `SingleStation` in `src/materialflow_objects/station.rs`; one with geometry — `Conveyor` in `src/materialflow_objects/conveyor.rs`
- `Interruptions`, `Interruptible` — `src/materialflow_objects/interruptions.rs`
