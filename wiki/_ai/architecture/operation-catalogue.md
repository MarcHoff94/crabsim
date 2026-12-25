---
title: Operation Catalogue (AI context)
for: architecture/operation-catalogue.md
section: architecture
---

## Facts
- `crabsim-catalogue` (`catalogue/`): every capability as an `Operation` (NAME, DESCRIPTION, EFFECT, flags such as `USER_ONLY` and `CHANGES_MODELS`, serde + JsonSchema Input/Output, `run`); front-ends use only `operations()` and `call(name, json)` / `call_cancellable`
- Front-ends: `crabsim-mcp` (`mcp/`, rmcp `=3.9.0`, stdio, not a default member, every operation but the user's own), the CLI (subcommands and `crabsim call`), the window and its chat
- Errors: `OperationError { kind, message, problems }`; kinds include invalid_input, invalid_model, not_found, model_in_use, model_changed, changed_outside, conflict, agreed, cancelled; MCP returns them as tool results marked as errors
- Operation groups: model files (validate/list/read/write/copy/delete/adopt_model, model_file_format, syntax); changing (the change operations, one per action on a list: add/remove_instances, rename_instance, move_instances, change_class, set_instance_values, connect, disconnect, set_connection, set_model_description, use_layout, add/remove_classes, rename_class, set_parent, set_class_values, add_folder, move_to_folder, the request and draft ones, the profile's expectations and scenario ones, user's set_stream; call_together for the user's front-ends; get_attributes, run_commands, macros); layouts (get_layouts, set_layout, read_drawing = a DXF's layers and the hall in those named; claims, history, undo, copy, delete, adopt and validate take a layout's path too); claims (claim/release_model, get_editors, user's take_model, revoke_claim, block/unblock_agent); history (get_history, undo/redo_model); runs (start_run, run_status, cancel_run, run_results, compare_runs, find_bottleneck, label/forget_run, query_results, get_decisions); expectations (list_figures, run_scenarios, get_status, wait_for_answer, user's answer_request and take_answers); structure (describe_model, query_model, export_model)
- Jobs: pool of one thread per core, one observation per thread, chunks of 100,000 events, jobs take turns; observation k seed = `splitmix64(seed + k)`; built with the folder's `code/`; `deterministic` runs; expectations' watches
- Store: `<models>/.crabsim/results.sqlite`, WAL, tables runs, observations, statistics (long and thin), histograms, failure_profiles, expectation_values, violations, ADR 0010; described in `results-tables.md`

## Invariants
- Operations touch only model files inside the models folder, `.crabsim/`, `macros.json` and `exports/`; never commands or the network
- A models folder with `Cargo.toml`, `.git` or `.rs` outside `code/` is refused; paths must stay inside after following links
- Every model change checks the caller's claim, is kept in the history and refuses an agent changes to what the user agreed
- A run error fails only its observation; a run is `failed` only if every observation failed
- `query_results` can't write, attach a database, return more than 1,000 rows or run past 5 s

## Pitfalls
- A run whose process ended first is marked `interrupted` (lock files in `.crabsim/processes/`, `runs.process`), when the store opens and in run_status, cancel_run and forget_run
- Seeds are TEXT in the store: they use all 64 bits
- Debug test builds run the engine unoptimised: keep test runs short

## Code locations
- `catalogue/src/`: `lib.rs` (Catalogue, Operation), `error.rs`, `folder.rs`, `model_files.rs`, `edit.rs`, `commands.rs`, `editing.rs`, `history.rs`, `agreeing.rs`, `jobs.rs`, `results.rs`, `compare.rs`, `scenarios.rs`, `answers.rs`, `syntax.rs`, `graph.rs`, `export.rs`, `store.rs`, `process.rs`
- `mcp/src/main.rs`; `cli/src/main.rs`, `cli/src/tables.rs`; design in `docs/design/operation-catalogue.md`
