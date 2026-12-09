---
name: scripted-models
description: How to build or change a large crabsim model with a script rather than by hand, through your drafts folder, and how to use crabsim's CLI in your shell. Use it when a model or a batch of changes is too big to write into a tool call.
---

# Scripted models

A large model, or a long batch of changes, costs context every time you read it or send it. Write it with a script instead, and let crabsim load it from a file.

## Your drafts folder

Every agent has its own drafts folder in the models folder, `.crabsim/drafts/<your name>/`, your name being the one your claims show; crabsim's instructions give its path. Save there what your script writes, then load it:

- a whole model with `write_model`'s `file`;
- a batch of changes with `edit_model`'s `file`, a JSON list of changes;
- command lines with `run_commands`'s `file`.

crabsim removes the file once the model is written and keeps it when it refuses, so you can fix it and try again. A whole model written without `expectations`, `requests` and `stages` keeps the file's own, so a script needn't carry what the user agreed. Each instance keeps its random numbers by its name.

Read the model file format first (`.crabsim/format/index.md` and the topic you need), and `syntax` for lines such as rules and expectations, so the script writes what crabsim reads.

## Run in this models folder

Run experiments with `start_run` in this models folder, never in a scratch copy, so the user sees them and their results stay in the results store. Compare runs with `compare_runs` and read them with `run_results` or `query_results`.

## crabsim's CLI

The `crabsim` CLI in your shell acts as you where crabsim knows your shell, such as in crabsim's chat or in Claude Code. Elsewhere give it `call --agent <your name>`, such as `crabsim call --models . --agent claude-code get_status '{"path": "line.json"}'`. `crabsim operations` lists the operations.
