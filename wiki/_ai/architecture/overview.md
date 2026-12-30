---
title: Architecture Overview (AI context)
for: architecture/overview.md
section: architecture
---

## Facts
- Workspace: engine `crabsim` (root, library), `crabsim-model` (`model/`, model files, ADR 0009), `crabsim-catalogue` (`catalogue/`, operations, jobs, results store), `crabsim-cli` (`cli/`, binary `crabsim`), `crabsim-mcp` (`mcp/`, MCP server), `crabsim-ui` (`ui/`, Bevy, ADR 0006), `crabsim-window` (`ui/window/`, the window without Bevy, tests open it, ADR 0050), `crabsim-code` (`code-host/`, wasmtime host for user code, ADR 0029), `crabsim-guest` (`guest/`, bindings user code is written with), `crabsim-chat` (`chat/`, ACP client, ADR 0031); the UI and the MCP server are the non-default members; the engine depends on none of them
- A model file → `crabsim_model::load` → `Model` or every `Problem` → `to_description()` (or `to_description_in` with code) → `ModelDescription` → `build(seed)` / `build_deterministic(seed)`
- Layers: front-ends (CLI, MCP server, UI and its chat) → operation catalogue → model files → optional live session + Picture → `SimulationRun` → material-flow objects (`enum ModelObject`: Source, Station, MultiStation, Buffer, Drain, Conveyor)
- User code reaches a run only through the engine's `Hooks` trait
- Headless run = a `SimulationRun` with nothing attached: build, `init`, `advance_to`, `state`
- One `Vec<ModelObject>` indexed by id; objects refer to each other by id; the run splits the `Vec` around the object handling an event and passes `OtherObjects` (ADR 0005)
- No shared ownership, no `unsafe`; a run runs on one thread at a time and can move; a clone is a checkpoint

## Invariants
- An object's id must match its index; build through `ModelDescription`
- Live sessions and views cost a headless run nothing

## Code locations
- `src/simulation_run.rs` SimulationRun · `src/model.rs` ModelDescription · `src/event.rs` events · `src/report.rs` occurrences and state · `src/statistics.rs` · `src/figures.rs` · `src/locations.rs` · `src/routing.rs` · `src/distribution.rs` · `src/rules.rs` · `src/watch.rs` · `src/decisions.rs` · `src/hooks.rs` · `src/live_session.rs` · `src/picture.rs` · `src/time.rs` · `src/demo.rs`
- `model/src/`: `lib.rs` (Model, Problem, load), `read.rs`, `check.rs`, `write.rs`, `form.rs` (the order of keys, `fixed_form`), `sketch.rs` (`Model::sketch`, what a view draws of a model with problems), `build.rs`, `warn.rs`, `overlap.rs`, `bounds.rs`, `path.rs`, `rules.rs`, `code.rs`, `expect.rs`, `agree.rs`, `decisions.rs`, `schema.rs`; `cli/src/main.rs`; `models/demo.json`, `models/model-file.schema.json`
- `src/materialflow_objects/`: `model_object.rs`, `flows.rs`, `interruptions.rs`, `source.rs`, `station.rs`, `multi_station.rs`, `buffer.rs`, `drain.rs`, `conveyor.rs`, `cross.rs`
- `ui/src/main.rs`; `ui/window/src/`: `view.rs`, `workspace.rs`, `inspector.rs`, `status.rs`, `chat.rs` and the rest; `chat/src/`, `code-host/src/`, `guest/src/`
