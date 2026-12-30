# An agent is one editor, whether it calls over MCP or through the CLI

The CLI run from an agent's shell acts as that agent, not as the user. crabsim knows it runs there from `CRABSIM_AGENT`, which crabsim's chat sets in the environment of the agent it starts, and otherwise from a harness's own variable, Claude Code's `CLAUDECODE=1` read as `claude-code`; more are added as trials find them. Without either it is the user, as before, and `--as-user` makes it the user in an agent's shell, for a person typing there. A CLI command with the same agent name as the one MCP process of that name holding the models folder is that agent: it shares the process's claims, change history and runs. With none or several such processes it stays `cli:<name>`, as ADR 0013's CLI agents are today.

We decided it with the owner on 2026-12-08, in the design round on agents working around crabsim (spec issue 251, from issues 232, 239, 240 and 246), after the trials of 2026-12-02 and 2026-12-07. In the seat-line trial the agent called the CLI from its shell without `--agent`: its 634 runs and its changes were recorded as the owner's, and the owner never saw them as the agent's. With `--agent claude-code` it became a second editor beside its MCP identity, so it released its MCP claim, claimed through the CLI, wrote, released and claimed over MCP again, each time it saved.

## Considered Options

- **Refusing changing operations and runs without `--agent` in an agent's shell.** Safe, but every agent would first be refused and then retry, and one that forgets `--agent` once more is refused again.
- **Leaving it as it is.** Agents with a shell keep acting as the user, which breaks the guard of agreed lines and makes their runs look like the user's.
- **Joining the CLI to the MCP process by a token the MCP server hands out.** Exact, but the agent would have to pass it on every command, and the MCP server can't set the agent's shell's environment.
- **Matching by name alone, whatever number of MCP processes hold the folder.** Simple, but two agents of one harness would share claims they took for different goals.

## Consequences

- An agent's runs through the CLI show as the agent's, so `label_run` and `forget_run` on the user's runs stay refused to it, and the window tells them apart.
- An agent in a shell that crabsim doesn't recognise still acts as the user. The MCP instructions and the chat's note tell it to give `--agent`.
- The name crabsim's chat sets is the agent's name as the MCP server receives it from the harness, so the two meet without the agent typing anything.
- `--as-user` is the user's word that a person is typing. An agent could give it too: this is a guard against mistakes, not against an agent set on acting as the user, as ADR 0011's controls are.

## Amended on 2026-12-30 (ADR 0049)

The process a CLI command joins is the one MCP process of its name on the same crabsim file, given with `--file`, rather than on the same models folder. Nothing else changes.
