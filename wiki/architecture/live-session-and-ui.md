---
title: Live Session & UI
section: architecture
related:
  - simulation-run
  - running-crabsim
  - configuration-flags
---

# Live Session & UI

A headless run needs none of this. A live session plays a run on a clock for someone to watch, and the UI draws it. Both are optional layers that cost a headless run nothing.

## Live session

`LiveSession` (`src/live_session.rs`, ADR 0002) owns a thread on which a builder closure creates the whole run. It knows nothing about any UI technology.

- **Read-ahead:** the run computes ahead as fast as it can into a buffer of instants, bounded by their number and by their memory, and the clock releases what it computed. Everything the user sees follows **shown time**, while the run is at a later **computed time**. One thread alternates between computing a slice and releasing.
- **Commands in:** `start`, `halt`, `reset`, `set_speed`, `set_time_mode`, `go_back`, `step_forward`, `step_back`, `locate_step_back`, `set_reset_keeps_changes`, `set_end_time`, `set_animation`, `go_to`, `request_state`, `pause`, `resume`, `stop_object`, `end_stop`, `set_process_time`, `clear_statistics`.
- **Outputs out:** `Occurrences`, `Decisions` (the decision record's, just before the occurrences that stand for them), `ShownTime`, `State`, `Status`, `Error`, and `StepBackTarget`, which answers `locate_step_back` with where stepping back would go, changing nothing. A full state comes only at Init, after Reset, after going back and on request. A session records everything, because its observers rebuild what they show from occurrences.
- **End time:** `set_end_time(Some(t))`, later than shown time, makes the session compute no further than `t` and halt there by itself, with everything at `t` done, as status `ReachedEnd`. Start and stepping forward are refused there (`AtEndTime`) until it moves later or is cleared, and stepping forward goes no further than it. It isn't an intervention: it isn't logged, and Reset and going back keep it, like the speed. Each computed slice stops at it, so it costs nothing per event.
- **Animation off** (`set_animation(false)`): a session advancing races instead. It records nothing, ignores its speed and computes in slices as fast as the machine allows, to its end time or a time gone to, finishing each instant, with shown time following the run and a full state a few times a second and when it stops. Halted, it records again, so stepping and going back work as ever.
- **Go to** (`go_to(t)`): goes back to an earlier time, or advances to a later one and halts there, as `Halted` rather than `ReachedEnd`: at the speed when animated, racing otherwise. A race to a time the run was computed past already replays to there instead.
- **Time modes:** `Continuous`, or `Skipping`, where no gap between instants takes longer than a set wall time (0.25 s to start with). Results don't depend on it.
- **Interventions** (Pause, a stop by hand, a process time, clearing statistics) take effect at shown time, after everything else at it, and discard the computed future. What is left of that instant, such as at a breakpoint, is sent first. They go in an intervention log, so the same seed and the same log give the same result.
- **Backlog:** sending never blocks the session thread. Past `OUTPUT_BACKLOG_LIMIT` (256) unread outputs it stops releasing until they are read, keeps handling commands and drops nothing. A UI drains the channel every frame.
- **Clock:** wall time comes from a `Clock`. Tests use a fake clock with `sync`, which blocks until the session has handled earlier commands and shown time has reached the clock.

### Checkpoints and replay

A checkpoint is a clone of the run plus how much of the intervention log is in it. To reach an earlier instant, the session restores the nearest earlier checkpoint and replays with recording off, applying the logged interventions it passes. Going back drops the computed future, later log entries and their checkpoints. `step_back` finds the instant before the one on screen the same way, so nothing remembers past instants. Checkpoints are taken every 100,000 events within a memory budget (256 MB by default); past it, every other checkpoint in the older half goes, and the one from Init always stays.

## Picture

`Picture` (`src/picture.rs`) is what the user knows about a run at shown time. A UI feeds it every output in order through `observe`. A full state replaces it; occurrences then update each object's contents, process state, interruptions with when each began, the MUs it is receiving, each MU on a conveyor's motion (`ObjectPicture::motion`) and each MU in work with its own completion time, so a Station with capacity draws right. Statistics and waiting predecessors come only from a full state. A live session records the decision record too, and the picture pairs each `Decided` occurrence with the next decision sent before it and keeps each MU's latest 20 decisions while the MU is in the run (`decisions_of`), each with where the MU went, dropping an MU's as it leaves and, on a full state, those after its time and of MUs no longer in the run. It holds nothing about drawing, so a 2D view, a 3D view and tests read the same thing.

## UI

`crabsim-ui` (`ui/`) is a Bevy application with egui panels (ADR 0006). All of its window but the canvas's shapes is a crate without Bevy, `crabsim-window` (`ui/window/`), so tests can open it (ADR 0050). `ui/window/CLAUDE.md` describes every part in detail; this is the map.

- **The project:** started on a crabsim file, or without one on a start screen (new, open, the files last open, the demo); `--models <folder>` opens a models folder instead. It reaches the project only through the catalogue, as `Source::Ui`, holding `user.lock`: opening a file again brings its window to the front, and a second file opens in a window of its own. The File menu saves, shares a copy, shows what takes the room and writes a readable folder, all off the drawing thread. A Models panel lists the model files, marking those with problems, which open, are drawn as far as they can be read and can be edited, but run only once fixed (ADR 0041), and a Libraries panel shows one tree of the model's own classes and code in folders, crabsim's built-in classes and the libraries the model uses, with the macros under it.
- **Running:** the model clicked runs in a live session, at 60 times real time to start with, drawn in 2D as flat meshes under an orthographic camera: state colours, connections, names that shrink with the model, conveyors as bands with their paths, cross conveyors with their sides, MUs at their own footprint when zoomed in and slow enough to follow. The top bar has Play, which chooses the model as it is or one of its scenarios (`playing.rs`, ADR 0043), Init, Start, Halt, Reset (with Keep changes), stepping back and forward, Go to, Animate, speed, time mode, the seed, an end time and a measuring period. Each intervention leaves a mark on a strip under the top bar, and going back past one asks first.
- **Object windows:** each instance can have a floating window of its own (`inspector.rs`), with its States, Now, Interventions, Statistics, Attributes and Actions; the docked Inspector tab sums up the selection. Before Init or after Reset every attribute is edited through the change operations (`set_instance_values`), with where each value comes from.
- **Building** with no run in progress: new models, classes dragged onto the canvas, connections dragged from a handle, moving, renaming, removing, making a class from an instance, a conveyor's path and attach, all through the change operations, a gesture of several as one `call_together` step; refused ones while an agent holds the file offer "Change anyway".
- **Keyboard** (`keys.rs`): vim-like keys for moving, selecting and running, `:` for the command language (`run_commands`), macros, and `u` and Ctrl+R for undo and redo through the change history (`history.rs`).
- **Tabs and windows:** Paths (routes, weights and strategies drawn on the canvas, `paths.rs`), Agents (who holds which model, with the user's controls, and the model's history), a statistics window (throughput, lead time, the likely bottleneck, every Station's shares, intervals once measuring periods are complete), What the model must do in the dock under the canvas (a block per scenario with its changed values as one table, `scenario_table.rs` drawn by `scenario_grid.rs`, and its expectations, the requests waiting, the next step, `status.rs`, `scenarios.rs`, drawn by `must_do.rs`, with the layout rules above them, judged by the window itself after each change, `layout_rules.rs`), read away from the drawing thread (`behind.rs`), and the chat, docked or popped out, hosting an agent over ACP (`chat.rs`, `agents.rs`, `markdown.rs`).
- **Tables and lists:** each has an icon on the canvas, and a double-click opens its grid (`tables.rs`, `table_window.rs`). Cells are typed or pasted from a spreadsheet, columns are changed in a form, and a CSV file is read or written only when its button is pressed (`table_files.rs`). During a run the grid shows the run's rows (`run_tables.rs`), and Reset saves those of tables that keep their changes.
- **Layouts** (ADR 0046): the Layout panel (`layouts.rs`, `layout_windows.rs`) lists the folder's layouts with the models that stand in each, adds a DXF drawing to one, and sets its strength, layers and place. The drawing shows under the open model, or alone for a layout it doesn't stand in. A DXF is read by `crabsim-dxf` (`ui/dxf/`) away from the drawing thread and drawn below everything (`drawing_files.rs`, `drawing_scene.rs`, `docs/design/drawings.md`). The panel's Hall section (`hall.rs`, `hall_section.rs`, `hall_scene.rs`) sets the hall's walls, pillars and areas kept clear, typed or dragged on the canvas, where the objects that don't fit in it are outlined in red, also while they are dragged. It can also find them in a drawing: the user ticks the layers that show walls, pillars and areas, checks what was found on the canvas, and uses it as the hall (`finding.rs`, `finding_window.rs`).
- **Pacing** (`pace.rs`): a halted window draws nothing once things settle, a running one at most about 60 frames a second; egui's delayed repaints wake the window through an `Alarm` thread. Every wall time the view state gets reads the window's own clock, since Bevy's `Time<Real>` is a frame old, seconds old after an idle spell.

Its logic is in plain Rust, tested without a window (`ui/window/tests/`, against a real live session on a fake clock and a real catalogue on a temporary folder):

- `ui/window/src/flaws.rs` — what is wrong with the open model: its problems, each with what it is about, the objects drawn as placeholders and the connections a run can't have.
- `ui/window/src/workspace.rs` — what the window works on: the models folder through the catalogue, the model list, the model open and laid out, its problems, the seed, sessions built from them, and the building actions, each one call of a change operation or one `call_together` step. `check` is the one seam for noticing the open file changed.
- `ui/window/src/view.rs` — the view state: from the `ModelDescription`, the session's outputs and wall time, it works out what is drawn, which controls are offered and whether frames are needed.
- `ui/window/src/inspector.rs`, `attributes.rs`, `help.rs`, `decisions.rs` — object windows, their fields, what each state means, and an MU's decisions.
- `ui/window/src/editing.rs`, `history.rs`, `status.rs` — claims, the change history and the Status window as the window shows them.
- `ui/window/src/keys.rs`, `paths.rs`, `camera.rs`, `marks.rs`, `pace.rs` — the keyboard, the Paths tab, where the view looks, the interventions made, and how often the window draws.
- `ui/window/src/chat.rs`, `agents.rs`, `markdown.rs`, `fetch.rs` — the chat panel, its agent, the agent's Markdown with objects linked, and fetching over HTTPS.
- `ui/src/main.rs` — the program: Bevy, the canvas's shapes and the operating system's windows.
- `ui/window/src/window.rs` — the window: what the mouse does on the canvas and everything egui draws, only what the view state says. Panels are plain functions taking `&mut egui::Ui`.

The rules from ADR 0006: the engine never depends on Bevy, Bevy's ECS stays in the UI crate, and the Picture has no Bevy types.

## Code references

- `LiveSession`, `SessionOutput`, `SessionSettings`, `TimeMode`, `Clock` — `src/live_session.rs`
- `Picture`, `ObjectPicture` — `src/picture.rs`
- `ViewState` — `ui/window/src/view.rs`
- ADR 0002 (read-ahead session), ADR 0006 (UI technology) — `docs/adr/`
