# Objects in one `Vec` of an enum, with successors as ids

A run holds its objects in one `Vec<ModelObject>` indexed by id, `ModelObject` is an enum over the object types, and objects refer to each other only by id. To handle an event, the run splits the `Vec` around the object in hand, and that object reaches the others through `OtherObjects`. This replaced a `BTreeMap` of `Rc<RefCell<dyn MaterialFlow>>`. We chose it for speed and for what later steps need: a run can move between threads, a clone of the objects is close to a checkpoint, and the `Rc` cycles and their leak are gone.

Measured together with the 32-byte queue entry and the removal of the per-move list clone, on the owner's PC, median of 7 runs in rotation, with identical events and MUs left: 1.74 times as fast on the demo model and about 1.9 to 2.4 times on the 2,800-object model. See `docs/design/first-profile.md`.

## Considered Options

- **Keep `Rc<RefCell<dyn MaterialFlow>>` and only remove the per-event costs.** The profile put most of the possible gain here, but saving objects for a checkpoint would have had to go through `Rc<RefCell<dyn ...>>`, and a run couldn't leave its thread.
- **Raw pointers between objects.** The prototype behind the profile did this. It skips the split and its bounds checks, but it needs `unsafe` on the per-event path. The measured speed of the safe version left no reason to accept that.

## Consequences

- **The set of object types is closed.** How user code gets in is still open. If it ever needs its own object types, one variant can hold a boxed trait object, which costs a dispatch only for those objects.
- **Models are built through `ModelDescription`,** so ids always match positions and tests hold no storage details. It is deliberately minimal: validating connections is still to come with "model as data".
- **Each entry is roughly 1 KB,** mostly random number generator state and statistics. Moving rarely used state out of the entry hasn't been tried.
- **A test object that fails part way through an event is a `#[cfg(test)]` variant.** No real object does that, so those few tests are unit tests in `src/`, and production code has no extra variant to match.

## Amended on 2026-11-30: what an entry holds now

- **An entry is 592 bytes, not roughly 1 KB,** which a size test keeps it at (`multi_station.rs`): the largest variant, a `SingleStation`, decides it, and every object of every type pays it. It was 1,280 bytes until spec issue 122's PR 2 (#125), which boxed the failure profiles and a Buffer's fill keeper, 584 after it, and 592 since PR 135 gave the statistics the time receiving.
- **Rarely used state has moved out of the entry,** to where only the objects that need it pay: a Station's and a `MultiStation`'s failure profiles and a Buffer's fill keeper are boxed, a Conveyor is a `Box` in `ModelObject` with its belt statistics and its cross conveyor part boxed in it, a distribution by code or rules is boxed in `Distributing`, and a Station's time rules and the watches live in the run's event context, not on the objects. The size test caught the one change that would have grown every object since, spec issue 162's PR 5's first version, by 8 bytes.
- **Validating connections came with the model file:** `crabsim-model`'s check refuses what a run can't take, so `ModelDescription` stays minimal, refusing only what a run would otherwise panic on.
