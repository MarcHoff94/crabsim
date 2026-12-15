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
- Agents in the chat often call crabsim through the CLI in their shell (`$CLI call edit_model --agent claude-code '{...}'`), not over MCP, so anything the chat learns only from its agent's MCP calls misses it (Marcus's test of 2026-12-14: answers never reached the agent). The chat knows its agent by the name it started it with; files also come from its shell's crabsim commands.
- ACP has no way to take back one prompt once sent, only `session/cancel` for the whole turn: anything the user may still cancel has to stay in crabsim until it is sent.
