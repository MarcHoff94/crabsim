---
name: scripted-models
description: How to build or change a large crabsim model with a script rather than by hand, through your drafts folder, how to write its user code so runs stay fast, and how to use crabsim's CLI in your shell. Use it when a model or a batch of changes is too big to write into a tool call, or when you write a model's code.
---

# Scripted models

A large model, or a long batch of changes, costs context every time you read it or send it. Write it with a script instead, and let crabsim load it from a file.

## Your drafts folder

Every agent has its own drafts folder in the models folder, `.crabsim/drafts/<your name>/`, your name being the one your claims show; crabsim's instructions give its path. Save there what your script writes, then load it:

- a whole model with `write_model`'s `file`;
- a long list for a change operation with its `file`, such as `add_instances`' instances or `connect`'s connections, a JSON list;
- command lines with `run_commands`'s `file`.

crabsim removes the file once the model is written and keeps it when it refuses, so you can fix it and try again. A whole model written without `expectations`, `requests` and `scenarios` keeps the file's own, so a script needn't carry what the user agreed. Each instance keeps its random numbers by its name.

Read the model file format first (`.crabsim/format/index.md` and the topic you need), and `syntax` for lines such as rules and expectations, so the script writes what crabsim reads. Every attribute has one type (`syntax types`), and one value of the wrong type refuses the whole batch, each such value named, so have the script write a time as text (`"90s"`) and a share as a percentage (`"97%"`).

## Run in this models folder

Run experiments with `start_run` in this models folder, never in a scratch copy, so the user sees them and their results stay in the results store. Call `validate_model` with the model's `path` after your script's last change: a run needs it, or `quick: true` for a try of one observation. A variant in `variants` is a label and `commands`, the same lines `run_commands` takes. Compare runs with `compare_runs` and read them with `run_results` or `query_results`.

## User code that stays fast

A hook runs at every MU, distribution or timer it is on, millions of times in a long run, so how you write it decides how long the user waits. Read `.crabsim/format/code.md` first.

- **Find objects once.** Give them as `Object` parameters in `with`, or find each by name once and keep it in the module's state. Never build names with `format!` and `find` them on every call.
- **React, don't poll.** Act in the hook where the change happens: on entry, on exit or in a distribution. To react to a station failing or a buffer filling, give the object an `on_change` row on that attribute, such as `failed` (called only at failures and repairs) or `mus`, whose function gets the old and new value. Calling yourself back with a timer every second to look is 2.6 million calls in 30 days, and can take most of the run. Keep timers for what happens at a time of its own, such as a shift.
- **Look after a run.** get_performance gives each function's calls and cost against the engine's, and run_results' findings name a timer that fires often for the model's events. If code takes much of the run, make it cheaper before running longer.

## crabsim's CLI

The `crabsim` CLI in your shell acts as you where crabsim knows your shell, such as in crabsim's chat or in Claude Code. Elsewhere give it `call --agent <your name>`, such as `crabsim call --models . --agent claude-code get_status '{"path": "line.json"}'`. `crabsim operations` lists the operations.
