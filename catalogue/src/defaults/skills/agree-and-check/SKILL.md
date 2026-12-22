---
name: agree-and-check
description: How to agree with the user what a crabsim model must do and may not do, as requests and lines crabsim judges, and how to check the model against them, from a deterministic first build to validation against the real line. Use it whenever you start, change or judge a crabsim model.
---

# Agree and check

crabsim judges a model against lines the user agreed. Your work goes in five steps (ADR 0030), and the first is the one that matters most: everything after it is only as good as what you pinned down there.

## 1. Agree what the model must do

Pin down what the system must do and what it may not do, as completely as you can, before you build. Gather it from the user's words, the spec they gave you and the model itself:

- targets: throughput, lead time, a Station's busy share, how full a Buffer may get;
- limits: what may be added or changed, fixed sizes, the MUs a Station may take (`Press.entering_mu.class in Frame, Door`);
- the product mix, shifts and breaks, and what counts as done.

Propose them as a request with `add_request`, the only way you propose. Give the user's own `words` exactly, or for your own suggestion its `reason`; your `restatement` in precise terms; and `drafts`, lines crabsim can judge. `syntax` gives the form of each kind of line with examples, and `list_figures` the figures. A constraint crabsim can't judge yet, such as no curves or a fixed pallet size, goes into the restatement, so the user agrees it and it stays in the model file. When something that matters is unknown, ask the user rather than guess, in one message.

Then the user answers: accept, ask for changes, or decline. Work asked-for changes into the same request (`revise_request`, `add_draft`, `set_draft`, `remove_draft`), so it waits again. Only the user answers, in crabsim's Status window, its chat or with `crabsim answer`, and an answer neither refuses your next change nor makes a check stale. Outside crabsim's chat, call `wait_for_answer`, which returns as soon as the user answers and keeps your claim meanwhile, rather than asking the user to confirm in chat; in crabsim's chat, say that a request waits and end your turn.

Before the user answers, read `get_status`: its `cannot_be_met` says which lines crabsim works out can't be met, without running anything. Revise those first. Skip this step only when the model already has agreed expectations for the work.

## 2. Build without randomness

Build the model with no failures first, so a check says whether its logic does what was agreed. Each change saves it even with problems and counts them, so a model can be built over several calls; `start_run` with `quick: true` tries it as it is, one observation, without counting towards a stage.

## 3. Verify

Call `validate_model` with the model's `path` once it is built: it checks the model and its code whole, building changed code, and marks it valid, which `check_stage` and `start_run` need after every change. `check_stage` with stage `verification` runs the model deterministically and judges the verification lines, drafts too, though only agreed lines count. crabsim also verifies when you release your claim and before an experiment. When an MU goes somewhere, or takes a process time, you didn't expect, `get_decisions` says what its rules or code read and answered.

## 4. Add randomness

Add failures and other random times once it verifies.

## 5. Validate

Validate against reference figures from the real line: validation lines with a tolerance and their `source`, such as `Drain.throughput_per_hour since start = 4100/d ± 3%`. `check_stage` with stage `validation` runs an experiment and judges each by its 95% interval, met once it lies within the tolerance.

## Throughout

`get_status` says at any time where the model stands and what to do next. It folds what is finished, a declined or accepted request and a met agreed line, into one line each: give `show` with their ids to read them whole.

You can't change what the user agreed. When the model or the data says an agreed line can't be met, propose a request whose draft replaces or removes it, with your reason, and tell the user.
