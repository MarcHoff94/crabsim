# Recorded ACP sessions

Each file is a session between crabsim and an agent, as `Chat::record_to` writes it and the
fake agent replays it (`crabsim_chat::replay`): `-> ` for a message crabsim sent, `<- ` for one the
agent sent, in the order crabsim saw them, `stderr: ` for the agent's stderr, `#` for comments.
A message crabsim sent is a pattern: a string `"*"` matches anything, and `cwd`, `mcpServers` and
`clientInfo` are never compared.

These first ones were written by hand for spec issue 174's PR 1, following ACP version 1's schema
(agentclientprotocol.com) and what the prototype on `prototype/acp-chat` parsed from
`@agentclientprotocol/claude-agent-acp` 0.113.0. Sessions recorded with Claude Code in the window
(`crabsim-ui --chat-log <file>`) should replace or join them. `requests.acp`, `answer-turn.acp`,
`release-turn.acp` (the owner's trial of 2026-11-30) and `attached.acp`, for PR 2, were written by hand
the same way. `login.acp`, for PR 3, has Claude's adapter's logins as 0.113.0 words them for a client
that can run a terminal, read from its source in npm's cache; `no-login.acp` now asks for its login
through `authenticate`. `copilot-login.acp` has GitHub Copilot 1.0.117's answer to crabsim's
`initialize` as it gave it when run by hand on 2026-12-01, its login offered the older way, with a
refused session written by hand, since it was logged in. `earlier.acp` and `resumed.acp`, for PR 5, were written by hand from
`@agentclientprotocol/claude-agent-acp` 0.115.0's source in npm: its sessions listed, loaded with
their history replayed, or resumed. `skipped.acp`, `run-progress.acp` and `breakdown.acp`, for PR 6, were written by
hand; `breakdown.acp`'s answer to `/context` is a guess at its form. `mcp-server.acp`, for spec issue 417,
was written by hand too: its test puts a server's key where it says `LAYOUT-KEY-HERE`. Since PR 6, `--chat-log` notes the
local time as a `#` line, which replaying skips.
