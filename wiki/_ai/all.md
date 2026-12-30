# crabsim — full AI context

Discrete-event material-flow simulator in Rust, built for speed. Engine library at the root, model files in `model/`, the operation catalogue in `catalogue/`, the headless CLI in `cli/`, the MCP server in `mcp/`, the Bevy UI in `ui/` with its chat in `chat/`, and user code's host and bindings in `code-host/` and `guest/`. `CLAUDE.md` and each crate's own `CLAUDE.md` describe what is built and `docs/agents/handoff.md` the agreed design. Generated from the summaries in `wiki/_ai/`.

---

## CONCEPTS

### Discrete-Event Simulation

#### Facts
- Time jumps from event to event; nothing changes in between, and no time passes inside an event, so a move takes no simulation time
- `SimulationRun` holds `BinaryHeap<ScheduledEvent>`; processing: pop earliest → clock to its time → object's `execute_event(context, eventtype, others)`, which schedules `EventTemplate`s through `context.schedule` → the run queues them at `now + exec_time` → then makes any user-code calls the event noted
- A run advances only when asked (`step`, `advance_to`, `advance_bounded`, `advance_events`) and has no end time of its own
- `SimTime` = 64-bit count of whole milliseconds, for points and lengths; sampled times rounded to the nearest ms; wall time stays `std::time::Duration`

#### Invariants
- At one time: `BlockedRetry` before all other events, then FIFO by `seq` within each group
- Same seed on the same version → identical results; `seq` order is load-bearing

#### Pitfalls
- More than `ZERO_TIME_EVENT_LIMIT` (1,000,000) events at one time → `RunError::ZeroTimeLoop`, not an endless loop

#### Code locations
- `SimulationRun`, `ZERO_TIME_EVENT_LIMIT` — `src/simulation_run.rs`
- `ScheduledEvent` `Ord`, `EventTemplate`, `EventContext` — `src/event.rs`
- `SimTime` — `src/time.rs`

### Material Flow Model

#### Facts
- Object types: Source (an MU of its MU class every interval), Station (capacity 1 a `SingleStation`, above 1 a `MultiStation`), Buffer (capacity or unlimited, dwelling time, FIFO or LIFO), Drain (takes MUs out, exit statistics), Conveyor (geometry, ADR 0021 to 0024), cross conveyor (a conveyor with a `Cross` part)
- Every type can be interrupted (ADR 0020): failures, stops by hand, pauses
- Built through `ModelDescription`: `add_source/add_station/add_station_holding/add_buffer/add_drain/add_conveyor/add_cross_conveyor` return ids (= Init order), `connect(from, to)` appends a successor, `connect_at` names a cross conveyor's side, `build(seed)` gives a run; one description builds many runs
- `add_table` adds a table (an object, no connections, read by index in lines and code, ADR 0044), `set_table` gives it its rows later, `add_inner_table` one inside a cell or attribute
- It also holds MU kinds, work plans, distribution strategies, rules and hooks; names, positions, dimensions are for views and dropped by `build`
- Topology is static; objects know only successor ids; predecessors appear only in `blockedlist`
- Push: `try_to_move_to_successor` tries successors in the order the distribution strategy gives: round robin from `succ_pointer` (default), weighted (ADR 0016), by destination (ADR 0025), rules (ADR 0030) or code (ADR 0029); all refuse → `Blocked`
- A move between objects without geometry takes no time; onto or off a conveyor the taker reserves a place and is Receiving

#### Invariants
- Round robin tries successors in the order connected, from `succ_pointer`

#### Pitfalls
- `connect` panics as it is made on a successor on a Drain, an edge into a Source, a self-loop or an unknown id; the rest of a model's connections are checked only by `crabsim-model`
- Pull isn't built

#### Code locations
- `ModelDescription` — `src/model.rs`
- `try_to_move_to_successor`, `Distributing`, `DistributionStrategy` — `src/materialflow_objects/flows.rs`
- `DistributionRule` — `src/distribution.rs`; rules — `src/rules.rs`
- Demo model — `src/demo.rs`

### Moveable Units

#### Facts
- `MoveableUnit` is 16 bytes (ADR 0027): `id: u32`, `step: u16` (its work plan step, ADR 0026), `detour: DestinationId`, and one `u64` packing when it left its Source (48 bits of ms) and its kind (16 bits); read with `left_source()` and `kind()`
- 48 bits of ms are about 8,900 years: a run refuses to go further (`RunError::BeyondTimeLimit`)
- An MU class (model file) has `length`, `width` and `booking_point` (0 front, 1 rear); the engine holds them as `MuKind`s, the built-in MU (0.6 × 0.4 m, booked at its centre) first; a Source makes every MU of its kind (`set_mu_kind`)
- A kind can have a work plan (`add_mu_kind_with_plan`); a Source gives each MU its first step; alike classes still get separate kinds (`add_separate_mu_kind`)
- Ids are unique across the run, from `EventContext::new_mu_id`, starting above the highest configured starting MU id
- A Source creates its first MU at Init, ready to leave after one interval; a Station holds one MU (capacity 1) or up to its capacity (`MultiStation`); a Buffer holds MUs in entry order; a Conveyor holds its belt's MUs front first; a Drain keeps none
- Occurrences along the way: `MuCreated` (with its kind) → `MuMoved` → `WorkStarted` → `WorkFinished` → ... → `MuLeft { lead_time }`; onto and off conveyors also `MotionPlanned` and `Reserved`

#### Invariants
- Per-MU data of MUs that left exists only through recorded occurrences (ADR 0004); for those in the run, `MuLocations` keeps which object holds each, so memory follows the MUs in the model, not the run's length
- An MU stays 16 bytes: a size test keeps it there

#### Code locations
- `MoveableUnit`, `MuKindId` — `src/materialflow_objects/flows.rs`
- `MuKind`, `add_mu_kind`, `add_mu_kind_with_plan`, `set_mu_kind` — `src/model.rs`
- `Routing`, `PlanStep` — `src/routing.rs`
- `Source::create_mu` — `src/materialflow_objects/source.rs`
- `Drain::process_mu_entrance` — `src/materialflow_objects/drain.rs`
- `MuLocations` — `src/locations.rs`

### Blocked Retry Semantics

#### Facts
- MUExit → `try_to_move_to_successor`; each refusing successor gets the predecessor in its `blockedlist` (`add_blocked` → `list_blocked`)
- All refuse → predecessor `Blocked`, keeps its MU, entrance stays locked, records `Blocked`
- An object that frees up calls `notify_blocked_predecessors` → `retries_for_blocked` empties the list into `BlockedRetry { from }` events due now, longest-waiting first
- On a retry: nothing if working or empty; interrupted, answered as refused, keeping its place and its MU's ready time (spec issue 122); else `retry_move_to_successor` offers the MU to `from` only
- `MUExit` is scheduled (work done); `BlockedRetry` is reactive (successor freed up)

#### Invariants
- `blockedlist`: `Waiting { since, id }` per predecessor, once each, ordered by when its offered MU became ready to leave (ADR 0018), ties in the order they joined; a refused retry puts it back in the place it had; when its MU moves it gives up its place and waits on by its next ready MU, if any (`relist_blocked`)
- A predecessor whose MU moves is removed from all its successors' lists
- Retries run before other events at the same time, and offer only the sender, so nothing overtakes those waiting
- A Drain refuses only while interrupted; those waiting get retries when it is back
- A conveyor's room comes between events, so while any wait it takes an MU only from one answering its retry (`waiting_ahead_of`)

#### Pitfalls
- An entry stays in the line, marked, while its retry is on its way; one whose retry came to nothing is dropped at the next round
- A Buffer and a `MultiStation` wait on in the same lines by their next MU; a LIFO Buffer keeps the place of the MU it was first refused with
- A Source answers a retry only once its MU's interval is over; a Buffer only while blocked
- Without dedup, refused retries once multiplied into a false `ZeroTimeLoop`

#### Code locations
- `try_to_move_to_successor`, `retry_move_to_successor`, `list_blocked`, `relist_blocked`, `retries_for_blocked`, `waiting_ahead_of` — `src/materialflow_objects/flows.rs`
- Retry handling — `src/materialflow_objects/station.rs`, `source.rs`
- Tests — `tests/simulation_run.rs`

---

## ARCHITECTURE

### Architecture Overview

#### Facts
- Workspace: engine `crabsim` (root, library), `crabsim-model` (`model/`, model files, ADR 0009), `crabsim-catalogue` (`catalogue/`, operations, jobs, results store), `crabsim-cli` (`cli/`, binary `crabsim`), `crabsim-mcp` (`mcp/`, MCP server), `crabsim-ui` (`ui/`, Bevy, ADR 0006), `crabsim-window` (`ui/window/`, the window without Bevy, tests open it, ADR 0050), `crabsim-code` (`code-host/`, wasmtime host for user code, ADR 0029), `crabsim-guest` (`guest/`, bindings user code is written with), `crabsim-chat` (`chat/`, ACP client, ADR 0031); the UI and the MCP server are the non-default members; the engine depends on none of them
- A model file → `crabsim_model::load` → `Model` or every `Problem` → `to_description()` (or `to_description_in` with code) → `ModelDescription` → `build(seed)` / `build_deterministic(seed)`
- Layers: front-ends (CLI, MCP server, UI and its chat) → operation catalogue → model files → optional live session + Picture → `SimulationRun` → material-flow objects (`enum ModelObject`: Source, Station, MultiStation, Buffer, Drain, Conveyor)
- User code reaches a run only through the engine's `Hooks` trait
- Headless run = a `SimulationRun` with nothing attached: build, `init`, `advance_to`, `state`
- One `Vec<ModelObject>` indexed by id; objects refer to each other by id; the run splits the `Vec` around the object handling an event and passes `OtherObjects` (ADR 0005)
- No shared ownership, no `unsafe`; a run runs on one thread at a time and can move; a clone is a checkpoint

#### Invariants
- An object's id must match its index; build through `ModelDescription`
- Live sessions and views cost a headless run nothing

#### Code locations
- `src/simulation_run.rs` SimulationRun · `src/model.rs` ModelDescription · `src/event.rs` events · `src/report.rs` occurrences and state · `src/statistics.rs` · `src/figures.rs` · `src/locations.rs` · `src/routing.rs` · `src/distribution.rs` · `src/rules.rs` · `src/watch.rs` · `src/decisions.rs` · `src/hooks.rs` · `src/live_session.rs` · `src/picture.rs` · `src/time.rs` · `src/demo.rs`
- `model/src/`: `lib.rs` (Model, Problem, load), `read.rs`, `check.rs`, `write.rs`, `form.rs` (the order of keys, `fixed_form`), `sketch.rs` (`Model::sketch`, what a view draws of a model with problems), `build.rs`, `warn.rs`, `overlap.rs`, `bounds.rs`, `path.rs`, `rules.rs`, `code.rs`, `expect.rs`, `agree.rs`, `decisions.rs`, `schema.rs`; `cli/src/main.rs`; `models/demo.json`, `models/model-file.schema.json`
- `src/materialflow_objects/`: `model_object.rs`, `flows.rs`, `interruptions.rs`, `source.rs`, `station.rs`, `multi_station.rs`, `buffer.rs`, `drain.rs`, `conveyor.rs`, `cross.rs`
- `ui/src/main.rs`; `ui/window/src/`: `view.rs`, `workspace.rs`, `inspector.rs`, `status.rs`, `chat.rs` and the rest; `chat/src/`, `code-host/src/`, `guest/src/`

### Simulation Run

#### Facts
- `SimulationRun` holds objects, `BinaryHeap<ScheduledEvent>` (32 bytes each), clock, `next_seq`, zero-time counters, seed, streams, distribution rules, `Arc<Routing>`, recording, `statistics_since`, hooks (or none), measuring periods, rules' stretches, watches, `EventContext`
- `init`: t=0, per-object seed, each object's `init` in id order, first events queued but not processed (even at t=0); only from the default state
- `step`, `advance_to(t)` (includes t, clock left at t), `advance_bounded(t, n)`, `advance_events(n)`; splitting an advance changes nothing
- `reset`: every object to its default state; `state()`: full typed `RunState` incl. `ObjectStatistics`, also after an error
- Per event: close a measuring period if passed, count zero-time events, roll stretches, `execute_event`, queue what it scheduled through `context.schedule`, then make noted user-code calls
- `location_of`, `set_measuring_period`, `watch`, `take_decisions`, `schedule_event`, `set_process_time` (from the next MU, schedules nothing), `set_object_value` (an object's own attribute, schedules nothing), `edit_table` (a table by hand, stays over Reset; code's changes don't unless `reset_to_default` is false), `keep_tables`, `keep_changes_as_default`, `clear_statistics`, `set_recording` (`NOTHING` default, `ALL`, `only(&[...])`, `with`; `ALL` leaves out the decision record's `Decided`, which `with(OccurrenceType::Decided)` adds)
- Failure → `AdvanceFailure { error, occurrences }`; errors: `NotInitialised`, `AlreadyInitialised`, `EventInThePast`, `UnknownObject`, `NotAStation`, `ObjectFailed`, `ZeroTimeLoop`, `BeyondTimeLimit`, `Hook`
- Stale exits: `MUExit(ExitTicket { mu_id, stop_count })`; a stop bumps `stop_count`, so the old exit is ignored

#### Invariants
- Order: time, then `BlockedRetry` first, then `seq`; preserve `seq` assignment
- Control order: Init only from default state, advancing needs Init, Reset any time; violations are errors, not panics

#### Pitfalls
- A zero-time loop leaves its event queued, so the run keeps refusing until Reset

#### Code locations
- `SimulationRun`, `BoundedAdvance`, `HookRun` — `src/simulation_run.rs`
- `MuLocations` — `src/locations.rs`
- `ScheduledEvent`, `ExitTicket`, `EventContext` — `src/event.rs`
- `RunError`, `AdvanceFailure` — `src/error.rs`

### Material Flow Objects

#### Facts
- `enum ModelObject { Source, Station(SingleStation), MultiStation, Buffer, Drain, Conveyor(Box<Conveyor>), #[cfg(test)] RecordsThenFails }`; traits dispatched by `on_the_object!`; every entry 592 bytes (a size test, ADR 0005 amended)
- Traits: `EventInterface` (init, execute_event scheduling through `context.schedule`, reset, report, clear_statistics, ids, seed), `MaterialFlow` (entrance/exit allowed, `accepts` an `Offer`, `arriving`, `reserve`, `process_mu_entrance`, the waiting line, `wake_on_listing`), `Interruptible` (every type, ADR 0020), `SuccessorContainer` (Source, Station, Buffer, Conveyor: successors as ids, distribution, `take_content(now)`, what it offers, `statistics_mut`)
- Station: capacity 1 is a `SingleStation`, above 1 a `MultiStation` (individual or batch start); its time is its plan step's, else its time rules', else its own
- Interruptions: failures of named profiles, stops by hand (`StopOn`/`StopOff`), pauses (`PauseOn`/`PauseOff`), kept by `Interruptions`; first freezes work, last to end resumes; completion time = entry + process time + time interrupted, overlaps once
- `state()` reports the most serious as `interrupted` (Failed > Stopped > Paused) and all of them, with since when, in `interruptions`
- `FailureProfile::new(availability, mttr_distribution, seed)`; an object has a list of them, each with its stream and time basis; time between failures `TimeBetweenFailures` (ADR 0032): exponential by default with mean mttr_mean / (1/availability - 1), constant or Erlang with that mean, or `Given` (availability follows); 1.0 = never fails
- Source creates the first MU at Init, ready after one interval, the next once one moves; never takes MUs; interrupted, its interval freezes; `set_source_orders`: works off an order list (a table's rows, `src/orders.rs`), Idle while no order has begun, woken by `OrderDue` at a start or when the list changes
- A successor taking a conveyor's MU reserves a place and is Receiving until it arrives (see Conveyors)
- Drain: entrance open unless interrupted, records `MuLeft` and exit statistics, keeps no MU

#### Invariants
- Every object calls `update_statistics` at the end of everything it handles
- Every object implements `reset` fully, incl. starting MUs; new fields need reset tests
- Random failures carry on under a stop by hand

#### Pitfalls
- Buffer: `VecDeque` of MUs in entry order with each one's ready time; `Capacity::Limited(n)` or `Unlimited` (ADR 0019); `dwelling_time`; `ExitStrategy` picks the offered MU (`offered`), so movement code never knows it; one `MUExit` per MU at the end of its dwelling; `pass_on` moves every ready MU until refused, then blocked; retries to its own waiting predecessors after any MU left; reports `Idle` empty, `Processing` holding, `Blocked`; starting MUs; interrupted, it takes and releases nothing, its dwelling running on unless `stop_freezes_dwelling`

#### Code locations
- `src/materialflow_objects/model_object.rs`, `flows.rs`, `interruptions.rs`, `source.rs`, `station.rs`, `multi_station.rs`, `buffer.rs`, `drain.rs`, `conveyor.rs`, `cross.rs`
- `src/random_numbers.rs`, `src/statistics.rs`

### Conveyors

#### Facts
- A conveyor (`Conveyor`, spec issue 133, ADR 0021 to 0024) has a length, width, speed, gap and `accumulating`; its MUs are front first, each with its front's position at a time and its speed (the conveyor's, 0 standing, or the slower of two conveyors'), so position later is a formula (ADR 0022)
- It queues only events at which something changes (`EventType::Conveyor`, `ConveyorStep`: `FrontAtEnd`, `Booked`, `CloseUp`, `Room`, `Wake`, `Straddle`, cross conveyor steps, rear steps for user code), all worked out again by `replan` on any change; older ones are voided by a plan count
- It takes an MU only knowing which (`accepts` with an `Offer`): from an object without geometry the booking point enters at the start (booking offset + gap free); from a conveyor the front enters (gap free)
- While predecessors wait in its line it takes an MU only from one answering its retry (`flows::waiting_ahead_of`, ADR 0018 as amended 2026-11-30): its room comes between events and its own `Room` event sends the retries
- The front MU reaching the end is offered; the successor taking it reserves a place (`reserve`) and the MU is handed over as its booking point crosses the end (`hand_over`, ADR 0023)
- Conveyor to conveyor: the second reserves the space under the front (`reserved_by`); the MU is the first's until its booking point crosses, at the slower speed, never into the second's last MU (`tail_lead`); then the second's with its rear on the first (`straddle_from`, `led_by`)
- Receiving: a Station, Buffer or Drain that has reserved a place for a conveyor's MU, doing nothing else (`ProcessState::Receiving`, `time_receiving`, `Reserved` occurrence); a Station of capacity 1 locks its entrance, the others count `incoming`
- A cross conveyor is a conveyor with a `Cross` part: four sides, one MU at a time, its exit chosen as the MU is let in (`decide_exit`), an MU no exit lists going straight across; a turning MU stops at the centre for `switch_time` and leaves sideways lying crosswise; `release_time` after a turned MU
- Statistics: busy in three parts (partly blocked, full, not full), a fill histogram, length taken and crossing times (`BeltKeeper`, `BeltStatistics`); a cross conveyor adds switching share and MUs out by side (`CrossStatistics`)

#### Invariants
- A transfer once begun always finishes, even if the receiver is interrupted
- Interrupted, every MU stands and the conveyor takes and passes on none
- A conveyor fed by one predecessor gives the same results with or without the waiting-line rule

#### Pitfalls
- `accepts` judges the MU offered: a too-wide MU waits for ever, but holds up no other predecessor, since a retry answered is accepted whoever waits
- A Conveyor is boxed in `ModelObject`, so it doesn't set every object's size

#### Code locations
- `Conveyor`, `ConveyorStep`, `replan`, `settle`, `accepts`, `offer`, `hand_over`, `decide_exit` — `src/materialflow_objects/conveyor.rs`
- `Cross`, `Side`, `CrossStatistics` — `src/materialflow_objects/cross.rs`
- `Offer`, `waiting_ahead_of`, `try_to_reserve_successor` — `src/materialflow_objects/flows.rs`
- `BeltKeeper`, `BeltStatistics` — `src/statistics.rs`

### Live Session & UI

#### Facts
- `LiveSession` owns a thread that builds the run from a closure, computes ahead into a buffer of instants, and releases by a `Clock`; the user sees shown time, the run is at computed time (ADR 0002)
- Commands: start, halt, reset, set_speed, set_time_mode, go_back, step_forward, step_back, locate_step_back, set_reset_keeps_changes, set_end_time, set_animation, go_to, request_state, pause, resume, stop_object, end_stop, set_process_time, clear_statistics
- Animation off: an advancing session races, recording nothing, ignoring speed, a full state a few times a second; `go_to(t)` goes back, or advances and halts at `t` as `Halted`, replaying to it if the run was computed past it
- Outputs: `Occurrences`, `Decisions` (just before the occurrences that stand for them), `ShownTime`, `State` (only at Init, after Reset, after going back, on request), `Status`, `Error`, `StepBackTarget { shown, to }` (answer to `locate_step_back`, changes nothing)
- UI step back: `ViewState::step_back()` gives `Now`, `Confirm(to)` or `Locate`; on `Locate` the window halts, sends `locate_step_back`, and `located_step_back()` decides once answered; any other command cancels
- End time: `set_end_time(Some(t))` (later than shown time) stops computing at `t` and halts there with everything at `t` done, status `ReachedEnd`; Start and step forward refused there (`AtEndTime`); not an intervention, kept by Reset and going back
- Time modes: `Continuous`, `Skipping` (no gap longer than 0.25 s wall time by default)
- Interventions act at shown time, after the rest of its instant (sent first), discard the computed future and go in an intervention log; Pause and a stop by hand reach the run through `schedule_event`
- Checkpoint = clone of the run + log position; going back restores the nearest earlier one and replays with recording off; every 100,000 events within 256 MB, thinning the older half, Init's always kept
- `Picture`: what the user knows at shown time, fed every output in order; contents, states, interruptions, MUs being received, conveyor motion, each MU in work with its completion time; statistics and waiting predecessors only from a full state; each MU's latest 20 decisions while it is in the run (`decisions_of`), a live session recording the decision record
- UI (`ui/`, `ui/window/CLAUDE.md` has every detail): Bevy + egui; started on a crabsim file, else a start screen (New, Open, Open a models folder, recent files, demo), one window a file; reaches the project only through the catalogue as `Source::Ui` holding `user.lock`; opening, saving and sharing run off the drawing thread (`file_windows.rs`); Models and Libraries panels; runs the model clicked in a live session (60x to start), 2D flat meshes, conveyors as bands, cross conveyors with sides, MUs at their footprint when zoomed in and slow
- A model with problems (`ui/window/src/flaws.rs`, ADR 0041) opens, is drawn from `Model::sketch` with a mark on each object and connection a problem is about, and is edited by hand, an edit refused only for a problem it would add; it never runs until fixed, its session being on an empty model
- Top bar: Play (the model as it is or one of its scenarios, chosen before Init), Init, Start, Halt, Reset (Keep changes), step back/forward, Go to, Animate, speed, time mode, seed, end time, measuring period; intervention marks under it
- Object windows per instance (`inspector.rs`) and a docked Inspector summary; attributes edited via the change operations (`set_instance_values`) before Init or after Reset; building with no run in progress (drag classes, connect handles, move, rename, remove, make class, paths, attach), "Change anyway" while an agent holds the file
- Keyboard (`keys.rs`): vim-like motions and run keys, `:` command line (`run_commands`), macros, `u`/Ctrl+R undo/redo (`history.rs`)
- Paths tab, Agents tab (claims, user's controls, history), statistics window, What the model must do in the bottom dock (a block per scenario: changed values as one table (`scenario_table.rs`, `scenario_grid.rs`), expectations; requests; next step; `status.rs`, `scenarios.rs`, `must_do.rs`; above the scenarios the agreed layout rules, judged by the window after each change of the model or hall through `Model::judge_layout_rules`, `layout_rules.rs`), read off the drawing thread (`behind.rs`), chat docked or popped out hosting an ACP agent (`chat.rs`, `agents.rs`, `markdown.rs`)
- Tables and lists (ADR 0044): an icon on the canvas, a double-click opens the grid (`tables.rs`, `table_window.rs`): typed, pasted from a spreadsheet, columns in a form, a CSV file read or written on a button only (`table_files.rs`). During a run it shows the run's rows (`run_tables.rs`); Reset saves those of tables with `reset_to_default` false.
- Layout panel (ADR 0046; `layouts.rs`, `layout_windows.rs`): the project's layouts, who stands in them, a DXF drawing's strength, layers, unit and place; drawn under the open model or alone (`drawing_files.rs`, `drawing_scene.rs`, reader `ui/dxf/` = `crabsim-dxf`, `docs/design/drawings.md`); the hall's walls, pillars and areas typed or dragged, what doesn't fit outlined in red (`hall.rs`, `hall_section.rs`, `hall_scene.rs`) or found in the layers of a drawing the user ticks (`finding.rs`, `finding_window.rs`)
- Pacing (`pace.rs`): frames capped at about 60/s, idle when halted, egui's delayed repaints woken by an `Alarm` thread; every wall time comes from the window's own clock (`Ui::clock`), since Bevy's `Time<Real>` is the previous frame's render instant, seconds old after idling
- UI logic in plain Rust, tested without a window: `workspace.rs`, `view.rs`, `inspector.rs`, `attributes.rs`, `editing.rs`, `history.rs`, `status.rs`, `scenarios.rs`, `behind.rs`, `keys.rs`, `paths.rs`, `chat.rs`, `agents.rs`, `camera.rs`, `marks.rs`, `pace.rs`; `main.rs` only draws

#### Invariants
- Sending never blocks the session thread; past 256 unread outputs it stops releasing, drops nothing
- Engine never depends on Bevy; Picture has no Bevy types; panels are plain functions of `&mut egui::Ui`
- Nothing in a UI may affect results

#### Code locations
- `src/live_session.rs`, `src/picture.rs`, `ui/window/src/view.rs`, `ui/window/src/window.rs`

### Operation Catalogue

#### Facts
- `crabsim-catalogue` (`catalogue/`): every capability as an `Operation` (NAME, DESCRIPTION, EFFECT, `AUDIENCE` (everyone, user, profile, switched), flags such as `CHANGES_MODELS`, serde + JsonSchema Input/Output, `run`); front-ends use only `operations()` and `call(name, json)` / `call_cancellable`
- Front-ends: `crabsim-mcp` (`mcp/`, rmcp `=3.9.0`, stdio, not a default member, every operation but the user's own), the CLI (subcommands and `crabsim call`), the window and its chat
- Errors: `OperationError { kind, message, problems }`; kinds include invalid_input, invalid_model, not_found, model_in_use, model_changed, conflict, agreed, outside_project, only_looking, cancelled; MCP returns them as tool results marked as errors
- Operation groups: model files (validate/list/read/write/copy/delete_model, model_file_format, syntax); changing (the change operations, one per action on a list: add/remove_instances, rename_instance, move_instances, change_class, set_instance_values, connect, disconnect, set_connection, set_model_description, use_layout, add/remove_classes, rename_class, set_parent, set_class_values, add_folder, move_to_folder, the request and draft ones, the profile's expectations and scenario ones, user's set_stream; call_together for the user's front-ends; get_attributes, run_commands, macros); layouts (get_layouts, set_layout, read_drawing = a DXF's layers and the hall in those named; claims, history, undo, copy, delete and validate take a layout's path too); claims (claim/release_model, get_editors, user's take_model, revoke_claim, block/unblock_agent); history (get_history, undo/redo_model); runs (start_run, run_status, cancel_run, run_results, compare_runs, find_bottleneck, label/forget_run, query_results, get_decisions, experiment_table, get_performance); expectations (list_figures, run_scenarios, get_status, wait_for_answer, user's answer_request and take_answers); structure (describe_model, query_model, export_model, draw_model); tables and enums (get/add/remove/sort/write_rows, set_cells, set_enums, rename_enum); code (get/write/edit/undo/build_code, user's allow_rust, debug_*); libraries (get_library, list_libraries when switched on, user's use/import/export/remove_library, discard_library_draft, switch_operation); the user's alone: other MCP servers (list/add/set/remove/try_mcp_server), the crabsim file (get/set_saving, save_project, discard_unsaved, save_copy, share_copy, get_size, make_smaller, get/set_readable_folder, list/allow_unseen) and library folders (check_libraries, get_library_folders, add/remove/put_in_library_folder, lock_library, skip_library_version)
- Jobs: pool of one thread per core, one observation per thread, chunks of 100,000 events, jobs take turns; observation k seed = `splitmix64(seed + k)`; built with the project's `code/`; `deterministic` runs; expectations' watches
- Project: one crabsim file (`Project`, SQLite, ADR 0049) holding the tree (models, `code/`, `libraries/`, `layouts/`, `agent/`, `macros.json`), history and results; a step is one transaction with its history; nothing but crabsim changes a model; `docs/design/crabsim-file.md`
- Outside it: beside the file CSV files, exports and `.crablib` files (`beside.rs`); its work folder in crabsim's home, called `.crabsim/` in texts for agents (claims, process locks, drafts, unpacked code, safety copies); crabsim's home (installed libraries, Rust, settings)
- Results: in the crabsim file, written through SQLite's log; tables runs, observations, statistics (long and thin), histograms, failure_profiles, expectation_values, violations, ADR 0010; described in `results-tables.md`

#### Invariants
- An agent's operations reach only the project's tree, its work folder and the folder the file lies in, there staying inside after following links; paths in the project are relative, without `..`, and never name `.crabsim`
- A models folder from before is made into a crabsim file (`make_file_from_folder`) and stays as it is; one holding source code is refused
- A file someone else has open is only looked at: changes are refused as `only_looking`
- Every model change checks the caller's claim, is kept in the history and refuses an agent changes to what the user agreed
- A run error fails only its observation; a run is `failed` only if every observation failed
- `query_results` can't write, attach a database, return more than 1,000 rows or run past 5 s

#### Pitfalls
- A run whose process ended first is marked `interrupted` (lock files in the work folder's `processes/`, `runs.process`), when the store opens and in run_status, cancel_run and forget_run
- Seeds are TEXT in the store: they use all 64 bits
- Debug test builds run the engine unoptimised: keep test runs short

#### Code locations
- `catalogue/src/`: `lib.rs` (Catalogue, Operation), `error.rs`, `project.rs`, `beside.rs`, `crabsim_file.rs`, `sharing.rs`, `unsaved.rs`, `unseen.rs`, `open_folder.rs`, `library_folders.rs`, `saving.rs`, `model_files.rs`, `edit.rs`, `commands.rs`, `editing.rs`, `history.rs`, `agreeing.rs`, `jobs.rs`, `results.rs`, `compare.rs`, `scenarios.rs`, `answers.rs`, `syntax.rs`, `graph.rs`, `export.rs`, `store.rs`, `process.rs`
- `mcp/src/main.rs`; `cli/src/main.rs`, `cli/src/tables.rs`; design in `docs/design/operation-catalogue.md`

---

## GUIDES

### Running crabsim

#### Facts
- CLI: `cargo run --release --bin crabsim -- --model models/demo.json --seed 7 --length 365d` runs a model file headless and prints per-object statistics, Drain throughput and lead time, conveyors' lines, expectations' verdicts, events and wall time; `--model` is required
- `--length` takes a time in any form crabsim reads (`300s`, `5min`, `8h`, `30d`, `90`, `1:30`, `8:00:00`, `30d 12:00:00`); defaults: seed 0, length `1d`; `--deterministic` runs without failures; `--code-log` for user code's lines
- Crabsim file: `crabsim new demo.crabsim --from models` makes one of a folder, which stays as it is, `crabsim new <file>` an empty one; `saving`, `save`, `discard`, `copy`, `share`, `size`, `make-smaller`, `readable-folder`, `unseen` work on it
- Experiments: `crabsim run --file <file> --model line.json --length 30d --observations 10`, then `runs`, `results <run>`, `query "<sql>"`; also `status`, `answer`, `check`, `edit`, `history`, `undo`, `editors`, `compare`, `describe`, `validate`, `graph`, `export`; `crabsim operations` and `crabsim call --file <file> [--agent <name>] <op> '<json>'`
- MCP server: `cargo build --release -p crabsim-mcp`, run as `crabsim-mcp --file <file>` over stdio; rebuild after pulling
- UI: `cargo run -p crabsim-ui --profile ui -- "Seat line.crabsim"` (first build several minutes), without a file the start screen; `--agent` and `--chat-log` for the chat
- In code: `crabsim_model::load(text)?.to_description().build(seed)` or `demo::model().build(seed)`, `init`, `advance_to`, `state`; `set_recording(Recording::ALL)` for occurrences
- Benchmark: `cargo bench --bench reference` (about five minutes; demo, 6,006 objects, buffered, conveyor and cross lines, crowded buffer; `-- --scenario <name> --reps <n>`)
- `RUST_LOG=info` logs every event (about 42,000 a simulated day for the demo)

#### Pitfalls
- Debug builds are about 10x slower; use release for long lengths
- A run error still prints statistics, then exits with failure
- `--models <folder>`, from before crabsim files, is refused with the command that makes a crabsim file of it; the UI begins with the dialog that does

#### Code locations
- CLI — `cli/src/main.rs`; MCP server — `mcp/src/main.rs`; catalogue — `catalogue/`; model files — `model/`, `models/demo.json`; demo — `src/demo.rs`; benchmark — `benches/reference.rs`

### Adding a New Object Type

#### Facts
- Struct: `BaseObject`, ids for successors, `Distributing`, `blockedlist: Vec<Waiting>`, `Interruptions`, `StatisticsKeeper`, default-state fields; must be `Clone` (checkpoints); keep `ModelObject` at 592 bytes by boxing what is large or rare
- Implement `EventInterface` (`execute_event` returns `Result<(), RunTimeError>` and schedules through `context.schedule`; incl. `reset`, `report`, `clear_statistics`), `Interruptible` (`interruption_parts`, `stop_began`, `stop_ended`; `handle_interruption` provided), `MaterialFlow` (incl. `add_blocked(id, since, answering_retry)`, `relist_blocked`, `notify_blocked_predecessors(context)`; geometry adds `accepts`, `arriving`, `reserve`, `wake_on_listing`), and `SuccessorContainer` if it has successors
- Wire in: `materialflow_objects/mod.rs`, `ModelObject` variant + `on_the_object!` (+ `take_out` for user code), `ObjectKind` + `ModelDescription::kind/successors` + `Dimensions::default_for`, an `add_` method, `connect`; then the model file, figures, results store and window

#### Invariants
- Call `update_statistics` after every event; record occurrences via `context.record`; moves via `context.moved`; MU ids via `context.new_mu_id()`
- Reach others only through `OtherObjects`
- Send retries whenever room frees up; on `BlockedRetry` act only if exit allowed and holding an MU, offering only `from`
- Uncancellable events must be recognisable as stale (like `ExitTicket`)

#### Pitfalls
- Check the agreed design first: Station capacity is a setting, not a new type (ADR 0001); a cross conveyor is a conveyor with a `Cross` part
- Reset tests are required; same-seed replay can't catch leftover events

#### Code locations
- `src/materialflow_objects/flows.rs`, `interruptions.rs`, `model_object.rs`, `src/model.rs`; examples: `station.rs`, `conveyor.rs`

### Writing Tests

#### Facts
- `tests/simulation_run.rs`: run behaviour via Init, advance, Reset, occurrences, state; helpers `secs`, `no_failures`, `station`, `preloaded_station`, `recorded`, `exit_ids`, `exit_times`, `statistics_of`
- `tests/live_session.rs`: commands and outputs with `FakeClock` and `sync`; Picture checked against the run
- `model/tests/model_file.rs`: model files, text in, a model, problems or a run out
- `cli/tests/cli.rs`: the binary end to end
- Unit tests in `src/`: failures part way through an event (`RecordsThenFails`), session buffer limit and thinning
- One file per feature beside it in `tests/` (buffer, station_capacity, conveyor, cross_conveyor, work_plans, distribution, rules, time_rules, watches, decisions, figures, measuring_periods, hooks)
- `model/tests/` (rules, expectations, requests, bounds, overlaps, code, schema drift); `catalogue/tests/` (operations as JSON on temporary crabsim files, `for_tests` to put a file into one as it is, `Setup::new` user / `Setup::agent`); `code-host/tests/wasm.rs`; `chat/tests/` (replayed ACP recordings); `mcp/tests/stdio.rs`
- `ui/window/tests/`: view state against a real session and workspace against a real catalogue, no window
- Build models through `ModelDescription`; `availability = 1.0` unless testing failures; `Recording::ALL` to read occurrences

#### Invariants
- Check every test can fail by breaking the code on purpose
- Every new field gets a reset test
- No speed or timing assertions
- Refactors of scheduling must keep every occurrence identical (hash against master)

#### Code locations
- `tests/simulation_run.rs`, `tests/live_session.rs`, `model/tests/model_file.rs`, `cli/tests/cli.rs`
- Long run: `cargo test --release --test simulation_run -- --ignored --nocapture the_demo_model`

---

## REFERENCE

### Event Types

#### Facts
- `MUExit(ExitTicket)`: a Source's interval, a Station's work or a Buffer's dwelling time is over; ignored if stale (`stop_count`) or for an MU no longer worked on, else the object passes its MU on
- `BlockedRetry { from }`: successor `from` has room; offered to `from` only; runs first at its time
- `StartFailure(ProfileIndex)`/`EndFailure(ProfileIndex)`: random failures of the profile at that place in the object's list; checked lazily against its time basis, requeued for the rest if too little counted
- `StopOn`/`StopOff`: a stop by hand, counts as a failure; `PauseOn`/`PauseOff`: planned, not against availability; both scheduled from outside (`schedule_event`), on any object
- `Conveyor(ConveyorTicket)`: a conveyor's own step (`FrontAtEnd`, `Booked`, `CloseUp`, `Room`, `Wake`, `Straddle`, cross conveyor steps, rear steps for user code), stale once it replans
- `Decided`: user code's answer, handed to the object at once, never queued; `Timer { function, data }`: user code's timer, queued for `NO_OBJECT`
- `EventTemplate { eventtype, exec_time, object_id }` (relative); `ScheduledEvent { time, seq, object_id, eventtype }` (32 bytes)

#### Invariants
- Order: earliest time; at one time `BlockedRetry` first; then lowest `seq`
- Events are engine internals; views see only occurrences
- A queue entry stays 32 bytes, which is why `ProfileIndex` is a `u8` and a `ConveyorStep` a plain byte in its ticket

#### Code locations
- `src/event.rs`; `ConveyorStep` in `src/materialflow_objects/conveyor.rs`; interruptions in `src/materialflow_objects/interruptions.rs`

### Configuration Flags

#### Facts
- CLI (`cli/src/main.rs`): `--model <FILE>` (required without a subcommand), `--seed <N>` (default 0), `--length <TIME>` (default `1d`, any time form), `--deterministic`, `--code-log <FILE>`; subcommands take `--file <FILE>`, the crabsim file (`new <FILE> [--from <FOLDER>]` makes one), `call` and changing ones `--agent <NAME>`
- MCP server: `--file <FILE>` (required), `--edit-timeout <TIME>` (default `10:00`), `--agent <NAME>`, `--profile <NAME>` (default `crabsim`), `--operations <NAMES>`
- UI: `[FILE]`, a crabsim file (without one, a start screen), `--agent "<COMMAND>"`, `--mcp <FILE>`, `--chat-log <FILE>`
- `RUST_LOG` controls `env_logger`; per-event `info` logging is slow; `CRABSIM_HOME` moves crabsim's home (libraries, agents, Rust, settings, work folders)
- Profiles: `dev` (deps optimised), `release` (thin LTO, 1 codegen unit, `panic = unwind` for `LiveSession`), `ui` (release without LTO)
- Rust version pinned in `rust-toolchain.toml`
- `SessionSettings`: `buffer_instants` 100,000; `buffer_bytes` 64 MB; `checkpoint_spacing` 100,000 events; `checkpoint_budget_bytes` 256 MB; `time_mode` Continuous; `reset_keeps_changes` off
- A session starts halted at speed 1; the UI uses 60x

#### Code locations
- `cli/src/main.rs`, `mcp/src/main.rs`, `ui/src/main.rs`, `src/live_session.rs`, `Cargo.toml`
