# PROTOTYPE, throwaway: crabsim hosting Claude Code over ACP

Not crabsim code. It lives on the branch `prototype/acp-chat` only, to answer one question:

**Can crabsim host an agent, rather than be one?** An egui window starts Claude Code through the
Agent Client Protocol adapter `@agentclientprotocol/claude-agent-acp`, gives it `crabsim-mcp` on a
models folder, and shows everything the agent streams: text, thinking, tool calls, plans,
permission prompts. A side panel shows the model's `get_status`. When a request or expectation
turns accepted, whether in crabsim's own window, with `crabsim accept` or with this panel's Accept,
the prototype tells the agent in a turn of its own, so nobody confirms in chat what was clicked.

## Verdict (2026-11-28, two trials with the owner)

**Yes.** crabsim can host an agent it didn't write and keep the agent's features, and agreeing
can happen in the chat. Claude Code 2.1.331 through `claude-agent-acp` 0.113.0, which answered
on ACP version 1, worked on `line.json` with the owner's Claude login, starting with no CLAUDE.md
or test doc. In both trials it read `get_status` first, claimed the file with a goal and
proposed a request with the user's words, a restatement and expectations. It then ended its
turn saying the request was waiting, as the preamble asked, and carried on by itself once the
user accepted.

- **Trial 1:** "Totes should take 25s on the Mill after noon." It proposed r2 with four
  busy-share expectations. The owner accepted in crabsim's own window, the prototype noticed
  within its 2 s poll and told the agent. The agent built a process-time rule, recovered from
  `model_changed`, verified (run-3) and released its claim.
- **Trial 2:** "Our MES says Shipping took 4300 a day in November, give or take 3%." It
  proposed r3, a validation-stage reference figure with its source, and before acceptance
  warned that the model leaves only about 3.5% for losses. The owner accepted on the card in
  the chat, and it then refused to invent failure figures, asking for November's data instead.

What the stream carries: text, tool calls with their status, input and output, permission
prompts with options, the agent's slash commands (the user's own skills among them), modes,
config options (model, effort, fast mode), a session title, and context use with a cost
estimate. No thinking came in either trial, though the adapter can send it.

Learnt for the real design:

- **Agreeing belongs in the chat.** Accepting in crabsim's window as a separate step felt wrong
  to the owner. A request card under the agent's message, with Accept and Ask for changes,
  worked. A second program can't accept while crabsim's window holds the folder (one user
  window per folder), which goes away once the chat is inside crabsim.
- **crabsim answers permissions for its own read-only operations,** from each operation's
  effect, once each: they still show as tool calls. Answering "don't ask again" made Claude Code
  write `.claude/settings.local.json` into the models folder, allowing `edit_model` for good.
  Claims and releases still asked, which is probably more than needed.
- **A permission for `edit_model` must say what changes:** one line per change.
- **Syntax is hard to find:** both trials fetched `model_file_format` (52.6 KB, saved to a file
  by the harness) and searched it with the shell, for process-time rules and for failures.
- **Some requests are only checks,** such as a reference figure: r3 stays open, with nothing
  to build.
- **Claude Code's plumbing shows,** such as ToolSearch calls loading crabsim's tools.
- **Needs for shipping:** Node.js on Windows (the ACP registry has the adapter as a download
  for macOS and Linux only), the adapter (about 420 MB with Claude Code's own binary) and a
  Claude login of its own. Logins, corrected after the chat's design round: Anthropic's terms
  for Claude Code let a user sign in to the unmodified Claude Code binary with their own
  subscription, also where a product hosts it, and forbid a product restricting its logins,
  offering its own claude.ai login, handling credentials or paying for usage. The adapter is
  built on the Agent SDK, whose developers the terms point to API keys, so crabsim asks
  Anthropic before it goes to others. `--hide-claude-auth`, which hides the subscription login,
  is not the answer: hiding a login is the restricting the terms forbid.

Not tried: Ask for changes, any agent but Claude, the chat inside the Bevy window.

## Run it

From the repository root, once:

```powershell
cargo build --release -p crabsim-mcp
cargo build --release --bin crabsim
cd prototypes\acp-chat
npm install
```

Then, from `prototypes\acp-chat`, on `..\crabsim-162` beside the repository or a folder given:

```powershell
cargo run
```

```powershell
cargo run -- C:\path\to\models
```

ACP is written by hand as JSON-RPC, read leniently, so protocol versions 1 and 2 both show. Raw, in
the top bar, shows every line both ways and the adapter's stderr.
