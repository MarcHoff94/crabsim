# Architect's memory

## Direction

Marcus's. Agents propose changes in a PR or reply, and never edit this section themselves.

- Performance comes first and AI-native second. Both are guidelines that can be overruled case by case, with real reasoning written down.
- Nothing is built before a design round with Marcus, run with the grilling skill. What is settled becomes an ADR, glossary entries and a spec issue.
- The codebase is big enough that each border has a specialist with memory of its own field, guided by the architect (design round of 2026-12-11).
- Later PRs of a spec go on their own branch, stacked on the previous one, without waiting for merges. Marcus decides when PRs merge.
- The layout and hall round (#241 #243 #238, with colours #196) comes last, at Marcus's wish. The window needs a round on its vision before larger UI work (2026-12-11).

## Decisions

- 2026-12-11, specialist agents: four borders (engine with user code, modelling language, agent interface, frontend) plus the architect. The agent interface stays one field until its memory nears 25 KB. Each crate describes itself in its own `CLAUDE.md` (PR #294). Agents and memory live in the repository (`.claude/agents/`, `.claude/agent-memory/`). The coordinator of Marcus's project works as the architect, and each thread it starts works as one specialist, named in its first line. A change crossing a border is reviewed by that border's agent as a subagent: one objection is answered, a second means a session with Marcus.
- 2026-12-17, Studies: optional directory-per-study (`study.json`), user-declared baseline, automatic membership, two layers of expectations/premises, three stages (`verification` → `goal` → `validation`, empty stages skipped), and the Compare & Report OS window with store-rendered reports (ADR 0039, ADR 0030 amended, spec #329; encapsulated results module logged as #328; Libraries next).
- 2026-12-21, Libraries (ADR 0040): one kind of library (classes, MU classes, code modules) in folders; classes named by class path (`robots/Welding/Robot cell`), moves recorded per version; models link to pinned versions; installed in crabsim's home and copied into each models folder that uses them; default library `crabsim` = the built-ins, inside crabsim, nothing on crates.io (build scripts break the sandbox); libraries may depend on libraries, two versions meeting asks keep both (separate classes, warned) or use one; exports self-contained `.crablib` with dependencies kept separate; agent drafts per model, publishing is the user's; agents see only the model's libraries, listing installed ones is a user toggle (off); one purpose per operation (#334 on cutting `edit_model`), compile-time Rust sharing #335; code window read-only, window bar first.
- 2026-12-21, edit tools (ADR 0041, issue 334): one operation per action taking lists replaces `edit_model`, and there is no `edit_library`; a model may be invalid between calls and agents run `validate_model` before experiments (quick runs excepted). Run by the agent-interface specialist.
- 2026-12-22, user tests (ADR 0042): a simulated user on Sonnet 5.6 reviews crabsim through the window alone, the source deleted from the machine while it plays. It reports hurdles and writes no prompts. A thread per round repeats the hurdles, the orchestrator decides, and design hurdles go to Marcus. Runs happen only when Marcus asks. The architect owns `user-tests/`. Harder tasks: #371.
- 2026-12-23, scenarios (ADR 0043, issue 386): the user defines the scenarios a model is checked in (length, warm-up, runs, changed values for several objects at once), each expectation counting in one or more. They replace verification, validation and the unbuilt `goal` stage; "verified" and "validated" go. Built first for single models, then shared by a study's candidates. Next round, at the owner's wish: tables and lists in crabsim, possibly nested, which may later give the changed values their look.
- The engine depends on nothing above it (ADR 0009). Models change only through operations (ADR 0011). One operation catalogue serves people and agents (ADR 0007).

## Lessons

- The project's own memory holds project state (threads, PRs, what's merged); this file holds only where the architecture is going.
- Libraries round (2026-12-21): a simplification that removes something the domain needs (libraries never depending on each other) was rejected. Before proposing a restriction to keep a design simple, check whether the domain the user models needs what it removes, and offer the safer default inside the richer design instead (asking when versions meet, rather than forbidding it).
- Before a design rests on what a tool's documentation says, try it where it will run: the first lock for user tests followed Claude Code's documentation and didn't start in a project thread, whose Claude runs outside the cloud machine (2026-12-22, ADR 0042).
- Look at how people and agents really used a concept before redesigning it (2026-12-23, ADR 0043): the trial models showed at once that "validation" had only ever held targets, and that lines already fell into groups by their settings. That settled in minutes what the terms alone would have kept open.
