---
title: Configuration Flags (AI context)
for: reference/configuration-flags.md
section: reference
---

## Facts
- CLI (`cli/src/main.rs`): `--model <FILE>` (required without a subcommand), `--seed <N>` (default 0), `--length <TIME>` (default `1d`, any time form), `--deterministic`, `--code-log <FILE>`; subcommands take `--file <FILE>`, the crabsim file (`new <FILE> [--from <FOLDER>]` makes one), `call` and changing ones `--agent <NAME>`
- MCP server: `--file <FILE>` (required), `--edit-timeout <TIME>` (default `10:00`), `--agent <NAME>`, `--profile <NAME>` (default `crabsim`), `--operations <NAMES>`
- UI: `[FILE]`, a crabsim file (without one, a start screen), `--agent "<COMMAND>"`, `--mcp <FILE>`, `--chat-log <FILE>`
- `RUST_LOG` controls `env_logger`; per-event `info` logging is slow; `CRABSIM_HOME` moves crabsim's home (libraries, agents, Rust, settings, work folders)
- Profiles: `dev` (deps optimised), `release` (thin LTO, 1 codegen unit, `panic = unwind` for `LiveSession`), `ui` (release without LTO)
- Rust version pinned in `rust-toolchain.toml`
- `SessionSettings`: `buffer_instants` 100,000; `buffer_bytes` 64 MB; `checkpoint_spacing` 100,000 events; `checkpoint_budget_bytes` 256 MB; `time_mode` Continuous; `reset_keeps_changes` off
- A session starts halted at speed 1; the UI uses 60x

## Code locations
- `cli/src/main.rs`, `mcp/src/main.rs`, `ui/src/main.rs`, `src/live_session.rs`, `Cargo.toml`
