# crabsim's model file format

A crabsim model is a JSON file in the project, named by its path there, such as `line.json`. It holds the model only: classes, instances, connections, what the model must achieve, its scenarios and the user's requests, never an experiment's settings. Change it through crabsim's operations: the change operations, such as `add_instances` or `connect`, `run_commands` with command lines, or `write_model` with a whole text. A model is saved with the problems a change leaves, so it can be built over several calls. `write_model`, `run_commands` and the change operations taking a list take `file` instead, a file in your drafts folder; a whole text without `expectations`, `requests` and `scenarios` keeps the file's own. `validate_model` lists a file's problems and warnings, `syntax` gives the form of each kind of line or value, and `list_figures` the figures.

The ten topics, each a file beside this one in `.crabsim/format/`, or by name from `model_file_format`; read only what you need:

{topics}

## The file at the top level

```json
{
  "format_version": 5,
  "description": "A line with two branches",
  "layout": { "name": "hall 3" },
  "enums": { ... },
  "classes": [ ... ],
  "folders": [ ... ],
  "instances": [ ... ],
  "connections": [ ... ],
  "hooks": { ... },
  "libraries": { ... },
  "expectations": [ ... ],
  "requests": [ ... ],
  "scenarios": [ ... ]
}
```

- `format_version` is required, and is 5. Versions 2 to 4 are read and saved as 5 on their next change; version 1 is refused.
- `$schema`, for an editor, is kept and ignored.
- `description` is the model's, optional.
- `layout` is where the model stands (topic `layouts`); no run reads it.
- `enums` are fixed lists of words, `{"Colour": ["red", "blue"]}`, types for MU attributes (topic `carriers`).
- `instances` are the placed objects, in Init order. `classes` are optional, and `folders` lists only folders no class is in yet (topic `classes`).
- `connections` are the edges MUs move along, in any order (topic `objects`).
- `hooks` are user code around Init and Reset, `libraries` the published code its hooks may call, each with its version (topic `code`). Where two versions of a library meet, an entry says which: `{"version": 4, "kept": [3]}` keeps version 3 too, its classes named `conveyors@3/Pallet` and its module `conveyors@3`; `{"version": 2, "uses": {"conveyors": 4}}` has that library use version 4.
- `expectations`, `requests` and `scenarios` are what the model must achieve, what was proposed, and the conditions it is checked under (topic `expectations`).

**Names** of instances and classes are each unique, compared exactly; never empty or with spaces at either end; anything else is allowed, dots included, but `/` and `@`: an instance's name holds neither, and a class's name is its path, with `/` only between folders (topic `classes`). Instances and classes are separate namespaces.

**Types.** Each attribute has one type (topic `classes`), and a value of another type is never saved.

**Times** are strings: a number with its unit, `s`, `min`, `h` or `d`, a fraction allowed (`"300s"`, `"5min"`, `"1.5h"`, `"2d"`); a bare number of seconds (`"300"`); or as the window shows time (`"1:30"`, `"2:00:00"`, `"2d 06:00:00"`, `"0:00:12.5"`). One unit to a time: `"1h 30min"` is refused. A model file saves a time as the window shows it, so `"300s"` becomes `"00:05:00"`. Exact to the millisecond.

**Saving** writes one canonical form: crabsim's own order, defaults left out, connections by the instance they leave and then by exit. A model with problems is refused with every problem at once, each with a JSON Pointer into the file, such as `/instances/3/attributes/process_time`, the instance or class it is about, and a message.

**A small valid model**, as crabsim saves it:

```json
{example}
```

## Objects and flow

**MUs** (moveable units) are the items flowing through a model. Objects pass them along `connections` by push: an object holding a finished MU offers it on to its successors, the objects its connections lead to, and a move takes no simulated time.

**Connections** are a top-level list, each an edge with properties:

```json
{ "from": "Mill 1", "to": "Station 2", "exit": 1, "entrance": 2, "description": "via the lift" }
```

- `from` and `to` name instances: `to` is a successor of `from`.
- `exit` is the connection's place among the connections out of `from`, from 1: the order MUs are offered to successors. `entrance` is its place among those into `to`, from 1; nothing reads it yet, so it changes no result. Both run 1 to n per object with no gaps or repeats. `connect`, `disconnect` and `set_connection`, and removing or renaming an instance, number them again, so nobody numbers connections by hand.
- `description` is optional.
- `from_side` and `to_side` name the side of a cross conveyor a connection leaves or comes in by, given for an end that is a cross conveyor and only then (topic `conveyors`).
- A Drain has no successors, a Source no predecessors, and nothing connects to itself.

**Passing MUs on.** The successors are tried round robin in exit order, starting after the one that took the last MU, skipping any that can't take one now. When none can, the object is blocked: it keeps the MU and waits in line at each of them, and when a successor frees up, the predecessor whose MU has been ready to leave longest gets it first, whichever object holds it. An interrupted object waiting to pass an MU on keeps its place in line. Its `distribution` can choose otherwise (below, and topics `mu_classes`, `rules` and `code`).

**Source** creates one MU, which takes its `interval`, then offers it on. It creates the next only once that one has left, so a blocked Source falls behind and loses arrivals rather than piling them up. Its `interval` is 0 by default, which creates the next MU as soon as one leaves, so such a Source must reach every Drain, and every Buffer with no limit, through an object that takes time. Its MUs are of its `mu_class` (topic `mu_classes`), or those an order list names, its `orders` (topic `classes`). With a `limit`, a whole number from 1, it makes that many MUs in a run and then stays idle, such as the carriers of a loop (topic `carriers`).

**Station** is one machine that works on up to its `capacity` of MUs at once, 1 by default and at most 10,000, each for its `process_time` (0 by default), then offers each on, blocked until a successor takes it.
- `start` `"individual"`, the default, starts each MU on entry; `"batch"` begins work once the Station is full, all finishing together, and takes no MU until it is completely empty again.
- A finished MU waiting to leave keeps its place, and finished MUs leave earliest finished first. Work outranks blocking: a Station is blocked only when nothing is in work and a finished MU can't leave.
- A Station with a process time of 0 is a dummy Station that passes MUs straight on; it can still fail.
- `load_time` and `unload_time`, 0 by default and only for a Station of capacity 1, are handling, never part of `process_time`, which is the work alone: the Station is loading for its load time after it takes an MU in, then works on it, and once a successor takes the finished MU it is unloading for its unload time, that successor receiving it meanwhile, before the MU moves. An interruption makes loading wait, but unloading, like every transfer, always finishes. Loading and unloading are states of their own (`loading_share`, `unloading_share`).
- `starting_mus` puts that many MUs in it at the start, at most its capacity: a full starting batch begins work at once, a part of one waits. Starting MUs are of the built-in MU class and have no work plan.
- `process_time` can also differ by MU, as when/then lines (topic `rules`) or by a function (topic `code`), and a work plan step can give its own (topic `mu_classes`). `detour` sends every MU it works on somewhere first (topic `mu_classes`).

**IndexingTable** is a rotary or indexing table: one machine whose `places` move on together, a place to an index. It reports as a Station, in a Station's figures and states.
- `places` lists them from place 1, each `{ "process_time": "40s" }`, `"0"` for a place that only carries; four places of 0 s by default. An MU is loaded at `load_place` (1 by default), worked on at each place it reaches for that place's time, moved on a place at each index, and unloaded at `unload_place` (the last by default). If both are the same place, an MU goes once round.
- It indexes, taking `index_time` (2 s by default), once every place's work is done, its unload place is empty and its load place filled. If no MU waits at that moment, it indexes with the load place empty, a gap going round; an empty table waits for an MU. If the MU at the unload place can't leave, the table waits, blocked once every other place's work is done.
- Its dwell time is its longest place time, and its cycle the dwell time plus the index time: a full table passes on one MU a cycle. `get_attributes` gives both.
- A failure stops the whole table, work and indexing alike. Each place has its own time, so a work plan step's time and process-time lines don't apply to it; it has a `distribution` and a `detour` as a Station does, but no `capacity`, `start`, `starting_mus` or handling times.

**Buffer** holds MUs, up to its `capacity`: a whole number from 1, or `"unlimited"`, the default, which takes every MU and grows as far as it is filled (`-1` is read as unlimited).
- Each MU stays for the `dwelling_time`, 0 by default, counted from its own entry; then the Buffer offers on one MU at a time, chosen by its `exit_strategy` among those whose dwelling time is over: `"first_in_first_out"`, the default, or `"last_in_first_out"`.
- `starting_mus` puts that many MUs in it at the start, at most its capacity and at most 1,000,000.
- It is idle when empty, holding while it has MUs, and blocked when an MU that may leave can't; its `working_share` is the time it was holding. A full Buffer takes no MU, so what feeds it is blocked.
- `histogram_bar_width`, a whole number from 1, sets how many MUs each of its fill histogram's 64 bars covers, the last then taking everything beyond; left out, one MU a bar, doubling whenever more MUs come than the bars reach.
- `stop_freezes_dwelling`, false by default: while it is interrupted its dwelling time runs on, unless this is true, when the MUs still dwelling become ready later by the interruption's length.
- A Buffer with no limit that fills faster than it empties grows without end, which `validate_model` warns about.

**Drain** takes every MU it is offered at once, so it is never blocked, and measures throughput and lead time, from leaving the Source to entering the Drain.

**Failures and interruptions.** Any object can be interrupted: failed at random, stopped by hand or paused. While interrupted, a Station's work and a Source's interval freeze, a Drain refuses MUs, and a Buffer takes and releases nothing. `failures` is a list of named failure profiles, independent of each other, overlapping failures making one interruption:

```json
"failures": [
  { "name": "Tool wear", "stream": 0, "availability": "90%", "repair_time": { "erlang": { "mean": "1:00", "k": 2 } } },
  { "name": "Jam", "stream": 1, "time_basis": "processing", "availability": "98%", "repair_time": { "constant": "0:20" } },
  { "name": "Service", "stream": 2, "availability": "97%", "repair_time": { "constant": "10:00" }, "time_between_failures": "constant" },
  { "name": "Breakdown", "stream": 3, "repair_time": { "exponential": { "mean": "10:00" } }, "time_between_failures": { "exponential": { "mean": "8h" } } }
]
```

- `availability` is the share of time it isn't failed, above 0% and below 100%. The time between failures is then exponential, its mean following from the availability and the mean repair time, unless `time_between_failures` gives another shape with that mean: `"constant"`, always the mean, or `{"erlang": {"k": n}}`.
- Or `time_between_failures` is a whole distribution with its mean, as `repair_time` takes, in place of `availability`, which then follows from it: its mean over its mean plus the mean repair time. A profile gives one or the other, not both.
- `repair_time` is `{"constant": t}`, `{"exponential": {"mean": t}}`, `{"uniform": {"min": t, "max": t}}`, `{"normal": {"mean": t, "std": t}}` or `{"erlang": {"mean": t, "k": n}}`, its mean above 0.
- `time_basis` is what counts down to the next failure: `"simulation"`, all time, the default; `"working"`, all time but paused; or `"processing"`, only busy time, which only a Station or Source has.
- Each name is unique within its object. `stream` is the profile's own within its object, unique there; without one, its place in the list counts as its stream. At most 255 profiles.
- The list is inherited as a whole, and an empty list says an instance never fails though its class does. A single `failures` object, as older files have it, reads as a list of one named "Failures".
- A scenario can turn breakdowns off, for every object or some, or change their availability or repair time (topic `expectations`). A run with `deterministic` true leaves every failure out.

**Random numbers.** Each instance's random numbers come from the run's seed and its `stream`, which crabsim gives it when it is placed and keeps through every edit, so changing a model changes no other instance's random numbers and variants compare pair by pair. Instances are built in file order.

**Distribution** says which successor receives the MU an object passes on, on a Source, Station, Buffer, Conveyor or cross conveyor, inherited as a whole:
- `"round_robin"`, the default: each successor in turn, as above.
- Weighted: `{ "weighted": { "by": "process_time", "order": "smallest", "rank": "route", "drains": ["Out"] } }` ranks the successors and offers the MU to the best one that can take it, those ranking equal taking turns, waiting only when all are blocked. `by` is `process_time`, `interval`, `starting_mus` or `capacity`, resolved through inheritance on each object weighed, 0 without it. `order` is `smallest`, the default, or `largest`. `rank` is `route`, the default, a successor's best route onward to a Drain, itself included, or `successor`, its own weight only. `drains`, optional and not empty, names the Drains a route counts, left out every Drain; a successor with no route to a counted Drain ranks last. `query_model`'s `distribution` gives an object's ranking.
- By destination (topic `mu_classes`), rules (topic `rules`) and code (topic `code`).

**Visual and descriptive attributes**, which never reach a run, so never change a result:
- `position` on an instance, in metres: the centre of its footprint, `x` and `y`, and `z` optional. A conveyor's is where its path starts (topic `conveyors`).
- `dimensions` on any object: `length`, `width`, `height` above 0 and `rotation_degrees`, 0 by default. By type: a Station 2 × 1.5 × 1.5 m, a Buffer 2 × 1 × 1 m, a Source and a Drain 1 m each way.
- `validate_model` warns, once a pair, about placed objects whose footprints overlap in plan, naming both and about where: a conveyor's band crossing another's or running through a Station, two Stations on top of each other. Connected objects may meet where they are connected: a conveyor's end may reach into the object at that end. A different `z` doesn't hide a crossing: the warning still comes, with both heights, since the top view shows them on the same floor and a real plant needs a bridge or a tunnel for it. Lay conveyors around each other, or join crossing ways with a cross conveyor.
- `description`, free text, on any class or instance.
- `state_notes`, a note per state saying what it means for this class or instance, such as `{ "blocked": "waits for the conveyor to clear", "failed": "the gripper needs changing" }`. The states are `busy`, `holding`, `blocked`, `idle`, `failed`, `stopped` and `paused`, and a note may name only the states its class can be in: a Source busy or blocked, a Station any but holding, a Buffer holding, blocked or idle, a Drain only idle. Inherited as a whole.

## Classes and instances

**An instance** is a placed object:

```json
{ "name": "Mill 1", "class": "CNC mill", "stream": 7, "position": { "x": 4, "y": 0 }, "attributes": { "process_time": "0:45" } }
```

- `name` and `class` are required. `stream` is given by crabsim when it is placed (topic `objects`), and an instance a file gives none gets the next unused one in file order when the model is read; two instances with one stream are a problem. `position` is optional (topic `objects`).
- `attributes` holds only the values set on this instance. Anything not there comes from its class; left out when empty.

**A class** names its `parent`, a built-in class or another class, so chains are allowed:

```json
{ "name": "CNC mill", "parent": "Station", "attributes": { "process_time": "0:45", "description": "5-axis" } }
```

- The built-in classes are `Source`, `Station`, `Buffer`, `Drain`, `Conveyor`, `CrossConveyor`, `IndexingTable`, `AssemblyStation` and `DisassemblyStation` (topic `carriers`), `Table`, `List` and `Order list`, which hold data no MU goes through, and `MU` for MU classes (topic `mu_classes`), which are never placed.
- A class named like a built-in class, with no `parent`, is this model's own values for it, such as `{ "name": "Station", "attributes": { "process_time": "0:10" } }`: every class and instance built on that built-in class inherits them. At most one for each built-in class; one that names a `parent` is a problem. `set_class_values` makes it when a value is set on the built-in class's name.
- Classes can appear in any order. A cycle is a problem. A class writes only the attributes it changes, which must suit the built-in class at the root of its chain, as an instance's must.

**Folders.** A class's name is its path: its folders and its own name joined by `/`, such as `"Welding/Robot cell"`, and every line names it so (`"parent": "Welding/Robot cell"`, `when class = Parts/Frame then 30s`, `every Welding/Robot cell.working_share since start >= 60%`). A class with no `/` is at the root. Each part is a name; `@` is never in one. A class and a folder can't share a path, and a folder at the root can't share a used library's name. Only `Station` at the root refines Station: `Welding/Station` needs a `parent`. An instance placed takes the class's own name, `Robot cell 1`. Top-level `"folders": ["Welding/Robots"]` keeps a folder no class is in yet. `rename_class` to another path moves a class, renaming it everywhere.

**Where a value comes from:** an instance's value of an attribute is the first one set along its chain: on the instance, then its class, then that class's parent and so on, then the model's own values for the built-in class, ending at the built-in default. Setting a value cuts inheritance of that attribute only, and removing it restores it. `get_attributes` gives every value of an instance with where it comes from, those of attributes of your own in `own`. A class's change reaches every instance that inherits that attribute.

**Types.** Every attribute has one type, the same in every model, which `get_attributes` gives with its value: `Int`, `Float`, `Bool`, `String`, `Time`, `Length`, `Speed`, `Angle`, `Share`, an enum such as `Direction`, `Object`, `Class`, `Function`, or a `List` or group of them. A `Length`, `Speed` or `Angle` is a number in metres, metres a second or degrees, or text with its unit (`"600 mm"`, `"30 m/min"`, `"90°"`), and a `Share` a percentage (`"97%"`). A value of another type is refused by every change and never saved; one of the right type that doesn't fit yet, such as an object that isn't there or a number out of range, is saved as a problem. `syntax types` gives the form of each.

**The attributes,** by the built-in class at the root of the chain; any other is a problem. Each is explained in its topic.

| Attribute | On | Default | Topic |
|---|---|---|---|
| `interval` | Source | 0 | objects |
| `mu_class` | Source | `"MU"` | mu_classes |
| `mu_values` | Source | none | mu_classes, carriers |
| `limit` | Source | none | objects, carriers |
| `orders`, `repeat_orders` | Source | none, false | classes |
| `process_time` | Station, AssemblyStation, DisassemblyStation | 0 | objects, rules, classes |
| `capacity` | Station, Buffer, MU class | 1 for a Station, `"unlimited"` for a Buffer, none for an MU class | objects, carriers |
| `start` | Station, AssemblyStation | `"individual"`, `"all_parts"` | objects, carriers |
| `load_time`, `unload_time` | Station of capacity 1, AssemblyStation, DisassemblyStation | 0 | objects, carriers |
| `main`, `parts`, `parts_time` | AssemblyStation | none, none, `"station"` | carriers |
| `unload` | DisassemblyStation | none | carriers |
| `own_attributes` | a class of any kind, never an instance | none | classes |
| `starting_mus` | Station, Buffer | 0 | objects |
| `detour` | Station, IndexingTable | none | mu_classes |
| `places`, `load_place`, `unload_place`, `index_time` | IndexingTable | four places of 0 s, 1, the last, 2 s | objects |
| `dwelling_time` | Buffer | 0 | objects |
| `exit_strategy` | Buffer | `"first_in_first_out"` | objects |
| `histogram_bar_width` | Buffer | automatic | objects |
| `stop_freezes_dwelling` | Buffer | false | objects |
| `distribution` | Source, Station, Buffer, Conveyor, CrossConveyor, IndexingTable, AssemblyStation, DisassemblyStation | `"round_robin"` | objects, mu_classes, rules, code |
| `failures` | any | none | objects |
| `on_entry` | any | none | code |
| `on_exit` | any but Drain | none | code |
| `on_change` | any, and MU classes | none | code |
| `state`, each state (`failed`, `blocked`, …), `mus` | any, read-only: observed, never set | | code |
| `path`, `direction`, `min_radius`, `max_incline`, `width`, `speed`, `gap`, `accumulating` | Conveyor | see topic | conveyors |
| `length`, `width`, `speed`, `switch_time`, `release_time`, `exits`, `turns`, `turn_time` | CrossConveyor | see topic | conveyors |
| `length`, `width`, `booking_point`, `work_plan` | MU class | 0.6, 0.4, 50%, none | mu_classes |
| `columns`, `row_index`, `rows` | Table | none, the first column, none | classes |
| `value_type`, `rows` | List | `"Float"`, none | classes |
| `csv_file`, `csv_writes`, `reset_to_default`, `row_limit` | Table, List | none, `"per_run"`, true, 100000 | classes |
| `dimensions`, `description` | all | by type, none | objects |
| `state_notes` | all but tables | none | objects |

`failures`, `distribution`, `process_time` as lines, `state_notes`, `work_plan`, `mu_values`, `exits`, `parts`, `unload`, `on_entry` and `on_exit` are each inherited as a whole: setting one replaces the class's. `own_attributes` and `on_change`'s rows add up: a class has its parents' attributes and its own, an observer its classes' rows and its own.

**Renaming** an instance or class (rename_instance, rename_class) renames it everywhere it is named: connections, work plans, detours, exits, rules, process-time lines, expectations, tables' headings and cells and, for an instance, the values code is given for an `Object`. Removing one something still names is refused until that goes too, or with its dependents; one only a table or a lookup names goes, and leaves a problem there.

**Attributes of your own** are declared on a class, for every object or MU of it:

```json
{ "name": "Press", "parent": "Station", "attributes": { "own_attributes": { "tool_wear": { "type": "Share", "default": "0%" }, "spare": { "type": "Object<Press>" } } } },
{ "name": "Press 1", "class": "Press", "attributes": { "tool_wear": "12%", "spare": "Press 2" } }
```

- `type` is `Int`, `Float`, `Bool`, `String`, `Time`, `Length`, `Speed`, `Share`, `Angle`, `Object`, `Object<class>` or an enum's name. `default` is where it starts: 0, false, no text, no object or an enum's first word when left out.
- A derived class or an instance gives another value by the attribute's name, as for crabsim's own, through set_class_values, set_instance_values or `set Press 1.tool_wear 12%`; one of another type is refused. One name has one type in the whole model, and none is a built-in attribute's, a state's or a figure's name.
- Lines read them as `this.<attribute>` or `<instance>.<attribute>` (topic `rules`), expectations as they are at the run's end, observers at every change, and code reads and sets them with `value` and `set_value` (topic `code`). Reset puts them back.

**Tables and lists** are instances of `Table` and `List`, or of classes derived from them, placed like any other but connected to nothing: they hold data that lines and code read, and have no figures.

```json
{ "name": "Cycle times", "class": "Table", "attributes": {
  "columns": [{ "name": "Part", "type": "Class<MU>" }, { "object": "Mill 1", "type": "Time" }, { "object": "Mill 2", "type": "Time" }],
  "rows": [["Frame", "45s", "50s"], ["Door", "30s", null]] } },
{ "name": "Pauses", "class": "List", "attributes": { "value_type": "Time", "rows": ["30s", "45s"] } },
{ "name": "Orders", "class": "Order list", "attributes": { "rows": [["Frame", 20, null], ["Door", 5, "8h"]] } }
```

- A column is headed by a `name`, an `object` (an instance) or a `class`, and has a `type`: one an attribute of your own can have, `Class`, `Class<class>`, `List<type>`, or `Table` with `columns` of its own for the table in each cell. A row has a cell for every column in their order, `null` for an empty one.
- `row_index` is the heading of the column whose entries find a row, each once: the first column when left out, or `"none"`.
- **A lookup** reads a cell: `Cycle times[this, mu.class]`, the column first, then the row; a list's value is `Pauses[#2]`. Either is a heading or entry by its text, `this`, `mu.class` (the MU's class, or the nearest above it that is there), `mu.<attribute>`, `this.<attribute>`, `<instance>.<attribute>`, or a number from 1, `#2`. A cell holding a table is read on: `Plans[Steps, mu.class][Time, #1]`.
- Lookups stand in when/then lines, as a process time or on either side of a comparison (topic `rules`). A cell the model alone shows missing or empty is a problem before the run; one only the run shows ends it, and validate_model warns.
- An attribute of your own can be one: `"times": {"type": "Table", "columns": […], "default": [rows]}` or `{"type": "List<Time>", "default": ["30s"]}`, read as `this.times[…]`, a derived class or instance giving other rows by its name. Not on MU classes.
- `get_rows` reads a table's rows a page at a time, or with `where` those a condition holds for, `Status = open and Due < 8:00:00 or Due is empty` (`8:00` is eight minutes; `syntax` `table` has the form). `set_cells`, `add_rows` and `remove_rows` change them, each row found by its entry or `"#2"`, and `sort_rows` puts them in another order. The rows are always in the model: `add_rows` with `file` and `replace` reads a CSV file into them, its first line the headings, and `write_rows` writes one, only when called. `csv_file` notes which file was read last. `csv_writes` says where a file goes that code writes from the table: with `"per_run"` the file itself from a run in the window or by the CLI alone, and one per observation from an experiment, with `"always"` the file itself from an experiment's first observation too, with `"never"` nowhere (topic `code`). `set Cycle times[Mill 1, Frame] 45s` is the command.
- Columns and rows are each inherited as a whole. New `columns` keep the cells under their headings. Code changes cells and rows for the run; Reset takes that back unless `reset_to_default` is false. `row_limit` ends a run whose code adds more rows.
- **An `Order list`** is a Table with the columns `Product` (`Class<MU>`), `Count` (`Int`) and `Start` (`Time`, may be empty) and no row index. A Source whose `orders` names one, `"orders": "Orders"`, in place of `mu_class` and `limit`, makes each row's `Count` MUs of the class `Product`, an MU an `interval`, row after row, none before its `Start`, a time since the beginning of the run. Then it stops, or begins again with `repeat_orders`, starts that are past holding nothing back; an order added during the run goes on with it. In `columns` of its own, one headed like an attribute the MU classes have (`own_attributes`), and of its type, gives each MU of the order that value.

## MU classes and work plans

**MU classes** derive from the built-in class `MU`, or from another MU class, and say what a Source's MUs are. They are never placed as instances.

```json
{ "name": "Tote", "parent": "MU", "attributes": { "length": 0.6, "width": 0.4, "booking_point": "50%" } }
```

- `length`, along the way it travels, and `width`, across it, are its footprint in metres above 0, 0.6 by 0.4 by default.
- `booking_point` is a share of its length from its front, 0% at the front to 100% at the rear, 50% by default: where it passes from one object to the next.
- A class named `MU` with no parent is the model's own values for the built-in MU.
- A Source makes MUs of its `mu_class`, `"MU"` by default. Its `mu_values` change any of `length`, `width`, `booking_point` and `work_plan` for its MUs alone, and give values of the class's own attributes (topic `carriers`).
- Only objects whose geometry counts, conveyors and cross conveyors, read an MU's footprint: a Source, Station, Buffer or Drain takes any MU.
- Rules and expectations tell MUs apart by their class, a class standing for every MU class derived from it.

**Work plans** are a list of steps on an MU class, or in a Source's `mu_values` for its MUs alone:

```json
"work_plan": [{ "at": "Saw", "process_time": "0:40" }, { "at": "Mill", "process_time": "1:30" }, { "at": "Shipping" }]
```

- Each `at` is a destination: an instance's name, or a class's, standing for every instance of it or of a class derived from it, a built-in class such as `Station` included, never an MU class. A `process_time` on a step whose name can't be a Station is a problem.
- An MU's next destination is its detour if it has one, otherwise its plan's current step.
- Entering a Station its next destination names, it is worked on for the step's time, or the Station's own without one, and moves on to its next step, or clears its detour. Entering any other object its next destination names, such as a Drain, moves it on too.
- At a Station its next destination doesn't name, it is worked on for the Station's own time, keeps its step and counts as off plan (`mus_off_plan`, topic `statistics`).
- Starting MUs have no plan. A model may name at most 65,535 destinations, and its MU kinds may have at most 65,535 steps between them.

**A detour** on a Station names a destination every MU it works on goes to first, such as `"Rework"`, before carrying on with its plan: while it has a detour, that is its next destination, and reaching it clears it.

**A work plan only says where an MU should go;** what moves it there is each object's distribution. Routing by destination reads it:

```json
"distribution": { "by_destination": { "then": "round_robin" } }
```

- It offers the MU only to the successors from which its next destination can be reached along the connections, choosing among them by `then`, round robin when left out, or weighted, and waits for one of them when they are all blocked.
- An MU with no destination left, or one none of them reaches, is offered to every successor by `then`. `validate_model` warns where it follows a Source's MUs through plans and detours to an object routing by destination none of whose successors leads where they go next.
- A Source, Station, Buffer or Conveyor can route by destination; a cross conveyor routes by its `exits` instead (topic `conveyors`). Rules can read the destination and step too (topic `rules`).

## Carriers, joining and MU attributes

**A carrier** is an MU that carries other MUs, such as a pallet with parts on it or a box of items. Its MU class's `capacity` says how many, as places along each axis:

```json
{ "name": "Pallet", "parent": "MU", "attributes": { "capacity": { "x": 2, "y": 2, "z": 1 } } }
```

- It carries x·y·z MUs, 1 along an axis left out; the axes only arrange how a view draws them on it. Left out, its MUs carry nothing.
- An MU it carries keeps its own class, values and the time it left its Source, and goes wherever the carrier goes. Conveyors read the carrier's footprint alone, and a Drain deletes a carrier with everything on it.
- A carrier loop: a Source with a `limit` makes that many carriers, which go round, a Disassembly station taking their load off each time. Put a Buffer in the loop, so the stations never wait for each other: a loop that jams is a model to change.
- **About each MU entering an object:** `<instance or class>.entering_mu.load[.<MU class>] <comparison> <count>` and `<instance or class>.entering_mu.<attribute> <comparison> <value>`, such as `Unload.entering_mu.load.Part = 2` or `Assembly.entering_mu.order >= 1` (topic `expectations`); an attribute's value is compared by its type, and an MU whose class lacks it isn't judged.
- **An MU class's figures:** a run of a model that carries counts each MU class's MUs in the run, carried ones included, a class counting its derived classes' too: `mus` (`now`, or `always` for the most at any moment), `mean_mus` and `max_mus` (`since start`), and for a class of carriers `empty_share`, the share of its carriers carrying nothing, weighted by time. A line names the class, such as `Pallet.empty_share since start <= 30%` or `MU.mus always <= 200`, which makes a model without carriers count too. How many carriers a loop needs is for a sweep of the Source's `limit` to find.

**An Assembly station** (`AssemblyStation`) takes a main MU, loads parts onto it, works on it and passes it on carrying them:

```json
{ "name": "Fit wheels", "class": "AssemblyStation", "attributes": {
    "main": { "class": "Frame" },
    "parts": [{ "class": "Wheel", "count": 4 }, { "entrance": 3, "count": "mu.doors", "match": "order" }],
    "start": "all_parts", "parts_time": "station", "process_time": "1:00", "load_time": "2s" } }
```

- `main` takes the MU coming in by an `entrance`, counted from 1, or of an MU `class` and those derived from it. The main MU's class needs the `capacity` for its parts.
- `parts` lists what it loads onto each main MU, in order: each entry by `entrance` or `class`, its `count`, 1 by default or `"mu.<attribute>"`, the main MU's value of an int attribute, its own `process_time` and `match`, an attribute each part must share with the main MU. Parts wait in front, in their lines, until a main MU is in; a part that doesn't match waits, and a Buffer in front offers the next that does.
- `start` is `"all_parts"`, the default: work begins once every part is on, taking the station's `process_time` with `parts_time` `"station"`, the default, or that and each part entry's time for each part with `"sum"`. With `"each_part"` it works on the main MU for its own time, then on each part for the entry's time, or the station's without one, as the part is loaded.
- Each part is loaded for the `load_time`. While it waits for parts it is `waiting_for_parts`. It reports as a Station, a main MU counting in its figures and its parts not.

**A Disassembly station** (`DisassemblyStation`) works on a carrier, then takes off what its `unload` entries name:

```json
{ "name": "Unload", "class": "DisassemblyStation", "attributes": { "process_time": "20", "unload": [
    { "class": "Wheel", "exit": 1 },
    { "where": { "attribute": "line", "equals": "A" }, "count": "up to 2", "exit": 2 }
] } }
```

- Each entry takes MUs of a `class` or those `where` an attribute has a value, at any depth of the load, `count` 1, `"up to <n>"` or `"all"`, the default, and sends them out by its `exit`, counted from 1. Parts leave first, in the entries' order, the carrier last, by an exit no entry names, chosen by its `distribution`; it is blocked until they have all gone.
- To take parts by where they came from, give them an attribute at their Source, such as `"mu_values": { "line": "A" }`.

**MU attributes** are attributes of your own (topic `classes`) declared on an MU class, a value each of its MUs has:

```json
"own_attributes": { "order": { "type": "Int" }, "colour": { "type": "Colour", "default": "blue" }, "baked": { "type": "Time", "default": "1:30" } }
```

- `default` is every MU's value unless a Source or code gives another. None is called `load`, `class`, `step`, `orientation`, `lead_time_s` or a figure's name (`list_figures`), which `entering_mu.` reads as their own.
- A Source's `mu_values` give its MUs a value, such as `"colour": "blue"`, or `{"from": "sequence"}` for an Int: 1 for its first MU, 2 for the next and on.
- **An enum** is one word from a fixed list, defined in the model's `enums`, `{"Colour": ["red", "blue"]}`, or in a library's, named with the library in front, `robots/Colour`. Prefer one to a `String` where the words are known: a word it doesn't have is never saved as a value, and is a problem in a line. `set_enums` gives an enum its words, and `rename_enum` renames it, or one word in every value and line using it.
- Rules read them as `mu.<attribute>` (topic `rules`), and code reads and sets them (topic `code`). Only MU classes that declare attributes cost memory in a run.

## Conveyors and cross conveyors

**A Conveyor** carries MUs along its `path` at its `speed`.

- `path` is a list of segments that starts at the Conveyor's position, heading along its rotation (`dimensions.rotation_degrees`), each starting where the one before ends, `[{"straight": 5}]` by default:
  - a straight: `{"straight": 4}` or `{"straight": {"length": 4, "rise": 0.5}}`;
  - an arc: `{"arc": {"radius": 1.5, "angle": 90}}`;
  - a transition curve, easing from the bend before it to a radius or to straight: `{"transition": {"length": 1, "to_radius": 1.5}}` or `"to_radius": "straight"`;
  - a helix: `{"helix": {"radius": 1.2, "turns": 2, "rise": 3}}`, its rise never 0.

  Angles and turns are positive to the left. Any segment may have a `rise` in metres, negative falling. Lengths are in plan, and only the path's length in 3D changes results: bends and slopes don't slow MUs. The command language writes a path in a short form, such as `set Belt.path 4, arc 1.5 90, helix 1.2 2 rise 3`.
- `direction`, `"forward"` by default, or `"backward"`: which end its MUs enter at, backward at the path's last point.
- `min_radius`, unset by default: the tightest bend its path may have, in metres; a bend tighter than it or than half the width is a problem. `max_incline`, 30 degrees by default: the steepest a segment may climb or fall. A transition that ends at the bend it starts at is a problem too.
- `width`, 0.6 m: an MU wider than it doesn't fit. `speed`, 0.5 m/s, above 0. `gap`, 0 m: the least space between two MUs on it. `accumulating`, true by default.
- Its position is where its path starts, and its rotation the way it heads there, so editing segments never moves its start; a view draws it centred on its path's bounds. Its size is its path's length and its width: its `dimensions` give only height and rotation. `get_attributes` gives its path's worked-out `geometry`: where MUs enter and leave, its length in 3D and in plan, bounds, tightest radius and steepest incline, so what comes after it can be placed where it ends. `attach` in the command language moves an object to meet its neighbour.
- Nothing checks that its ends meet its neighbours: the engine treats every connection as touching.

**How MUs ride it.** It holds as many MUs as fit along it with at least its gap between two, refusing an MU wider than its width or longer than its path. An MU enters with its booking point at the start, so the length from its front to its booking point plus the gap must be free there; a predecessor refused waits as for any object. Entering, an MU takes the conveyor's length over its speed to cross when nothing stops it. MUs close up behind one waiting at the end; with `accumulating` false, every MU stops as a whole when the first can't leave, to start together again.

**Handing over.** When an MU's front reaches the end it is offered to the successors, and one that takes it is receiving, its place taken, until the MU's booking point crosses the end, when the MU moves to it; with the booking point at the front that is at once. A transfer once begun always finishes, even if the successor is interrupted meanwhile. An interrupted Conveyor stops every MU on it and takes and passes on none.

**A Conveyor into a Conveyor:** the second reserves the space under the MU's front from when it touches its start, an MU on both moves at the slower of their speeds, and the MUs behind it close up to its rear. While one is interrupted, an MU on both moves at the speed of the one its booking point is on.

`validate_model` warns about a Source whose MUs are too wide or too long for a conveyor it reaches through objects without geometry, which would refuse them for good, and about MUs whose corners stick out past a conveyor's edge in its tightest bend. It also warns where a conveyor's band, its path widened by its `width`, crosses an object it isn't connected to (topic `objects`).

**A CrossConveyor** is a square transfer between conveyors with four sides: `front`, where its own x axis points, `back`, `left`, 90° counter-clockwise from the front, and `right`.

- `length` (back to front) and `width` (right to left), 0.6 m each, so default conveyors meet every side; `speed`, 0.5 m/s.
- `switch_time`, `"2"`: how long an MU turning there stands at its centre, such as a lift raising it onto cross rollers. `release_time`, `"0"`: how long it takes no MU after one that turned has left.
- `turns`, unset by default: the exit sides that turn an MU so it leaves lengthwise, such as `["left"]`, a turntable. An MU that would leave such a side crosswise stands at the centre for the `turn_time` too, `"2"`, after the switch time when it leaves sideways; one that would leave lengthwise anyway passes as before. Straight across, an MU that came in crosswise is turned back.
- Each connection to or from it names its side, `to_side` or `from_side`, one connection a side, so a side is an entry or an exit, never both, and MUs pass at its middle: `{ "from": "Feed", "to": "Cross", "to_side": "back", "exit": 1, "entrance": 1 }`. In the command language: `connect Feed > Cross.back`.
- `exits` lists, by side, the destinations each exit side takes, as a work plan's steps name them: `{"left": ["Mill"], "right": ["Rework", "Shipping"]}`, inherited as a whole (`set Cross.exits.left Mill, Rework` in the command language).
- It carries one MU at a time. An MU whose next destination an exit side's list stands for leaves by that side: it runs to the centre, stands for the switch time and leaves sideways, keeping its orientation, so it lies crosswise on what comes next until a side that `turns` or another cross conveyor turns it again or an object without geometry takes it. Several sides listing it, straight across included, are chosen among by its `distribution` as the MU is let in: the first in its order whose successor would take it then, otherwise the first, which it then waits for. Every MU no exit side lists goes straight across, without stopping. It takes the next MU once the last one's rear has left, and after a turned MU, once the release time is over.
- `validate_model` warns about an entry side with no exit straight across where MUs can arrive going somewhere no exit lists, exits at a side no connection leaves by, and MUs that fit no way across. `get_attributes` gives its `sides`, each side's way, neighbour and exits.

## Layouts and the hall

A layout is what a model stands in: a file of its own, `layouts/<name>.json`, which several models can stand in. It holds CAD drawings shown under them and the hall crabsim checks their objects against. No run reads it, so it changes no result.

- `get_layouts` reads layouts with the models standing in each. `set_layout` makes or changes one, for every model in it, under your claim on its path; claims, history, undo, copying and deleting take that path as they take a model's.
- `use_layout` has a model stand in one. A model file's `layout`, `{"name": "hall 3", "position": {"x": 4, "y": 2.5}, "rotation_degrees": 90}`, says where the layout's zero lies in the model and how far it is turned about it, counter-clockwise. The objects stay where they are.

**The hall** is given in metres, or with a unit (`"600 mm"`), in the layout's own coordinates, points and sizes as `[x, y]`. Each part is optional, so a hall of which only the pillars are known has only those. In `set_layout`'s `hall` a part given replaces that part, and `[]` or 0 removes it:

```json
{
  "outline": [[0, 0], [72, 0], [72, 48], [0, 48]],
  "wall_height": 8,
  "pillars": [
    { "size": [0.6, 0.6], "every": [12, 12], "from": [12, 12], "to": [60, 36] },
    { "size": [0.8, 0.8], "at": [66, 6], "height": 5 }
  ],
  "keep_clear": [{ "name": "Aisle", "area": [[0, 22], [72, 22], [72, 26], [0, 26]], "up_to": 4 }],
  "clearance": 0.5
}
```

- `outline` is the inside of the walls, corner by corner, any shape that doesn't cross itself.
- `pillars` are single ones, their middle in `at`, or grids, one `every` so far from `from` to `to`. **`size` is required, and specifications often leave it out: ask the user for it, or write in the layout's `description` what you assume.** A round pillar is the square around it. Without a `height` it reaches the roof.
- `keep_clear` are named areas where no object may stand, up to `up_to` or all the way.
- `clearance` is the distance objects keep from walls and pillars, not from areas or each other.

**From a CAD drawing:** `read_drawing` on a layout that shows one tells what each layer holds. Name those with the walls, the pillars and the areas to keep clear, and it gives the `hall` it finds in them, with `notes` on what it guessed or left out. Show the user what was found before you give it to `set_layout`: a DXF doesn't say that a square is a pillar.

**What doesn't fit** is a warning of `validate_model` on the object, never a problem: it reaches out of the hall, stands in or too close to a pillar, or in an area. What is higher than a pillar or an area's `up_to` passes over it. Where more than ten objects don't fit with the same part, the worst are listed and the rest told in one: then the hall or the layout's place in the model is more often wrong than the objects.

**While a model has an agreed layout rule** (topic `expectations`), only the user changes the layout it stands in, once that has a hall, or where the model stands in it: move the objects, not the pillar. To propose another hall, copy the layout, change the copy and ask the user to have the model stand in that.

**Look before you show it.** `draw_model` gives a picture from above of the model in its hall, all of it or `around` objects, with a ruler in metres and red outlines around what doesn't fit. Look at it after moving objects and before you tell the user about an arrangement: overlaps, a belt running the wrong way and wasted floor are seen at once. `describe_model`'s `floor` gives the figures to compare arrangements by: floor space, cross conveyors, curves, overlaps, collisions and objects out of place.

## Rules

**Distribution rules** decide by when/then lines, on a Source, Station, Buffer, Conveyor or cross conveyor, inherited as a whole like any distribution:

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

- The lines are read in order as the object passes an MU on; the first whose conditions hold decides. A line is `when <conditions> then <action>` or `otherwise <action>`, saved in canonical form.
- **Conditions,** joined by `and`, which binds first, and `or`:
  - `class = <MU class>` or `!=`, a comma-separated list for any, each standing for the MU classes derived from it;
  - `destination = <destination>` or `!=`, the MU's next one, an instance or a class of objects;
  - `step = <class or instance>` or `!=`, a list for any, the MU's current step as an expectation reads it; an MU without one is on none;
  - `orientation = lengthwise` or `crosswise`, or `!=`, how the MU lies: crosswise only on a conveyor after a cross conveyor sent it out sideways, and as such a conveyor hands it to a Station with process-time lines;
  - `time of day <comparison> <hh:mm>`, counted from the run's start, a day long;
  - `<instance>.state now = <state>` or `!=`, a state its class can be in, a stop by hand reading as failed;
  - `<instance>.<figure> <scope> <comparison> <value>`, the value with its unit as in an expectation, or another `<instance>.<figure> <scope>` in the same unit;
  - `mu.<attribute> <comparison> <value>`, the MU's own value of an attribute (topic `carriers`), a value of its type: a bool or text compared with = or != only, a time with its unit. An MU whose class lacks it never holds. `mu.` always means the MU;
  - `this.<attribute> <comparison> <value>`, an attribute of your own of the object deciding, or `<instance>.<attribute>`, another's (topic `classes`): with a value of its type, or another attribute of the same type, such as `mu.weight > this.limit_kg`. A bool, text, an enum's word and an object are compared with = or != only, an object with an instance's name, `this` or `none`;
  - `mu.load <comparison> <count>`, how many MUs it carries, or `mu.load.<MU class>`, how many of that class and those derived from it.
- **What a rule reads:** the figures the statistics keep as the run goes: `mus` `now`, and the shares, `mus_in`, `mus_out`, `failures`, `availability`, `throughput_per_hour`, `mean_lead_time_s` and `mean_mus` `since start` or over `last <time>`, a stretch kept in 60 buckets, so it covers its length and up to one bucket more, and since statistics began while the run is younger than it. A rule names other objects, never the one deciding.
- **Actions:**
  - `to <successor>`: the MU waits for it alone;
  - `smallest` or `largest <figure> <scope>`, each successor's, `of <successors>` or all, `among those free` (the default: offered to them best first, the first free taking it) or `and wait` (only the best, waited for);
  - `round robin`, among some successors or all;
  - `weighted among <successors>`, by the object's own weighted ranking, so its `default` must be weighted;
  - `default`.
- **`default`** is round robin when left out, or weighted, or by destination, never rules or code: it decides when no line holds and when a line says `default`.

**Process time by MU:** a Station's `process_time` can be when/then lines, each giving a time:

```json
"process_time": {
  "rules": ["when class = Frame then 30s", "when step = Deburr, Grind then 1:20", "otherwise default"],
  "default": "20"
}
```

- The lines are read in order as an MU enters the Station; the first that holds gives its time, or `default`. With none holding, the Station's own time.
- `default` is required: the Station's own time, which an intervention changes and a weighted strategy weighs. The whole value is inherited as one: a plain time set below a class's lines cuts them off.
- A time can be a table's cell (topic `classes`): `when class = Frame then Cycle times[this, mu.class]`. For every MU alike it is `"process_time": {"table": "Cycle times[this, mu.class]", "default": "20"}`.
- The conditions are a distribution rule's, without `destination`. A line reading another object reads it as the MU is handed over, the giver having already counted the MU out.
- A work plan step's own time wins for an MU on plan at the Station; the lines decide for the rest. A Station with capacity decides each MU's time as it enters, even in batch mode. Starting MUs take the Station's own time.
- In the command language: `set Mill.process_time when class = Frame then 30s | otherwise default | default 20s`.

**Problems** point at the line where it is written, such as `/instances/2/attributes/distribution/rules/1`, and say why: a line that doesn't read, or the successor, class, destination, figure or state that is wrong. `syntax` with `distribution_rules` or `process_time_rules` gives every form with examples, and `get_decisions` shows, for a stored run, what each rule read and answered for an MU.

## Expectations, requests and scenarios

**Expectations** say what a model must achieve, as checks crabsim judges itself, in each scenario they count in:

```json
"expectations": [
  { "id": "presses-busy", "text": "every Press.working_share since start >= 60%", "scenarios": ["Without breakdowns", "With breakdowns"], "assumptions": "one shift", "source": "the planner", "request": "r1" },
  { "id": "buffer-limit", "text": "Buffer X.mus always <= 20", "scenarios": ["With breakdowns"] },
  { "id": "measured", "text": "Drain.throughput_per_hour since start = 4100/d ± 3%", "scenarios": ["With breakdowns"], "source": "the line's MES, October" }
]
```

- `id` is required, unique and without spaces. `text` is one line, saved canonical. `scenarios` names the scenarios it counts in, at least one, with a verdict in each; a layout rule has none. `assumptions` and `source` are optional text. `request` names the request it came from, none for the user's own.
- **A line** is `[every|mean] <subject>.<figure> <scope> <comparison> <value>`:
  - the subject is an instance by its name; a class with `every`, each of its instances meeting it, or `mean`, their mean; `model`, its Drains together; or an MU class, its MUs in the run (topic `carriers`);
  - the figure is one of `list_figures`', one its subject's class has;
  - the scope is `since start` (after the warm-up), `now` (at the run's end), `last <time>` (the stretch before the end, such as `last 1h`) or `always`, a limit at every moment, upper on `mus`;
  - the comparison is `>=`, `<=`, `>`, `<`, `=` or `!=`, a state only `=` or `!=`;
  - the value has an explicit unit: a share as a percentage (`60%`), a rate (`4000/h`, `70/min`, `96000/d`), a time with its unit (`90s`, `30min`, `2h`, `1:30`), MUs and counts plainly (`20`), a state by its name (`busy`). A bare number for a share or a time is a problem.
  - Such as `every Press.working_share since start >= 60%`, `mean Press.throughput_per_hour since start >= 4000/h`, `model.mean_lead_time_s last 8h <= 2h`.
- **About each MU entering an object,** with no scope word: `[every] <instance or class>.entering_mu.<class, step, orientation, lead_time_s, load[.<MU class>] or an attribute> <comparison> <value>`, such as `Weld 1.entering_mu.class = Frame`, `Weld 1.entering_mu.orientation = lengthwise`, `Unload.entering_mu.load.Part = 2`, `Assembly.entering_mu.order >= 1`, `Press.entering_mu.class in Frame, Door`, `Mill.entering_mu.step in Welding, Deburr` or `Shipping.entering_mu.lead_time_s <= 1h`. `class` and `step` take `=` or `!=` with one name and `in` or `not in` with a list; `orientation` takes `=` or `!=` with `lengthwise` or `crosswise`, how the MU lies as it enters, crosswise only off a conveyor it lies across, having turned at a cross conveyor; `lead_time_s` takes `<=`, `<`, `>=` or `>`. `load` counts the MUs directly on the MU, `load.<MU class>` those of a class, with a whole number; an attribute is compared by its type, and an MU whose class lacks it isn't judged. On any object MUs enter, never a Source; `model.entering_mu.lead_time_s` is each MU into any Drain. A step is what the MU's detour names while it has one, else its plan's current step; an MU without one breaks the line. Its value is how many MUs broke it, and the first is reported with its time, MU, class and step.
- **Layout rules** are about the model itself, not a run: `model.<figure> <comparison> <value>` on `floor_space_m2`, `floor_length_m`, `floor_width_m`, `cross_conveyors`, `curves`, `overlaps`, `collisions` (overlaps but for one object passing under another) or `out_of_place`, or `<MU class>.<length or width> <comparison> <value>`, such as `model.curves = 0`, `model.floor_space_m2 <= 2000` or `Pallet.length = 1.8 m`. They have no scope word and no `scenarios`, and are judged at each change: `get_status` gives each one's verdict in `layout_rule`. Propose what the user says about the arrangement or an MU's size as one. Once agreed, an agent's change that adds a curve or gives an MU another size against its rule is refused; the others are judged only. `syntax` with `layout_rule` gives them with examples.
- **About an attribute of your own** on an object (topic `classes`), at the run's end: `[every|mean] <instance or class>.<attribute> now <comparison> <value>`, such as `Press 1.tool_wear now <= 80%`, the value of its type.
- **Stations needed:** `<class>.count = needed for <rate>[, <share> <MU class>]... [± <points>%]`, such as `Weld.count = needed for 60/h, 30% Frame ± 2%`: met when the class has exactly as many Stations as the rate and mix need (the rate times the mix's mean process time, divided by capacity, rounded up; failures don't count; the share left over is the other MU classes reaching them), and the mix entering them in a run is the line's, each share within the tolerance, 5 points by default. Not met, it names both mixes. `query_model` `mix` works out the mix the model sends there without a run.
- **A reference figure,** measured on the real line, is `=` with a tolerance after `±`: in the figure's own unit (`± 100/d`, `± 30s`, `± 5%` for a share) or, for a figure not in shares, a percentage of the value (`= 4100/d ± 3%`). Met once the 95% interval lies within it. Give its `source`, where it was measured, and have it count in a scenario with breakdowns, as the real line has them. `validate_model` warns of one without a tolerance or a source.
- **Verdicts:** met, not met, undecided while an experiment's 95% interval straddles the value (with about how many observations would decide it), or error when it couldn't be judged, such as a figure with no value. One observation decides by its value. An experiment without a scenario judges nothing. `every` takes its worst instance. A limit names where it was first broken.
- **Bounds:** crabsim works out from each scenario's model, without a run, where a line can't be met (a share above 100%, more MUs than an object holds, more throughput than a maximum flow lets through, a lead time shorter than the work, a failure where breakdowns are off) or contradicts another, given as `cannot_be_met` in `get_status` and as warnings in `validate_model`.
- Renaming an instance or class renames it in the lines. `syntax` with `expectation` or `entering_mu` gives every form with examples.

**Requests** are the only way an agent proposes lines and scenarios; the top-level `expectations` and `scenarios` are exactly what is agreed, the user's own and those of accepted requests:

```json
"requests": [
  { "id": "r2", "reason": "Press B is slower than the Source, so the Buffer fills without end", "agent": "claude-code",
    "restatement": "the Buffer never holds more than 20 MUs in an eight-hour shift",
    "drafts": [{ "id": "buffer-limit", "text": "Buffer X.mus always <= 20", "scenarios": ["One shift"] }, { "removes": "old-limit" }],
    "scenarios": [{ "name": "One shift", "length": "8:00:00" }],
    "thread": [{ "at": "2026-11-28T11:00:00Z", "by": "user", "answer": "ask_for_changes", "comment": "for an eight-hour shift" }] }
]
```

- A request has an `id` (`r1`, `r2` from `add_request`); the user's own `words`, exactly, or for the agent's own suggestion its `reason`; the `agent` that wrote it; a `restatement`; its `drafts`; its `scenarios`; a `publish` entry `{module?, from?, library, version}` when it asks to publish a library, without `module` for the model's draft of it, or of `from` as a new library; a `use_library` entry `{library, version, versions?}` when it asks for the model to use a library version, `versions` answering where versions of a library would then meet (`{"conveyors": 4}` uses one, `{"conveyors": "keep"}` keeps all); a `grant` entry `{library}` when an agent asks the right to edit a library's draft; an `import_library` entry `{file, clashes?}` when it asks to install the libraries of a `.crablib` or folder in the project, each clash `{library, version, choice}` with `keep_both`, `replace` or `use_existing`; a `discard_library_draft` entry `{library}` when an agent asks to throw the model's draft of a library away; its `thread`; and its `state`, `waiting` (the default), `accepted` or `declined`.
- A draft is a line written as an expectation is, new, naming the agreed line it `replaces`, or a removal, `{"removes": "<id>"}` alone. A waiting request's drafts are checked against the model and judged in the scenarios they count in, but no scenario's verdict rests on them.
- A proposed scenario is written as the model's are: new, taking the place of the one its `replaces` names, or a removal, `{"removes": "<name>"}` alone. Drafts of the same request may count in it; it runs once accepted.
- The thread holds the user's answers, `accept`, `ask_for_changes` with a comment, or `decline` with a reason, and notes crabsim writes of what changed.
- Only the user answers (`answer_request`, the Status window, `crabsim answer`): accepting makes the scenarios the model's and the drafts agreed lines with the same ids; asking for changes leaves it waiting for its agent, which alone revises it (`revise_request`, `add_draft`, `set_draft`, `remove_draft`); declining keeps it. A request whose lines all went to later requests is superseded.
- An agent never adds, changes or removes an agreed expectation or a scenario directly, answers a request, or changes another's: the catalogue refuses it. To change an agreed line, propose a request whose draft replaces or removes it, with a reason.

**Scenarios** are the conditions a model is checked under: how long, after what warm-up, how many runs, and the values that differ from the model's, which hold in the scenario alone. A new model has two, `Without breakdowns` and `With breakdowns`:

```json
"scenarios": [
  { "name": "Without breakdowns", "length": "30d", "changes": [{ "all": true, "attribute": "breakdowns", "value": "off" }] },
  { "name": "A bad month", "length": "30d", "warm_up": "1d", "observations": 20, "changes": [
    { "classes": ["Press"], "except": { "objects": ["Press B"] }, "attribute": "availability", "value": "94%" },
    { "objects": ["Press B"], "attribute": "process_time", "value": "-10%" }
  ] }
]
```

- Left out, `length` is a day, `warm_up` none, `observations` 10, or 1 where nothing breaks down, and `runs_by_itself` true only where nothing breaks down: it then runs when the model is opened or released and before an experiment, unless it was checked as it is.
- A row's objects are `all`, or `objects` and `classes`, a class reaching every object of it, also one with a value of its own; `except` leaves some out. Its `value` is fixed, or relative to each object's own (`"-10%"`) for a time, a speed or a gap, or for a Source's `orders` and a `detour` another object's name, for its `mu_class` an MU class's. An attribute of the user's own goes by its name. `syntax` with `scenario` gives every attribute. Rows apply in order.
- `run_scenarios` checks the scenarios named, or every one; `get_status` gives each scenario's verdict, the worst of its agreed lines', whether that is of the model as it is now, every request and line, and the next step. `start_run` with `scenario` runs an experiment in one.

## Statistics

What a run measures for each object, named as the results store, `run_results`, `list_figures`, expectations and rules name them. Statistics count from the end of the warm-up.

- **Every object:** `mus_in` and `mus_out`; the shares of time `working_share`, `blocked_share`, `idle_share`, `receiving_share`, `failed_share` and `paused_share`, from 0 to 1 in results and as percentages in lines; `failures`, how many; and `availability`, achieved. A stop by hand counts as failed.
- **A Station with a capacity above 1, and a Conveyor:** working's three parts, which add up to it: `working_full_share` (every place in work, or a conveyor's start taken), `working_not_full_share` (working with room), `working_partly_blocked_share` (working while a finished MU can't leave).
- **A Station with a load or unload time:** `loading_share` and `unloading_share`, which count as busy for the bottleneck.
- **A Station working MUs with plans or detours:** `mus_on_plan`, those worked on for their step or detour, and `mus_off_plan`, those on their way somewhere else, which shows MUs going the wrong way.
- **A Drain, and the model's Drains together:** `throughput_per_hour` and `mean_lead_time_s`, lead time being from leaving the Source to entering the Drain; `lead_time_s`, each MU's, for limits.
- **A Buffer and a Conveyor:** `mean_mus`, `min_mus`, `max_mus` and `median_mus`, and their fill histogram, how long they held each number of MUs, which `run_results` gives for one named in `objects`. A Buffer with a limit also has `full_share`.
- **A Conveyor:** `mean_length_taken_share` and `max_length_taken_share`, the length its MUs take, and `mean_crossing_time_s` and `max_crossing_time_s`, booking point to booking point.
- **An Indexing table:** `mean_cycle_time_s`, from one indexing's end to the next's, and `mean_dwell_time_s`, the part of it standing before the indexing, longer than its places' work while it waits for MUs or for its unload place to empty. `get_attributes` gives the cycle and dwell its times make, which they are when nothing holds it up.
- **A cross conveyor:** `switching_share`, part of its working, and `mus_out_front`, `mus_out_back`, `mus_out_left` and `mus_out_right`.
- **An MU class,** in a model that carries or with a line about one: `mus`, `mean_mus`, `max_mus` and, for carriers, `empty_share` (topic `carriers`).
- **States,** for lines and rules: `busy` (a Buffer: `holding`), `blocked`, `idle`, `failed`, `stopped`, `paused`, receiving while a Station, Buffer or Drain has reserved a place for an MU a conveyor or a Station unloading is handing over, `loading` and `unloading` for a Station's load and unload times, and `waiting_for_parts` for an Assembly station holding its main MU while parts are missing (topic `carriers`), which its `idle_share` counts.
- **The bottleneck** is never named in a model: look for the Station, Conveyor or cross conveyor busy and full, loading or unloading, or stopped the largest share of the time, while what comes before it is blocked and what comes after it is idle, as `find_bottleneck` does.
- **Runs:** a run of one observation, as a scenario without breakdowns has, gives each figure's value; an experiment gives each figure's mean over its observations and 95% interval. `compare_runs` compares two runs, paired by observation when they used the same seed and number of observations, `query_results` reads the store with SQL, and `get_decisions` replays an observation to say why an MU went where it went.

## User code

A model can run user code: functions in code modules, WebAssembly built from Rust with the `crabsim-guest` crate, kept as `code/<module>.wasm` in the project, their sources allowed in `code/<module>/`. A hook names a function with values for its parameters:

```json
"on_entry": { "code": { "function": "routing.report", "with": { "drain": "Drain", "every": "1:00:00" } }, "at": ["front", "rear"] }
```

- `function` is `<module>.<function>`. `with` gives each parameter the function declares, by name: a whole number, a number, true or false, a time as text, an instance's name, or text; a length, speed, share or angle as a number or with its unit, `"5%"`.
- **Each place wants a function of one type,** and one giving back another is a problem where it is named: a `distribution` an `Answer`, a `process_time` a `Time`, and hooks and observers nothing.
- `on_entry` runs as an MU comes in, on any object; `on_exit` as it leaves, after it has moved on, on any object but a Drain. Each is inherited as a whole.
- `at` lists the trigger points it runs at, each once: `"front"`, `"booking_point"` (the default alone) and `"rear"`. They differ only where a conveyor is at either end of a move; between two objects without geometry all three are one instant.
- **`on_change`** is an observer: a table from each attribute it observes to the function called at every change of it, after the event, rather than code polling with a timer:

  ```json
  "on_change": { "failed": { "function": "lines.down_or_up", "with": { "group": "F03" } }, "mus": { "function": "lines.count" } }
  ```

  - On an object it observes `state` as a whole, each state its kind can be in as yes or no (`failed`, `blocked`, `busy`, `idle`, `paused`, `receiving`, `loading`, `unloading`, `waiting_for_parts`; a Buffer's `holding`, a stop by hand reading as `failed`), `mus`, the MUs it holds, a Station's `process_time`, and each attribute of your own its class declares. On an MU class, each attribute it declares, for each of its MUs. Other attributes can't change during a run yet, so they can't be observed. These states and `mus` are read-only: a file never sets them.
  - The function declares one parameter for the change, of the attribute's type: `Change<Bool>` for a state, `Change<State>` for `state`, `Change<Int>` for `mus`, `Change<Time>` for `process_time`, `Change<String>` or any other type an attribute of your own declares, an enum's words as `String`. It reads `change.old` and `change.new`; `with` gives its other parameters. There are no conditions: compare the new value in the function. One function may sit on many rows whose attributes have its type.
  - Rows add up along the classes: an instance gets every row of its classes and adds its own. Its row on an attribute a class observes replaces the class's, and `"failed": "off"` switches the class's row off. `off` on an attribute no class observes is a problem. Each attribute is observed at most once. `set_instance_values` and `set_class_values` change one row as `on_change.failed`, and get_attributes gives every row that applies with the class it comes from.
  - Calls come after the event's own hooks, object by object in the order they changed, each object's rows together: the state it left, the state it entered, `state`, then `mus`. A value that changes and changes back within one event calls nothing. Nothing calls at Init or as an MU is made, only later changes. `syntax on_change` gives the form.
  - Observe what you need: `failed` calls at failures and repairs only, `state` at every change, about two calls per MU on a busy Station.
- **A distribution by code** answers one successor, hold, or default, which hands the choice to `default`, round robin when left out. A held MU stays until code moves it, and the object offers nothing else on meanwhile; once code has moved it, the object offers its next MU on, asking the code again:

  ```json
  "distribution": { "code": { "function": "routing.every_nth", "with": { "n": 3, "left": "Left", "right": "Right" } }, "default": "round_robin", "asked_on_entry": "booking_point" }
  ```

  `asked_on_entry`, optional, asks at that trigger point as the MU comes in rather than when it wants to leave; a cross conveyor's is always asked as it lets the MU in, so it can't have one.
- **A process time by code,** on a Station, Assembly or Disassembly station, is asked once as each MU enters, and answers a `Time`: `"process_time": { "code": { "function": "times.by_wear", "with": { "slow": "9s" } }, "default": "4s" }`. `default` is required, the station's own time, as for lines. A work plan step's own time wins. It takes lines or code, never both.
- **The model's `hooks`** run around Init and Reset: `before_init`, `after_init`, `before_reset` and `after_reset`, each `{"code": {"function": …, "with": {…}}}`.
- **What code can do:** read any object, its state, contents, statistics and process time, and an MU's class and place; move an MU into any object that takes it now, connected or not, or place it on a conveyor; set a process time or an MU's own work time; pause or stop an object; and call itself back later. Each object has its own random numbers for code. A call is limited in fuel and memory, and a failing call is a run error.
- **Tables and lists by code** (topic `classes`): code reads and sets cells, finds, counts, appends, inserts, deletes and sorts rows, and adds columns up. Changes hold for the run; Reset takes them back unless `reset_to_default` is false. More rows than `row_limit` end the run, so code that adds rows deletes those it is done with.
- **CSV files by code:** `read_csv` replaces a table's rows with those of a `.csv` file beside the crabsim file, and `write_csv` writes them into one, parted by commas, with a decimal point. Without a name both take the file the table remembers, its `csv_file`. Nothing is read or written by itself.
  - A run reads each file once and keeps what it held: all observations and variants of an experiment read the same, and so does get_decisions or debug_start on a stored run, whatever the file is by then. The rows still belong in the model where they can: a run on a file is only as repeatable as the file.
  - An experiment's or a check's observations each write a file of their own, `files/<run>/<observation>/<file>` in crabsim's folder for the project, unless the table's `csv_writes` says otherwise. run_results names what was read and written, where, and what couldn't be written, which ends no run.
  - A scenario's check goes outdated when a file its code read holds something else, or isn't there any more; crabsim says so and starts no check for it. So read and write different files: code that writes, with `always` or from the window, the file it reads makes its own checks outdated. The code itself counts too: a check is outdated once a module it ran is built to something else, or the model's own is edited.
  - Load in `before_init`, or in `after_init` where placed MUs matter. `before_reset` is the place to write a run's last state in the window, but experiments never reset, so it isn't called there: write as things happen, or from a `call_after`.
- **Keeping it fast:** code runs at every MU, distribution or timer it hooks, so a slow call is paid millions of times over a long run. Give objects as `Object` parameters in `with`, which crabsim checks before the run, or `find` each by name once and keep it with `with_state`: building names with `format!` and finding them on every call can cost more than the rest of the model. Act in the hooks where things happen, on entry, on exit, in a distribution or in a row of an `on_change` observer, such as one on `failed`, rather than calling yourself back with `call_after` to look whether something changed: a check every simulated second is 2.6 million calls in 30 days. Use `call_after` for what happens at a time of its own, such as a shift or an hourly report. get_performance shows each function's calls and cost, and a run's findings name a timer that fires often for the model's events.
- **Checked in two steps:** reading the file checks a hook's shape; building the model with its code checks the module is there and of this interface version, the function exists, and every parameter is given with a value of its type. Each is a problem where it is written, and validate_model checks both. A model with code always runs with it. Its bounds are only range, capacity and contradictions, since code can move MUs and change times, and the analysis takes a distribution by code to reach any successor.
- **Writing it:** a model's own modules live in `code/models/<model>/<module>/`, written with write_code, edit_code and undo_code while you hold the model's claim, and built with build_code (runs build changed modules themselves); crabsim writes the module's `Cargo.toml`, which uses crabsim-guest alone. Its own module comes ahead of one of the same name directly in `code/`, which you can read but not change.
- **Libraries:** a module worth sharing is published as a library: propose it with `add_request` and `publish {module, library?}`; when the user accepts, its sources are frozen as the library's next version in `libraries/<library>/v<N>/`, the module named like the library, and built. A model uses it at a version, `"libraries": {"sorting": 2}`, and its hooks call `sorting.<function>`; a library can't share its name with one of the model's own modules. A new version is proposed the same way from any model's own module. Which libraries a model uses, and at which version, changes only by a request: `add_request` with `use_library {library, version?}`, which the user accepts. Libraries the model uses can hold classes too, named by their path with the library's name in front (`robots/Welding/Robot cell`), read-only in the model: derive a class of your own from one to change its values. Where two versions of one library meet (the model's and one a library it uses pins), the model has a problem at that `libraries` entry until the user says which: keep both or use one; a `use_library` request that would make them meet is refused until its `versions` answers it. A library another crabsim exported, a `.crablib` you put beside the crabsim file, is installed by a request's `import_library`, each version installed already with other files answered in `clashes`; `list_libraries` lists what is installed, only while the user has switched it on. get_library gives a library the model uses, and get_code with the model's `path` its code. To change a library, ask once for the right to with `add_request`'s `grant`: accepted, the model has its own draft of that library, in `libraries/<library>/drafts/<model>/`, which it uses in place of the version it started from, and you change its code with write_code, edit_code and build_code given `library`, and its classes and folders with the class operations given `library` (paths in the library), while you hold the model's claim; a class renamed, moved or removed there is renamed or removed in the model too, in one step undo takes back. Runs on a draft say so (`drafts` in run_results), and a scenario isn't met by a check on one. Publishing it is a request too, `publish {library}` without `module`: accepted, the draft is the library's next version and the model uses it, which is a change you read again. Where a later version than the draft started from has moved a class, the published version and the model have the class where it moved to, unless the draft moved it itself; what else that later version changed isn't in it. A library may be locked, and then the user can't accept that: `publish {from, library}` proposes your draft of `from` as a new library under another name, which the model then uses in its place. To drop the draft instead, ask with `discard_library_draft`: accepted, the model is back on the version the draft started from, which is refused while the model uses a class or function only the draft has. Only the user removes a version, and the project keeps its copy in `libraries/` while a model or a stored run uses it.
- **Seeing it:** get_code lists the modules in `code/` with their functions, parameters, what each gives back (`gives`) and sources; a run records each module's SHA-256 (`code_modules`), `start_run` with `code_log` keeps the lines code logs (`log_lines`), and get_performance gives the time each function took at each object, apart from the engine's.
- **Debugging it:** debug_start runs the model, or a stored run's observation, and stops just before a hook is called, at the breakpoints you give (a function, an object, a kind of hook such as `distribution` or `process_time`, the nth call, the first call after a time); each stop shows the call, the objects around it and what the call will do (its answer or the time it gives, what it read, its actions and refusals, its log lines and fuel). debug_continue and debug_step go on, debug_try makes the call with another function or other values on a copy, and debug_stop ends it. A breakpoint with `line` (and `file`, `src/lib.rs` by default, and `module`) stops inside the call before that line runs, showing the source around it, the call stack and the variables; debug_step then goes statement by statement (`into` to step into functions). crabsim builds a model's own modules and libraries with debug information for this; a shared module stops at lines only if its `.wasm` was built with it (a dev build).


### Writing a module

A module is a Rust library built for WebAssembly with the `crabsim-guest` crate. write_code and build_code make one of a model's own, `Cargo.toml` and build included. To build one yourself, make it a crate of its own:

```toml
[package]
name = "routing"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
crabsim-guest = { git = "https://github.com/MarcHoff94/crabsim", rev = "{build}" }

[profile.release]
opt-level = "s"
lto = true
codegen-units = 1

[workspace]
```

- **`hook!`** wraps the module's functions. Each takes a `Call` first, then its parameters, each typed `Int`, `Float`, `Bool`, `Time`, `Length`, `Speed`, `Share`, `Angle`, `Object` or `String`, which `with` gives by name, and an observer's function one `Change<T>`, which the call gives. A distribution returns an `Answer`: `Answer::Successor(object)`, `Answer::Hold` or `Answer::Default`. A process time returns a `Time`. Any other hook returns nothing, or `Result<(), Refusal>` so an action can use `?`, its error ending the run with its message.
- **`Call`** says why it was called (`call.kind`: `CallKind::Entry { at }`, `Exit { at, to }`, `Distribution`, `ProcessTime`, `Timer { data }`, `Changed { attribute }`, `BeforeInit`, `AfterInit`, `BeforeReset`, `AfterReset`), on which object (`call.this()`) and which MU (`call.mu()`). An observer's `Changed` says which row's attribute changed (`Observed::State`, `Is(state)`, `Mus`, `ProcessTime` or `Attribute(attribute)`, `attribute.is("quality")`); its `Change<T>` parameter gives the old and new value.
- **`Object`** reads `name()`, `kind()`, `successors()`, `successor(exit)`, `predecessors()`, `process_time()`, `state()`, `mus_held()`, `contents()`, `mus_in()`, `mus_out()`, `busy_share()` and the other shares, `mus_per_hour()` and `random()`, its own random number for code, and `value::<Share>("tool_wear")`, an attribute of your own, and acts with `set_value`, `set_process_time`, `set_work_time(mu, time)`, `pause(on)` and `stop(on)`. **`Mu`** reads `class()`, `location()` and `left_source()`, and acts with `move_to(object)` and `place_on(conveyor, metres, point)`. Actions give a `Refusal` saying why they couldn't.
- **`Table`** is a table or a list, from `object.table()`, `Table::named("Orders")`, or an attribute of the user's own that is one. Columns go by heading, `Object` or `Class`, rows by their entry in the row index, both also by place, `Column(0)` and `Row(0)` the first; a list has the one column `Column(0)`.
  - It reads `rows()`, `get::<Time>("Due", Row(0))`, an `Option`, `None` for an empty cell or one that isn't there, and `read_column` and `read_row`; and changes with `set(column, row, value)`, `append([Cell::from(1), "open".into()])`, `append_rows`, `insert_rows(at, rows)`, `copy_rows(from)`, `delete(row)`, `delete_rows(..Row(5))`, `clear()` and `restore()`, back to the model's rows. `take_first()` and `take_last()` read a row and delete it.
  - It searches with `find(condition)`, the first row that matches as `Option<Row>`, `find_from(row, condition)` from there on, `find_all` and `count`. A condition is `column("Status").is("open").and(column("Due").below(now()))`, with `is_not`, `at_most`, `above`, `at_least`, `contains`, `is_empty` and `.or(…)`, a list's `value().above(…)`. It sorts with `sort("Due")`, `sort(descending("Due"))` or by several, and gives `sum`, `min`, `max` and `mean` of a column.
  - It reads and writes files with `read_csv("orders.csv")` and `write_csv("done.csv")`, or `None` for the file it remembers.
  - What can be refused gives `Result<…, TableError>`: `?` ends the run with the reason, in a hook that returns `Result<(), TableError>`, and a `match` goes on, such as on `Err(TableError::NoSuchFile(_))`. A refusal changes nothing.
  - A row found by its place or its row index entry costs the same however long the table is; `find` looks at the rows in turn, about 13 µs for 100,000. Deleting or taking a table's first rows moves the rest, so delete many in one call. Rows move as others go: a `Row` kept from before may be another one.
  - For a Source that works an order list off, `source.current_order()` is the row it is at, so `orders.delete_rows(..at)?` drops the orders that are done.
- **`find(name)`** finds an object by name, once rather than on every call, **`now()`** is the time, **`call_after(time, data)`** calls the function again later with `CallKind::Timer { data }`, **`with_state(|state: &mut T| …)`** keeps the module's own state for the run (any `Default + Clone` type, fresh at Reset), and **`log!`** writes a line to the code log.
- **Build** your own crate with `cargo build --release --target wasm32-unknown-unknown` (`rustup target add wasm32-unknown-unknown` once), which gives `target/wasm32-unknown-unknown/release/<module>.wasm`. It comes into a project from a folder's `code/`, when the user makes a crabsim file of that folder (`crabsim new --from`). A hook names it as `<module>.<function>`. The same crate built natively runs its functions from your own tests.

A whole module, crabsim's example `routing`:

```rust
{code_example}
```

More: [the code interface's design](https://github.com/MarcHoff94/crabsim/blob/{build}/docs/design/code-interface.md), [ADR 0029](https://github.com/MarcHoff94/crabsim/blob/{build}/docs/adr/0029-user-code-runs-as-webassembly-hooks-that-act-through-crabsim.md) and [the example module with a model using it](https://github.com/MarcHoff94/crabsim/tree/{build}/code-examples/routing), as of the commit this crabsim was built from.
