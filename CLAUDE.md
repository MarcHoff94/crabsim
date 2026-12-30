# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

```bash
# Build
cargo build

# Run the demo model file headless for a simulated day, then print its statistics
cargo run --release --bin crabsim -- --model models/demo.json

# The same with a seed and a simulated length, a time in any form crabsim reads (300s, 8h, 365d, 8:00:00)
cargo run --release --bin crabsim -- --model models/demo.json --seed 7 --length 365d

# Run a model without randomness (no failures), then print its statistics; or in a scenario of the model, with its length and values, judging its expectations
cargo run --release --bin crabsim -- --model models/demo.json --length 8:00:00 --deterministic
cargo run --release --bin crabsim -- --model models/demo.json --scenario "With breakdowns"

# Run an experiment of 5 observations, keep it in the models folder's results store, then list the runs
cargo run --release --bin crabsim -- run --models my-models --model line.json --length 30d --observations 5
cargo run --release --bin crabsim -- runs --models my-models

# Make a crabsim file, which holds a project's models, history, code, libraries and results in one (ADR 0049); every command takes --file in place of --models
cargo run --release --bin crabsim -- new "Seat line.crabsim"
cargo run --release --bin crabsim -- runs --file "Seat line.crabsim"

# Save a crabsim file when you say so rather than at once (off), then save what a window left waiting, or go back to the last save
cargo run --release --bin crabsim -- saving off --file "Seat line.crabsim"
cargo run --release --bin crabsim -- save --file "Seat line.crabsim"
cargo run --release --bin crabsim -- discard --yes --file "Seat line.crabsim"

# Make a crabsim file of a models folder, which stays as it is, copy it whole, or share a copy without its undo history and with the results of the runs named
cargo run --release --bin crabsim -- new "Seat line.crabsim" --from my-models
cargo run --release --bin crabsim -- copy "Seat line 2.crabsim" --file "Seat line.crabsim"
cargo run --release --bin crabsim -- share "For Anna.crabsim" --run run-3 --file "Seat line.crabsim"

# What takes the room in a crabsim file, give room back, and have each save written to a folder as plain files for Git
cargo run --release --bin crabsim -- size --file "Seat line.crabsim"
cargo run --release --bin crabsim -- make-smaller --old-runs --history --file "Seat line.crabsim"
cargo run --release --bin crabsim -- readable-folder texts --file "Seat line.crabsim"

# See the texts for agents, and the code that uses CSV files, which a crabsim file from someone else brings, then allow them
cargo run --release --bin crabsim -- unseen --file "Seat line.crabsim"
cargo run --release --bin crabsim -- unseen --allow texts,code --file "Seat line.crabsim"

# What a save costs in a models folder and in a crabsim file, by the model's size, and what saving by hand costs
cargo test --release -p crabsim-catalogue --lib -- --ignored --nocapture --test-threads 1 how_long

# What copying, sharing and shrinking a crabsim file of 340 MB costs, and a readable folder at each save (under a minute)
cargo test --release -p crabsim-catalogue --test sharing -- --ignored --nocapture how_long

# Where a model stands (its scenarios, requests, verdicts and next step), answer what an agent proposed (accept, ask-for-changes or decline, with --comment), and check it in its scenarios, or those --scenario names
cargo run --release --bin crabsim -- status --models my-models line.json
cargo run --release --bin crabsim -- answer --models my-models line.json r1 accept
cargo run --release --bin crabsim -- check --models my-models line.json --scenario "Without breakdowns"

# The form of one kind of line or value, with examples: expectation, entering_mu, distribution_rules, process_time_rules, failures, work_plan, time, on_change, scenario, types, hall, layout_rule or table
cargo run --release --bin crabsim -- syntax --models my-models entering_mu

# Why MU 4711 went where it went in run-3: the decision record, read by running its observation again
cargo run --release --bin crabsim -- call --models my-models get_decisions '{"run": "run-3", "mu": 4711}'

# A picture of a model from above in its layout's hall, as the canvas draws it, written to .crabsim/images/ in the models folder
cargo run --release --bin crabsim -- call --models my-models draw_model '{"path": "line.json"}'

# Libraries through a shared folder, named once per computer: name it, put a library there, look for newer versions, lock one
cargo run --release --bin crabsim -- call --models my-models add_library_folder '{"folder": "/mnt/team/libraries"}'
cargo run --release --bin crabsim -- call --models my-models put_in_library_folder '{"library": "robots"}'
cargo run --release --bin crabsim -- call --models my-models check_libraries '{}'
cargo run --release --bin crabsim -- call --models my-models lock_library '{"library": "robots", "locked": true}'

# What looking for newer versions costs (under a minute)
cargo test --release -p crabsim-catalogue --test library_folders -- --ignored --nocapture how_long

# As an agent with a shell: list the operations, then call one as JSON, as that agent
cargo run --release --bin crabsim -- operations
cargo run --release --bin crabsim -- call --models my-models --agent claude-code get_status '{"path": "line.json"}'

# Write models/model-file.schema.json again after changing the model file format
cargo test -p crabsim-model --test schema -- --ignored write_the_schema_file

# Run all tests
cargo test

# What CI runs on every PR and on master (.github/workflows/ci.yml); the formatting check only warns for now
cargo test --no-fail-fast
cargo clippy --all-targets -- -D warnings
cargo fmt --all --check

# Run tests with log output
RUST_LOG=info cargo test -- --nocapture

# Run a single test
cargo test <test_name>

# Run the long-run test (minutes, on demand, in release)
cargo test --release --test simulation_run -- --ignored --nocapture the_demo_model

# Run the benchmark (about five minutes)
cargo bench --bench reference

# What reading a table by index costs, by each kind of entry on tables of 10 to 100,000 rows, from lines and from code (under a minute each)
cargo bench --bench tables
cargo bench -p crabsim-code --bench tables

# Build the MCP server, then run it as `crabsim-mcp --models <folder>` or `--file <file>` from a harness, over stdio.
# Rebuild it after pulling: nothing else does, and a running one locks its .exe on Windows
cargo build --release -p crabsim-mcp

# Run the MCP server's end-to-end test
cargo test -p crabsim-mcp

# Measure the tool list as a harness gets it, whole and as the owner's trials loaded it (issue 58); `cargo test -p crabsim-mcp` keeps it within its budget
cargo test -p crabsim-mcp --test stdio -- --ignored --nocapture the_tool_lists_size

# What crabsim's operations, the shell and the agent's other tools sent the agent in recorded chat sessions (--chat-log), with inputs, by session, and get_status folded and cached replayed
cargo run -p crabsim-chat --bin crabsim-measure -- chat.acp

# Run the chat's tests, which replay recorded ACP sessions through a fake agent (no Node, login or tokens)
cargo test -p crabsim-chat

# Run the UI with the chat's agent given as a command rather than the one chosen from the ACP registry, recording its session
cargo run -p crabsim-ui --profile ui -- --models models --agent "npx -y @agentclientprotocol/claude-agent-acp@0.113.0" --chat-log chat.acp

# Build the example code module for WebAssembly, then run its model with the module in code/ beside it
cargo build --release --target wasm32-unknown-unknown --manifest-path code-examples/routing/Cargo.toml
cargo run --release --bin crabsim -- --model <folder>/every-nth.json --length 1d --code-log code.log

# Debug a model's user code: stop just before a hook (here the third call at Fork), then c, s, b, o, t, q at the prompt
cargo run --release --bin crabsim -- debug --models my-models every-nth.json --break object=Fork,call=3

# Debug at a line of a module built with debug information (a model's own code is built so by crabsim): stop before line 12 of src/lib.rs runs, showing the lines, stack and variables (s steps, i steps into)
cargo run --release --bin crabsim -- debug --models my-models every-nth.json --break lib.rs:12

# Allow and install the Rust that builds agents' code modules (about 190 MB), for good or for one models folder
cargo run --release --bin crabsim -- allow rust
cargo run --release --bin crabsim -- allow rust --models my-models

# Run the user code host's tests, which build the example and test modules for WebAssembly
cargo test -p crabsim-code

# Measure what a call of user code costs, against the demo without code
cargo bench -p crabsim-code --bench calls

# Run the UI (a Bevy application, ADR 0006) on a crabsim file, with its start screen, or on a models folder, optimised without LTO so it rebuilds quickly
cargo run -p crabsim-ui --profile ui -- "Seat line.crabsim"
cargo run -p crabsim-ui --profile ui
cargo run -p crabsim-ui --profile ui -- --models models

# Make crabsim's installer for Windows, on Windows with Inno Setup 6 and cargo-about; GitHub builds and tries it on each PR that touches it. How a release is made is in ui/installer/README.md
./ui/installer/build.ps1

# Run the window's tests, the ones that open it and use it too, without Bevy or a screen; optimised (--profile ui) its speed is judged as well
CARGO_PROFILE_DEV_DEBUG=0 cargo test -p crabsim-window
cargo test -p crabsim-window --profile ui

# What crabsim draws of a DXF drawing: what it holds, how long reading took, and a picture of it
cargo run --release -p crabsim-dxf --example look -- hall.dxf hall.svg

# Run the benchmark for one scenario, with more repetitions
cargo bench --bench reference -- --reps 9 --scenario demo-dropped

# Count how many MUs a conveyor walks each time it works out its events again (slower: not for speeds)
cargo bench --bench reference --features counters -- --scenario conveyor-line
```

## Design pillars

**Performance** is the first thing to weigh in design trade-offs: crabsim exists to simulate long periods as fast as possible. It is a guideline and doesn't automatically win. Every significant design states its performance cost. Results stay correct, and the same seed gives the same result.

- **Measure:** the benchmark (`benches/reference.rs`) tracks events per second, simulated time per wall second and peak memory. Every performance trade-off made, and every idea that could make crabsim faster, goes into `docs/design/performance-trade-offs.md` in the same commit, with what it costs, measured how, and who decided. Changes to the per-event path show before and after numbers. Optimise against a measurement, except for decisions that are expensive to undo, which get settled up front. The current baseline and profile are in `docs/design/first-profile.md`. The Rust version is pinned in `rust-toolchain.toml`, so changing it means a new baseline.
- **Memory** stays flat as simulated length grows, unless the user asked for recording, or gave a Buffer no limit and fills it faster than it empties (ADR 0019).
- **Headless runs** are plain simulation runs. Live sessions, views and animation are optional layers that cost nothing when absent.

**AI-native** comes second: anything a person can do with crabsim, an AI agent can do too, through the same operations: build a model, run it, read the results, manage models. No feature exists only behind a mouse. Like performance, it is a guideline that can be overruled case by case with real reasoning. See ADR 0007.

- **One operation catalogue:** every capability is an operation with typed input, typed output and a description, offered to agents through front-ends. The MCP server is the first, and the chat in crabsim's window hosts existing agents over the Agent Client Protocol, its agent using the same catalogue through `crabsim-mcp` (ADR 0031).
- **Models are readable text,** changed only through operations: in the UI, the CLI or an agent's harness. One editor changes a model file at a time: an agent claims it, saying its goal and what it's doing, and is refused if someone holds it. The user controls the claims, which is the pillar's first deliberate exception: agents can't over MCP (ADR 0011, ADR 0013).
- **Every attribute can change during a run,** as an intervention, so a person or agent can experiment with a running model (ADR 0008).
- **Agents act from outside a simulation run,** as a user does. AI decisions inside a run are a possible later opt-in that keeps runs reproducible through a decision log. See `docs/design/ai-decisions-in-runs.md`.

The design already agreed for this, including what isn't built yet, is in `docs/agents/handoff.md`. Each crate's own `CLAUDE.md` describes what is built today.

## Architecture

This is a Rust discrete-event material-flow simulator: the engine is a library (`src/`) at the root of a Cargo workspace, with member crates for model files (`model/`, `crabsim-model`), the operation catalogue (`catalogue/`, `crabsim-catalogue`), the headless CLI (`cli/`, `crabsim-cli`, binary `crabsim`), the MCP server (`mcp/`, `crabsim-mcp`), the UI (`ui/`, `crabsim-ui`, a Bevy program around the window itself, `ui/window/`, `crabsim-window`, which has no Bevy so that tests can open and use it, ADR 0050) with its reader of DXF drawings (`ui/dxf/`, `crabsim-dxf`) and what a view from above draws (`ui/top-view/`, `crabsim-top-view`), both of which the catalogue uses too, the host for user code (`code-host/`, `crabsim-code`, with wasmtime), the bindings user code is written with (`guest/`, `crabsim-guest`) and the chat (`chat/`, `crabsim-chat`). The UI, its window and the MCP server aren't default members, so `cargo test` and `cargo bench` at the root never build Bevy or tokio; the chat, the DXF reader and the view from above are, since they bring neither. The engine depends on none of them (ADR 0009). `code-examples/` and `code-host/tests/modules/` hold code modules, each its own workspace, built for `wasm32-unknown-unknown`, which `rust-toolchain.toml` installs.

### Borders

The code falls into four borders, each with folders of its own and a pillar it guards. Each crate describes itself in a `CLAUDE.md` in its folder, which Claude Code loads when you work on files there. Before changing a crate, read its file, also when a change crosses into another border.

| Border | Folders | Guards | Described in |
|---|---|---|---|
| Engine | `src/`, `tests/`, `benches/`, and user code: `code-host/`, `guest/`, `code-examples/` | Performance: events per second, flat memory, the same seed giving the same result | `src/CLAUDE.md`, `code-host/CLAUDE.md`, `guest/CLAUDE.md` |
| Modelling language | `model/`, `models/` | Readable models: files and lines a person and an agent both write right | `model/CLAUDE.md` |
| Agent interface | `catalogue/`, `mcp/`, `cli/`, `chat/` | AI-native: every capability an operation, the tool list and context within budget | `catalogue/CLAUDE.md`, `mcp/CLAUDE.md`, `cli/CLAUDE.md`, `chat/CLAUDE.md` |
| Frontend | `ui/` | The user's experience: a window a person finds their way around | `ui/CLAUDE.md`, `ui/window/CLAUDE.md` |

How they call each other: the front-ends (the window, the CLI, the MCP server and the chat) reach models, runs and results only through the catalogue (`Catalogue::call`), except that the window runs live sessions on the engine directly (`LiveSession`, `Picture`). The catalogue reads and changes model files through `crabsim-model` and runs them on the engine. `crabsim-model` builds the engine's `ModelDescription` and loads code modules through `crabsim-code`, which implements the engine's `Hooks` trait. The engine depends on none of them (ADR 0009).

## Specialist agents

Each border has an agent of its own in `.claude/agents/`, and so does the architect over them: `architect`, `frontend`, `agent-interface`, `modelling-language` and `engine`. Each keeps a memory in `.claude/agent-memory/<name>/MEMORY.md`, kept in git: a Direction that only Marcus changes, the decisions settled about its field, and the lessons its sessions learned, written in the same PR as the work that taught them. A session told to work as one of them reads its definition and its memory first.

The architect also owns `user-tests/`, where an agent plays a first-time user who only sees the window (ADR 0042). `simulated-user` in `.claude/agents/` is that agent, not a specialist: it is started only in a round of user tests that Marcus asked for, as `user-tests/CLAUDE.md` says.

**Crossing a border.** When a change touches the folders of a border other than the session's own, by the table above, that border's agent reviews it. This rule is an instruction to use subagents:

1. Start that border's agent as a subagent (the Agent tool, with its name as the type), giving it only the diff in its folders and what the change is for.
2. It answers approve, or object with reasons, and may add a lesson to its own memory in the same PR.
3. On an objection, change the work and ask it once more. If it objects a second time, stop and ask Marcus for a session.

Mechanical follow-ons of a change inside the session's own border, such as call sites fixed after a rename, need no review. List them in the PR instead.

## Wiki sync

Two ways to keep the wiki in sync with the source:

**Automatic (post-commit)**: `.githooks/post-commit` calls `claude` non-interactively after every commit that touches `src/`. Requires one-time setup:
```bash
git config core.hooksPath .githooks
```

**Manual**: type `/update-wiki` in Claude Code at any time. Checks both uncommitted changes and the last commit.

Both use `git diff` to detect changed `.rs` files and update only the affected wiki pages and their `_ai/` summaries.

## Wiki

Deep-context pages live in `wiki/`. Pull these in with `@` when working on a specific area:

| Topic | AI context file |
|---|---|
| Full project context | `@wiki/_ai/all.md` |
| Blocked/retry mechanics | `@wiki/_ai/concepts/blocked-retry.md` |
| Event scheduling & FIFO | `@wiki/_ai/architecture/simulation-run.md` |
| Station/source/drain internals | `@wiki/_ai/architecture/material-flow-objects.md` |
| Conveyors, cross conveyors and Receiving | `@wiki/_ai/architecture/conveyors.md` |
| Adding a new object type | `@wiki/_ai/guides/adding-a-new-object-type.md` |
| Test patterns | `@wiki/_ai/guides/writing-tests.md` |
| Live session and UI | `@wiki/_ai/architecture/live-session-and-ui.md` |

## Agent skills

### Issue tracker

Issues live in GitHub Issues (MarcHoff94/crabsim), managed with the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Uses the five default labels: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
