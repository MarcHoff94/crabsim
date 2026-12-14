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
- A new `model_file_format` topic must reach three texts no test compares with `FORMAT_TOPICS`: the overview's "overview of <n> topics", the operation's `DESCRIPTION` (in the tool list, so its bytes count against the budget) and `catalogue/CLAUDE.md`. Missed in #235 PR 3's first draft.
