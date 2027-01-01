<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="./assets/crabsim-logo-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="./assets/crabsim-logo-light.svg">
  <img alt="crabsim" src="./assets/crabsim-logo-light.svg" width="380">
</picture>

</div>

A discrete-event simulator for any material flow, such as a factory line, written in Rust. A model is made of Sources, Stations, Buffers and Drains that create, work on, hold and take out moveable units (MUs), and Conveyors that carry them along curved and rising paths. Any object can fail at random, be paused or be stopped by hand, and every object keeps statistics such as busy, blocked and failed time, lead time and throughput. Rules, or code of your own, decide where each MU goes and how long it takes, and expectations say what a model must do, so crabsim can check it.

## Download for Windows

**[Get the installer][installer]** (about 54 MB, for 64-bit Windows 10 or later). It needs no admin rights and nothing installed beforehand, not even Rust.

There is no release yet, so for now GitHub hands it out with the run that built it, and only to people signed in, with any GitHub account:

1. Follow the link and open the newest run with a green tick.
2. Under **Artifacts**, at the foot of that page, click **installer**. You get a zip file. GitHub deletes it after a while, 7 to 90 days, so if it says **Expired**, no newer one has been built yet.
3. Open the zip file and double-click `crabsim-…-setup.exe` in it. The installer isn't signed yet, so Windows may say "Windows protected your PC": click **More info**, then **Run anyway**.

Start crabsim from the Start menu and click **Open the demo**, or double-click any `.crabsim` file. The window, the command line and the server for AI agents are all in it. To build crabsim yourself instead, go to [Build from source](#build-from-source).

[installer]: https://github.com/MarcHoff94/crabsim/actions/workflows/installer.yml?query=branch%3Amaster+is%3Asuccess

## What it does

An AI agent can do anything you can, through the same operations: build a model, run it and read the results, from its own harness or from a chat in crabsim's window. What it proposes a model must do, you agree or decline.

crabsim exists to simulate long periods as fast as possible: a year of the demo model takes about 1.2 seconds, at about 12.5 million events per second, and a run's memory stays flat however long it is. A live session can also play a run at a chosen speed, step forward and back through it, and take interventions while it plays, which is what the window shows.

**Status:** the engine, the window, the command line, the server for AI agents and the chat all work on the same model files and the same operations.

- **Models** are model files, readable JSON, kept in one crabsim file with their results and history. Classes derive from the built-in Source, Station, Buffer and Drain, or from each other, and an instance sets only the values it changes.
- **The window**, a Bevy application with egui panels (ADR 0006), lists a folder's models and plays the one you choose live in 2D. You build models in it too: place instances from a class, connect them, set values and make classes, with the mouse or from the keyboard.
- **The command line** runs model files headless, runs experiments of several observations and keeps their results, compares runs and changes models.
- **The MCP server** gives AI agents the same operations. An agent claims a model before changing it, and you see and manage its claims.
- **The chat** hosts an AI agent in crabsim's window, docked at its right or in a window of its own. You choose the agent the first time you open it, such as Claude Code or GitHub Copilot, from the Agent Client Protocol's registry, and crabsim installs it ([#174](https://github.com/MarcHoff94/crabsim/issues/174), ADR 0031).
- **Expectations** are lines saying what a model must do, such as `every Press.working_share since start >= 60%` or `Weld 1.entering_mu.class = Frame`. You say in which **scenarios** each counts, conditions you define: a length, a warm-up, a number of runs and values that differ from the model's, such as breakdowns off or every Station 10% faster (ADR 0043). A new model starts with two, "Without breakdowns" and "With breakdowns". Each line gets a verdict in each of its scenarios: met, not met, or undecided until more observations decide it. Some can't be met at all, which crabsim works out without a run. An agent proposes lines as a request, which you accept, ask to change or decline in the Status tab, and only lines you agreed count ([#172](https://github.com/MarcHoff94/crabsim/issues/172), ADR 0030).
- **Undo and redo** take back any change to a model file, yours or an agent's, from a change history kept beside the models.
- **Buffers** hold MUs between machines, up to a capacity or without limit, for a dwelling time, first in, first out or last in, first out. `models/buffered-line.json` is an example.
- **Stations** work on one MU at a time, or on several at once with a capacity, each MU starting as it enters or all together once full.
- **MU classes** say what the MUs are: their size and their booking point, the point that decides when an MU passes from one object to the next. Each Source makes MUs of one MU class, and may change its values for its own MUs.
- **Conveyors** carry MUs along a path of straights, arcs, transition curves and helices, rising or falling, at a speed, holding as many as fit. MUs close up behind one that stops, or the whole conveyor stops with it, and pass smoothly from one conveyor to the next. An object taking an MU from a conveyor is Receiving until the MU is in. A conveyor measures how full it was and how long MUs took to cross it, and can be the likely bottleneck. Only a path's length in 3D changes results, so a curve costs nothing more to run. `models/conveyor-line.json` is an example.
- **Failures** come from named failure profiles, several on one object if you like, such as "Tool wear" and "Jam", each with its own availability, repair time and random numbers, counting down on simulation time, working time or only while busy. The statistics show what each one cost.
- **Work plans and destinations** send each MU the way its next step lies, and at a **cross conveyor** MUs go straight through or turn, after a switch time ([#148](https://github.com/MarcHoff94/crabsim/issues/148)). `models/cross-line.json` is an example.
- **Rules** decide where an object sends each MU, as when/then lines such as `when class = Frame then to Weld 1` or `when Mill.state now = failed then to Rework`. Lines can read the MU's class or step, the time of day, another object's state, or a figure over the last half hour. A Station's process time can be lines too, such as `when class = Door then 45s` ([#162](https://github.com/MarcHoff94/crabsim/issues/162)).
- **User code** decides what rules can't. A function of yours runs as an MU comes into an object or leaves it, at a conveyor at its front, booking point or rear, or to choose where the MU goes next. It reads the whole run and acts through crabsim: moving any MU, setting process times, pausing objects and starting timers. Code is written in Rust with the `crabsim-guest` crate and compiled to WebAssembly, and runs in a sandbox. A model file names it by module and function ([#156](https://github.com/MarcHoff94/crabsim/issues/156), ADR 0029). See "User code" below.
- **Not yet:**
  - user code shown and edited in the window, and compiled by crabsim for agents ([#156](https://github.com/MarcHoff94/crabsim/issues/156));
  - MUs that drive themselves, such as shuttles, accelerating and braking on their trips ([#133](https://github.com/MarcHoff94/crabsim/issues/133));
  - failure profiles that take turns, so that a failure due while another is being repaired waits for it ([#129](https://github.com/MarcHoff94/crabsim/issues/129)).

  The plan for what comes next is under "Possible next steps" in `docs/agents/handoff.md`.

## Build from source

To use crabsim on Windows, [the installer](#download-for-windows) is all you need. To build it you need Rust, installed through [rustup](https://rustup.rs). The repo pins its Rust version in `rust-toolchain.toml`, so rustup fetches the right one by itself the first time you build, with the WebAssembly target that code modules are built for. On Windows you also need the Visual Studio C++ build tools, which the rustup installer offers.

The chat's agent needs its own account, such as a Claude subscription for Claude Code. crabsim installs the agent, and the Node.js it may need, into a folder of its own.

### Quick start

The commands are for Windows PowerShell, one per line. Run them in the repo's folder.

Run the tests:

```powershell
cargo test
```

Open the window, click "Open the demo" and press Start. The first build takes several minutes. A project is one crabsim file, such as `Seat line.crabsim`, with its models, results and undo history, which the start screen makes or opens:

```powershell
cargo run -p crabsim-ui --profile ui
```

To open a crabsim file at once, name it. The repo's own `models` are a folder of model files, which `crabsim new` makes a crabsim file of, leaving the folder as it is:

```powershell
cargo run --release --bin crabsim -- new demo.crabsim --from models
cargo run -p crabsim-ui --profile ui -- demo.crabsim
```

Run the demo model headless for a simulated day, then print each object's statistics and how long the run took. `models/demo.json` is the demo model as a file, `models/model-file.schema.json` is the format's JSON Schema, which editors such as VS Code use to check a file as you type, and `docs/design/model-file.md` describes the format:

```powershell
cargo run --release --bin crabsim -- --model models/demo.json
```

The same with a seed and a simulated length, written as any time in crabsim, such as `300s`, `8h`, `30d`, `1:30`, `8:00:00` or `30d 12:00:00`:

```powershell
cargo run --release --bin crabsim -- --model models/demo.json --seed 7 --length 365d
```

Run the benchmark, which takes about five minutes and reports events per second, simulated time per wall second and peak memory:

```powershell
cargo bench --bench reference
```

The engine logs every event at `info` level. To see that while running the demo or the tests, set `RUST_LOG` first:

```powershell
$env:RUST_LOG = 'info'
```

## Working in the window

Hover over any control to see what it does, and press `?` for the list of keys.

- **Run:** Init, Start, Halt and Reset, a speed, stepping back and forward, and going to a time. With Animate off a run goes as fast as it can.
- **Look:** double-click an object for its own window, which shows its state, statistics and every attribute with where its value comes from. The Results tab of the dock under the canvas (`t6`) gives each Drain's throughput, every Station's shares of time, the Buffers' and Conveyors' fill, how long MUs took to cross each Conveyor, each cross conveyor's switching share and MUs out by side, how many MUs each Station worked on on and off their work plan, and the likely bottleneck, with 95% intervals once enough measuring periods are complete. `i` steps the canvas's text through names, names with annotations (a cross conveyor's exits, a conveyor's rises and heights), and none. The Paths bar at the canvas's top left draws routes, weights and distribution strategies on the canvas.
- **Experiment during a run:** pause or stop any object by hand, or change a Station's `process_time`. Each intervention leaves a mark, and going back past one asks first.
- **Build**, with no run in progress: drag a class onto the canvas, drag from an object's handle to connect it, drag objects to move them, and change values in an object's window. Double-click a class for a window of its own, where a work plan is a row per step. Attributes are called what the model file calls them, each with its type beside it. A long list, such as the objects or classes a step, a rule or a detour can name, opens with a click and narrows as you type. Right-click a class to derive, duplicate, rename or remove it. Tick Rules in an object's `distribution`, or a Station's `process_time`, to send MU classes to objects or give them times, or to write any other when/then line.
- **Conveyors** are drawn along their paths, with arrows the way MUs go and, with `i`, labels for rises and heights. A conveyor's window edits its path a segment at a time, or all at once in a short form such as `4, arc 2 90, helix 1.2 2 rise 3`, where a negative angle turns right. It also says how each end sits against its neighbours. Right-click an object and choose Attach to line it up with a neighbour, or select several and choose Attach them.
- **Cross conveyors** are drawn with an arrow in at each entry side and out at each exit side. Their MUs stand at the centre while switching and leave sideways. A connection dragged to or from one meets the free side nearest where you let go, and a selected connection has a menu to move it to another side.
- **From the keyboard:** `h` `j` `k` `l` move between objects, Space starts and halts, and `:` opens a command line, such as `:add Mill; connect Split > Mill 3` or `:set Belt.path 4, arc 2 90; attach Mill to Belt`. `qa` records the lines you give into a macro and `@a` runs it.
- **Undo:** `u` takes back the latest change to the model and Ctrl+R redoes it, with a count such as `3u`. It asks first before taking back an agent's change. The History panel (`t4`) lists every change with who made it, and a click on one goes back to it.
- **Agents:** the Agents section of the Settings panel, behind the gear at the foot of the icons on the left, shows which agent holds which model, its goal and what it's doing, and lets you take the model, revoke the claim or block the agent.
- **What the model must do** (`t5`, the first tab of the dock under the canvas, which says how many requests wait for you) says where the open model stands: what to do next, the requests waiting for your answer, and a block for each scenario with how its latest runs judged it, what is different in it from the model, and its expectations with their verdicts, what isn't met first. Add a scenario with New scenario, and in it values that differ, such as `Production station except M10`, availability, `94%`, the MU class a Source makes or an attribute of your own, and expectations, ticking the scenarios each counts in. Run checks a scenario, Run all every one, and Open results shows the figures of its last runs. To watch a scenario, choose it under Play beside Init: the canvas runs with its values, and Results shows its figures so far beside its last check. Answer a waiting request with Accept, Ask for changes or Decline, the last two with a comment, and change or take out what it proposes first.
- **Chat** (`t9`, or Chat in the top bar) talks to an agent beside the model:
  - **Starting:** the first time, you pick an agent and crabsim installs it, then starts it on the open crabsim file with crabsim's operations. The chat's agent uses `crabsim-mcp`, which the installer brings. If you build crabsim yourself, build that first (see "AI agents" below). To give the agent as a command instead, start the window with `--agent`, such as `--agent "npx -y @agentclientprotocol/claude-agent-acp@0.113.0"`, which needs Node.js.
  - **Writing:** `@` names an object of the open model, and `/` the agent's own commands. The objects you select go with your message.
  - **What the agent does:** crabsim's operations show in crabsim's words, and before each that changes a model you choose Allow once, Allow for this conversation or Deny. Its requests appear as cards you answer in the chat.
  - **Where it sits:** Pop out puts the chat in a window of its own, such as on a second screen, and Dock brings it back. `C` hides it.

  An object named in the agent's messages is a link: a click selects it on the canvas.

Undo is for the model file. In a run, going back in time is what takes an intervention away.

## The command line on a crabsim file

With `--file`, `crabsim` works on a crabsim file as you do in the window. These examples use a file made of the repo's `models` folder:

```powershell
cargo run --release --bin crabsim -- new demo.crabsim --from models
```

Run an experiment of 5 observations of 30 simulated days and keep its results:

```powershell
cargo run --release --bin crabsim -- run --file demo.crabsim --model demo.json --length 30d --observations 5
```

List the runs, then print one's results:

```powershell
cargo run --release --bin crabsim -- runs --file demo.crabsim
```

```powershell
cargo run --release --bin crabsim -- results --file demo.crabsim run-1
```

See where a model stands: its scenarios, its requests, each expectation's verdict and what to do next:

```powershell
cargo run --release --bin crabsim -- status --file demo.crabsim demo.json
```

The demo has no expectations yet. On a model of your own, here `line.json` in `Seat line.crabsim`, add one, which is agreed at once since it's yours. It names the scenarios it counts in:

```powershell
cargo run --release --bin crabsim -- call --file "Seat line.crabsim" add_expectations '{"path": "line.json", "expectations": [{"text": "model.throughput_per_hour since start >= 200/h", "scenarios": ["Without breakdowns"]}]}'
```

Then run that scenario and wait for the verdicts, or every scenario without `--scenario`:

```powershell
cargo run --release --bin crabsim -- check --file "Seat line.crabsim" line.json --scenario "Without breakdowns"
```

An agent's lines arrive as requests, which `answer` answers.

The other subcommands, each with `--help`:

| Subcommand | Does |
|---|---|
| `answer` | Answers an agent's request: `accept`, `ask-for-changes` or `decline`, the last two with `--comment` |
| `figures`, `syntax` | Lists the figures expectations and rules can read, and gives the form of a kind of line, such as `syntax distribution_rules`, with examples |
| `compare` | Compares two runs, each figure's difference with a 95% interval |
| `query` | Runs one read-only SQL query on the results store |
| `validate` | Lists a model's problems and warnings |
| `describe`, `graph`, `export` | Sums up a model, answers questions about its structure, and writes it for graph tools |
| `attributes` | Shows an object's values and where each comes from |
| `edit` | Applies a batch of changes from a file or stdin |
| `history`, `undo`, `redo` | Lists a model's changes and steps through them |
| `new` | Makes a crabsim file, empty or, with `--from`, of a folder of model files |
| `copy`, `share`, `size`, `make-smaller` | Copies a crabsim file, makes one to hand on, and says what takes its room and gives it back |
| `editors` | Shows which agents hold which models, and revokes or blocks them |
| `operations`, `call` | Lists the operations agents get, and calls one with a JSON input, as you or, with `--agent`, as an agent |

While a window has a crabsim file open, the command line can read and run in it but changes nothing.

## AI agents

`crabsim-mcp` is an MCP server over stdio that offers every operation as a tool: building and changing models, running experiments, reading and comparing results, and undoing its own changes. The installer puts it in `%LOCALAPPDATA%\Programs\crabsim`. From source, build it once:

```powershell
cargo build --release -p crabsim-mcp
```

Then point your harness, such as Claude Code or VS Code with GitHub Copilot, at `target\release\crabsim-mcp.exe` with the arguments `--file "C:\Models\Seat line.crabsim"`. Build it again after pulling, with every harness using it closed, since Windows won't replace a running program: nothing else rebuilds it, and an old one tells agents what crabsim did then. It warns agents itself when it's older than its source. What the operations are and what they may touch is in `docs/design/operation-catalogue.md`.

An agent works in four steps, which the server's instructions give it, starting from `get_status`, which says where a model stands and what to do next:
1. **Agree:** it proposes what the model must do as a request, with your words or its own reason draft lines and the scenarios they count in, and waits for your answer. Nothing it proposes counts until you accept it, and it can't change the lines or scenarios you agreed, only propose to replace them.
2. **Build** the model without randomness first.
3. **Check** it in its scenarios, "Without breakdowns" first. Scenarios without randomness also run by themselves when the agent lets a model go and before every experiment.
4. **Add breakdowns** and other random times, and run the scenarios that have them. Each line is judged by its 95% interval over the runs, a figure from the real line within its tolerance.

An agent with a shell but no MCP, or an agent in a script, can call the same operations with `crabsim call --agent <name> <operation> '<json>'`, as that agent from one command to the next. `crabsim call --help` gives the process.

The chat in crabsim's window starts an agent with this server already given, on the window's crabsim file, so there's nothing to set up there, unless you build crabsim yourself: then build `crabsim-mcp` too.

## User code

A code module is a Rust crate built for WebAssembly with the `crabsim-guest` crate (`guest/`), whose `hook!` declares the functions a model can call, each with typed parameters. `code-examples/routing` is one, and `code-examples/routing/every-nth.json` a model that uses it. One of its functions:

```rust
use crabsim_guest::*;

hook! {
    /// Sends every n-th MU to `left` and the others to `right`.
    fn every_nth(_call: Call, n: Int, left: Object, right: Object) -> Answer {
        let count = with_state(|count: &mut i64| {
            *count += 1;
            *count
        });
        Answer::Successor(if count % n == 0 { left } else { right })
    }
}
```

A model file names it by module and function, with its parameters, here as a Station's distribution:

```json
"distribution": { "code": { "function": "routing.every_nth", "with": { "n": 3, "left": "Left", "right": "Right" } } }
```

An answer can also be `Answer::Default`, the object's own strategy, or `Answer::Hold`. Besides a distribution, an object can have `on_entry` and `on_exit`, with `at` naming the trigger points, and a model can have `hooks` that run around Init and Reset. Code runs in a sandbox, with a limit on the work of each call and on its memory, and the same seed still gives the same result. `docs/design/model-file.md` has the form, and `docs/design/code-interface.md` and ADR 0029 the rest.

To try it, build the module for WebAssembly, then put it in a `code/` folder beside the model, here in `target/code-demo`:

```powershell
cargo build --release --target wasm32-unknown-unknown --manifest-path code-examples/routing/Cargo.toml
```

```powershell
New-Item -ItemType Directory -Force target/code-demo/code
```

```powershell
Copy-Item code-examples/routing/every-nth.json target/code-demo/
```

```powershell
Copy-Item code-examples/routing/target/wasm32-unknown-unknown/release/routing.wasm target/code-demo/code/
```

Run it for a simulated day, with the lines the code logs going to a file. Every third MU goes to Left:

```powershell
cargo run --release --bin crabsim -- --model target/code-demo/every-nth.json --length 1d --code-log target/code-demo/code.log
```

The window runs it too, from a crabsim file made of that folder:

```powershell
cargo run --release --bin crabsim -- new target/code-demo.crabsim --from target/code-demo
```

```powershell
cargo run -p crabsim-ui --profile ui -- target/code-demo.crabsim
```

## Using it as a library

A headless run, which records nothing and keeps memory flat:

```rust
use crabsim::random_numbers::Distribution;
use crabsim::{FailureProfile, ModelDescription, SimTime};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut model = ModelDescription::new();
    let source = model.add_source(SimTime::from_secs(5));
    // Available 90% of the time, with repairs taking 60 s on average.
    let failures = FailureProfile::new(0.9, Distribution::ERLANG { mean: 60_000.0, k: 2 }, 0);
    let station = model.add_station(SimTime::from_secs(4), failures);
    let drain = model.add_drain();
    model.connect(source, station);
    model.connect(station, drain);

    let mut run = model.build(42);
    run.init()?;
    run.advance_to(SimTime::from_secs(365 * 86_400))?;
    let state = run.state();
    println!("{} MUs left the model", state.objects[drain as usize].statistics.mus_in);
    Ok(())
}
```

The same seed always gives the same result. For a run to watch, `LiveSession` takes commands, such as `start`, `halt`, `set_speed`, `go_back`, `step_back` and `pause`, and sends back outputs, which `Picture` turns into what a UI shows. `CLAUDE.md` describes all of it.

## Project layout

- `src/` is the engine:
  - **`simulation_run.rs`:** a run you can advance, reset and read.
  - **`model.rs`:** builds a model.
  - **`live_session.rs`:** plays a run on a clock.
  - **`picture.rs`:** what a UI shows.
  - **`statistics.rs`:** statistics, and **`figures.rs`** the figures expectations and rules read.
  - **`rules.rs`:** when/then lines, and **`hooks.rs`** how the engine calls user code.
  - **`materialflow_objects/`:** Sources, Stations, Buffers, Drains, Conveyors and cross conveyors.
- `model/` reads, checks and saves model files, with their expectations, requests and rules, and works out conveyors' paths (`model/src/path.rs`). `models/` holds the example models and the format's schema.
- `catalogue/` is the operation catalogue: every capability as an operation with typed input and output, which the front-ends below all use.
- `cli/` is the command line, `mcp/` the MCP server for agents, `ui/` the window, a Bevy application, and `chat/` the chat's side of the Agent Client Protocol.
- `code-host/` runs code modules with wasmtime, `guest/` is the `crabsim-guest` crate code is written with, and `code-examples/` holds an example module.
- `tests/` holds the behaviour tests, and `benches/reference.rs` the benchmark.
- `docs/` holds the decisions (`adr/`), design notes and measurements (`design/`), and the handoff for whoever works on it next (`agents/handoff.md`).
- `GLOSSARY.md` defines the terms, such as Halt, Interrupted, Stopped and Paused, which mean different things here.

## More

- **`CLAUDE.md`:** how the code is built, its borders, and the conventions to keep, with a `CLAUDE.md` in each crate for that crate.
- **`docs/agents/handoff.md`:** the agreed design, including what isn't built yet, and the order of work.
- **`docs/design/first-profile.md`:** the current performance baseline.
- **`docs/design/performance-trade-offs.md`:** every performance trade-off made, what it cost, and the ideas for making crabsim faster.
- **`docs/design/ui-prototype.md`:** the throwaway prototype that settled the window's technology, on the branch `prototype/ui-bevy`.
