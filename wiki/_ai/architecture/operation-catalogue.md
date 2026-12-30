---
title: Operation Catalogue (AI context)
for: architecture/operation-catalogue.md
section: architecture
---

## Facts
- `crabsim-catalogue` (`catalogue/`): every capability as an `Operation` (NAME, DESCRIPTION, EFFECT, `AUDIENCE` (everyone, user, profile, switched), flags such as `CHANGES_MODELS`, serde + JsonSchema Input/Output, `run`); front-ends use only `operations()` and `call(name, json)` / `call_cancellable`
- Front-ends: `crabsim-mcp` (`mcp/`, rmcp `=3.9.0`, stdio, not a default member, every operation but the user's own), the CLI (subcommands and `crabsim call`), the window and its chat
- Errors: `OperationError { kind, message, problems }`; kinds include invalid_input, invalid_model, not_found, model_in_use, model_changed, conflict, agreed, outside_project, only_looking, cancelled; MCP returns them as tool results marked as errors
- Operation groups: model files (validate/list/read/write/copy/delete_model, model_file_format, syntax); changing (the change operations, one per action on a list: add/remove_instances, rename_instance, move_instances, change_class, set_instance_values, connect, disconnect, set_connection, set_model_description, use_layout, add/remove_classes, rename_class, set_parent, set_class_values, add_folder, move_to_folder, the request and draft ones, the profile's expectations and scenario ones, user's set_stream; call_together for the user's front-ends; get_attributes, run_commands, macros); layouts (get_layouts, set_layout, read_drawing = a DXF's layers and the hall in those named; claims, history, undo, copy, delete and validate take a layout's path too); claims (claim/release_model, get_editors, user's take_model, revoke_claim, block/unblock_agent); history (get_history, undo/redo_model); runs (start_run, run_status, cancel_run, run_results, compare_runs, find_bottleneck, label/forget_run, query_results, get_decisions, experiment_table, get_performance); expectations (list_figures, run_scenarios, get_status, wait_for_answer, user's answer_request and take_answers); structure (describe_model, query_model, export_model, draw_model); tables and enums (get/add/remove/sort/write_rows, set_cells, set_enums, rename_enum); code (get/write/edit/undo/build_code, user's allow_rust, debug_*); libraries (get_library, list_libraries when switched on, user's use/import/export/remove_library, discard_library_draft, switch_operation); the user's alone: other MCP servers (list/add/set/remove/try_mcp_server), the crabsim file (get/set_saving, save_project, discard_unsaved, save_copy, share_copy, get_size, make_smaller, get/set_readable_folder, list/allow_unseen) and library folders (check_libraries, get_library_folders, add/remove/put_in_library_folder, lock_library, skip_library_version)
- Jobs: pool of one thread per core, one observation per thread, chunks of 100,000 events, jobs take turns; observation k seed = `splitmix64(seed + k)`; built with the project's `code/`; `deterministic` runs; expectations' watches
- Project: one crabsim file (`Project`, SQLite, ADR 0049) holding the tree (models, `code/`, `libraries/`, `layouts/`, `agent/`, `macros.json`), history and results; a step is one transaction with its history; nothing but crabsim changes a model; `docs/design/crabsim-file.md`
- Outside it: beside the file CSV files, exports and `.crablib` files (`beside.rs`); its work folder in crabsim's home, called `.crabsim/` in texts for agents (claims, process locks, drafts, unpacked code, safety copies); crabsim's home (installed libraries, Rust, settings)
- Results: in the crabsim file, written through SQLite's log; tables runs, observations, statistics (long and thin), histograms, failure_profiles, expectation_values, violations, ADR 0010; described in `results-tables.md`

## Invariants
- An agent's operations reach only the project's tree, its work folder and the folder the file lies in, there staying inside after following links; paths in the project are relative, without `..`, and never name `.crabsim`
- A models folder from before is made into a crabsim file (`make_file_from_folder`) and stays as it is; one holding source code is refused
- A file someone else has open is only looked at: changes are refused as `only_looking`
- Every model change checks the caller's claim, is kept in the history and refuses an agent changes to what the user agreed
- A run error fails only its observation; a run is `failed` only if every observation failed
- `query_results` can't write, attach a database, return more than 1,000 rows or run past 5 s

## Pitfalls
- A run whose process ended first is marked `interrupted` (lock files in the work folder's `processes/`, `runs.process`), when the store opens and in run_status, cancel_run and forget_run
- Seeds are TEXT in the store: they use all 64 bits
- Debug test builds run the engine unoptimised: keep test runs short

## Code locations
- `catalogue/src/`: `lib.rs` (Catalogue, Operation), `error.rs`, `project.rs`, `beside.rs`, `crabsim_file.rs`, `sharing.rs`, `unsaved.rs`, `unseen.rs`, `open_folder.rs`, `library_folders.rs`, `saving.rs`, `model_files.rs`, `edit.rs`, `commands.rs`, `editing.rs`, `history.rs`, `agreeing.rs`, `jobs.rs`, `results.rs`, `compare.rs`, `scenarios.rs`, `answers.rs`, `syntax.rs`, `graph.rs`, `export.rs`, `store.rs`, `process.rs`
- `mcp/src/main.rs`; `cli/src/main.rs`, `cli/src/tables.rs`; design in `docs/design/operation-catalogue.md`
