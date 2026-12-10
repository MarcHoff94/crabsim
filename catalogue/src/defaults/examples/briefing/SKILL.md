---
name: briefing
description: A checklist for briefing yourself on a production line before building its crabsim model. An example crabsim ships switched off; copy it into agent/skills/ to use it.
---

# Briefing

Before you build a model, find out what the line must do and what it may not do. Read the spec and the model first, then ask the user, in one message, only what they don't answer:

- the target rates, per hour, shift or day, and how they are measured;
- the product mix: which variants, in what shares, and whether it changes;
- what may be added or changed: Stations, Buffers, conveyors, their places;
- fixed sizes: pallets, carriers, the hall, conveyor widths;
- shifts and breaks, and whether the line runs through them;
- what counts as done: the figures and the tolerance the user will judge the model by.

Propose what you learn as a request, with a draft for every line crabsim can judge and the rest in its restatement (see the agree-and-check skill).
