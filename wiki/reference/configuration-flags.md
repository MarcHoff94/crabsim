---
title: Configuration Flags
section: reference
related:
  - running-crabsim
  - live-session-and-ui
---

# Configuration Flags

## CLI

Parsed by `clap` in `cli/src/main.rs`. Without a subcommand it runs one model file and prints its statistics:

| Flag | Default | Effect |
|---|---|---|
| `--model <FILE>` | required | A model file to run. An invalid one prints every problem and runs nothing |
| `--seed <N>` | `0` | Seed for the run's random numbers. The same seed gives the same results |
| `--length <TIME>` | `1d` | Simulated length, as any time crabsim reads: `300s`, `5min`, `8h`, `30d`, `90` (seconds), `1:30`, `8:00:00`, `30d 12:00:00`. Anything else is refused |
| `--deterministic` | off | Runs without randomness: no object fails (ADR 0030) |
| `--scenario` | none | Runs in a scenario of the model, with its length, warm-up and changed values, and judges the expectations that count there (ADR 0043) |
| `--code-log <FILE>` | none | Writes the lines the model's code logs to this file |

Its subcommands (`run`, `runs`, `results`, `status`, `check`, `call` and the rest) take `--file <FILE>`, the crabsim file they work on, and `new <FILE> [--from <FOLDER>]` makes one; `crabsim <subcommand> --help` gives each one's flags. `call` and the subcommands that change models take `--agent <NAME>` to act as that agent.

## MCP server

| Flag | Default | Effect |
|---|---|---|
| `--file <FILE>` | required | The crabsim file its operations work on |
| `--edit-timeout <TIME>` | `10:00` | How long an agent's claim on a model file lasts unused |
| `--agent <NAME>` | the harness's own | The name the agent goes by |
| `--profile <NAME>` | `crabsim` | The agent profile whose first message and operations the agent gets (ADR 0035) |
| `--operations <NAMES>` | the profile's | Only these operations, separated by commas |

## UI

| Flag | Default | Effect |
|---|---|---|
| `[FILE]` | none | The crabsim file to open; without one, a start screen offers new, open and recent files. A file a window has already comes to the front |
| `--agent "<COMMAND>"` | the agent chosen in the chat | The agent the chat hosts over ACP, as a command started in the crabsim file's work folder |
| `--mcp <FILE>` | the one built beside the window | The `crabsim-mcp` the chat's agent starts |
| `--chat-log <FILE>` | none | Records the chat's session, which the chat's tests can replay |

`--models <FOLDER>`, from before crabsim files, is refused by the CLI and the MCP server with the command that makes a crabsim file of the folder. The UI begins with the dialog that makes one.

## Environment

| Variable | Effect |
|---|---|
| `RUST_LOG` | `env_logger` level, such as `info`, `debug` or `crabsim=debug`. Per-event logging slows a run down a lot |
| `CRABSIM_HOME` | crabsim's home, else `crabsim` in the local data folder: installed libraries, agents, Rust, settings and each crabsim file's work folder |

## Cargo profiles

| Profile | Use |
|---|---|
| `dev` | Tests. Dependencies are optimised even here, because Bevy is slow without |
| `release` | The CLI and the benchmark: thin LTO and one codegen unit, about 11% faster than the default. `panic` stays `unwind`, because `LiveSession` catches panics |
| `ui` | The UI day to day: release without LTO, so it rebuilds in seconds |

The Rust version is pinned in `rust-toolchain.toml`.

## Live session settings

`SessionSettings`, fixed when a session is created except the time mode and `reset_keeps_changes`, which have commands:

| Setting | Default | Effect |
|---|---|---|
| `buffer_instants` | 100,000 | How many instants the run may compute ahead of what has been released |
| `buffer_bytes` | 64 MB | How much memory what was computed ahead may take. Many things happening at the same time reach it long before the limit on instants |
| `checkpoint_spacing` | 100,000 events | How far apart checkpoints are |
| `checkpoint_budget_bytes` | 256 MB | Memory for checkpoints. Past it, every other one in the older half goes |
| `time_mode` | `Continuous` | Or `Skipping`, where no gap between instants takes longer than a set wall time (`TimeMode::SKIPPING`: 0.25 s) |
| `reset_keeps_changes` | off | Whether Reset keeps changed process times as the new default state |

A session starts halted at speed 1. The UI sets 60 times real time.

## Code references

- `Opts`, `SingleRun` — `cli/src/main.rs`; `Opts` — `mcp/src/main.rs`, `ui/src/main.rs`
- `SessionSettings`, `TimeMode` — `src/live_session.rs`
- Profiles — `Cargo.toml`
