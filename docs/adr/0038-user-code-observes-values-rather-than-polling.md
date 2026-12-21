# User code observes values rather than polling them

_Amended on 2026-12-17 (issue 327): an observer is now a table of rows, one attribute and one function each. The amendment at the end replaces `when`, its conditions and the one function per object described here._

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

## Amended on 2026-12-17, in the observer table round (issue 327)

The owner reworked the observer the day after it merged, before any model outside the trials used it: "I prefer if I could just table the value I wanted to observe", and a function should never have to tell apart which of several values called it.

- **An observer is a row: one attribute and one function.** `on_change` is a table from attribute to the function it calls, called at every change of that attribute, with no conditions:

  ```json
  "on_change": {
    "failed": {"function": "seat_marriage.down_or_up", "with": {"group": "F03"}},
    "mus": {"function": "seat_marriage.count", "with": {}}
  }
  ```

  An object or MU class observes each attribute at most once, counting the rows it inherits. The same function may be the function of many rows, on many objects, as long as each row's attribute has the type the function takes.
- **Every attribute can be observed.** An object's state is an attribute, read-only: `state` as a whole, and each state it can have as a yes/no attribute of its own (`failed`, `blocked`, `busy`, `idle`, `paused`, `receiving`, `loading`, `unloading`, as its kind has them), with a stop by hand reading as failed. So is `mus`, the MUs it holds. Every attribute a run can change (ADR 0008), such as `process_time` or `capacity`, can be observed too; one that only an intervention or code changes is looked at where it is written, at no cost per event. An MU class's rows are its declared attributes, one row each. A yes/no state takes the place of the conditions: a row on `failed` calls only at a failure and its repair.
- **The function takes the attribute's old and new value, typed.** It declares one parameter for the change, such as `Change<bool>` for `failed` or `Change<Int>` for `mus`, and crabsim checks it against the row's attribute as the model loads, reporting a mismatch as a problem where the row is. The call no longer says which entry or value called: the row says it.
- **Rows add up along the classes.** An instance gets every row of its class and of the classes above it, and adds its own. Its row on an attribute its class observes replaces the class's row, and `"failed": "off"` switches it off. A class's row added later still reaches every instance that didn't replace or switch off that attribute. Switching off an attribute no class observes is a problem in the file. `restore_inheritance` (the `:` line's `restore F03.on_change.failed`) takes an instance's own row or `off` away, so the class's applies again, and restoring `on_change` takes them all away. This makes `on_change` the one hook that adds up rather than replaces: several observers on one object are natural, and several entry hooks are not.
- **Calls follow the order the values changed.** After an event the run calls the rows whose attribute changed, in the order the event's occurrences report the changes, which is the order the engine made them: an MU moved from A to B calls A's rows before B's, after both objects' `on_entry` and `on_exit`, and with both objects as the move left them. A state moving from blocked to failed calls `blocked` (now false), then `failed` (now true), then `state`. Changes made by a call of code are called in the order the code made them. A value that changes and changes back within one event calls nothing, as before. Calling code in the middle of an event's step, as each value is written, was left: the code would see an event half done and could change things under the engine's feet, against ADR 0029's rule that the hooks an event sets off follow it. Code that must act before an MU enters its next object answers `Hold` or a successor from the routing hook.
- **The first form is refused, not read.** A file with `on_change` as `code` and a `when` list is a problem, its message showing the table form, since conditions have no place in the table and a conversion would have to guess what each meant.
- **The code interface gains addition 2.** The call of kind 8 carries the old and new value rather than an entry, a value and a truth. A module built with addition 1 (`1.1|`) keeps working, but crabsim refuses its functions as an observer's until it is built again, rather than let its bindings misread the new call. `docs/design/code-interface.md` describes it.
- **The window shows the table.** One line per observed attribute, with its function and that function's `with`; an instance's inherited rows show the class they come from, and a row it replaced or switched off has a restore button.

### Considered Options (2026-12-17)

- **One function with a `when` list,** the form above. A function given several entries had to tell them apart by their place in a list, which an inserted entry shifted.
- **One function per value across the model,** so a function observes one thing only. The seat line gives `down_or_up` to eight stations, each with its own group, and would have needed eight functions.
- **Conditions on a row,** such as `state in failed, blocked`. Each state as a yes/no attribute calls as rarely, and the row stays one attribute and one function.
- **Two rows on one attribute,** say `state = failed` and `state = blocked` with different functions. Answered by the yes/no states instead.
- **Rows inherited as a whole,** as other hooks are, or an instance that cuts its inheritance and edits its copy. The owner wants an instance to drop one class row and still get the rows its class adds later.
- **Named rows,** so an instance could switch off one by name. With one row per attribute the attribute is the name.
- **A fixed order of calls,** by object id and attribute. The owner wants calls in the order values change.
