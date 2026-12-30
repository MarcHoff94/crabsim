# The program (`crabsim-ui`, `ui/`)

This file describes the program that puts crabsim's window on the screen, part of the **frontend** border. The window itself, all of its panels, windows, keys and gestures, is `crabsim-window`, without Bevy, described in `ui/window/CLAUDE.md` (ADR 0050). Read that one for nearly every change.

`crabsim-ui` is a Bevy application (ADR 0006) with only what needs Bevy:

- `src/main.rs`: `main()` and its options, the operating system's windows with their icons (the chat's and the Performance window's own too), the canvas's objects, connections and MUs as Bevy shapes and lines, where its camera looks, and how often it draws and what wakes it (`cap_frames`, `honour_egui_repaints`, `set_the_waker`, `draw_until_ready`). Started on a crabsim file that a window already has, it leaves word for that window (`project_file::bring_forward`) and ends. A second file opened in the window starts this program once more (`open_another`), so each window is a process of its own. `name_the_window` writes the file's name in the operating system's title. Each frame it hands the mouse to `window::before_panels`, draws the canvas, and calls `window::panels` in egui's pass.
- `src/file_dialog.rs`: Windows' own dialogs for choosing a file or folder, given to the window as `files.picker`. Elsewhere there is none, and the window asks for the place in a field.
- `src/on_windows.rs`: on Windows it is a program without a terminal, or one would open beside the window at every double-click. This has its words written to the terminal it was started from, if any, and says why it broke off in a dialog, as nobody would see it otherwise. Whatever it starts needs `creation_flags(0x0800_0000)`, or a terminal flashes up.
- `build.rs`: its icon (`logo/crabsim.ico`) and name on Windows.
- `src/drawing_scene.rs` and `src/hall_scene.rs`: a drawing's lines and fills, and a layout's hall, on the canvas.

`installer/` holds the installer for Windows, how a release is made and how both are tried on GitHub (spec issue 478, F12): read its `README.md`. What the installer puts beside the program tells it that it was installed: `unins000.exe`, without which it never looks for a newer crabsim, and `example.crabsim`, which the start screen's demo is a copy of. After the window has gone `main` starts the installer of a newer one, if the user asked for it (`Updates::at_the_end`). `--updates <address>` tries that on a release of one's own.

A rule for what happens when something is clicked, dragged or typed doesn't belong here, since no test can reach it: it goes into `crabsim-window`. GitHub only compiles this crate, so look at the real window after changing it.

`ui/dxf/` and `ui/top-view/` are crates of their own, listed in `ui/window/CLAUDE.md`.
