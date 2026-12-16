# Agent-interface specialist's memory

## Direction

Marcus's. Agents propose changes in a PR or reply, and never edit this section themselves.

- Requests and expectations are the core of how agents work with crabsim: an agent pins down as well as it can what the system must and may not do, as requests the user answers (round on #254, 2026-12-09).
- The user has full control over what crabsim gives agents: the first message, skills and profiles are defaults the user builds on, replaces or drops, and users bring their own agents, skills and MCP servers (ADR 0035).
- crabsim adds to an agent's own system prompt and never overrides it.
- What an agent is sent is precious context: answers give what decides and fold the rest, and the tool list stays within its budget. The budget was raised to 74,500 bytes while the build stacks merged and is to be brought back down (#284).
- crabsim doesn't search for answers on the agent's behalf: variants and sweeps run what the agent asks, and findings are notes, never verdicts.

## Decisions

- One operation catalogue for people and agents (ADR 0007). One editor at a time with claims the user controls (ADR 0011, ADR 0013). An agent is one editor whether it calls over MCP or through the CLI (ADR 0033). The chat hosts existing agents over ACP (ADR 0031).

## Lessons

- Claude Code is reported to cut an MCP server's instructions at 2,048 characters, so crabsim's first message stays within that (a test checks it).
- `crabsim-measure` on a recorded chat session (`--chat-log`) shows what operations sent the agent; the trial recordings are in the project's files under `trials/`.
- A new `model_file_format` topic must reach three texts no test compares with `FORMAT_TOPICS`: the overview's "overview of <n> topics", the operation's `DESCRIPTION` (in the tool list, so its bytes count against the budget) and `catalogue/CLAUDE.md`. Missed in #235 PR 3's first draft. The same holds for a new `syntax` kind (`SyntaxKind`): the CLI's `Syntax` help in `cli/src/main.rs`, the root `CLAUDE.md`'s `syntax` command line and `catalogue/CLAUDE.md` list the kinds by hand; and a new hook kind (`HookPoint`/`CallKind`) must reach `debug.rs`'s `CallOutput` (its `hook` doc and fields for what the call carries), not only `hook_name` and the parser (ADR 0038 review, 2026-12-15).
- `statistics.object` holds more than instance names once a new subject is stored there (MU classes, #235 PR 3b), and class and instance names are separate namespaces, so every reader by `object` alone (`run_results`, `compare_runs`, `experiment_table`, `query_model`'s `paths` weight) can mix a class's rows into a same-named instance's. Readers keep the instance's rows with `AND built_in_class != 'MU'`; `find_bottleneck`'s `likely_in` groups by object alone and is safe only because its state shares aren't MU class figures, so check it when a subject gains a `*_share`. A new subject also needs a way through `run_results` and `experiment_table`, not only `query_results`. And through the agreeing guard: it compares agreed lines by the identity of every name they read (`agreeing::by_identity`, over `Check::renamed`/`renamed_mu_class`), so a name a new kind of line reads that those miss makes the line look changed on every edit, refusing the agent everything but a request-only batch (#319: lines on MU classes locked a trial's file). Classes have no identity but their name, so a renamed one is known by its place in `classes`, which a rename keeps: the nth class gone pairs with the nth new one (renaming and inserting a class before it in one batch is refused, the safe way).
- A line about each entering MU answers `run_results` with `figure` as written after `entering_mu.` (`load.Part`, an attribute's name; `Check::entering_read`), not a `list_figures` name. Its violation gives the first MU's time, class and step but not the value it read (`value` is left out for every entering line), so for `lead_time_s`, `load` and attribute lines the agent can't see by how much the MU missed; giving it needs the engine's `Break` to carry it (#235 PR 3c review, 2026-12-14).
- Agents in the chat often call crabsim through the CLI in their shell (`$CLI call edit_model --agent claude-code '{...}'`), not over MCP, so anything the chat learns only from its agent's MCP calls misses it (Marcus's test of 2026-12-14: answers never reached the agent). The chat knows its agent by the name it started it with; files also come from its shell's crabsim commands.
- ACP has no way to take back one prompt once sent, only `session/cancel` for the whole turn: anything the user may still cancel has to stay in crabsim until it is sent.
- Findings are no longer gridlocks alone (a `timer` kind since 2026-12-15): a reader of `findings` that means a gridlock filters on `kind`, as `stages.rs`'s next step and the window's `Status::next_words` do. A new kind needs the window's label too (`ui/src/status.rs`'s `FindingLine::label`), which is frontend's to review.
- A default skill can't name snake_case words crabsim's schemas lack (`defaults.rs`'s test), so the guest API (`with_state`, `call_after`) is named in the format's `code` topic and described in words in a skill.
- An agent's slow user code shows in `get_performance` (calls and fuel by function and object); a function's row at no object is its timer's calls with its few model-hook calls. The seat line (2026-12-15): ~11 events a simulated second, a 1 s poll at 25,500 fuel a call took 86% of the run.
