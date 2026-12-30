# The model file

Agreed with the owner on 2026-11-07 in a design round, as step 2 of the AI-native order of work (issue 28). The code is in `model/` (`crabsim-model`, ADR 0009). It's built in three slices: today's objects with the built-in classes only, then derived classes and inheritance, then the published JSON Schema. All three are built. Format version 2 (spec issue 87, ADR 0014) made connections a list of their own and gave a Source's interval a default of 0. Format version 3 (spec issue 172, PR 1, ADR 0030) made requests hold their draft lines and the user's answers, and the expectations only what is agreed.

## What it is

A model as a readable JSON file that people, agents and scripts can write, read, diff and keep in git. Most people will build models in the UI, which offers only valid choices, so the file's validation errors are mainly for agents and scripts.

A file holds the model only: classes, instances, their attributes, names, positions, dimensions, descriptions and connections. Seed, length, warm-up and the number of observations are inputs to a run and never appear in it.

## Top level

```json
{
  "$schema": "./model-file.schema.json",
  "format_version": 5,
  "description": "A line with two branches",
  "layout": { "name": "hall 3" },
  "enums": { "Colour": ["red", "blue"] },
  "classes": [ ... ],
  "instances": [ ... ],
  "connections": [ ... ],
  "hooks": { ... },
  "expectations": [ ... ]
}
```

- `$schema` is optional: where the JSON Schema is, so an editor checks the file as it's typed. crabsim keeps it when saving and otherwise ignores it.
- `format_version` is required, and is 5. Versions 2 to 4 are read too, the requests, expectations and stages of versions 2 and 3 converted (see "Requests and agreeing" and "Scenarios"), and saved as version 5 on their next change. Version 4 wrote shares as numbers and the types of MU attributes in lower case (`int`, `text`), which version 5 still reads (see "Types"). A file that leaves it out has that one problem, not one for every line written before scenarios. Version 1, where each instance listed its `successors`, is refused with one problem saying connections are their own list since version 2: no code reads or converts it (ADR 0014). Any other version is refused too.
- `description` is optional, for the model as a whole.
- `layout` is optional: the layout the model stands in, a file of its own, by its `name`, with the `position` and `rotation_degrees` it lies at in the model (ADR 0046, see `layout-file.md`). It changes no result.
- `enums` is optional: the user's own enums, each a name with its words (ADR 0044, see "Types" below).
- `classes` is optional.
- `folders` is optional: folders the model keeps that no class's path names, such as a new folder still empty, each a path, `["Welding/Robots"]` (ADR 0040, see "Folders and paths" below). Saving lists only those, sorted.
- `instances` is in Init order: ids follow it.
- `connections` is optional, and its order means nothing.
- `hooks` is optional: the model's hooks around crabsim's own Init and Reset, `before_init`, `after_init`, `before_reset` and `after_reset`, each `{"code": {"function": "<module>.<function>", "with": {…}}}` (ADR 0029, see "User code" below).
- `libraries` is optional: each library the model uses, with the version it uses, such as `{"robots": 2}`, or where two versions of a library meet an object saying which, `{"version": 4, "kept": [3]}` or `{"version": 2, "uses": {"conveyors": 4}}` (ADR 0040, see "Using libraries" and "Versions meeting and kept versions" below). Its classes are named with the library's name in front, `robots/Welding/Robot cell`, and its code module is called `robots.<function>`. A library holding only code is phase 4's code library (spec issue 156, PR 3b-3), whose hook calls `sorting.<function>` from `code/lib/sorting/v2.wasm`. A library can't share its name with a module of the model's own code. A request may carry `publish` (`module`, `library`, `version`): accepted, the module of the model's own code becomes that version of the library; without `module`, the model's draft of the library does, and the model then uses that version (spec issue 339, PR A2b). With `from` (`{"from": "robots", "library": "our_robots", "version": 1}`), the model's draft of `robots` becomes version 1 of `our_robots`, a new library with an id of its own, which the model uses in its place (`Model::use_in_place_of`, ADR 0049). A request may carry `use_library` (`library`, `version`), written by crabsim from an agent's `add_request` (spec issue 339, PR A1): accepted, the model uses that version of the library, or moves to it from an earlier one. A request may carry `grant` (`library`), an agent asking the right to edit the model's draft of a library it uses (PR A2): accepted, the agent may while it holds the model's claim. A model's draft of a library, `libraries/<library>/drafts/<model>/`, is read in place of the version it started from (`LibraryPlaces::and_draft`). A request may carry `discard_library_draft` (`library`), an agent asking the user to throw that draft away (issue 380): accepted, the draft goes and the model is back on the version it started from.
- `expectations` is optional: what the model must achieve, checks crabsim judges on its own after a run (ADR 0030, see "Expectations" below).
- `requests` is optional: what the user or an agent proposed, with the draft lines, the scenarios and the user's answers (ADR 0030, see "Requests and agreeing" below).
- `scenarios` is optional: the conditions the model is checked under (ADR 0043, see "Scenarios" below).

## Instances

```json
{
  "name": "Mill 1",
  "class": "CNC mill",
  "stream": 7,
  "position": { "x": 4, "y": 0 },
  "attributes": { "process_time": "0:45" }
}
```

- An instance owns `name` and `class`, both required, `stream` and `position`. Its connections are in the list of connections, not in the instance.
- `stream` (ADR 0012) is the number that, with a run's seed, gives the instance's random numbers. crabsim gives one when the instance is placed: one more than the highest in the model, or, for a file from before streams, its position. It stays whatever else changes, so variants of a model keep their common random numbers. Saving always writes it, and two instances with one stream are a problem. The user may change it by hand or with `set_stream`, which is the user's alone, and which ends pairing with earlier runs.
- `position` is in metres, the centre of the object's footprint: `x` and `y`, and `z` optional, 0 until there's a 3D view. Without a position, the UI places the object where it puts unplaced objects.
- `attributes` holds only the values set on this instance, where its inheritance is cut. Anything not there comes from its class. It is left out when empty, so an instance that changes nothing is a name, a class, a stream and a position.

## Connections

```json
{ "from": "Mill 1", "to": "Station 2", "exit": 1, "entrance": 2, "description": "via the lift" }
```

- A connection (glossary: Connection) is a thing of its own, an edge of the model's graph with properties, so it lives in a top-level list rather than inside the instance it leaves (ADR 0014).
- `from` and `to` name instances. `to` is a successor of `from`.
- `exit` is the connection's place among the connections out of `from`, from 1: the order MUs are offered to successors, round-robin. The engine connects each object's successors in exit order.
- `entrance` is its place among the connections into `to`, from 1. Nothing reads it yet, so it doesn't change results until an entrance rule, such as pull or priorities, does. The inspector will say so on hover once it shows connections, in spec 87 PR 4.
- Both run 1 to n per object, n being how many connections leave it or lead into it, with no gaps or repeats. Both are written on every connection because no single order of the list could give both orders at once, and so that sorting or editing the list by hand can't change a result.
- `description` is optional.
- `from_side` and `to_side` (spec issue 148) name the side of a cross conveyor a connection leaves or comes in by: `"front"`, where its own x axis points, `"back"`, `"left"`, 90° counter-clockwise from the front, or `"right"`. Each is given for an end that is a cross conveyor and only then. A side has one connection, in or out, so it is an entry side or an exit side, never both, and MUs pass at its middle. The format stayed version 2.
- Saving writes the list in one order: by the place of the instance each connection leaves, then by exit, so it reads as each object's exits in turn.
- `connect`, `disconnect`, `set_connection`, `remove_instances` and `rename_instance` number the exits and entrances at both ends again, so people never number connections themselves.

## Classes

```json
{ "name": "CNC mill", "parent": "Station", "attributes": { "process_time": "0:45", "description": "5-axis" } }
```

- The built-in classes are Source, Station, Buffer, Drain, Conveyor (spec issue 133) and CrossConveyor (spec issue 148), a table's `Table`, `List` and `Order list` (see "Tables and lists"), and MU for MU classes. A derived class names its `parent`, a built-in or another derived class, so chains are allowed.
- A class named like a built-in class, with no `parent`, is this model's own values for that built-in class (ADR 0015), such as `{ "name": "Station", "attributes": { "process_time": "0:10" } }`. Every class and instance built on the built-in class inherits them, between its own chain and the built-in's defaults, so a model can change what a Station is without a class of its own. A model has at most one for each built-in class, and one that names a `parent` is a validation error. `set_class_values` makes it when a value is set on the built-in class's name and removes it when the last is restored with `null`, and the window's class library shows it as the built-in class. A new model made in the window starts with one for Station at 10 s, and so does a model when the first Station is placed or a class is first derived from Station.
- **MU classes** (ADR 0021, spec issue 133) derive from the built-in class `MU`, or from each other, and say what a Source's MUs are: `{ "name": "Tote", "parent": "MU", "attributes": { "length": 0.6, "width": 0.4 } }`. They are never placed as instances, which is a validation error, and have only an MU's attributes. A class named `MU` with no parent is the model's own values for the built-in MU, which a Source makes unless set to another. `rename_class` renames an MU class wherever a `mu_class` names it, and `remove_classes` refuses while a Source or a class of them makes its MUs, unless asked to remove dependents (`delete_dependents`), when they make the MUs they inherit again (`also_removed.mu_classes_from`).
- Classes can appear in any order. A cycle in the class tree is a validation error.
- A class writes only the attributes it changes from its parent, the same way an instance does.
- A class's attributes must suit the built-in class at the root of its chain, as an instance's must, and are checked the same way, with problems reported on the class.

### Folders and paths

A model's classes sit in folders that only organise them (ADR 0040, spec issue 339, PR M1). A class's name is its **path**: its folders and its own name joined by `/`.

```json
{ "name": "Welding/Robots/Robot cell", "parent": "Station" }
```

- Every place that names a class names it by its path: `parent`, an instance's `class`, `mu_class`, work plans' `at`, detours, exits, parts and unloading, rules (`when class = Parts/Frame then 30s`), expectations (`every Welding/Robots/Robot cell.working_share since start >= 60%`, `Parts/Frame.mus always <= 20`) and needed lines. A class at the root has no folder, so every file from before folders means what it did.
- Each part of a path is a name: not empty and with no spaces at either end, so `Welding//Robot`, `/Robot` and `Welding /Robot` are problems. Two folders may each hold a class of the same own name, `Welding/Robot` and `Painting/Robot`.
- A class and a folder can't share a path: with `Welding/Robot` a class, `Welding` can't be one.
- A class refines a built-in only by the built-in's bare name at the root (`Station`, ADR 0015): `Welding/Station` with no parent is a problem saying it needs one, and with a parent it is a class like any other.
- A folder at the root can't be named like a library the model uses (`libraries`), since paths are resolved against libraries by their first part once models use libraries' classes (spec issue 339, PR M3).
- The folders a class names need no entry. `folders` keeps the ones nothing names, so a new folder survives saving: saving leaves out a folder a class or a kept folder below it names, and repeats. `Model::folders` gives every folder, named or kept, sorted.
- `crabsim_model::own_name` gives a class's own name, the last part of its path, which the window shows and an instance placed takes (`Robot cell 3`); `folder_of` gives its folder.
- **Moving is renaming.** `rename_class` to another path, or `move_to_folder`, moves a class to another folder, renaming it wherever it is named, as any rename does.

### Using libraries

A model uses a library at a pinned version (ADR 0040, spec issue 339, PR M3); the library file's format is in `library-file.md`.

- **Where versions are found.** `LibraryPlaces` says where to look, in order: the project's copies, `libraries/<name>/v<N>/library.json` (`LIBRARIES_FOLDER`, beside `code/`, so a folder zipped or kept in git carries them, #339 question 2), then each installed root given after it, such as crabsim's home (the catalogue's, PR A1), then phase 4's `code/lib/<name>/v<N>.wasm` or its sources, read as a library holding only its code module. The project and each root are a `TreeFolder`, which the caller gives: a folder on the disk, or a tree of its own that implements `FileTree` (ADR 0049).
- **Loading.** `load_with_libraries(text, places)` reads the model, then each version `libraries` names and, depth first, each version those build on, once each. It links their classes into the model's `classes` after its own, each named with its library's name in front and every name in it of its own library's classes too (`when class = robots/Welding/Fixture pallet then 50s`); names of a library it builds on are already written that way. A class's `library` says whose it is, and `Model::linked` holds the libraries with their folders. Everything else, the checks, the build and every analysis, then treats them as the model's own classes, so a run pays nothing for them. Saving writes only the model's own classes.
- **Problems.** A version found nowhere, a `library.json` with problems, a cycle (`robots → conveyors → robots`) and two versions of one library meeting unanswered (below) are each a problem at the model's `libraries` entry that brings it. A library class's problem in the model, such as a rule naming an MU class the model doesn't have, points there too, saying the library, version, class and where in its file.
- **What a model may change.** A model derives its own classes from a library's and sets values on its instances; a library class changes only in its library (refused by the catalogue, PR A1). Observer rows add up along library classes as along the model's own.
- **Upgrading.** `Model::upgrade(name, version, answers, places)` applies the moves recorded by each version after the one used, and by each library it builds on whose version changes with it, renaming every name the model gives their classes (`Model::rename_class`), then names the new version and links again.
- **Copy into this model.** `Model::copy_into_model(class)` copies a library class, named as the model names it, with the classes of its library it derives from, into the model's own classes at their paths in the library (`robots/Welding/Fast cell` becomes `Welding/Fast cell`), refused where a path is taken. The model's instances and classes keep naming the linked class until changed.
- **Code.** `load_code` loads each linked library's module, named like the library, from `<name>.wasm` in its version's folder, or phase 4's `code/lib/<name>/v<N>.wasm`, a library it builds on's too.

### Versions meeting and kept versions

Two versions of one library meet when the model uses `conveyors` 4 and `robots` 2 builds on `conveyors` 3, or two libraries build on different versions of one (ADR 0040, spec issue 339, PR M4). crabsim never picks: the model's `libraries` entry for a library may be an object holding the answer.

```json
"libraries": {
  "conveyors": { "version": 4, "kept": [3] },
  "robots": { "version": 2, "uses": { "conveyors": 4 } }
}
```

- **Keep both.** `kept` lists versions kept beside the one the model uses. A kept version is a separate set of classes named with its version, `conveyors@3/Pallet` (#339 question 1, `@` reserved in names since PR M1), and a code module of its own, `conveyors@3`, which the code host loads under that name and its log lines and the Performance window show. A library building on version 3 has its names of conveyors' classes and calls of `conveyors.<function>` given the kept version's name when linked; the model may name a kept version's classes itself. With all kept, the version the model names keeps the plain name, or the latest if it names none, which adds an entry for it.
- **Use one.** `uses` gives the versions an entry, and every library it brings, uses in place of those they pin: `robots` with `"uses": {"conveyors": 4}` links conveyors 4 only. Using one the model names itself changes its own `version`. A `uses` naming a library the entry doesn't bring is a problem.
- **Unanswered.** Loading gives a problem at the entry bringing the other version, saying who uses which version and how the file writes each choice, and `Model::meetings` gives each meeting as data (`VersionsMeeting`: the library, each version and who uses it, through which entry). `Model::use_library` and `upgrade` take answers (`MeetingAnswer`: the library and `KeepAll` or `Use(version)`) and are refused with the meetings unanswered (`LibraryRefused::Meetings`), the model unchanged; `answer_meetings` answers a loaded model's. The catalogue turns the meetings into a dialog or a request's choices (PRs A3, F4).
- **The warning.** Where a Source makes MUs built on one version and, following connections, they reach an object whose rules, parts list or other named MU classes name a class of another version and none of their own, or an expectation does, `Model::warnings` warns at that place: an MU of `conveyors/Pallet` never matches a line naming `conveyors@3/Pallet`.

## Where a value comes from

An instance's value of an attribute is the first one set along its chain: on the instance itself, then on its class, then on that class's parent, and so on, then on the model's own values for the built-in class, if it has them, ending at the built-in class's default, if it has one. Setting a value cuts inheritance of that attribute only, and removing it from the file restores it.

`Model::resolve(instance)` gives every value an instance ends up with, and its origin: `Instance`, `Class(name)` of the nearest class that sets it, or `BuiltIn`. This is what the operation catalogue's `get_attributes` will show, so a person or agent can see why an instance behaves as it does.

A class change reaches every instance that inherits that attribute, through any number of derived classes, and leaves alone those that set their own. Duplicating a class or an instance, as an independent copy, and restoring inheritance as an intervention during a run are operations, so they come with the catalogue.

## Attributes

Which attributes an instance has depends on its built-in class at the root of its chain. Any other attribute is a validation error.

| Attribute | On | Built-in default | Rule |
|---|---|---|---|
| `interval` | Source | 0, so every Source is valid when placed | A time, 0 or more |
| `process_time` | Station | 0, a dummy Station | A time, 0 or more, or a time by MU, `{"rules": [...], "default": time}`, see "Process time by MU" below (ADR 0030), `{"table": "Cycle times[this, mu.class]", "default": time}`, a table's cell, see "Tables and lists" (ADR 0044), or `{"code": {...}, "default": time}`, see "User code" (ADR 0044). Inherited as a whole |
| `failures` | any | none: never fails | See below |
| `starting_mus` | Station, Buffer | 0 | At most its capacity, and for a Buffer at most 1,000,000: they count as entered at Init, in their order. A Station's full starting batch begins work at Init, and a part of one waits |
| `capacity` | Station, Buffer | 1 for a Station, `"unlimited"` for a Buffer | A Station's is a whole number from 1 to 10,000: one machine working on that many MUs at once. A Buffer's is a whole number from 1, or `"unlimited"` (ADR 0019). `-1` is read as unlimited and saved as `"unlimited"`, so a Station refuses it |
| `start` | Station | `"individual"` | `"individual"`, each MU starting on entry, or `"batch"`, work beginning once the Station is full, its entrance closed until it is empty |
| `dwelling_time` | Buffer | 0 | A time, 0 or more: how long each MU stays before it may leave, counted from its own entry |
| `exit_strategy` | Buffer | `"first_in_first_out"` | That or `"last_in_first_out"`: which of the MUs whose dwelling time is over it passes on next |
| `histogram_bar_width` | Buffer | automatic | A whole number from 1: how many MUs each of its fill histogram's 64 bars covers, the last bar then taking everything beyond, such as 315 or more with 5. Left out, one MU a bar, doubling whenever more MUs come than the bars reach |
| `dimensions` | all | by type: Station 2 × 1.5 × 1.5 m, Buffer 2 × 1 × 1 m, Source and Drain 1 m each way | `length`, `width`, `height` above 0, `rotation_degrees` optional, 0 by default |
| `description` | all | none | Free text |
| `state_notes` | all | none | A note per state, see below |
| `distribution` | Source, Station, Buffer, Conveyor, CrossConveyor | `"round_robin"` | `"round_robin"`, weighted, by destination or code, see below (ADR 0016, ADR 0025, ADR 0029) |
| `on_entry` | any | none | User code run as an MU comes in, see "User code" below. Inherited as a whole |
| `on_exit` | any but Drain | none | User code run as an MU leaves, after it has moved on. Inherited as a whole |
| `mu_class` | Source | `"MU"` | An MU class: the MUs it makes are of it (ADR 0021) |
| `limit` | Source | none | A whole number from 1: how many MUs it makes in a run before it stops |
| `orders` | Source | none | An `Order list` by its name, in place of `mu_class` and `limit`, see "Order lists" (ADR 0044) |
| `repeat_orders` | Source | `false` | Whether it begins its orders again after the last |
| `mu_values` | Source | none | Any of `length`, `width`, `booking_point` and `work_plan`, changing its MU class's values for its MUs alone. Inherited as a whole |
| `work_plan` | MU class | none | Steps its MUs follow, each `{"at": name}` with an optional `"process_time"`, see below (ADR 0026). Inherited as a whole |
| `detour` | Station | none | A destination every MU it works on goes to first, before carrying on with its plan, such as `"Rework"` (ADR 0026) |
| `length` | MU class | 0.6 | Metres above 0: the footprint's length along the way it travels |
| `width` | MU class | 0.4 | Metres above 0: the footprint's width across the way it travels |
| `path` | Conveyor | `[{"straight": 5}]` | Its segments from its position, heading along its rotation (ADR 0024, spec issue 141): `{"straight": 4}` or `{"straight": {"length": 4, "rise": 0.5}}`, `{"arc": {"radius": 1.5, "angle": 90}}`, `{"transition": {"length": 1, "to_radius": 1.5}}` (or `"to_radius": "straight"`) and `{"helix": {"radius": 1.2, "turns": 2, "rise": 3}}`, angles and turns positive to the left, any with an optional `rise` in metres, a helix's never 0. Lengths are in plan, and its length counts each segment in 3D |
| `direction` | Conveyor | `"forward"` | `"forward"`, from its first segment to its last, or `"backward"`: which end its MUs enter at |
| `min_radius` | Conveyor | unset | The tightest bend its path may have, in metres above 0. Unset, only half its width limits it |
| `max_incline` | Conveyor | 30 | The steepest its path may climb or fall, in degrees above 0 and below 90 |
| `width` | Conveyor | 0.6 | Metres above 0: an MU wider than this doesn't fit |
| `speed` | Conveyor | 0.5 | Metres per second, above 0 |
| `gap` | Conveyor | 0 | The least space between two MUs on it, in metres, 0 or more |
| `length`, `width` | CrossConveyor | 0.6, 0.6 | Metres above 0: its length along its own x axis, back to front, and its width, right to left. A conveyor's default width each way, so default conveyors meet every side |
| `speed` | CrossConveyor | 0.5 | Metres per second, above 0 |
| `switch_time` | CrossConveyor | `"2"` | How long an MU turning there stands at its centre, such as a lift raising it onto cross rollers |
| `release_time` | CrossConveyor | `"0"` | How long it takes no MU after one that turned has left, such as its lift going back down |
| `exits` | CrossConveyor | none | Each exit side's destinations, such as `{"left": ["Mill"], "right": ["Rework", "Shipping"]}`: see below. Inherited as a whole |
| `booking_point` | MU class | `"50%"` | A share of the MU's length from its front, `"0%"` at the front to `"100%"` at the rear: where it passes from one object to the next (ADR 0023) |

- **Times** are strings, read by `parse_time` as everywhere a time is entered (the window, the CLI, operations and lines): a number with its unit, `s`, `min`, `h` or `d`, a fraction allowed (`"300s"`, `"5min"`, `"1.5h"`, `"2d"`); a bare number of seconds (`"300"`); or as the UI shows time (`"1:30"`, `"2:00:00"`, `"2d 06:00:00"`, `"0:00:12.5"`). One unit to a time: `"1h 30min"` is refused. Saved as the UI shows time, so `"300s"` becomes `"00:05:00"`. Exact to the millisecond.
- **A dummy Station** has a process time of 0. It takes no time, and exists so that something can happen as an MU passes, such as user code at a hook later. It can still fail, like any Station.
- **A cross conveyor's exits** (spec issue 148) list, by side, the destinations each exit side takes: instances, or classes standing for any of their instances, as a work plan's steps do. An MU whose next destination an exit side's list stands for (any object both stand for) leaves by that side: it runs to the centre, stands for the switch time and leaves sideways, keeping its orientation, so it lies crosswise on what comes next until another cross conveyor turns it again or an object without geometry takes it. Several sides listing it, the one straight across included, are chosen among by the cross conveyor's `distribution` as the MU is let in, the first in its order whose successor would take it then, otherwise the first, which it then waits for; leaving straight across, it doesn't stop. Every MU no exit side lists goes straight on, through to the side opposite the one it came in by, without stopping. A `by_destination` distribution there chooses by what follows it, since the exits already route by destination. Renaming an instance or class renames it in exits.
- **A Source with an interval of 0** creates an MU and offers it at once. It holds one MU at a time and creates the next only once that MU has left, so it waits whenever its successor is busy.
- **Failures** are a list of named failure profiles, independent of each other (spec issue 122, PR 3):
  ```json
  "failures": [
    { "name": "Tool wear", "stream": 0, "availability": "90%", "repair_time": { "erlang": { "mean": "1:00", "k": 2 } } },
    { "name": "Jam", "stream": 1, "time_basis": "processing", "availability": "98%", "repair_time": { "constant": "0:20" } }
  ]
  ```
  Each name is unique within its object. Availability is strictly between 0% and 100%. The repair time is one of `{"constant": t}`, `{"exponential": {"mean": t}}`, `{"uniform": {"min": t, "max": t}}`, `{"normal": {"mean": t, "std": t}}` or `{"erlang": {"mean": t, "k": n}}`, with its mean above 0. The time between failures has a distribution of its own (decided 2026-12-07, after the stator trial, where a constant repair time made every station fail at the same moments): exponential by default, its mean derived from the availability and the mean repair time, or a shape with that mean given as `"time_between_failures": "exponential"`, `"constant"` or `{"erlang": {"k": n}}`. A profile can instead leave out `availability` and give `time_between_failures` whole, any distribution a repair time can be with its mean above 0, the availability then being its mean over its mean plus the mean repair time; giving both is a problem. Before then the time between failures took the repair time's distribution, so a constant repair time meant a constant time between failures, and older files now get exponential times between failures, with the same random-number streams. A profile's `stream` is its own within its object, unique there: with the object's random numbers it gives the profile's, so adding or removing another profile changes nothing for it, and a class's profiles fail apart in each of its instances. Without one, its place in the list counts as its stream, and stream 0 is the object's own random numbers. A single `failures` object, as older files have it, reads as a list of one named "Failures" with no stream, so it fails exactly as before, and saves as a list. A profile's `time_basis` is what counts down to its next failure: `"simulation"`, all time, the default and left out when saved; `"working"`, all time but paused; or `"processing"`, only time busy, which only a Station or Source has. The list is inherited as a whole, and an empty list says an instance never fails though its class does. At most 255 profiles.
- **State notes** say what a state means for this class or instance, beside crabsim's own meaning of it, which the window shows in its help on an object:
  ```json
  "state_notes": { "blocked": "waits for the conveyor to clear", "failed": "the gripper needs changing" }
  ```
  The states are `busy`, `holding`, `blocked`, `idle`, `failed`, `stopped` and `paused` (`forced_failure`, its name before ADR 0020, is still read as `stopped`), and a note may name only states its built-in class can be in: a Source is busy or blocked, a Station any of them but holding, a Buffer holding, blocked or idle, and a Drain only idle. A note can't be empty. Like every attribute, the notes are inherited as a whole, so an instance that sets its own replaces its class's. A note never changes what is measured or a state's colour.
- **Distribution** says which successor receives the MU an object passes on (ADR 0016): `"round_robin"`, each successor in turn, or weighted:
  ```json
  "distribution": { "weighted": { "by": "process_time", "order": "smallest", "rank": "route", "drains": ["Out"] } }
  ```
  A weighted object ranks its successors and offers the MU to the best one that can take it, those ranking equal taking turns, and waits only when all are blocked. `by` is `process_time`, `interval`, `starting_mus` or `capacity`, resolved through inheritance on each object weighed, which weighs 0 without it. `order` is `smallest`, the default, or `largest`. `rank` is `route`, the default, a successor's best route onward to a Drain with itself included, or `successor`, its own weight only. `drains`, optional and not empty, names the Drains a route counts: left out, every Drain. A name that isn't a Drain is ignored, and `validate_model` warns about it. A successor with no route to a counted Drain ranks last. Inherited as a whole. Saving writes `order` and `rank` out.
- **Work plans** (spec issue 148, ADR 0026) are a list of steps on an MU class, or in a Source's `mu_values` for its MUs alone:
  ```json
  "work_plan": [{ "at": "Saw", "process_time": "0:40" }, { "at": "Mill", "process_time": "1:30" }, { "at": "Shipping" }]
  ```
  Each `at` is a destination (ADR 0025): an instance's name, or a class's, standing for every instance of it or of a class derived from it, a built-in class such as `Station` included, but never an MU class. A name that is neither is a problem, and so is a `process_time` on a step whose name can't be a Station. An MU's next destination is its detour if it has one, otherwise its plan's current step. Entering a Station its next destination names, it is worked on for the step's time, or the Station's own without one, and moves on to its next step, or clears its detour; entering any other object its next destination names, such as a Drain, moves it on too. At a Station its next destination doesn't name it is worked on for the Station's own time, keeps its step and counts as off plan (`mus_off_plan`). Starting MUs have no plan. Two MU classes, or a class and a Source's own values, alike but for their plans are two MU kinds. A model may name at most 65,535 destinations and its MU kinds may have at most 65,535 steps between them (ADR 0027). Renaming an instance or class renames it in every plan and detour. Where an instance has a class's name, a plan, detour, exit or line's step names the instance, so renaming the class leaves it.
- **By destination** routes each MU only to the successors from which its next destination can be reached along the connections, and `then`, round robin or weighted, chooses among them:
  ```json
  "distribution": { "by_destination": { "then": "round_robin" } }
  ```
  `then` is round robin when left out, and saved written out. Rules or code there are a problem, since they go around it: `{ "rules": [...], "default": { "by_destination": {} } }`. A way that reaches but is blocked is waited for. An MU with no destination left, or one none of the successors reaches, is offered to every successor by `then`, and `validate_model` warns where it follows a Source's MUs, plans and detours through the model to an object routing by destination none of whose successors leads to where they go next.
- **Code** chooses the successor in user code (ADR 0029), answering one successor, hold or default, which hands the choice to `default`, round robin when left out:
  ```json
  "distribution": { "code": { "function": "routing.every_nth", "with": { "n": 3, "left": "Left", "right": "Right" } }, "default": "round_robin", "asked_on_entry": "booking_point" }
  ```
  `asked_on_entry`, optional, asks the code at that trigger point as the MU comes in rather than when it wants to leave; a cross conveyor's distribution always runs as it lets the MU in, so it can't have one.
- **Starting MUs** are a count. MU ids belong to a run, and are handed out when a run is built, in file order. They are of the built-in MU class, with the model's own values for it.
- **A conveyor's position** is where its path starts, and its rotation the way its path heads there (spec issue 141), so editing its segments never moves its start. A view draws it centred on its path's bounds (`Model::drawn_position`). In files from before increment 2 it was the centre of a straight conveyor, so those conveyors now start half their length back. A bend tighter than half its width or its `min_radius`, or a segment steeper than its `max_incline`, is a problem, and a transition that ends at the bend it starts at is one too. Nothing checks that its ends meet its neighbours: the engine treats every connection as touching. `Model::warnings` also warns about MUs that a Source sends to a conveyor whose corners stick out past its edge in its tightest bend, which only a view sees. The geometry worked out from a path is in `crabsim_model::path`, with the short form `4, arc 1.5 90, helix 1.2 2 rise 3` that the command language reads and the window shows.
- **A conveyor's size** is its path's length in 3D and its width: its `dimensions` give only its height and rotation. A conveyor can lead straight into another. Its `accumulating` is true by default: MUs behind one that stops close up and stop while the rest move, and with false every MU on it stops as a whole when the first can't leave. `Model::warnings` warns about a Source whose MUs are too wide or too long for a conveyor it reaches through objects without geometry, which would refuse them for good.
- **An MU's values** reach the engine as its MU kind: each different set of values a Source makes is one entry in the run's table of them, and every MU carries its entry's number. Only objects whose geometry counts read them, such as conveyors.
- **Visual only:** `position`, `dimensions`, `description` and `state_notes` never reach a run, so they can't change a result. The 3D model path will be one more inheritable attribute when there is a 3D view, a path and never embedded.

## Types

Every value has a type (ADR 0044, spec issue 403; `model/src/types.rs`): what a file has to write there. `Attribute::value_type` gives each built-in attribute's, in one place, with the ways it may be given: a `process_time` is a `Time`, fixed, by lines, from a table or by a function, and a `distribution` gives an `Object`, by a strategy, by lines or by a function. An attribute that holds several values has a type for each: a work plan is a `List` of steps, each with an `Object` (a class standing for any of its objects) and a `Time`. A Buffer's `capacity` is an `Int` that may also be `"unlimited"`.

| Type | Written | Read too |
|---|---|---|
| `Int`, `Float`, `Bool`, `String` | `4`, `1.5`, `true`, `"text"` | |
| `Time` | `"00:01:30"` | `"90"`, `"90s"`, `"1.5min"`, see "Times" above |
| `Length` | `0.6`, in metres | `"0.6"`, or with a unit: `m`, `cm`, `mm` or `km` |
| `Speed` | `0.5`, in metres a second | `"0.5"`, or `m/s`, `cm/s`, `mm/s`, `m/min` or `km/h` |
| `Angle` | `90.0`, in degrees | `"90"`, or `°` or `deg` |
| `Share` | `"97%"` | `0.97`, as versions before 5 wrote it |
| An enum | one of its words, `"red"` | |
| `Object`, `Class`, `Function` | its name | |

- **A unit is checked:** `"0.5 m/s"` for a length is a problem, as is any value of another type, and the problem says how to write one.
- **A wrong type and a value that doesn't fit are two things.** `Model::wrong_types` finds the first in a value given for an attribute, before anything is changed; an object that isn't there or a number out of range is of its type, and one of the problems a model may keep for a while (ADR 0041). A file changed outside crabsim opens with both kinds as problems.
- **The user's enums** stand once in the file's `enums`, or in a library's:

  ```json
  "enums": { "Colour": ["red", "blue"] },
  "classes": [{ "name": "Part", "parent": "MU", "attributes": { "own_attributes": { "colour": { "type": "Colour" }, "size": { "type": "Int", "default": 4 } } } }]
  ```

  A name is written as an attribute's is, letters, digits and `_`, and isn't one of crabsim's own types or enums. A word may have spaces but no comma, since a rule line has to read back with it. The order is kept, and the first word is what an MU has unless its class or Source says otherwise. A value, a rule line or an expectation with a word the enum doesn't have is a problem. A library's enum is named with the library in front, `conveyors/Colour`, and never saved in the model.
- **crabsim's own enums**, such as `State`, `Side` and `ExitStrategy`, are read-only: `types::OWN_ENUMS`.
- **`Object<class>`** is an `Object` that has to be of the class, or of one derived from it.

Types are looked at as a file is read or changed. A run knows nothing of them.

### Attributes of the user's own

A class of any kind declares attributes of the user's own in `own_attributes`, each with a type and a starting value (ADR 0044, spec issue 403, PR T6), for its objects or, on an MU class, its MUs (ADR 0036):

```json
"classes": [
  { "name": "Press", "parent": "Station", "attributes": { "own_attributes": {
    "tool_wear": { "type": "Share", "default": "5%" },
    "spare": { "type": "Object<Press>" }
  } } },
  { "name": "Old press", "parent": "Press", "attributes": { "tool_wear": "40%" } }
],
"instances": [{ "name": "Press 1", "class": "Old press", "attributes": { "spare": "Press 2" } }]
```

- **`type`** is `Int`, `Float`, `Bool`, `String`, `Time`, `Length`, `Speed`, `Share`, `Angle`, `Object`, `Object<class>` or one of the user's enums, or on objects `Table` or a `List<…>`, see "Tables and lists". `Class`, `Function` and crabsim's own enums aren't possible yet, and a problem that says so.
- **`default`** is where it starts. Left out, that is 0, false, no text, no object or an enum's first word. An object's own attribute may name an instance there in a model, never in a library, which has none.
- **They add up along the classes.** A class has its parents' and its own. A class or an instance gives another value by the attribute's name among its `attributes`, as for a built-in one, the nearest holding. A class that declares one gives its value as the `default`, so writing both is a problem. An instance declares none.
- **Names** are letters, digits and `_`, read in any case. One name has one type in the whole model, on objects and MUs alike. It can't be the name of a built-in attribute, a figure or a state, nor `load`, `class`, `step`, `orientation` or `lead_time_s`, which lines read as crabsim's own, nor `breakdowns` or `repair_time`, which a scenario's row does. An MU class is only kept from the built-in attributes MUs have.
- **Read** by lines as `this.<attribute>` and `<instance>.<attribute>`, an MU's as `mu.<attribute>` (see "Rules"), by expectations as `<instance>.<attribute> now <comparison> <value>`, `every` or `mean` before a class, by observers (`on_change`), and by code, which also sets them. A Source gives its MUs a value in `mu_values`. Reset puts them back to what the file says.
- **Older files** call it `mu_attributes`, on MU classes only. That is read in every version and saved as `own_attributes`; having both is a problem.
- **A scenario** changes an object's by its name, unless it is a table or a list, see "Scenarios".

## Tables and lists

`Table` and `List` are built-in classes (ADR 0044, spec issue 403, PR T10): an instance holds data that lines and code read. It has a name, a position, `dimensions` for its icon and a `description`, no connections, MUs, failures, hooks or figures, and its classes derive as any other. `BUILT_IN_OBJECT_CLASSES` are the classes MUs go through, `BUILT_IN_TABLE_CLASSES` these two and `Order list`, `BUILT_IN_CLASSES` all with `MU`.

```json
{ "name": "Cycle times", "class": "Table", "attributes": {
  "columns": [
    { "name": "Part", "type": "Class<MU>" },
    { "object": "Weld 1", "type": "Time" },
    { "class": "Frame", "type": "Colour" },
    { "name": "Steps", "type": "Table", "columns": [{ "name": "At", "type": "Object" }, { "name": "For", "type": "Time" }], "row_index": "none" }
  ],
  "row_index": "Part",
  "rows": [
    ["Frame", "00:00:45", "red", [["Weld 1", "00:00:10"]]],
    ["Door", "00:00:30", null, null]
  ],
  "csv_file": "times.csv",
  "reset_to_default": false,
  "row_limit": 500
} },
{ "name": "Pauses", "class": "List", "attributes": { "value_type": "Time", "rows": ["00:00:30", "00:00:45"] } }
```

- **`columns`**, each headed by one of `name`, a text of its own, `object`, an instance, and `class`, a class or MU class, with the `type` of every cell in it: what an own attribute can be, `Class`, `Class<class>`, `List<type>`, or `Table`, which then has the `columns` and `row_index` of the table in each cell, to any depth. No two are headed by the same text. A name can't be `this`, `mu.class` or `none`, start with `#`, or hold `,`, `[` or `]`, since a lookup has to read back; nor can a table's own name end with `]`. A class's columns name no instance in a library, which has none.
- **`row_index`** is the heading of the column whose entries find a row, each entry there once: the first when left out, `none` for a table whose rows are only counted.
- **`rows`** are lists with a cell for each column in order, `null` for an empty one. A cell is written as an own attribute's value is, a class by its name, a table in a cell as its rows. Saved with a row on a line. A List has a `value_type`, `Float` when left out, and its values as `rows`.
- **CSV files:** the rows are always in the model. A CSV file is read into them, or written from them, only when someone asks for it (`add_rows` with `file`, `write_rows`, or the window), decided by the owner on 2026-12-25. **`csv_file`** notes the file that belongs to the table, a `.csv` beside the crabsim file or by its full path, so that reading or writing it again is one click. Reading a file beside the crabsim file in place of all rows sets it. It is also the file that code reads and writes when it names none (`read_csv`, `write_csv`, ADR 0047). It does nothing else, a file that is gone is no problem, and an operation reads and writes only in the crabsim file's folder, so one by its full path is for the window. It goes with the rows: an instance or class with rows of its own has none from above it, restoring the rows takes it away, a check stays current when only it changes, and publishing a library leaves it out.
  - **Reading** (`rows_of_csv`): the first line has the table's headings, all of them, in any order; a List's file has none. The cells are parted by commas, semicolons or tabs, whichever that line has most, and with semicolons a number or a time in seconds may have a decimal comma, as a German Excel writes. What is wrong refuses the whole file and names the line, a cell under no heading or beyond a List's one value among them, as `47,5` gives where commas part the cells.
  - **Writing** (`csv_of_rows`): UTF-8 with a byte order mark, by which Excel knows it, and with semicolons a decimal comma. A table of one column ends each line with a semicolon then, since nothing else would show that a decimal comma is one. Rows a file wouldn't give back as they are, such as an empty one, are refused, naming the row and column.
  - **`csv_writes`** says where the files go that code writes from this table (ADR 0047, spec issue 447 F3): with `per_run`, the default, a run in the window writes the file itself, and an experiment or check one for each observation, into its run's folder; with `always` the first observation of its base model writes the file itself too; with `never` nothing is written and `write_csv` still succeeds. It is inherited as `row_limit` is, holds for own attributes too, and says nothing about files a user or an agent asks for.
  - **Code's files** have the same form (`CodeFilesForm`), except that they are always parted by commas, with a decimal point. Reading takes all of what `rows_of_csv` takes.
  - A table with a column of tables or lists has no CSV form. A renaming doesn't reach into a file, so its old name is refused when it is read again.
- **`reset_to_default`**, true when left out, says whether Reset takes back what code changed. **`row_limit`**, 100,000 when left out, ends a run whose code adds more rows. Runs outside the window write nothing back.
- **Inherited** each on its own, `columns` and `rows` as a whole, but for `csv_file`, which goes with the rows.
- **An own attribute** may hold one: `{"type": "Table", "columns": […], "row_index": …, "reset_to_default": …, "row_limit": …, "csv_writes": …, "default": [rows]}`, or `{"type": "List<Time>", "default": ["30s"]}`. A class or an instance gives other rows by the attribute's name. Not on an MU class. It has no `csv_file`.

**A lookup** reads a cell, column first: `Cycle times[this, mu.class]`, and of a list `Pauses[#2]`. In front of the brackets stands the table's name, or `this.<attribute>` or `<instance>.<attribute>` for one in an own attribute. Between them:

| Entry | Finds a column | Finds a row |
|---|---|---|
| a text | headed so | with that entry in the row index |
| `this` | headed by the object whose line it is | with that object |
| `mu.class` | headed by the MU's class, or the nearest above it that has one | the same |
| `mu.<attribute>`, `this.<attribute>`, `<instance>.<attribute>` | headed by its value, an Object, a String or an enum's word | with its value |
| `#2` | the second | the second |

A cell with a table or list in it is read on: `Cycle times[Steps, mu.class][For, #1]`. A class given by name also finds the row of the nearest class above it. Anything of another type than the row index is a problem.

- **Where one may stand:** as a line's time, `when class = Frame then Cycle times[this, mu.class]`; on either side of a condition's comparison, `when Cycle times[Weld 1, mu.class] > 40s then to Weld 2`; and as the whole process time, `{"table": …, "default": …}`. That is the line `otherwise <lookup>` alone, which is also what the model holds and what a file with that one line is saved as.
- **A cell that isn't there** or is empty is a problem before the run when the model alone shows it: which MU classes come to a Station is followed from the Sources through the connections and the lines before this one. Where only the run can tell, because of an attribute's value, a branch that may never send such an MU, or code that may still write the cell, `Model::warnings` says so and the run ends there, naming table, column and row (`RunError::MissingCell`).
- **Bounds** take every time a lookup may find, and none where code can write it. A scenario's fixed process time stands in for a table's, and one in percent is a problem, as with code.
- **Finding and sorting rows** (ADR 0047, spec issue 447 F3): a condition on a table's rows is one text, `Status = open and Due < 8:00:00`, no part of a model file, but what an operation or the window is given (`Model::rows_where`).
  - A comparison is a column by its heading or as `#2`, then `=`, `!=`, `<`, `<=`, `>`, `>=` or `contains` and a value written as the column's cells are, or `is empty`. A list's names no column: `> 30s`.
  - `and` binds before `or`, and there are no brackets. A heading may hold any words. A value with `and` or `or` in it stands in quotes, `Name = "Nuts and bolts"`.
  - What doesn't fit is refused rather than finding nothing: a column that isn't there, a value of another type than the column, `<` on a column without an order, a cell of another type in a column named. A time is written as everywhere, so `8:00` is 8 minutes.
  - Sorting takes columns in turn, each `Due` or `Due descending` (`Model::rows_in_order`), rows alike staying in their order and empty cells coming last.
  - Both use the engine's own search, so a condition means the same in code and here.
- **Left out** of what is about MUs: statistics, the results store, the CLI's report and expectations' subjects, `every` and `mean` among them; connections, destinations and warnings about objects no MU reaches; scenarios' rows; and floor, so nothing overlaps a table or stands in its way in a hall. They stay in what is about the model: its instances and classes, `describe_model`'s counts, the class tree and exports.

## User code

A hook names a function of a code module with values for its parameters (ADR 0029, spec issue 156):

```json
"on_entry": { "code": { "function": "routing.report", "with": { "drain": "Drain", "every": "1:00:00" } }, "at": ["front", "rear"] }
```

- `function` is `<module>.<function>`, the module being `code/<module>.wasm` in the project, built from Rust with the `crabsim-guest` crate (`docs/design/code-interface.md`). Its sources may sit in `code/<module>/`, which the check for source code in a folder made into a crabsim file leaves alone.
- `with` gives each parameter the function declares, by name: a whole number, a number, true or false, a time as text such as `"300s"` or `"1:30"`, a length, speed, share or angle as a number in its base unit or with its unit (`"5%"`), an instance's name, or text. It is left out when empty, and saved as it was written.
- `at`, for `on_entry` and `on_exit`, lists the trigger points the hook runs at, each once, front first: `"front"`, `"booking_point"` and `"rear"`. The booking point alone by default, and then left out.
- **Checked in two steps.** Reading the file checks a hook's shape: `function`'s form, `with` an object, `at` and `asked_on_entry` trigger points, a Drain without `on_exit`. Building it with its code (`Model::to_description_in`, `load_code`, `code_problems`) checks the rest against the modules in `code/`: a module that's missing or isn't a crabsim module of this interface version, a function it doesn't have, a parameter it doesn't declare or one missing, and a value that doesn't fit its type, such as an instance's name that isn't in the model. Each is a problem where it is written, a class's on the class. The CLI, `start_run` and the window build every model this way, so a model with code never runs without it.
- **What a function gives back has to fit** where it is named (ADR 0044, spec issue 403, PR T6; `CodeUse`): an `Answer` for a distribution, a `Time` for a process time, and nothing for `on_entry`, `on_exit`, an observer's row and the model's `hooks`. Another type is a problem at the `function`. A module built before functions said so loads and runs as before; only a process time by code needs to know, and says to build it again.
- **A process time by code:** `"process_time": { "code": { "function": "times.by_wear", "with": {…} }, "default": "4s" }`. The function is asked once as each MU enters, and answers its time. `default` is required, the Station's own time, as with lines. A work plan step's own time wins, and starting MUs take the own time. The function always answers, so lines beside it would never be read: a file has one or the other. A scenario's fixed time stands in for the function; one in percent is a problem.
- **A model without code** builds exactly as before. `to_description` builds a model's structure without its code, for what only reads it, such as `query_model`.

## Expectations

What a model must achieve, as checks crabsim judges itself after every run (ADR 0030, spec issue 162, PR 1):

```json
"expectations": [
  { "id": "presses-busy", "text": "every Press.working_share since start >= 60%", "scenarios": ["Without breakdowns", "With breakdowns"], "assumptions": "one shift", "source": "the planner" },
  { "id": "buffer-limit", "text": "Buffer X.mus always <= 20", "scenarios": ["Without breakdowns"] },
  { "id": "output", "text": "model.throughput_per_hour last 8h >= 400/h", "scenarios": ["With breakdowns"] },
  { "id": "measured", "text": "Drain.throughput_per_hour since start = 4100/d ± 3%", "scenarios": ["With breakdowns"], "source": "the line's MES, October" }
]
```

- `id` is required, unique among the expectations and without spaces. `add_expectations` gives the first free of `e1`, `e2` and so on when it's left out.
- `text` is required: one line, `[every|mean] <subject>.<figure> <scope> <comparison> <value>`, parsed by `crabsim_model::expect::Check` and saved in its canonical form once it parses, such as `every Press.working_share since start >= 60%`.
  - **The subject** is an instance by its name, a class with `every` (each of its instances must meet it) or `mean` (their mean), a class counting every instance whose chain holds it and a built-in class every instance of it, or `model`, its Drains together. The address ends at the last `.` followed by a figure's name, so a name may hold dots.
  - **The figure** is one of the vocabulary's (`crabsim::figures`, the operation `list_figures`), whose names are the results store's, such as `working_share` or `mean_lead_time_s`, and it must be one of its subject's built-in class: a Drain has no `working_full_share`. The model's figures are `throughput_per_hour`, `mean_lead_time_s` and `lead_time_s`. An MU's figures (`next_destination`, `plan_step`) are for rules and code, not expectations, but `class` and `step` are a limit on which MUs an object takes (spec issue 162, PR 5), written about each MU entering it (spec issue 172, PR 3): `Mill.entering_mu.step in Welding, Deburr` or `every Press.entering_mu.class != Tote`, on any object MUs enter, never a Source or the model. `class` lists MU classes, each standing for those derived from it; `step` lists classes of objects or instances, the MU's current step as it enters (what its detour names while it has one, otherwise its plan's current step), a listed class standing for itself, the classes derived from it and their instances, an instance for itself alone, and an MU without a step breaking it whether `in` or `not in`. Its value is how many MUs broke it, met when none did, and the first that did is reported with its time, MU, class and step. A run judging expectations watches only the objects such a limit names (`Model::entry_watches`, `SimulationRun::watch`); the window's live session watches nothing. No bounds are worked out for them.
  - **About each entering MU** (spec issue 172, PR 3): `[every] <instance or class>.entering_mu.<class, step or lead_time_s> <comparison> <value>`, with no scope word, since every MU as it enters is the only reading: `Weld 1.entering_mu.class = Frame`, `Mill.entering_mu.class != Frame`, `Press.entering_mu.class in Frame, Door`, `Weld 1.entering_mu.step = Welding`, `Shipping.entering_mu.lead_time_s <= 1h`, `every Drain.entering_mu.lead_time_s <= 1h` and `model.entering_mu.lead_time_s <= 2h`, each MU into any Drain. `=` and `!=` take one name, `in` and `not in` several; `lead_time_s` takes `<=`, `<`, `>=` or `>`. No `mean`, scope word or tolerance. The older forms, `class` and `step` with `always` and `in` or `not in`, and `lead_time_s always`, are still read, meaning the same, and saved in this form: one name with `=` or `!=`.
  - **The scope** is required, one the figure can be read over: `since start` (since statistics began, after the warm-up), `now` (at the run's end), `last <time>` (the stretch before the end, such as `last 1h`) or `always`, a limit at every moment. A limit is upper (`<=`, `<`) on `mus`, the most MUs held, which Stations, Buffers, Conveyors and cross conveyors keep; a Drain's `lead_time_s`, each MU's either way, is written about each entering MU; the fewest MUs held is `min_mus since start`. `mean` takes no `always`.
  - **The comparison** is `>=`, `<=`, `>`, `<`, `=` or `!=`, a state only `=` or `!=`, and an entering MU's `class` and `step` `=` or `!=` with one name and `in` or `not in` with a comma-separated list.
  - **A tolerance** may follow an `=` value after `±` (typed `±`, `+-` or `+/-`, saved as `±`), for a reference figure, measured on the real line (spec issue 162, PR 4): in the figure's own unit (`± 100/d`, `± 30s`, `± 5%` for a share, in percentage points) or, for a figure not counted in shares, as a percentage of the value (`= 4100/d ± 3%`), more than 0. Not on a limit or a state, nor with any other comparison.
  - **The value** has an explicit unit: a share as a percentage (`60%`), a rate with its unit (`4000/h`, `70/min`, `96000/d`), a time as everywhere one is entered, with its unit (`90s`, `30min`, `2h`, `1d`, kept as written), a bare number of seconds (`90`, saved as `90s`) or as the UI writes time (`1:30`, saved as `00:01:30`), MUs and counts plainly (`20`), a state by its name, one its subject's class can be in. A bare number for a share or a time is a problem, so a line never means something other than it says.
- `scenarios` is required, but for a layout rule, which counts in none: the scenarios it counts in, by name, one at least. It gets a verdict in each. The schema leaves it optional, for files older than version 4, so crabsim is what refuses a line without it.
- `assumptions` and `source` are optional text: what it takes for granted, and where it comes from, such as a SysML element, a document or a person, so a later import of SysML v2 requirements maps onto the record.
- **Bounds** (`model/src/bounds.rs`, `Model::scenario_bounds`, spec issue 162, PR 4) are warnings at the line, among `validate_model`'s and in `get_status`'s `cannot_be_met`, of an expectation crabsim works out without a run can't be met, or contradicts another. They are worked out for each scenario, on the model with its values, and a warning starts with the scenario it holds in, `in "With breakdowns", …`. Each is certain, from the model alone: a share above 100% or a value below 0; more MUs than an object holds; a failure of an object that has no failure profile there, a pause, or receiving where no conveyor leads in; more MUs in or out, a higher throughput or a higher Station busy share than a maximum flow lets through (each object passing at most its own pace in the stretch, a Source one MU an interval, a Station its capacity a process time, its shortest of its own and its work plans', a conveyor one MU at its speed per the MUs' least spacing, a cross conveyor one MU per its shorter side, from Sources and what each object can hold as the stretch begins); a lead time or a conveyor's crossing time shorter than the work, dwelling and crossing on the shortest way; and two expectations reading the same figure of the same instance in the same scenario with no value both accept, or shares of one object's time that can't add up to 100%. A since-start throughput, which counts from the Drain's first MU, is bounded as if that came as early as it can: the one bound resting on how a run goes, since MUs arriving together just before the end could make the figure anything. An object in a loop is bounded by its own pace alone, since its MUs pass it more than once. A model with code gets only the range, capacity and contradiction bounds, since code can move MUs and change times (ADR 0029). Warnings never stop a check, whose verdict is what counts. `validate_model` also warns of an expectation with `=` and no tolerance that counts in a scenario with breakdowns, and of a reference figure without a `source`.
- **Problems** point at the expectation's `id` or `text`: a line that doesn't parse says at which character and what it expected there, and one that doesn't fit the model names what's missing, such as "there is no instance `Press`: `Press` is a class, which takes `every` or `mean` before it". Renaming an instance or a class with `rename_instance` or `rename_class` renames it in the lines naming it. Removing one an expectation names is refused until the expectation goes too.
- **Judged outside the run,** from its states: since start and now from the state at its end, `last` from the difference of the statistics at the end and at the stretch's start, where the run stops on its way, and a limit from the extreme the statistics keep (the most MUs held, the longest and shortest lead time). Only an observation that broke a limit runs again, with the same seed, recording MUs coming and going until it finds the moment and the MU that first broke it. A run with no expectations stops nowhere and runs nothing again.
- **Verdicts** (`crabsim_model::expect::judge`): over an experiment's observations, met when the mean's 95% interval lies wholly on the right side of the value, not met when wholly on the wrong side, and undecided when it straddles it, with about how many observations would decide it, or that it lies too close to the value when that is more than 10,000. One observation, or a deterministic run, decides by its value, a random run's single observation saying "so far". `=` with a tolerance is met by a value within it, and over an experiment when the mean's 95% interval lies within it, not met when wholly outside it, and undecided otherwise, with about how many observations would bring the interval inside or outside the nearer edge. `=` without one, `!=` and states are judged observation by observation: met when every one holds, not met when none does, undecided otherwise. A limit is not met if any observation broke it. A figure with no value, such as a mean lead time with no MU in the Drain, or a stretch longer than the run, is an error. `every` takes its worst instance: not met, then error, then undecided, then met.

### Layout rules

An expectation about the model itself rather than a run (ADR 0046, spec issue 416, PR L7; `model/src/layout_rule.rs`):

```json
"expectations": [
  { "id": "straight", "text": "model.curves = 0" },
  { "id": "small", "text": "model.floor_space_m2 <= 2000" },
  { "id": "pallets", "text": "Pallet.length = 1.8 m", "source": "the specification" }
]
```

It stands among the expectations and is agreed, proposed, replaced and removed like any other, but names no `scenarios`: one that does is a problem. The line is `model.<figure> <comparison> <value>` or `<MU class>.<length or width> <comparison> <value>`. It has no scope word, no `every` or `mean` and no tolerance, since there is one model and no chance in it.

| Figure | What it counts | Value |
|---|---|---|
| `floor_space_m2` | the rectangle along the model's axes around all objects | square metres, plainly: `2000` (`2000 m²` is read too) |
| `floor_length_m`, `floor_width_m` | how far that rectangle reaches along x and y | a length: `72 m`, `7200 cm`, a bare number being metres |
| `cross_conveyors` | the cross conveyors | a whole number |
| `curves` | the segments of conveyors' paths that bend: arcs, helices and transition curves | a whole number |
| `overlaps` | the pairs of objects taking the same floor, also where one passes under the other | a whole number |
| `collisions` | those of them that would run into each other | a whole number |
| `out_of_place` | the objects that don't fit in the hall of the model's layout | a whole number |
| `<MU class>.length`, `.width` | the size of every MU of the class, those of the classes derived from it included | a length: `1.8 m`, `1800 mm` |

- **Nothing overlapping or crossing** is `model.overlaps = 0`, which one conveyor passing under another breaks. A user who allows that agrees `model.collisions = 0` instead. One passes under another where the top of the lower, its height above its `z`, is no higher than the upper's `z`, everywhere the two overlap. A model's warnings tell the two apart the same way.
- **An MU class's size** holds for the class, each class derived from it and each Source whose `mu_values` change it. A rule on a class of pallets that a half pallet is derived from is broken by the half pallet.
- **Reading:** `LayoutRule::parse` gives `None` for a line about a run, and `Check::parse` refuses a layout rule, so each reader gets only its own. `Model::read_layout_rule` also checks that there is such an MU class. Renaming the class renames it in the line.
- **Judging:** `Model::judge_layout_rules(layout)` gives a `LayoutJudgement` for each rule, agreed or drafted: met or not met, never undecided, with what was `found`, `why` it isn't met, the `objects` a view can mark and how far it is `off_by`. `model.out_of_place` without a layout or a hall is an error, saying which is missing. Lengths count as the same within a thousandth of a millimetre, so rounding breaks no rule.
- **At once or judged:** `LayoutFigure::refused_at_once` says which rules an agent's change may not break even for a moment, `curves` and an MU class's size. Moving objects one by one can break the others until all are moved.
- **Through the operations** (PR L8, `catalogue/src/layout_rules.rs`): an agent's change, whichever operation makes it, is refused as `agreed` when a rule of the at-once kind was met before and isn't after, or is further off than before, naming the change in a batch that does it. A model that breaks one already can be mended step by step. The user may break any rule. Every change by an agent or in the CLI answers with `layout_rules`, the agreed rules the model doesn't meet after it, and `get_status` gives each rule's verdict without a run, agreed or drafted, in `layout_rule` with what was `found` and `why`. Its `summary` counts them apart from the scenarios, and `next` names those not met before it asks for a run. In a model with problems they have no verdict, and what an agent may not do is judged as far as the model reads. An agreed rule also keeps the layout from agents: `docs/design/layout-file.md`, "Operations".
- **In the window** (PR L9, `ui/window/src/layout_rules.rs`, `ui/window/src/window/must_do.rs`): What the model must do has a Layout block above the scenarios, with a row per agreed rule, those not met first: subject, figure, what is expected, what was found and the verdict. Unfolded, a rule says why it isn't met, selects the objects that have to do with it on the canvas, and says what agreeing it asks of agents. **Add a layout rule** and the pencil give fields for a rule, with what the figure is in the model now beside the value, or its text. The window judges the rules itself, away from its drawing thread, after each change of the model, and of the hall as soon as a drag of it is let go. In a model with problems they read "not judged". Rules not met have verdict badges on the canvas: on their objects, or in the chip where there are none or more than 20.
- **What it costs:** only what the rules are about is worked out, and nothing in a run. All seven kinds together take 8 ms on a trial model of 197 objects with a 65,535-step work plan, 6 of them for the MU class's size (optimised build in the container, 2026-12-25), and 1.4 s on 5,000 objects in a debug build.

## Requests and agreeing

What the user agreed with an agent (ADR 0030, spec issue 162, PR 2, reshaped by spec issue 172, PR 1, and by ADR 0043):

```json
"requests": [
  { "id": "r1", "words": "the presses must earn their keep", "agent": "claude-code", "restatement": "both Presses working at least 60% of the time",
    "drafts": [{ "id": "presses-busy", "text": "every Press.working_share since start >= 60%", "scenarios": ["Without breakdowns"] }],
    "thread": [{ "at": "2026-11-28T10:00:00Z", "by": "user", "answer": "accept" }], "state": "accepted" },
  { "id": "r2", "reason": "Press B is slower than the Source, so the Buffer fills without end", "agent": "claude-code",
    "drafts": [{ "id": "buffer-limit", "text": "Buffer X.mus always <= 20", "scenarios": ["One shift"] }, { "removes": "old-limit" }],
    "scenarios": [{ "name": "One shift", "length": "8:00:00" }],
    "thread": [{ "at": "2026-11-28T11:00:00Z", "by": "user", "answer": "ask_for_changes", "comment": "for an eight-hour shift" }] }
],
"expectations": [
  { "id": "presses-busy", "text": "every Press.working_share since start >= 60%", "scenarios": ["Without breakdowns"], "request": "r1" },
  { "id": "old-limit", "text": "Buffer X.mus always <= 10", "scenarios": ["Without breakdowns"] }
]
```

- **The `expectations` are exactly what is agreed:** the user's own, written directly and agreed at once, naming no request, and those of accepted requests, each naming its `request`. Only the user adds, changes or removes one directly (`add_expectations`, `set_expectation`, `remove_expectations`), and an agent whose profile the user gave that group.
- **A request** is the only way an agent proposes lines. It has an `id` (unique, no spaces, `r1`, `r2` and so on from `add_request`); its origin, the user's own `words`, exactly, or for the agent's own suggestion its `reason`, one of them; the `agent` that wrote it, by the name its harness gave, left out for the user's own and for one converted from version 2; an agent's `restatement`; its `drafts`; the `scenarios` it proposes; its `thread`; and its `state`, `waiting` (the default, left out), `accepted` or `declined`. Whether it is met, broken, not met yet or superseded is never written here: crabsim works it out from the checks it keeps and the later requests, so a check never changes the model file, its hash, its history or anyone's claim.
- **A draft** is a line written as an expectation is (`id`, `text`, `scenarios`, `assumptions`, `source`), new or naming the agreed line it `replaces`, or a removal, `{"removes": "<id>"}` alone. A waiting request's drafts are lines crabsim checks against the model, warns of with bounds and judges in the scenarios they count in, but no scenario's verdict rests on them: their ids are unique among the agreed lines and the other waiting drafts, and what they replace or remove must be agreed, or a warning when another accepted request already took it out, which can't be accepted until revised. An answered request's drafts are its record, kept as written, renames left out: one answered before version 4 keeps its `stage` and settings, the only place they are still read. What it left to its stage's settings went with `stages`.
- **The thread** holds the user's answers, each `{"at", "by": "user", "answer", "comment"}` with `accept`, `ask_for_changes` (a comment required) or `decline` (a reason required), and notes crabsim writes of what changed in a waiting request: always for the user's changes, so the agent learns of them, and for its agent's once someone has said something, so the user sees what was revised.
- **Answering** (`answer_request`, the user's alone): accepting makes the drafts agreed lines with the same ids, each naming the request, a replacement in the place of the line it replaces; asking for changes leaves the request waiting for its agent, which alone revises it; declining keeps it, folded away. A request whose lines all went, replaced or removed by later accepted requests, is superseded, naming them.
- **Only the user agrees:** the catalogue refuses an agent anything that adds, changes or removes an agreed expectation, adds, changes or removes a scenario, answers a request or takes an answer back, changes what the user said, or changes an answered request or another agent's, whichever operation it tries (one that changes the model, `write_model`, `adopt_model`, `delete_model`, `undo_model`, `redo_model`). Renaming what an agreed line names keeps it: an instance is the same when it keeps its stream (ADR 0012). An agent revises its own waiting requests, and withdraws one only before anyone said anything in its thread.
- **Version 2** files are read and converted, then saved in the current version on their next change: a proposed expectation (a `state` of `proposed`, or none) moves into the drafts of the first waiting request listing it, or one request of the agent's own collecting those no request lists; an accepted or questioned one is agreed, its question left in the history, naming the first accepted request that listed it, which keeps a copy as its record; a request with `accepted` is accepted, and one without is waiting; `built` and `open` are dropped. A version 2 file wrote no `state` for a proposed line, so version 3 is what tells such a line from an agreed one.

## Scenarios

A model's `scenarios` say under which conditions it is checked, and each expectation names those it counts in (ADR 0043, spec issue 386; `model/src/scenario.rs`). They came with format version 4. A model's `stages`, and a line's `stage`, `length`, `warm_up` and `observations`, went with it, and are refused with where they went, though the schema still takes them for older files and marks them deprecated. `scenarios` in a file that says it is version 2 or 3 is refused too.

```json
"scenarios": [
  { "name": "Without breakdowns", "length": "1d 00:00:00", "warm_up": "04:00:00",
    "changes": [ { "all": true, "attribute": "breakdowns", "value": "off" } ] },
  { "name": "A bad month", "length": "20d 00:00:00", "observations": 20,
    "changes": [
      { "classes": ["Production station"], "except": { "objects": ["M05"] }, "attribute": "availability", "value": "94%" },
      { "objects": ["M09"], "attribute": "process_time", "value": "-10%" }
    ] }
],
"expectations": [
  { "id": "output", "text": "Drain.throughput_per_hour since start >= 48/h", "scenarios": ["Without breakdowns", "A bad month"] }
]
```

- **Settings** left out take their default: a day, no warm-up, and 10 runs, or 1 where nothing breaks down. crabsim can't see whether code draws random numbers, so a model whose code does and where nothing breaks down needs its number of runs set. `runs_by_itself` is on where nothing breaks down and off otherwise, and saved only when it differs from that.
- **A row's objects** are `"all": true`, or names in `objects` and `classes`, kept apart since an instance may have its class's name. A class reaches every object whose chain holds it, those with a value of their own too. `except` holds `objects` and `classes` it leaves out. A row that reaches no object is a problem.
- **A row's attribute** is a time (`interval`, `process_time`, `load_time`, `unload_time`, `index_time`, `dwelling_time`, `switch_time`, `turn_time`, `release_time`), `speed`, `gap`, `capacity`, `starting_mus`, `mu_class`, `limit`, `accumulating`, `stop_freezes_dwelling`, `orders`, `detour`, the name of one of the user's own, or about breakdowns: `breakdowns`, whose value is `"off"`, `availability` and `repair_time`, for every failure profile or the one `profile` names. Connections, positions, paths, sizes, code, distributions and the values of MU classes can't change: a Source is given another MU class.
- **A row's value** is fixed, or relative (`"+10%"`, `"-10%"`, the sign needed) for times, `speed`, `gap` and the user's own of type `Time`, `Float`, `Length`, `Speed` or `Angle`: each object applies it to its own value. A share and a whole number are only fixed. A process time by rules: a relative value changes its own time and each line's, a fixed one replaces both. A work plan's own time stays, which is a warning at the row.
- **A row may give an object another one** (spec issue 403, T16): `orders` a Source another order list, such as `"Orders December"`, and `detour` a Station another object or class to send MUs to first. The value is its name, renamed with it, and one that can't be is a problem at the row's `value`. A Source given orders loses the `mu_class` and `limit` it had, its own and an earlier row's, and a later row on `limit` passes it over. A single cell of a table can't change: the scenario names another table.
- **A row may give a Source another MU class:** `mu_class`, such as `"Door"`, renamed with the class. `mu_class` and `orders` take each other's place, the later row holding. Orders taken off a Source this way leave it the `limit` it has beside them, its class's or an earlier row's, so it doesn't matter where a row on `limit` stands.
- **A row may change an attribute of the user's own** (ADR 0044) by its name, `{"classes": ["Press"], "attribute": "tool_wear", "value": "60%"}`, for the objects whose class declares it. Its declared type says what the value may be, a relative one such as `"-10%"` being a text on a `String`, and it is saved in the type's one form. A table or a list can't change, nor an attribute of MUs. A name nothing declares is a problem of the scenario, at the row's `attribute`, since taking the attribute out of a class must not break the file. A line may compare a `String` with a text that only a scenario gives, or that only a scenario takes away: the model a run in a scenario keeps names those in `texts_replaced`, `{"finish": ["red"]}`, which crabsim writes there and no other file needs.
- **Rows apply in order,** each to what the rows before left. A class reached with all its objects gets the value too, so a needed line sizes its Stations by the scenario's time.
- **Classes first.** The window shows the rows as a table, each class with its exceptions and objects under it, which can't show a class's row below that of one of its objects. `Model::classes_first(rows)` (`model/src/classes_first.rs`) gives rows with the same effect in an order it can show, and rows that stand so already as they are:
  - A later fixed value of the class makes the object's earlier one go, and a relative one becomes part of it: `M05` at 45s, then its class at `-10%`, is the class at `-10%`, then `M05` at 40.5s.
  - Where the class leaves out some of what a narrower class gave, that class keeps its row and gets a second one with the exception.
  - Only the order on one attribute matters, and two relative values may stand in any. All about breakdowns belongs together, and so do `mu_class`, `limit` and `orders`.
  - `None` when the rows have a problem, or no such order has the same effect: a class in percent after an object of it whose process time in the model comes from code or a table.
- **Breakdowns.** A repair time keeps its shape and takes the new mean. A new availability keeps the repair time and changes the time between failures, one given whole keeping its shape. Turning off one profile leaves the others their random numbers.
- **Problems.** What is wrong whatever the model holds, a name used twice, a value the attribute can't take or an expectation naming no scenario, is a problem of the file (`Model::check`). What is wrong for this model, a name nothing has, a row that reaches nothing or a value the model can't run with, comes from `Model::scenario_problems`, at the row: the model itself stays valid and runs, and only that scenario can't.
- **The scenario's model:** `Model::in_scenario(name)` gives the model with its values, its settings, whether anything is random, the lines that count in it and the objects each row changed (`InScenario`). Bounds are worked out on that model.
- **Requests** carry `scenarios`: one written as the model's are is new, or with `replaces` takes that scenario's place, and `{"removes": "<name>"}` takes one out. Accepting applies the request's scenarios, then its drafts, or refuses and leaves the model as it is: a scenario can't go while an expectation counts in it alone. A draft may count in a scenario of its own request.
- **Older files are converted** (`model/src/from_stages.rs`). The lines of a stage with the same settings make one scenario: the first of verification becomes "Without breakdowns", the first of validation "With breakdowns", and further ones add what differs, such as "With breakdowns, 5 days". Waiting drafts are converted too. An answered request's drafts are its record and keep their stage and settings. A model without lines gets both scenarios. A number of runs is written only where it differs from the scenario's default. `validate_model` may warn at `/scenarios/…` of a file that has none yet: they are those its stages become when it is next saved.

## Rules

A distribution by when/then rules (ADR 0030, spec issue 162, PR 3), on a Source, Station, Buffer, Conveyor or cross conveyor, inherited as a whole like any distribution:

```json
"distribution": {
  "rules": [
    "when class = Frame then smallest working_share last 30min of Line A, Line B among those free",
    "when time of day >= 22:00 or time of day < 06:00 then to Night shift",
    "otherwise default"
  ],
  "default": "round_robin"
}
```

- **The lines** are read in order as the object passes an MU on; the first that holds decides. A line is `when <conditions> then <action>` or `otherwise <action>`, saved in canonical form (`crabsim_model::rules::Line`): `among those free` written out, a time of day as `06:00`, values as an expectation writes them.
- **Conditions,** joined by `and`, which binds first, and `or`: `class = <MU class>` or `!=`, with a comma-separated list for any of them, each standing for the MU classes derived from it too; `destination = <destination>` or `!=`, an instance or a class of objects, the MU's next one; `step = <class or instance>` or `!=`, a list for any, the MU's current step as an expectation reads it (PR 5), an MU without one on none; `time of day <comparison> <hh:mm>`, from the run's start, a day long; `<instance>.state now = <state>` or `!=`, a state its class can be in, a stop by hand reading as failed; and `<instance>.<figure> <scope> <comparison> <value>`, or another `<instance>.<figure> <scope>` in the same unit. The scope is `now` (for `mus`), `since start` or `last <time>`; the figures are those the statistics keep as the run goes (`crabsim::rules::readable`). A rule never names the object deciding.
- **Attributes of the user's own** (ADR 0044, spec issue 403, PR T6): `this.<attribute>` the deciding object's, `<instance>.<attribute>` another's and `mu.<attribute>` the MU's, compared with a value of the type or with another attribute of it (`mu.weight > this.most`). A number, a time and a measure take every comparison, a Bool, a String, an enum's word and an object `=` and `!=`, an object with an instance, `this` or `none`. A figure on one side needs an attribute in its unit on the other: a share with a `Share`, a count with an `Int` or `Float`. A figure in seconds takes no `Time` attribute yet.
- **Actions:** `to <successor>`, the MU waiting for it alone; `smallest` or `largest <figure> <scope> [of <successors>] [among those free|and wait]`, each successor's figure, the best free one taking the MU, or only the best, waited for; `round robin [among <successors>]`; `weighted among <successors>`, by the object's own ranking, so its `default` must be weighted; and `default`.
- **`default`** is round robin when left out, or weighted, or by destination, never code or rules: it decides when no line holds and when a line says `default`.
- **Problems** point at the line where it is written: the instance's `/attributes/distribution/rules/<n>`, or the class's, naming the instance it doesn't fit. A line that doesn't read says why; one that doesn't fit names the successor, class, destination, figure or state that's wrong. Renaming an instance or class with `rename_instance` or `rename_class` renames it in the lines, as a destination either way.
- **Built** into the engine's `crabsim::rules::Rules` by id (`ModelDescription::set_rules`), a class's MU kinds those of its own Sources and every MU class derived from it.

## Process time by MU

A Station's `process_time` can be when/then lines (ADR 0030, spec issue 162, PR 5), the same lines as a distribution's rules but each giving a time:

```json
"process_time": {
  "rules": ["when class = Frame then 30s", "when step = Deburr, Grind then 1:20", "otherwise default"],
  "default": "20"
}
```

- **The lines** are read in order as an MU enters the Station; the first that holds gives its time, as everywhere one is entered (`30s` and `2min` kept as written, `30` saved as `30s`, `1:30` as `00:01:30`), or `default`. With none holding, the Station's own time.
- **A line's time may be a table's cell,** `when class = Frame then Cycle times[this, mu.class]`, see "Tables and lists".
- **`default`** is required: the Station's own time, as a plain `process_time` is. It is what an intervention changes, Keep changes saves, a weighted strategy and the Paths view weigh, and what `get_attributes` and the bounds call its own. The whole value is inherited as one: a plain time set below a class's lines cuts them off.
- **Conditions** are a distribution rule's, without `destination`: `class`, `step`, `time of day`, another object's `state now`, and figures. A line reading another object reads it as the MU is handed over, the giver included, which has already counted the MU out.
- **A work plan step's own time wins** for an MU on plan at the Station; the lines decide for MUs off plan, without a plan, or on a step without a time. A Station with capacity decides each MU's time as it enters, even in batch mode, where the Station's own time is otherwise taken as work starts. Starting MUs, which never enter, take the Station's own time.
- **Problems** point at the line where it is written, `/attributes/process_time/rules/<n>` of the instance or the class; renaming an instance or class with `rename_instance` or `rename_class` renames it in the lines.
- **Bounds** take the shortest and longest time the lines can give, with the Station's own and its plan steps'. The warning of a Buffer that fills faster than it empties counts such a Station as unknown.
- **Built** into the engine's `crabsim::rules::TimeRules` by id (`ModelDescription::set_time_rules`).

An MU class alike another in every value still gets an MU kind of its own once a Source makes it (`ModelDescription::add_separate_mu_kind`), so rules and expectations tell their MUs apart by class. Before PR 5 such a class shared the first one's kind, and a rule naming it never held.

## Names

- Instance names and class names are each unique, compared exactly (case-sensitive).
- A name can't be empty or have spaces at either end, and may otherwise contain anything but two reserved characters (ADR 0040): `/`, which joins a class's folders and own name in its path, and `@`, kept for naming a library's kept version (`conveyors@3/Pallet`, spec issue 339, question 1). An instance's name holding either is a problem at its place, offering a name with `-` instead (`Weld/1` → `Weld-1`); a class's or folder's path holds `/` only between its parts, and never `@`. Library names were already lowercase letters, digits and underscores.
- Instances and classes are separate namespaces. A class takes a built-in's name only as the model's own values for it, with no parent.

### Order lists

`Order list` is a built-in class derived from `Table` (ADR 0044, spec issue 403, PR T14), the one built-in class that derives from another. A Source's `orders` names an instance of it, or of a class derived from it, and the Source works its rows off:

```json
{ "name": "In", "class": "Source", "attributes": { "interval": "00:01:00", "orders": "Orders", "repeat_orders": true } },
{ "name": "Orders", "class": "Order list", "attributes": { "rows": [
  ["Frame", 20, null],
  ["Door", 5, "08:00:00"]
] } }
```

- **Its columns** are `Product` (`Class<MU>`), `Count` (`Int`) and `Start` (`Time`), and its `row_index` is `none`, since two orders may be of one product. These are its class's, so an order list writes only its rows. One that needs more columns gives all of them. They are found by their headings, in any order, `Start` may be left out, and a `Product` of type `Class<Frame>` takes frames and the classes derived from Frame alone.
- **A column headed like an attribute of the MU classes** (`own_attributes`) has that attribute's type and gives each MU of the order its value. Where the cell is empty, the MU has the Source's own value for it (`mu_values`) or its class's. Any other column is for whoever reads the list. A warning says so of one headed like an MU's built-in attribute, such as `length`, or nearly like one of the classes' own.
- **How it is worked off:** in the order of the rows, each from its `Start`, a time from the run's begin, or as soon as the one before is done if that is later or empty, its MUs at the Source's `interval`. After the last the Source stops, or begins again with the first with `repeat_orders`. Rows changed or added during a run, by code or by hand, hold from the next MU on, and a Source waiting at the end goes on. An empty list is fine: the Source waits for an order.
- **`orders` takes the place of `mu_class` and `limit`.** Given together at one class or instance they are a problem. Along the classes the nearer one counts: an instance with `orders` leaves its class's `mu_class` and `limit` aside, and one with a `mu_class` its class's `orders`. A `limit` alone, nearer than inherited `orders`, is a problem. A scenario's row on `limit` passes such a Source over, and is wrong when it names it.
- **An order's MUs are of their class,** with its size and work plan. So `mu_values` can't give a Source with `orders` a `length`, `width`, `booking_point` or `work_plan`, but can give values for attributes of the user's own that some class its orders can be of has.
- **Problems:** `orders` naming no order list; a list without `Product` or `Count` or with one of the wrong type; a row without its product or count, which a Source would wait at for good, or with a count below 0. A count of 0 makes nothing. A `Start` before the order's turn is no problem.
- **What is said before a run** takes every product with an order into account: which classes come to a Station (`lookup.rs`), their way through rules on class (`routes.rs`), the bounds, the warnings and the mix of a needed line, each product's share by the orders' counts. The mix isn't settled for a list that is empty or whose orders have starts. Of a class only code may order, nothing is known before the run.
- **In the engine** every class the `Product` column can hold has an MU kind of its own, whether a row names it now or not, since orders can be added during a run (`Model::order_products`).

## Validation

Loading returns every problem at once and never panics. Each problem has:

- a JSON Pointer into the file, such as `/instances/3/attributes/process_time`,
- the name of the instance or class it is about, when there is one,
- a plain message.

- a "did you mean" when a mistyped name is one or two edits from a known one (an insertion, deletion, substitution or two letters swapped each count as one, and no more than a third of the name may change), for attributes, fields, classes and the instances connections name, such as `unknown attribute proces_time: did you mean process_time?`.

An instance or class whose class is unknown can't have its attributes checked, so the message says they weren't: fixing it may bring up more problems.

They come in file order, as JSON for agents, and one per line on the CLI:

```
/instances/3/attributes/process_time "Station 3": "1:75" is not a time
```

What it catches:

- JSON that doesn't parse, a missing or unsupported `format_version`, wrong types, and unknown fields, such as a typo like `proces_time`, which would otherwise leave a value silently inherited.
- Names that are missing, empty, padded or used twice, and a class named like a built-in that names a parent.
- Unknown classes, a class deriving from itself, and classes deriving from each other in a circle, named in the order they go round.
- Connections to an unknown name, into a Source, out of a Drain, from an object to itself, or the same connection twice, each with the connection's pointer, such as `/connections/3/to`, and its ends as its name, such as `In → Mill`.
- Exits or entrances with gaps or repeats, such as an exit of 3 out of an object with 2 connections out, or two connections out of one object with exit 1.
- Attributes the class doesn't have, values out of range, and required values set nowhere in the chain.
- **A Source that would create MUs forever:** a Source with an interval of 0 that can reach a Drain, or a Buffer with no limit, through nothing but zero-time objects: Stations with a process time of 0 and Buffers with a capacity and a dwelling time of 0. Nothing ever fills, so it would create MUs without time passing. A Buffer with a capacity and a dwelling time fills, and then the Source waits. The run's zero-time-loop error stays as the backstop.
- **A Buffer that starts with more MUs than it holds,** wherever the two values come from.
- **Sides** (spec issue 148): a connection to or from a cross conveyor without its side, a side on an end that isn't a cross conveyor, a side that isn't front, back, left or right, and a side with a second connection, in or out. Exits listing a place that is neither an instance nor an object class, or at a side that is none of the four.

A model without problems can still get warnings from `validate_model`, which never stop a run. One of them is a Buffer with no limit that can get MUs faster than it can pass them on, judged from the intervals of the Sources and the process times of the Stations directly before and after it. A cross conveyor gets three (spec issue 148): an entry side with no exit straight across, where an MU going somewhere no exit side lists would wait for good, given only where MUs can arrive going so, found by following each Source's MUs through their plans, their detours and the cross conveyors' exits; exits listed for a side no connection leaves by; and MUs too long or wide for its way across from every side they come in by. Placed objects whose footprints overlap in plan get one warning a pair, naming both and about where (`model/src/overlap.rs`): a conveyor's band, its centreline widened by its `width`, and any other object's `dimensions` around its position, turned by its rotation. Connected objects may meet where they are connected, a conveyor's end reaching as far into the other as that one's half diagonal, and two connected objects without a path warn only when one lies over the other's centre; touching along an edge never warns. A different `z` still warns, naming both heights, since the top view shows the crossing and a real plant needs a bridge or tunnel for it. Instances without a position are left to the view.

## Saving

Saving writes one canonical form, so a file crabsim saved always reads back identically:

- keys in a fixed order, fields with their default values left out,
- times as `format_time_exact` writes them: hours, minutes and seconds, with days and milliseconds only when needed, so `"90"` and `"90s"` are saved as `"00:01:30"`,
- two-space indentation and a final newline.

A file written by hand may be reformatted the first time crabsim saves it. Saving, loading and saving again gives byte-identical files.

## A model with problems

An agent changes a model in small operations, and the model may have problems between them (ADR 0041). Such a file can't be loaded, so three things work on what it holds instead, for the operations and the window (spec issue 353, PR E1):

- **Its form is fixed too** (`fixed_form`): known keys in the order saving writes them at every level, keys crabsim doesn't know after them in the order they were read, connections sorted as saving sorts them, and every value left as written, so a time stays `"90"` and a mistyped value stays to be mended. Of a file crabsim saved, the fixed form is that file, byte for byte. The order of the keys is in one place, `model/src/form.rs`, which reading, saving and this share. `fixed_library_form` does the same for a `library.json`.
- **A rename is carried through** (`rename_in_file`) every place that names the instance, class or folder, the lines of rules, process times, expectations and waiting requests and the headings and cells of tables among them. What a library's classes declare, which the file doesn't say, `rename_in_file_with` is told (`Model::library_names`), and so where the code modules are (`Model::code_files`), since only a function's declaration says that a value in a call's `with` is an object: an instance's name is renamed in those, read from the module without compiling it. A line that can't be read is left as it was and given back with its pointer when it seems to hold the name, and so is a value that is the name where the function isn't known, so whoever renames can mend it by hand. An object's value names an instance, never a class of the same name, so renaming the class leaves it.
- **An enum is renamed the same way** (`rename_enum_in_file`), and so is one word of it (`rename_enum_word_in_file`), in every value, cell and line of the enum, for the operation `rename_enum` (ADR 0044).
- **It can be drawn** (`Model::sketch`), from what could be read of it: every instance keeps its place in the file's order, one whose class can't be worked out is a plain placeholder with the reason, and every connection whose two ends exist is given. It is for views only and never runs.

The operations this document names are those of ADR 0041. Until they are built (spec issue 353, PR E4), `edit_model` makes the same changes, under its own names.

## Building a run

A valid file becomes the engine's `ModelDescription`, with every instance's values worked out from its chain of classes, so a run never sees classes and pays nothing for them. Names, positions and dimensions go on the description for views, as today. Descriptions stay in the file's types.

## Files

- `models/demo.json` is the demo model as a file, pointing at the schema with `"$schema": "./model-file.schema.json"`. Its Stations share their failures through one class, `Demo station`, and set only their process times. A test checks it builds a run identical to `demo::model()` for the same seed.
- The benchmark's 6,006-object model is generated in code and checked to round-trip as a file in a test, rather than committed, since it is about 2 MB.

## The JSON Schema

`models/model-file.schema.json` is the published schema, generated from the types in `model/src/schema.rs` with `schemars`, pinned to one version because a new one can change the file. Its descriptions come from those types' doc comments, so an editor shows them on hover and an agent can read them.

The schema checks a file's shape: fields, types, time strings, ranges such as an availability between 0% and 100%. crabsim's own validation goes further: names that must exist, classes going round in a circle, seconds below 60, values set nowhere in a chain, a Source that would create MUs forever. So a file the schema accepts may still have problems, but a file crabsim accepts always passes the schema.

The reader reads files by hand, so it can report every problem at once, and the schema comes from separate types. Tests in `model/tests/schema.rs` keep the two from drifting apart:

- every file the reader accepts, including one with every field and kind of value, passes the schema,
- shape mistakes, from unknown fields to a time that isn't one, fail both,
- the schema's attributes are exactly the reader's,
- times crabsim saves and typical typed ones match the schema's pattern,
- the committed file is the generated one. After changing the format, write it again with `cargo test -p crabsim-model --test schema -- --ignored write_the_schema_file`.

The operation catalogue will reuse these types for its own input schemas, so the file's schema and the operations' never disagree.

## The JSON Schema

`models/model-file.schema.json` is the published schema, generated from the types in `model/src/schema.rs` with `schemars`, pinned to one version because a new one can change the file. Its descriptions come from those types' doc comments, so an editor shows them on hover and an agent can read them.

The schema checks a file's shape: fields, types, time strings, ranges such as an availability between 0% and 100%. crabsim's own validation goes further: names that must exist, classes going round in a circle, seconds below 60, values set nowhere in a chain, a Source that would create MUs forever. So a file the schema accepts may still have problems, but a file crabsim accepts always passes the schema.

The reader reads files by hand, so it can report every problem at once, and the schema comes from separate types. Tests in `model/tests/schema.rs` keep the two from drifting apart:

- every file the reader accepts, including one with every field and kind of value, passes the schema,
- shape mistakes, from unknown fields to a time that isn't one, fail both,
- the schema's attributes are exactly the reader's,
- times crabsim saves and typical typed ones match the schema's pattern,
- the committed file is the generated one. After changing the format, write it again with `cargo test -p crabsim-model --test schema -- --ignored write_the_schema_file`.

The operation catalogue will reuse these types for its own input schemas, so the file's schema and the operations' never disagree.

## The CLI

```bash
cargo run --release --bin crabsim -- --model models/demo.json --seed 7 --length 30d
```

Without `--model` it runs the built-in demo. An invalid file prints every problem and exits with failure, without running.
