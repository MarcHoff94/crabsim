---
title: Writing Tests (AI context)
for: guides/writing-tests.md
section: guides
---

## Facts
- `tests/simulation_run.rs`: run behaviour via Init, advance, Reset, occurrences, state; helpers `secs`, `no_failures`, `station`, `preloaded_station`, `recorded`, `exit_ids`, `exit_times`, `statistics_of`
- `tests/live_session.rs`: commands and outputs with `FakeClock` and `sync`; Picture checked against the run
- `model/tests/model_file.rs`: model files, text in, a model, problems or a run out
- `cli/tests/cli.rs`: the binary end to end
- Unit tests in `src/`: failures part way through an event (`RecordsThenFails`), session buffer limit and thinning
- One file per feature beside it in `tests/` (buffer, station_capacity, conveyor, cross_conveyor, work_plans, distribution, rules, time_rules, watches, decisions, figures, measuring_periods, hooks)
- `model/tests/` (rules, expectations, requests, bounds, overlaps, code, schema drift); `catalogue/tests/` (operations as JSON on temporary crabsim files, `for_tests` to put a file into one as it is, `Setup::new` user / `Setup::agent`); `code-host/tests/wasm.rs`; `chat/tests/` (replayed ACP recordings); `mcp/tests/stdio.rs`
- `ui/window/tests/`: view state against a real session and workspace against a real catalogue, no window
- Build models through `ModelDescription`; `availability = 1.0` unless testing failures; `Recording::ALL` to read occurrences

## Invariants
- Check every test can fail by breaking the code on purpose
- Every new field gets a reset test
- No speed or timing assertions
- Refactors of scheduling must keep every occurrence identical (hash against master)

## Code locations
- `tests/simulation_run.rs`, `tests/live_session.rs`, `model/tests/model_file.rs`, `cli/tests/cli.rs`
- Long run: `cargo test --release --test simulation_run -- --ignored --nocapture the_demo_model`
