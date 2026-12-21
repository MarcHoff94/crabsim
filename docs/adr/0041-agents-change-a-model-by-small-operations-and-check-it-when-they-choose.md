# Agents change a model by small operations and check it when they choose

`edit_model` goes. It took one batch of 28 kinds of change, tagged by a `change` field and applied all or nothing, so an agent had to write a whole small language right in one call. In its place come **small operations, one per action**: `add_instances`, `connect`, `set_class_values` and so on. Each takes a list of the same kind of thing, has a flat schema whose fields it explains itself, and saves what it did even if the model is invalid afterwards. The agent checks the model with `validate_model` when it chooses, and must have passed it before an experiment, a stage check or a study, except for a quick run of its own. The `edit_library` that ADR 0040 planned is never built: the class operations take a library draft as their place.

We decided it with the owner on 2026-12-21, in a grilling session of three rounds (17 questions) run by the agent-interface specialist on issue 334, before `edit_library` was built. The owner's stance from the libraries round: "no god tool, each tool concise with one purpose". The round first settled on a few batch operations, one per purpose. The owner then reopened it: with batches "an agent has to one shot the entire tool call instead of just doing smaller easier steps. This might hinder especially smaller models from using crabsim properly. I'm just worried that we create an entire language for one tool."

What we measured before deciding: `edit_model` was 9.8 KB of the 74.5 KB tool list, the largest tool and just under the 10 KB any one may take, and the list was exactly at its budget (#284). The four trial recordings held 37 `edit_model` batches, a median of 7 changes and at most 230 (a battery line rebuilt at once). 33 stayed within one purpose. 4 mixed classes with instances, always classes first, and 1 a class value with a request.

## Decision

### One operation per action

Each operation does one action on one kind of thing and takes a list of them, so building a line is a handful of calls, not one per instance: the battery rebuild becomes about five (remove 57 instances, add 5 classes, set their values, add 79 instances, connect 83 pairs). Its input is flat, each field described in its own schema, with no `change` tag and no format topic to read first.

- **Layout,** what the canvas and an object window change: `add_instances`, `remove_instances`, `rename_instance`, `move_instances`, `change_class`, `set_instance_values`, `connect`, `disconnect`, `set_connection`.
- **Classes,** what the Libraries panel and a class window change, classes and MU classes alike: `add_classes`, `remove_classes`, `rename_class`, `set_parent`, `set_class_values`, `add_folder`, `move_to_folder`. Each takes a **place**: the model, by default, or the agent's draft of a library the model uses (ADR 0040), so it is one operation for the same action in two places, as `write_code` and `edit_code` are. A published library version is never edited.
- **Requests,** how an agent proposes what the system must and may not do: `add_request`, `revise_request`, `withdraw_request`, `add_draft`, `set_draft`, `remove_draft` and `set_stage_settings`.
- **Values go by their target.** `set_instance_values` and `set_class_values` each take a list of `{name, attribute, value}`, `value: null` restoring inheritance. A class's values belong to the classes, an instance's to the layout, as the class window and the object window split them.
- **The model's description** is set with the layout.

The exact names, fields and which operation duplicating an instance or class and the model's own description fall to are settled in the build spec, keeping one action per operation.

### Agreed lines are an opt-in group

Only the user adds, changes and removes agreed expectations. These become `add_expectations`, `set_expectation` and `remove_expectations`, a group of operations that is out of an agent's tool list by default and that the user can give an agent through its profile (`tools: crabsim: [...]`, ADR 0035), where an agent so given acts for the user. The window and the CLI use them as the user. `set_stream`, which ends an instance's pairing with every earlier run, becomes an operation of the user's alone, outside that group, since it isn't about agreeing.

### A model may be invalid between calls

- **Each call saves what it did,** whatever the model's problems afterwards, as `write_model` already saves a model with problems. A change that can't apply at all, such as connecting an instance that doesn't exist, is refused with every such item named, and changes nothing.
- **Its answer is short:** what changed, the new `file_hash`, what went with what was removed, and `valid` with a count of `problems`. The problems themselves come from `validate_model`, which the agent calls when it chooses.
- **Before an experiment, a check or a study, the model must have passed `validate_model`** since its last change. `start_run`, `check_stage` and a study's runs refuse an agent's model otherwise, naming `validate_model`. The window and the CLI validate for the user as they start, without asking.
- **A quick run is the agent's own test.** `start_run` with `quick: true` needs no `validate_model` first. It still refuses a model that can't be built, with its problems, runs one observation unless told otherwise, and is marked as quick in the results store and the Runs list.
- **Releasing an invalid model is allowed** and says it is invalid. Verification starts by itself only once the model is valid. The window shows the user its problems, and undo takes it back step by step.

### What stays and what goes

- **`edit_model` goes,** with no alias. The window, the CLI and macros call the new operations.
- **`edit_library` is never built** (ADR 0040, amended below).
- **`run_commands` stays,** one line of the command language, which may cross every purpose, as the user types it and macros run it. It makes the same changes as the small operations and is one step in the history.
- **`write_model` stays** for a whole text.
- **Variants take commands only.** `start_run`'s `variants` take `run_commands` lines, such as `set Buffer 1.capacity 8`, no longer `edit_model` changes.
- **Every other rule holds for each call:** the claim, `expected_hash`, the `model_changed` refusal, the guard on agreed lines, renaming carried into rules and expectations, streams kept, the drafts folder's `file` in place of a list.

## Considered Options

- **Keep `edit_model` and add a second broad `edit_library`.** Fewest tools, but two god tools, against the owner's stance, and the list was already at its budget.
- **A few batch operations, one per purpose** (layout, classes, requests), all or nothing. The round's first answer: it kept one call for a whole change and cost about what `edit_model` did. The owner reopened it: each would still be a language of tagged changes to write right in one go, hard for smaller models.
- **One operation per single change, without lists.** Simplest schemas, but a line of 79 instances would be 79 calls, each costing a round trip and context.
- **Several MCP servers,** one per purpose, each with an operation per change. A harness could load one and leave the rest, but agent profiles already choose operations one by one, and each server would be a process of its own for one models folder that the user and crabsim's chat would have to configure.
- **Transactions** (begin, changes, commit) to keep all or nothing across small calls. State held in the server between calls, and more ways to go wrong, when letting the model be invalid between calls and checking it on purpose does the same job.
- **Edits answering with every problem,** as `edit_model` refusals did. The owner preferred the agent to decide when to check, so answers stay small.
- **Runs checking for themselves,** as `start_run` did. The owner wanted the agent to look at its model before it experiments, with a quick run for its own tests.

## Consequences

- **More, smaller tools.** About 23 operations replace `edit_model`, at an estimated 12 to 15 KB against its 9.8 KB, partly paid back by the user-only kinds and `edit_library` no longer in the list. The owner accepted a larger list: the build measures it with `the_tool_lists_size`, raises `WHOLE_LIST_BUDGET` by what it measures, and #284 keeps tracking it. Harnesses that load tools on demand, as Claude Code does, load only those an agent uses.
- **Invalid model files on disk become ordinary.** Every operation that reads a model file, and the window, must cope with one: those that need a valid model refuse it with its problems, as `start_run` does today, and the rest work on what they can, as `describe_model` does. The build spec lists them.
- **The history has more, smaller steps,** one per call. `run_commands` and the window's own actions group theirs into one step as they do now.
- **The model file format's `changes` topic** gives way to the operations' own schemas. The format document, the defaults' skills and first message, `catalogue/CLAUDE.md` and the CLI's help name the new operations.
- **A validated mark per file.** crabsim keeps, per model file, the hash `validate_model` last passed, so runs and checks know whether it passed since the last change. "Validated" stays the stage's name (ADR 0030): the mark is that the model passed `validate_model`, not that it reached the validated stage.
- **Agent interface only, with followers.** The operations, the store's quick mark and the validation mark are the agent interface's. The window changes its calls (frontend). Nothing in the engine or the model file format changes, except that the modelling-language border reviews the format document's rewrite.

## Amends ADR 0040

ADR 0040 planned `edit_library` for a library draft and rejected letting existing operations take a library as their place, because each would grow broader. With one operation per action, the class operations stay narrow, so they take the place and `edit_library` is never built. A library draft's dependencies change by a request, as a model's `libraries` do.
