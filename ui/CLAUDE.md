# The program (`crabsim-ui`, `ui/`)

This file describes the program that puts crabsim's window on the screen, part of the **frontend** border. The window itself, all of its panels, windows, keys and gestures, is `crabsim-window`, without Bevy, described in `ui/window/CLAUDE.md` (ADR 0050). Read that one for nearly every change.

`crabsim-ui` is a Bevy application (ADR 0006) with only what needs Bevy:

- `src/main.rs`: `main()` and its options, the operating system's windows with their icons (the chat's and the Performance window's own too), the canvas's objects, connections and MUs as Bevy shapes and lines, where its camera looks, and how often it draws and what wakes it (`cap_frames`, `honour_egui_repaints`, `set_the_waker`). Started on a crabsim file that a window already has, it leaves word for that window (`project_file::bring_forward`) and ends. A second file opened in the window starts this program once more (`open_another`), so each window is a process of its own. `name_the_window` writes the file's name in the operating system's title. Each frame it hands the mouse to `window::before_panels`, draws the canvas, and calls `window::panels` in egui's pass.
- `src/file_dialog.rs`: Windows' own dialogs for choosing a file or folder, given to the window as `files.picker`. Elsewhere there is none, and the window asks for the place in a field.
- `src/drawing_scene.rs` and `src/hall_scene.rs`: a drawing's lines and fills, and a layout's hall, on the canvas.

A rule for what happens when something is clicked, dragged or typed doesn't belong here, since no test can reach it: it goes into `crabsim-window`. GitHub only compiles this crate, so look at the real window after changing it.

`ui/dxf/` and `ui/top-view/` are crates of their own, listed in `ui/window/CLAUDE.md`.
