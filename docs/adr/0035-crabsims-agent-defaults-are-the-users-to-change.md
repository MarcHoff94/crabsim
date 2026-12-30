# crabsim's agent defaults are the user's to change

crabsim gives agents a set of defaults, not a fixed prompt: a **first message**, **skills** and **agent profiles**. The user builds on them, replaces any of them by name, or switches crabsim's off entirely (`defaults: none`), and brings their own agents, skills and tools. The first message gives the agent a basic identity, says how to pilot crabsim and where to learn it, and puts requests and expectations at the centre: the agent's job is to pin down what the system must do and may not do, as completely as it can, as requests the user answers. It never replaces an agent's own system prompt.

We decided it with the owner on 2026-12-09, in the design round on crabsim's prompt for agents (spec issue 254). In the trials of 2026-12-02 and 2026-12-07 agents built models before they knew the line's targets and constraints (a fixed pallet size, no curves, the stations that may be added, the mix), and the owner told them afterwards in chat. crabsim's guidance was spread over the MCP instructions (about 4.2 KB, `PROCESS` among them), the chat's note, the format files and `next` hints. Claude Code is reported to cut an MCP server's instructions at 2,048 characters, so its agents most likely never saw `PROCESS`'s five steps.

## Decision

- **One source.** The first message is one text in the catalogue. The MCP server's instructions are it, the user's own when the models folder or the user's crabsim folder has one, within 2,048 characters (a test keeps crabsim's under; the server warns on stderr when the user's isn't). crabsim's chat appends it to the agent's own system prompt where the agent offers that (Claude's adapter, `systemPrompt` in `append` mode), and sends it with the first message elsewhere, beside the chat's own lines. It names no skills.
- **Skills** are procedures in the open `SKILL.md` format, loaded on demand: by default "agree-and-check" (today's `PROCESS`, with how to gather constraints into requests) and "scripted-models" (today's `WORKING_AROUND`), and a briefing checklist as an example, off. crabsim's chat copies a profile's skills into its harness's folder in the models folder, marked as crabsim's copies; `crabsim skills install` does it for a harness the user starts. Getting skills into an agent without skill support is the user's job.
- **Agent profiles** are Markdown files with a header (`name`, `description`, `agent`, `skills`, `tools`, `defaults`) and their first message as the body, which the chat's picker lists, crabsim's default being "crabsim". `tools` says exactly which tools the agent has: its own built-in tools by name, crabsim's operations (all, or by name, narrowing `crabsim-mcp` with `--operations`) and other MCP servers with their tools. crabsim's server is always there, since the chat's request cards, claims and answers need it: a profile without any of its operations is refused. An agent whose adapter can't be told its built-in tools still runs, with one line in the chat saying so.
- **Where they live.** crabsim writes its defaults into `.crabsim/defaults/` on every start, to read and copy, not to edit. The user's own go in `agent/` (`agents.md` added after the first message, `skills/<name>/SKILL.md`, `profiles/<name>.md`), in the user's crabsim folder or the models folder: the models folder over the user's folder over crabsim's, the same name replacing. Agents read `agent/` but never change it.
- **Asked for, not enforced.** Nothing is refused for skipping requests; the `next` hint while nothing is agreed (ADR 0033's spec) stays.

## Considered Options

- **A fixed crabsim prompt, versioned with the build.** One text to maintain, but the owner wants users to own what goes into their agents, down to doing it all themselves.
- **Overriding the agent's system prompt** (Claude's adapter offers it). Rejected: it would throw away the harness's own prompt and tools guidance.
- **A fixed briefing checklist in the default** (rates, mix, what may be added, fixed sizes, shifts). Too specific for a default: the principle is in the first message and the checklist is an example skill.
- **Listing the skills in the first message for agents without skill support.** Rejected: it costs every agent context for a case the user can handle.
- **Refusing `write_model` until a request exists.** Rejected: it blocks quick exploration, and the trials' failures came from agents not knowing, not from ignoring.
- **`mcp_servers` in a profile.** Replaced by `tools`, which names exactly what the agent has, built-in tools included.

## Consequences

- The always-on cost falls from about 4.2 KB of instructions to at most 2 KB; a skill costs context only when loaded (issue 58).
- Constraints crabsim can't judge yet, such as no curves, go into a request's restatement, agreed by the user and kept in the model file, until issue 238 makes them lines. That raises issue 238's priority.
- Profiles are crabsim's form of #28's in-app agents (story 85), on hosted agents rather than crabsim's own LLM client.
- Only Claude's adapter can be told its built-in tools today; profiles for other agents control their MCP tools only.

## Amended on 2026-12-24, in the design round on layouts (ADR 0046)

The user adds other MCP servers for agents on a page in Settings, rather than only by writing a profile by hand: a server's name and command, which of its tools agents get, and a switch. It started from servers that read layout files, and works for any. Specified in [spec issue 417](https://github.com/MarcHoff94/crabsim/issues/417).

- **Only the user adds, changes or switches on a server,** never an agent, since it is a program running on the user's PC.
- **Kept in crabsim's home,** for every models folder, so a password or key in its settings never lies in a folder that is shared.
- **Off until switched on.** A profile that names its own servers works as before.

## Amended on 2026-12-30 (ADR 0049)

- **A project's own texts lie in the crabsim file,** in `agent/`, and go before the user's own in crabsim's home, as those of the models folder did. No operation changes them, and no way to change them inside a crabsim file is built yet: they come in as a file is made of a folder.
- **Texts from someone else wait for the user's yes,** since they tell an agent what to do and a profile may name programs to start. Until then agents get none of them and are told that some wait. Changed texts ask again.
- **crabsim's defaults** and the skills for the chat's agent are written into the file's work folder in crabsim's home. `crabsim skills install` copies skills beside the crabsim file, for a harness the user starts there.
- **The user's MCP servers** are the same for every crabsim file, and no file holds them.

## Amended on 2026-12-30, in the design round on skills and agents

The user names one folder with the skills and agents of the harnesses they use, the **agent folder**, and crabsim passes them on. Specified in [spec issue 501](https://github.com/MarcHoff94/crabsim/issues/501), not built yet.

- **crabsim designs no format for agents.** Harnesses such as Claude Code, Codex and Copilot have their own agent files, each in its own place and form. The folder looks like a project folder of theirs, crabsim passes the files on unchanged, and an agent file reaches only the harness it was written for. The recommendation had been one crabsim agent file, picked in the chat and called as a helper. The owner rejected it: "different harnesses already have agents, skills etc. we just have to give the users the possibility to provide a folder where those files live and thats it".
- **One folder, set once per computer,** takes the place of the skills and profiles in the `agent/` of crabsim's home. Several at once, a team's beside a private one, can come later. Everything in it counts, without installing or versions, unlike a library folder.
- **Only skills, agent files and crabsim's profiles are read from it,** none of a harness's other settings, which could start programs or change what an agent may do.
- **Agent profiles stay, and aren't developed further.** They are for what a harness's own files can't say: which agent the chat starts and which of crabsim's operations it has.
- **A file that names a program to start asks once,** since others may write in a shared folder. Skills and instructions don't ask.
- **crabsim's skills still aren't given over MCP** to a harness without skills. It was proposed again and left as decided on 2026-12-09: the harnesses looked at all have skills, and a sentence in a tool's description costs every agent context.
