# User tests

An agent plays a person who has never used crabsim, tries to reach a goal through the window alone, and reports every hurdle (ADR 0042, spec issue 372). The architect owns this folder, so that whoever builds the window doesn't also set its test. Nothing in crabsim's crates knows about it.

**A round runs only when Marcus asked for it or said yes to it.** Each one costs usage.

## What is here

- `round.sh` — prepares and leads a round on a cloud machine: `prepare` (installs, builds the window and the command line, copies what the round uses to `/opt/user-test`), `lock` (deletes the checkout, hides the project's shared folder, checks that no source is left), `start <task>` (makes a crabsim file of the task's `models/`, or an empty one, and opens the window on it, so the simulated user never sees the start screen, whose dialogs for files this machine lacks), `stop`, `unlock`. Run it from `/opt/user-test` after `prepare`, since `lock` deletes this copy.
- `window.py` — operates the window for the simulated user, who writes `do/1.json` and reads `seen/1.png`. Keeps the record (`run.jsonl` and the bare pictures) and the limits: asked after 25 actions without progress, stopped after 30 or 150 in all.
- `tests/` — `python3 -m unittest discover user-tests/tests`, about 20 seconds. They operate an xterm on a screen of their own. Not in CI, which has no screen.
- The simulated user's definition is `.claude/agents/simulated-user.md`. The actions it describes and those `window.py` knows must stay the same.

## Why the source is deleted

A project thread's Claude runs outside the cloud machine: it starts no server for an agent, and picks up an agent's definition only when the thread starts (tried on 2026-12-22). So the simulated user can't be given tools of our own. It gets Claude Code's Read and Write and nothing else, which could read any file, so the source must not be there while it plays. It has no shell and no web access to fetch it again.

- Lead a round in a thread of its own, started after the definition was merged.
- Don't print source, ADRs or a task's right answer before `lock`: command outputs are kept in files under `/tmp`. `lock` finds and names them.
- `lock` leaves the simulated user's definition in place, since Claude Code watches that folder.
- The right answers (`tasks/*/answer.md`) go with the checkout. Read them after `unlock`.
