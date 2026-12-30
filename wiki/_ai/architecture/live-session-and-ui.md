---
title: Live Session & UI (AI context)
for: architecture/live-session-and-ui.md
section: architecture
---

## Facts
- `LiveSession` owns a thread that builds the run from a closure, computes ahead into a buffer of instants, and releases by a `Clock`; the user sees shown time, the run is at computed time (ADR 0002)
- Commands: start, halt, reset, set_speed, set_time_mode, go_back, step_forward, step_back, locate_step_back, set_reset_keeps_changes, set_end_time, set_animation, go_to, request_state, pause, resume, stop_object, end_stop, set_process_time, clear_statistics
- Animation off: an advancing session races, recording nothing, ignoring speed, a full state a few times a second; `go_to(t)` goes back, or advances and halts at `t` as `Halted`, replaying to it if the run was computed past it
- Outputs: `Occurrences`, `Decisions` (just before the occurrences that stand for them), `ShownTime`, `State` (only at Init, after Reset, after going back, on request), `Status`, `Error`, `StepBackTarget { shown, to }` (answer to `locate_step_back`, changes nothing)
- UI step back: `ViewState::step_back()` gives `Now`, `Confirm(to)` or `Locate`; on `Locate` the window halts, sends `locate_step_back`, and `located_step_back()` decides once answered; any other command cancels
- End time: `set_end_time(Some(t))` (later than shown time) stops computing at `t` and halts there with everything at `t` done, status `ReachedEnd`; Start and step forward refused there (`AtEndTime`); not an intervention, kept by Reset and going back
- Time modes: `Continuous`, `Skipping` (no gap longer than 0.25 s wall time by default)
- Interventions act at shown time, after the rest of its instant (sent first), discard the computed future and go in an intervention log; Pause and a stop by hand reach the run through `schedule_event`
- Checkpoint = clone of the run + log position; going back restores the nearest earlier one and replays with recording off; every 100,000 events within 256 MB, thinning the older half, Init's always kept
- `Picture`: what the user knows at shown time, fed every output in order; contents, states, interruptions, MUs being received, conveyor motion, each MU in work with its completion time; statistics and waiting predecessors only from a full state; each MU's latest 20 decisions while it is in the run (`decisions_of`), a live session recording the decision record
- UI (`ui/`, `ui/window/CLAUDE.md` has every detail): Bevy + egui; started on a crabsim file, else a start screen (New, Open, recent files, demo), one window a file, or on `--models <folder>`; reaches the project only through the catalogue as `Source::Ui` holding `user.lock`; opening, saving and sharing run off the drawing thread (`file_windows.rs`); Models and Libraries panels; runs the model clicked in a live session (60x to start), 2D flat meshes, conveyors as bands, cross conveyors with sides, MUs at their footprint when zoomed in and slow
- A model with problems (`ui/window/src/flaws.rs`, ADR 0041) opens, is drawn from `Model::sketch` with a mark on each object and connection a problem is about, and is edited by hand, an edit refused only for a problem it would add; it never runs until fixed, its session being on an empty model
- Top bar: Play (the model as it is or one of its scenarios, chosen before Init), Init, Start, Halt, Reset (Keep changes), step back/forward, Go to, Animate, speed, time mode, seed, end time, measuring period; intervention marks under it
- Object windows per instance (`inspector.rs`) and a docked Inspector summary; attributes edited via the change operations (`set_instance_values`) before Init or after Reset; building with no run in progress (drag classes, connect handles, move, rename, remove, make class, paths, attach), "Change anyway" while an agent holds the file
- Keyboard (`keys.rs`): vim-like motions and run keys, `:` command line (`run_commands`), macros, `u`/Ctrl+R undo/redo (`history.rs`)
- Paths tab, Agents tab (claims, user's controls, history), statistics window, What the model must do in the bottom dock (a block per scenario: changed values as one table (`scenario_table.rs`, `scenario_grid.rs`), expectations; requests; next step; `status.rs`, `scenarios.rs`, `must_do.rs`; above the scenarios the agreed layout rules, judged by the window after each change of the model or hall through `Model::judge_layout_rules`, `layout_rules.rs`), read off the drawing thread (`behind.rs`), chat docked or popped out hosting an ACP agent (`chat.rs`, `agents.rs`, `markdown.rs`)
- Tables and lists (ADR 0044): an icon on the canvas, a double-click opens the grid (`tables.rs`, `table_window.rs`): typed, pasted from a spreadsheet, columns in a form, a CSV file read or written on a button only (`table_files.rs`). During a run it shows the run's rows (`run_tables.rs`); Reset saves those of tables with `reset_to_default` false.
- Layout panel (ADR 0046; `layouts.rs`, `layout_windows.rs`): the folder's layouts, who stands in them, a DXF drawing's strength, layers, unit and place; drawn under the open model or alone (`drawing_files.rs`, `drawing_scene.rs`, reader `ui/dxf/` = `crabsim-dxf`, `docs/design/drawings.md`); the hall's walls, pillars and areas typed or dragged, what doesn't fit outlined in red (`hall.rs`, `hall_section.rs`, `hall_scene.rs`) or found in the layers of a drawing the user ticks (`finding.rs`, `finding_window.rs`)
- Pacing (`pace.rs`): frames capped at about 60/s, idle when halted, egui's delayed repaints woken by an `Alarm` thread; every wall time comes from the window's own clock (`Ui::clock`), since Bevy's `Time<Real>` is the previous frame's render instant, seconds old after idling
- UI logic in plain Rust, tested without a window: `workspace.rs`, `view.rs`, `inspector.rs`, `attributes.rs`, `editing.rs`, `history.rs`, `status.rs`, `scenarios.rs`, `behind.rs`, `keys.rs`, `paths.rs`, `chat.rs`, `agents.rs`, `camera.rs`, `marks.rs`, `pace.rs`; `main.rs` only draws

## Invariants
- Sending never blocks the session thread; past 256 unread outputs it stops releasing, drops nothing
- Engine never depends on Bevy; Picture has no Bevy types; panels are plain functions of `&mut egui::Ui`
- Nothing in a UI may affect results

## Code locations
- `src/live_session.rs`, `src/picture.rs`, `ui/window/src/view.rs`, `ui/window/src/window.rs`
