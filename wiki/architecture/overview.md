---
title: Architecture Overview
section: architecture
related:
  - simulation-run
  - material-flow-objects
  - live-session-and-ui
  - operation-catalogue
---

# Architecture Overview

## Crates

crabsim is a Cargo workspace:

| Crate | Folder | What it is |
|---|---|---|
| `crabsim` | root | The engine, a library. It depends on none of the others |
| `crabsim-model` | `model/` | Model files: reading, checking, saving, and building them into a `ModelDescription` (ADR 0009) |
| `crabsim-catalogue` | `catalogue/` | The operation catalogue: every capability as an operation, runs as jobs, the results store (ADR 0007, 0010) |
| `crabsim-cli` | `cli/` | The headless CLI, binary `crabsim`, and people's front-end on the catalogue |
| `crabsim-mcp` | `mcp/` | The MCP server over stdio, binary `crabsim-mcp`, agents' front-end on the catalogue |
| `crabsim-ui` | `ui/` | The UI's program, a Bevy application (ADR 0006) |
| `crabsim-window` | `ui/window/` | The window itself without Bevy, so that tests open and use it (ADR 0050) |
| `crabsim-code` | `code-host/` | The host for user code: WebAssembly modules run in wasmtime, implementing the engine's `Hooks` (ADR 0029) |
| `crabsim-guest` | `guest/` | The bindings user code is written with, for `wasm32-unknown-unknown` or natively |
| `crabsim-chat` | `chat/` | The window's chat: an Agent Client Protocol client hosting an existing agent, which reaches crabsim through `crabsim-mcp` (ADR 0031) |

The UI and the MCP server aren't default members, so `cargo test` and `cargo bench` at the root never build Bevy or tokio. The chat is one, since it brings neither. `code-examples/` and `code-host/tests/modules/` hold code modules, each a workspace of its own.

## Layers

```
┌──────────────────────────────────────────────────────────────┐
│  Front-ends                                                  │
│  headless CLI (cli/) · MCP server (mcp/) · UI (ui/),         │
│  whose chat (chat/) hosts an agent using the MCP server      │
├──────────────────────────────────────────────────────────────┤
│  Operation catalogue (catalogue/): operations, jobs, store   │
├──────────────────────────────────────────────────────────────┤
│  Model files (model/): JSON in, ModelDescription out         │
├──────────────────────────────────────────────────────────────┤
│  Live session (optional)                                     │
│  LiveSession: computes ahead, releases on a clock,           │
│  checkpoints and replay · Picture: what the user knows       │
├──────────────────────────────────────────────────────────────┤
│  Simulation run                                              │
│  SimulationRun: Vec<ModelObject>, BinaryHeap<ScheduledEvent>,│
│  clock, recording, statistics                                │
├──────────────────────────────────────────────────────────────┤
│  Material-flow objects                                       │
│  enum ModelObject { Source, Station, MultiStation, Buffer,   │
│                     Drain, Conveyor }                        │
└──────────────────────────────────────────────────────────────┘
```

User code reaches a run only through the engine's `Hooks` trait, which `crabsim-code` implements, so the engine depends on no WebAssembly. A run with nothing attached is a headless run: build, Init, advance, read the state. The live session and views are optional layers that cost nothing when absent.

## Building and running a model

```
crabsim_model::load(text)       a model file, or every problem in it
  .to_description()              → ModelDescription

ModelDescription::new()         or in code

  add_source / add_station / add_buffer / add_drain
  add_conveyor / add_cross_conveyor → ids
  connect(from, to), connect_at(from, to, side) for a cross conveyor's side
  build(seed) → SimulationRun
  build_deterministic(seed) → a run without failures

run.init()          t = 0, every object's init in id order, first events queued
run.advance_to(t)   process events up to and including t, clock left at t
run.state()         RunState: every object's ObjectState, with statistics
run.reset()         every object back to its default state
```

Every advance returns the occurrences the run is recording, none by default. A failed advance returns an `AdvanceFailure` holding the `RunError` and everything recorded before it.

## Ownership

A run owns its objects in one `Vec<ModelObject>`, indexed by id, and objects refer to each other only by id (ADR 0005). While one object handles an event, the run splits the `Vec` around it, and the object reaches the others through `OtherObjects`. So there is no shared ownership and no `unsafe`, and a run executes on one thread at a time and can move between threads. A clone of a run is a checkpoint.

## Data flow for one MU

```
Source::init / create_mu         MuCreated, MUExit after the interval
Source MUExit                    try_to_move_to_successor
  → Station::process_mu_entrance  MuMoved, WorkStarted, MUExit after the process time
Station MUExit                   WorkFinished, try_to_move_to_successor
  moved     → Idle, entrance unlocked, retries to waiting predecessors
  refused   → Blocked, listed at each successor that refused
Drain::process_mu_entrance       MuLeft with lead time, exit statistics
```

## Module map

```
src/
  lib.rs              public API, re-exports
  demo.rs             the demo model and the buffered, conveyor and cross lines
  model.rs            ModelDescription, Position, Dimensions, MU kinds
  simulation_run.rs   SimulationRun
  event.rs            EventType, EventTemplate, ScheduledEvent, EventContext, ExitTicket
  report.rs           Occurrence, Recording, ObjectState, RunState
  statistics.rs       StatisticsKeeper, ObjectStatistics, fill and belt statistics
  figures.rs          Figure: the one vocabulary of figures
  locations.rs        MuLocations: which object holds each MU
  routing.rs          work plans and destinations
  distribution.rs     distribution strategies: round robin, weighted, by destination
  rules.rs            when/then lines for distribution and process times
  attributes.rs       MU attributes, and objects' own
  tables.rs           tables read by index in lines and code
  orders.rs           Sources working off an order list
  watch.rs            limits on which MUs an object takes
  decisions.rs        the decision record
  hooks.rs            the Hooks trait user code is reached through
  live_session.rs     LiveSession, SessionOutput, checkpoints and replay
  picture.rs          Picture
  time.rs             SimTime, format_time, parse_time
  error.rs            RunError, AdvanceFailure and others
  random_numbers.rs   Distribution, DistributionSampler
  materialflow_objects/
    model_object.rs   ModelObject, OtherObjects
    flows.rs          traits, MoveableUnit, movement helpers
    interruptions.rs  Interruptions, failure profiles, Interruptible
    source.rs · station.rs · multi_station.rs · buffer.rs · drain.rs
    conveyor.rs · cross.rs
model/src/
  lib.rs              Model, Instance, Attributes, Problem, load
  read.rs · check.rs  reading the JSON, then checking what it means
  write.rs · form.rs  canonical saving, and the one order of the keys
  build.rs · sketch.rs  building a ModelDescription, and a drawing of a model with problems
  warn.rs · overlap.rs · bounds.rs  warnings, overlapping objects, what can't be met
  path.rs             a conveyor's path
  rules.rs · code.rs  rule lines and code hooks in a file
  expect.rs · agree.rs expectations and requests
  decisions.rs        the decision record in words
  schema.rs           the published JSON Schema, generated with schemars
catalogue/src/
  lib.rs              Catalogue, Operation, operations() and call()
  project.rs · beside.rs  the project in a crabsim file, and the paths beside it
  crabsim_file.rs     the SQLite file: its tree, steps, opening, versions
  sharing.rs · unsaved.rs · unseen.rs · open_folder.rs  copies, saving by hand, a stranger's file, a folder made into a file
  libraries.rs · library_folders.rs  library versions, and folders they are shared through
  saving.rs · step.rs · checks.rs  one step: opened, checked and saved
  model_files.rs      validate, list, read, write, copy, delete, the format document
  edit.rs · edits.rs · commands.rs  the change core and operations, and the command language
  editing.rs · history.rs · agreeing.rs  claims, undo, what the user agreed
  jobs.rs · results.rs · compare.rs  runs as jobs, reading and comparing results
  scenarios.rs · answers.rs · syntax.rs  checks and status, answers, line syntax
  store.rs            the results in the crabsim file, query_results
  graph.rs · export.rs  describe_model, query_model, export_model
cli/src/main.rs       the headless CLI and its subcommands
mcp/src/main.rs       the MCP server
chat/src/             the ACP client: conversation, permissions, registry, install
code-host/src/        Code, Library, Host, the wasmtime host
guest/src/            the bindings for user code
models/demo.json      the demo model as a file, and model-file.schema.json its schema
ui/src/main.rs        the Bevy program around the window, drawing the canvas's shapes
ui/window/src/        the window without Bevy, which tests open (ADR 0050)
  window.rs           what is drawn with egui, from what the view state says
  view.rs             the view state, plain Rust
  workspace.rs        the project through the catalogue, the open model
  project_file.rs · window/file_windows.rs  the crabsim file open: start, opening, saving, sharing
  inspector.rs · status.rs · keys.rs · paths.rs · history.rs · chat.rs · agents.rs
  camera.rs · marks.rs · pace.rs
```

## Code references

- `SimulationRun` — `src/simulation_run.rs`
- `ModelObject`, `OtherObjects` — `src/materialflow_objects/model_object.rs`
- `ModelDescription` — `src/model.rs`
- ADRs — `docs/adr/`
