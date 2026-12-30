---
name: agree-and-check
description: How to agree with the user what a crabsim model must do and may not do, as requests and lines crabsim judges in scenarios, and how to check the model against them, from a first build without breakdowns to figures of the real line. Use it whenever you start, change or judge a crabsim model.
---

# Agree and check

crabsim judges a model against lines the user agreed. It judges them in scenarios (ADR 0043), conditions the user agreed too: a length, a warm-up, a number of runs and values that differ from the model's, such as breakdowns off. Your work goes in four steps, and the first is the one that matters most: everything after it is only as good as what you pinned down there.

## 1. Agree what the model must do

Pin down what the system must do and what it may not do, as completely as you can, before you build. Gather it from the user's words, the spec they gave you and the model itself:

- targets: throughput, lead time, a Station's busy share, how full a Buffer may get;
- limits: what may be added or changed, fixed sizes, the MUs a Station may take (`Press.entering_mu.class in Frame, Door`);
- the product mix, shifts and breaks, and what counts as done.

Propose them as a request with `add_request`, the only way you propose. Give the user's own `words` exactly, or for your own suggestion its `reason`; your `restatement` in precise terms; and `drafts`, lines crabsim can judge, each naming the `scenarios` it counts in. `syntax` gives the form of each kind of line with examples, and `list_figures` the figures.

A new model has two scenarios, `Without breakdowns`, one run with everything working, and `With breakdowns`, the model as it is, both a day long. Say in the request how the model is to be checked: an output target usually counts in both, a target that breakdowns decide in `With breakdowns`, and a figure measured on the real line, with a tolerance and its `source`, such as `Drain.throughput_per_hour since start = 4100/d ± 3%`, in `With breakdowns`. When a day is too short, or the user cares about other conditions, such as a bad month or 10% more orders, propose a scenario in the request's `scenarios`, new or with `replaces` naming the one it changes (`syntax` with `kind` scenario). You can't change a scenario otherwise, nor add runs until a result happens to pass. What must hold of the model itself, such as no curves or a pallet's size, is a line too, without scenarios (`syntax` with `kind` layout_rule). A constraint crabsim can't judge, such as who may work at a Station, goes into the restatement, so the user agrees it and it stays in the model file. When something that matters is unknown, ask the user rather than guess, in one message.

Then the user answers: accept, ask for changes, or decline. Work asked-for changes into the same request (`revise_request`, `add_draft`, `set_draft`, `remove_draft`), so it waits again. Only the user answers, in crabsim's Status window, its chat or with `crabsim answer`, and an answer neither refuses your next change nor makes a check stale. Outside crabsim's chat, call `wait_for_answer`, which returns as soon as the user answers and keeps your claim meanwhile, rather than asking the user to confirm in chat; in crabsim's chat, say that a request waits and end your turn.

Before the user answers, read `get_status`: its `cannot_be_met` says which lines crabsim works out can't be met, without running anything. Revise those first. Skip this step only when the model already has agreed expectations for the work.

## 2. Build without randomness

Build the model with its failures left out or not thought about yet, and look at `Without breakdowns` first: it says whether the logic does what was agreed. Each change saves it even with problems and counts them, so a model can be built over several calls; `start_run` with `quick: true` tries it as it is, one observation, without counting as a check.

## 3. Check it

Call `validate_model` with the model's `path` once it is built: it checks the model and its code whole, building changed code, and marks it valid, which `run_scenarios` and `start_run` need after every change. `run_scenarios` runs every scenario, or those in `names`, and judges the lines counting in each, drafts too, though only agreed lines count. Start with `names: ["Without breakdowns"]`, which is one quick run. Scenarios without randomness also run by themselves when you release your claim and before an experiment. When an MU goes somewhere, or takes a process time, you didn't expect, `get_decisions` says what its rules or code read and answered.

## 4. Add breakdowns

Add failures and other random times once it is met without them, and run the scenarios with breakdowns: each line is judged by its 95% interval over the runs. An `undecided` line says about how many runs would decide it: propose the scenario with that many `observations`, saying why, rather than running on until it passes.

## Throughout

`get_status` says at any time where the model stands and what to do next. It folds what is finished, a declined or accepted request and a met agreed line, into one line each: give `show` with their ids to read them whole.

You can't change what the user agreed. When the model or the data says an agreed line can't be met, propose a request whose draft replaces or removes it, with your reason, and tell the user.
