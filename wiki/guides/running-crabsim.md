---
title: Running crabsim
section: guides
related:
  - configuration-flags
  - live-session-and-ui
---

# Running crabsim

There are four ways to run a model: the headless CLI, experiments in a crabsim file through the CLI or the MCP server, the UI, and a `SimulationRun` in your own code. The CLI and the UI run model files; `src/demo.rs` holds the demo in code for the engine's tests and the benchmark, and `models/demo.json` is the same model as a file.

## Headless CLI

Runs the model file `--model` names, with a seed (0 by default) for a simulated length (a day by default), then prints each object's statistics, each Drain's throughput and mean lead time, each conveyor's and cross conveyor's own line, each expectation's verdict, and how many events it ran in how long.

```bash
cargo run --release --bin crabsim -- --model models/demo.json
cargo run --release --bin crabsim -- --model models/demo.json --seed 7 --length 365d
cargo run --release --bin crabsim -- --model models/demo.json --length 8:00:00 --deterministic
```

`--deterministic` runs it without randomness (no failures). `--scenario <name>` runs it in a scenario of the model (ADR 0043), with its length and changed values, and judges the expectations that count there. A model with user code runs with the modules in the `code/` folder beside it, and `--code-log <file>` writes the lines the code logs.

An invalid model file prints every problem in it, one per line with where it is, and runs nothing. `models/demo.json` is the demo model as a file, and `docs/design/model-file.md` describes the format.

`--length` is a time in any form crabsim reads: `300s`, `5min`, `8h`, `30d`, `90` for seconds, `1:30`, `8:00:00` or `30d 12:00:00`. The same seed always gives the same statistics. A run error still prints the statistics up to it, then exits with failure. Build in release for long lengths: a debug build is about ten times slower.

## Experiments in a crabsim file

A crabsim file holds a project whole: its models, their history, code, libraries, layouts and results (ADR 0049). `new` makes one, empty or, with `--from`, of a folder of model files, which stays as it is. With `--file` the CLI runs experiments of several observations in parallel and keeps their results in the file, where the window and an agent through the MCP server read the same ones.

```bash
cargo run --release --bin crabsim -- new demo.crabsim --from models
cargo run --release --bin crabsim -- run --file demo.crabsim --model demo.json --length 30d --warm-up 1d --observations 10 --label baseline
cargo run --release --bin crabsim -- runs --file demo.crabsim
cargo run --release --bin crabsim -- results --file demo.crabsim run-1 --class Station
cargo run --release --bin crabsim -- query --file demo.crabsim "SELECT id, label, state FROM runs"
```

Each observation's seed is printed with its results, and `crabsim --model <file> --seed <that seed>` reruns it alone. More subcommands work on the file: `status`, `answer` and `check` for where a model stands and its requests, `edit`, `attributes`, `history`, `undo` and `redo`, `editors`, `compare`, `figures`, `syntax`, `describe`, `validate`, `graph` and `export`, and for the file itself `saving`, `save`, `discard`, `copy`, `share`, `size`, `make-smaller`, `readable-folder` and `unseen`. `crabsim operations` lists every operation, and `crabsim call --file <file> [--agent <name>] <operation> '<json>'` runs any one, as the user or as that agent. See [Operation Catalogue](../architecture/operation-catalogue.md).

`--models <folder>`, which these commands took before crabsim files, is refused with the command that makes a crabsim file of that folder.

## MCP server

```bash
cargo build --release -p crabsim-mcp
```

Then point a harness at `target/release/crabsim-mcp` with `--file <file>`, over stdio. Every operation but the user's own is a tool. Nothing at the root rebuilds it, so rebuild it after pulling: a stale one warns in its instructions and on stderr.

## UI

```bash
cargo run -p crabsim-ui --profile ui -- "Seat line.crabsim"
```

It opens the crabsim file named. Without one it shows a start screen: new, open, a models folder to make a crabsim file of, the files last open, and the demo. Its chat starts the agent chosen from the ACP registry, or one given with `--agent "<command>"`, and `--chat-log <file>` records the session. The `ui` profile is optimised without LTO, so it rebuilds in seconds. The first build compiles Bevy and takes several minutes. See [Live Session & UI](../architecture/live-session-and-ui.md) for what it shows.

## In your own code

```rust
let model = crabsim_model::load(&std::fs::read_to_string("models/demo.json")?).expect("a valid model");
let mut run = model.to_description().build(seed);   // or crabsim::demo::model().build(seed)
// a model with user code: model.to_description_in(folder, options)? builds it with its code from folder/code
run.init()?;
run.advance_to(SimTime::from_secs(86_400)).map_err(|failure| failure.error)?;
let state = run.state();   // each object's ObjectState and statistics
```

Turn on recording (`run.set_recording(Recording::ALL)`) to get occurrences back from each advance. A headless run records nothing by default.

## Logging

The engine logs every event at `info` level through `env_logger`, which the CLI starts. Set `RUST_LOG` to see it, but only for short runs: the demo model logs about 42,000 events a simulated day, and 15.5 million a year.

| Value | Effect |
|---|---|
| `info` | Every event, MU moves and exits |
| `debug` | Also each refused successor |
| `crabsim=debug` | The same, for this crate only |

The UI filters this logging out, because Bevy's logger would otherwise print it.

## Benchmark

```bash
cargo bench --bench reference
```

About five minutes. It runs a copy of the demo model and 429 copies side by side (6,006 objects), the buffered line, the conveyor line, the cross line and a Buffer holding about 50,000 MUs, and reports events per second, simulated time per wall second and peak memory. `-- --scenario <name> --reps <n>` runs one scenario. The baseline is in `docs/design/first-profile.md`.
