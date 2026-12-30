---
title: Running crabsim (AI context)
for: guides/running-crabsim.md
section: guides
---

## Facts
- CLI: `cargo run --release --bin crabsim -- --model models/demo.json --seed 7 --length 365d` runs a model file headless and prints per-object statistics, Drain throughput and lead time, conveyors' lines, expectations' verdicts, events and wall time; `--model` is required
- `--length` takes a time in any form crabsim reads (`300s`, `5min`, `8h`, `30d`, `90`, `1:30`, `8:00:00`, `30d 12:00:00`); defaults: seed 0, length `1d`; `--deterministic` runs without failures; `--code-log` for user code's lines
- Crabsim file: `crabsim new demo.crabsim --from models` makes one of a folder, which stays as it is, `crabsim new <file>` an empty one; `saving`, `save`, `discard`, `copy`, `share`, `size`, `make-smaller`, `readable-folder`, `unseen` work on it
- Experiments: `crabsim run --file <file> --model line.json --length 30d --observations 10`, then `runs`, `results <run>`, `query "<sql>"`; also `status`, `answer`, `check`, `edit`, `history`, `undo`, `editors`, `compare`, `describe`, `validate`, `graph`, `export`; `crabsim operations` and `crabsim call --file <file> [--agent <name>] <op> '<json>'`
- MCP server: `cargo build --release -p crabsim-mcp`, run as `crabsim-mcp --file <file>` over stdio; rebuild after pulling
- UI: `cargo run -p crabsim-ui --profile ui -- "Seat line.crabsim"` (first build several minutes), without a file the start screen; `--agent` and `--chat-log` for the chat
- In code: `crabsim_model::load(text)?.to_description().build(seed)` or `demo::model().build(seed)`, `init`, `advance_to`, `state`; `set_recording(Recording::ALL)` for occurrences
- Benchmark: `cargo bench --bench reference` (about five minutes; demo, 6,006 objects, buffered, conveyor and cross lines, crowded buffer; `-- --scenario <name> --reps <n>`)
- `RUST_LOG=info` logs every event (about 42,000 a simulated day for the demo)

## Pitfalls
- Debug builds are about 10x slower; use release for long lengths
- A run error still prints statistics, then exits with failure
- `--models <folder>`, from before crabsim files, is refused with the command that makes a crabsim file of it; the UI begins with the dialog that does

## Code locations
- CLI — `cli/src/main.rs`; MCP server — `mcp/src/main.rs`; catalogue — `catalogue/`; model files — `model/`, `models/demo.json`; demo — `src/demo.rs`; benchmark — `benches/reference.rs`
