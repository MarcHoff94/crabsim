---
title: Operation Catalogue
section: architecture
related:
  - overview
  - running-crabsim
  - simulation-run
---

# Operation Catalogue

## Why it exists

crabsim is AI-native: anything a person can do, an agent can do through the same operations (ADR 0007). So every capability is defined once, in `crabsim-catalogue`, as an operation with a name, a description written for an agent, a typed input and a typed output. Front-ends only translate: the MCP server (`crabsim-mcp`) offers those an agent may use as tools, the CLI (`crabsim`) offers them as subcommands for people and runs any one with `crabsim call`, and the window and its chat use the same catalogue. Neither has logic of its own, so they can't drift apart. The full design is in `docs/design/operation-catalogue.md`.

## Operations

An operation implements `Operation`: `NAME`, `DESCRIPTION`, `EFFECT` (read-only, additive or destructive), `AUDIENCE` (everyone, the user alone, agents whose profile names it, or agents while the user switched it on), flags such as `CHANGES_MODELS`, an `Input` that deserialises and an `Output` that serialises, both deriving `schemars::JsonSchema`, and `run`. Front-ends use only two calls:

- `Catalogue::operations()`: every operation with its input and output JSON Schemas.
- `Catalogue::call(name, json)`: runs one, giving JSON back, or an `OperationError` with a `kind` (such as `invalid_input`, `invalid_model`, `not_found`, `model_in_use`, `model_changed`, `conflict`, `agreed`, `outside_project`, `only_looking` or `cancelled`), a message and, for an invalid model, every problem. `call_cancellable` also says whether the caller has given up, which only a waiting operation looks at.

A model inside an input is the model file's text, whose schema carries the model file's own schema as `contentSchema`, generated from `crabsim_model::schema`. `crabsim operations` lists them all. By group:

| Group | Operations |
|---|---|
| Model files | `validate_model`, `list_models`, `read_model`, `write_model`, `copy_model`, `delete_model`, `model_file_format`, `syntax` |
| Changing a model | the change operations, one per action, each on a list (`add_instances`, `remove_instances`, `rename_instance`, `move_instances`, `change_class`, `set_instance_values`, `connect`, `disconnect`, `set_connection`, `set_model_description`, `use_layout`, `add_classes`, `remove_classes`, `rename_class`, `set_parent`, `set_class_values`, `add_folder`, `move_to_folder`, `add_request`, `revise_request`, `withdraw_request`, `add_draft`, `set_draft`, `remove_draft`; a profile's `add_expectations`, `set_expectation`, `remove_expectations`, `add_scenario`, `set_scenario`, `remove_scenario`; the user's `set_stream`), `get_attributes`, `run_commands`, macros (`list_macros`, `save_macro`, `remove_macro`, `keep_macro`). `edit_model`, one tool taking a batch, went with spec issue 353's PR E8 (ADR 0041) |
| Layouts (ADR 0046) | `get_layouts`, `set_layout`, `read_drawing` (what a CAD drawing's layers hold, and the hall in those named); the operations on a file, from `claim_model` to `undo_model`, take a layout's path too |
| Who may change it (ADR 0011, 0013) | `claim_model`, `release_model`, `get_editors`, and the user's `take_model`, `revoke_claim`, `block_agent`, `unblock_agent` |
| History (ADR 0017) | `get_history`, `undo_model`, `redo_model` |
| Runs | `start_run`, `run_status`, `cancel_run`, `run_results`, `compare_runs`, `find_bottleneck`, `label_run`, `forget_run`, `query_results`, `get_decisions`, `experiment_table`, `get_performance` |
| Expectations, scenarios and requests (ADR 0030, ADR 0043) | `list_figures`, `run_scenarios`, `get_status`, `wait_for_answer`, and the user's `answer_request` and `take_answers` |
| Structure | `describe_model`, `query_model`, `export_model`, `draw_model` |
| Tables and enums (ADR 0044) | `get_rows`, `set_cells`, `add_rows`, `remove_rows`, `sort_rows`, `write_rows`, `set_enums`, `rename_enum` |
| Code (ADR 0029) | `get_code`, `write_code`, `edit_code`, `undo_code`, `build_code`, the user's `allow_rust`, and `debug_start`, `debug_continue`, `debug_step`, `debug_try`, `debug_stop` |
| Libraries (ADR 0040) | `get_library`, `list_libraries` (an agent's while the user switched it on), and the user's `use_library`, `import_library`, `export_library`, `remove_library`, `discard_library_draft`, `switch_operation` |
| Other MCP servers, the user's alone (ADR 0035) | `list_mcp_servers`, `add_mcp_server`, `set_mcp_server`, `remove_mcp_server`, `try_mcp_server` |
| Library folders, the user's alone (ADR 0049) | `check_libraries`, `get_library_folders`, `add_library_folder`, `remove_library_folder`, `put_in_library_folder`, `lock_library`, `skip_library_version` |
| The crabsim file, the user's alone (ADR 0049) | `get_saving`, `set_saving`, `save_project`, `discard_unsaved`, `save_copy`, `share_copy`, `get_size`, `make_smaller`, `get_readable_folder`, `set_readable_folder`, `list_unseen`, `allow_unseen` |

Every change to a model file goes through `edit.rs`'s or `model_files.rs`'s operations, which check the caller's claim (`editing.rs`), keep the change in the history (`history.rs`) and refuse an agent anything that would change what the user agreed (`agreeing.rs`).

## The project

A catalogue is opened on one crabsim file (`Project`, ADR 0049), an SQLite database holding the project's tree: models, `code/`, `libraries/`, `layouts/`, `agent/` and `macros.json`, with their history and the results. A path an operation is given names a file in that tree. It must be relative, without `..`, and paths naming `.crabsim` are refused. A step is one transaction with its history, so it is there whole or not at all, and nothing but crabsim changes a model.

Three places outside the file belong to it, and an agent's operations reach no others:

- **Beside it:** CSV files, exports and `.crablib` files. `beside.rs` checks that such a path stays in the folder the file lies in after following links.
- **Its work folder** in crabsim's home: claims, process locks, agents' drafts and pictures, unpacked code, safety copies. Texts for agents call it `.crabsim/`.
- **crabsim's home** itself: installed libraries, Rust and settings.

While someone else has the file open on another computer, or it can't be written, the catalogue looks at a copy: everything reads and runs, runs aren't kept, and what would change it is refused as `only_looking`. A models folder from before crabsim files is made into one (`make_file_from_folder`), which refuses a folder of source code. `docs/design/crabsim-file.md` has the details.

## Runs as jobs

`start_run` reads and checks the model, builds it with its code from the project's `code/`, keeps its canonical text and returns an id such as `run-3` at once. The observations run on a pool of one thread per core, started on the first run. Each thread runs one observation from Init to its end, in chunks of 100,000 events, recording the simulated time reached and checking the job's cancel flag between chunks. Jobs take turns: a freed thread takes the next observation of the next job in turn, so a quick run started during a long one doesn't wait for all of it.

Observation *k* gets `splitmix64(seed + k)` (`observation_seed`), so the experiment's seed reproduces everything, and results don't depend on the number of threads. With a warm-up, the observation advances to it, clears statistics and advances on. A `deterministic` run builds the model without randomness (one observation by default), and each observation runs with its expectations' watches, stopping where the model's `last` stretches begin. A run error fails only its observation, which is recorded with the error and its simulated time and gives no figures.

## The results store

The results lie in the crabsim file, which SQLite writes through its log, so the window, a CLI and an MCP server share it and no save waits for a query (ADR 0010, ADR 0049). Tables `runs`, `observations`, a long, thin `statistics` with one row per figure, `histograms`, `failure_profiles`, `expectation_values` and `violations`, written once per observation at its end; `catalogue/src/results-tables.md` describes them and is written into the work folder. `run_results` gives, to 4 significant digits, a one-observation run's values alone, and otherwise the mean and a 95% interval (Student's *t*), with `min_max` the minimum and maximum, by default a small model whole, otherwise every Drain, the busiest, the most blocked and the clearly most failed, with the expectations' verdicts. `query_results` runs one `SELECT` on a read-only connection with no attached databases, capped at 1,000 rows and 5 seconds.

## Interrupted runs

A crashed or killed process can't mark its runs finished. So each catalogue holds an exclusive lock on `processes/<id>.lock` in the work folder while it lives, and every run records that id in `runs.process`. The operating system releases a lock however its process ends, so another process that can take the lock knows the run's process is gone, and marks the run `interrupted`, keeping the observations it finished. This happens when a catalogue opens the store, and in `run_status`, `cancel_run` and `forget_run`. A run another live process is running can be neither cancelled nor forgotten from here.

## Performance

Nothing here touches the per-event path: a run is built from a `ModelDescription` as before, and the pool adds one check per chunk of events.

## Code references

- `Catalogue`, `Operation`, `Effect`, `Settings` — `catalogue/src/lib.rs`
- `OperationError`, `ErrorKind` — `catalogue/src/error.rs`
- `Project` — `catalogue/src/project.rs`; paths beside the file — `catalogue/src/beside.rs`
- The crabsim file — `catalogue/src/crabsim_file.rs`; copies and size — `catalogue/src/sharing.rs`; saving by hand — `catalogue/src/unsaved.rs`; a folder made into a file — `catalogue/src/open_folder.rs`; library folders — `catalogue/src/library_folders.rs`
- Model file operations — `catalogue/src/model_files.rs`
- Jobs, the pool, `observation_seed` — `catalogue/src/jobs.rs`
- `run_results`, `label_run`, `forget_run`, `STATISTICS` — `catalogue/src/results.rs`
- the change core, `call_together` and `get_attributes` — `catalogue/src/edit.rs`; the change operations — `catalogue/src/edits.rs`; the command language — `catalogue/src/commands.rs`
- Claims — `catalogue/src/editing.rs`; history — `catalogue/src/history.rs`; agreeing — `catalogue/src/agreeing.rs`
- Scenarios and `get_status` — `catalogue/src/scenarios.rs`; answers — `catalogue/src/answers.rs`
- `describe_model`, `query_model` — `catalogue/src/graph.rs`; `export_model` — `catalogue/src/export.rs`
- `Store`, `Store::sweep`, `query_results` — `catalogue/src/store.rs`
- `ProcessLock`, `is_alive` — `catalogue/src/process.rs`
- MCP server — `mcp/src/main.rs`; CLI subcommands — `cli/src/main.rs`, `cli/src/tables.rs`
