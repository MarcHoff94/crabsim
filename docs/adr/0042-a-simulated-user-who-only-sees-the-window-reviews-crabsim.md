# A simulated user who only sees the window reviews crabsim

crabsim gets **user tests**: an agent plays a person who has never used crabsim, is given a goal, and tries to reach it through the window alone. It writes a critical report of every hurdle on the way. It can't see the source, because the source isn't on the machine while it plays. The project's orchestrator reads the confirmed hurdles, decides what is worked on, and writes the prompts for the specialists.

We decided it with the owner on 2026-12-22, in a design round of four rounds (20 questions) run by the architect. The owner's idea: an agent "just operates the ui and tries to fullfill given tasks, but he is not allowed to look at the source code", and the outcome "should be a critical review of crabsim".

The agents that build crabsim know its source, so none of them can say what a person finds confusing. The owner sees the experience as one of crabsim's major problems, and the only outside view so far is his own.

A trial during the round showed that it works. The first task, done by hand in the window on a virtual screen, took 53 inputs and gave the right figure (522 MUs in 8 hours). It turned up a likely bottleneck that points at the faster of two Stations, and a Results tab that shows MUs an hour but not how many. It also produced one false hurdle, a key pressed faster than the window could read.

## Decision

- **The purpose is a review from a user's view,** not a regression test. Bugs met on the way are reported too, but checking that features still work stays with ordinary tests.
- **The source is out of reach, not only forbidden.** The thread leading the test deletes crabsim's checkout from the machine before a simulated user starts, and hides the project's shared folder. The user can read and write files, which is how it acts on the window and sees it, and has no shell or web access to fetch the source again. It gets neither the project's instructions nor the README. What the window shows, its hover texts and its ? help included, is all there is. A task may bring papers of its own, such as a supplier specification.
- **Two characters.** The *engineer* has simulation experience and can program, but knows no particular tool. The *planner* plans production and has never simulated. Each run is a first meeting with crabsim. A returning user, who keeps notes between runs, comes later.
- **By hand first.** The chat's agent needs a signed-in account, which the cloud machines don't have, so tests of the chat come later, on the owner's PC.
- **A task is a goal in the character's words,** never steps to click. It has a **right answer the user doesn't know**, because the worst hurdle is one nobody notices: the user believes they are done and the figure is wrong.
- **Hurdles are noted as they happen,** each with a picture, what was wanted, expected and seen, and a weight: stopped me, slowed me down, annoyed me. A list of kinds serves as a guideline, and the user may name their own.
- **Giving up is a result.** The user stops when a person would, at the latest after 25 actions without progress or 150 in all.
- **The report** is one page per run: how the task went, the hurdles with the worst first and their marked pictures beside the text, an honest review, and the actions needed against the shortest way. The user describes problems and doesn't write prompts or propose code.
- **One thread leads each test round.** It builds the window, starts the users one after another, compares their answers with the right ones, and repeats every hurdle that stopped or slowed the user, every crash and every wrong figure. The rest goes into the report marked "not checked".
- **The orchestrator decides.** Bugs that could be repeated become issues labelled `user-test`, and their fixes start without asking the owner. Whatever would change how crabsim looks or works stays in the report until the owner has decided on it in a design round.
- **Only when the owner asks.** The orchestrator may suggest a run, also to check a fix with a fresh user, but the owner says yes first. Automating it waits until a few rounds have shown it is worth its cost.
- **Claude Sonnet 5.6 plays the user,** for its cost.
- **The architect owns it,** in `user-tests/`, so that whoever builds the window doesn't also set its test.

## Considered Options

- **A rule not to look at the source,** in an ordinary agent's prompt. Nothing would show when it was broken, and the project's instructions, which describe crabsim's inside, load by themselves.
- **An agent whose only tools are a server's that shows and operates the window,** the design the round settled on first. Tried on 2026-12-22, it doesn't start in a project thread: Claude runs outside the cloud machine there and starts no server for an agent. The owner then chose deleting the source over signing Claude in on the cloud machine, which needs a token stored there, and over running the tests on his PC, which would tie every round to it.
- **The simulated user writes the prompts for the specialists,** the owner's first idea. Someone who has never seen the code can't tell whose work a hurdle is, and thinking about fixes spoils the review.
- **An engineer who knows Plant Simulation.** The owner doubted an agent could play that knowledge truthfully.
- **The strongest model as the user.** It reads the screen better, but costs more, and may get past hurdles that stop a person.
- **Every design hurdle as an issue.** The tracker would fill with opinions the owner may not share.
- **A run after every spec, or every night.** The owner wants to see its worth first.

## Consequences

- **A simulated user isn't a person.** It misreads small things on a screen, never gets tired, and knows much about software in general. Its hurdles are leads to check, and a task done without a hurdle doesn't prove that people find it easy.
- **Cost.** Compiling the window takes about 11 minutes on a fresh machine, once per round. A picture of the window is about 2,000 tokens by its size, so a run of 100 looks is about 200,000, before any context is read again. Real figures come from the first rounds.
- **Two steps for each action,** one to write it and one to read the picture, where a server of our own would take one.
- **A round needs a thread of its own,** since it deletes the checkout, and a new one has to prove the lock before the first round.
- **The tool that operates the window can cause hurdles itself,** as the trial's false one shows. It must act at a speed the window can follow, and it is tried out before a user gets it.
- **Performance.** Nothing in crabsim changes for it: no hook, no test mode, no cost in a run or in the window.
- The build spec is issue 372. Harder tasks are collected in issue 371.
