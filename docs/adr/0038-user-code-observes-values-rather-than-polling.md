# User code observes values rather than polling them

An object or an MU class can have an **observer**, `on_change`: user code called when a value it watches changes, so code reacts to a Station failing, being repaired or getting blocked instead of asking on a timer. An object's observer watches its `state` (the state code's `state()` reads, a stop by hand reading as failed), the MUs it holds (`mus`) and its `process_time`. An MU class's observer watches each of its MUs' attributes. Each is a value that changes only at an event or by an action of code. Its `when` lists what it watches, each entry a value written bare, which calls at every change of it, or a condition written as rules write them, which calls when it turns true or false:

```json
"on_change": {"code": {"function": "seat_marriage.gate", "with": {"group": "F03"}}, "when": ["state in failed, blocked", "mus >= 3"]}
```

`when` is optional: an observer without it watches every value the object or MU class has. A call says which entry called (none without a `when`), which value changed and, for a condition, what it turned to; the call's object is the one observed, or for an MU the object holding or carrying it, and its MU the MU. Code reads the rest, as from any hook. The observer lives on what it observes, and a class gives it to every instance or derived class, inherited as a whole as `on_entry` is. Nothing calls at Init or as an MU is made: what already holds then is read in `after_init` or the Source's `on_exit`.

We decided it with the owner on 2026-12-15, in a design round started from the investigation of user code's cost in the seat-line trial: its code reopened or closed four splits every simulated second, because it had no other way to learn that a station had failed or was repaired, and the polling took most of the run. The owner widened the asked-for failure and repair hooks into an observer of states and attributes, so the user or agent decides where code reacts.

## Considered Options

- **A hook for each moment,** `on_failure`, `on_repair`, `on_blocked`, `on_unblocked`. Explicit, but each new moment is a new field, and the seat line would write the same function four times.
- **One list of observers on the model,** each condition naming its subject as expectations do. Reading a station wouldn't show that code observes it.
- **Statistics figures as observed values,** such as `working_share`. They change continuously, with no event as a share crosses a value, so observing them would mean polling again.
- **A call for each failure profile's start and end.** Overlapping failures would call for nothing that code sees change.
- **A new interface version.** It would refuse every module built today. An addition to version 1 keeps them working.

## Consequences

- **The run looks after each event.** A run with observed objects keeps each one's state, MUs held and process time, and compares them after every event and every call of code, which is where they can change (`src/observers.rs`). An object's value read is a few loads (`EventInterface::glance`). After an event the run reads only the observed objects among the event's own and those its occurrences name, which a run with observers records whatever else it records, so the cost follows what an event does rather than how many objects are observed, and a run without observers takes the path it always did. After a call of code it reads them all. Every change of an object's state, MUs held or process time therefore has an occurrence that names the object: the engine's tests check it after every event with the `check-reports` feature, in CI. A run without observed objects pays one check per event. MU attributes change only through code's `set_mu_value`, which asks the class's observer there and costs nothing elsewhere.
- **Calls follow what code reads.** A second failure profile failing during a failure calls nothing, nor does a repair while another still fails. A station repaired while its finished MU can't leave goes from failed to blocked, one change. Busy with or without free places is one state to an observer, as to code.
- **Order is fixed.** An observer's calls follow the event's own hooks, objects in id order and each one's entries in their order, and those a call of code sets off follow it, at the same time, as ADR 0029 has it.
- **Watching `state` bare is the user's choice of cost.** A busy Station changes state about twice per MU, so it calls about as often as a fast timer would. The format document says so, and the guide for agents points to conditions.
- **The code interface gains addition 1.** A module declares its functions as `1.1|`, and one built before, declaring `1|`, keeps working, but its functions can't be an observer's until it is built again, since its bindings would read an observer's call as another kind. The run reads both. A call is kind 8 (`docs/design/code-interface.md`).
- **Checkpoints copy the values looked at,** with the run, so going back calls exactly as the run did.
