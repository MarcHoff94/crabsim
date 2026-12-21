# Frontend specialist's memory

## Direction

Marcus's. Agents propose changes in a PR or reply, and never edit this section themselves.

- The frontend is about the user's experience: an application that is easy to find one's way around. Marcus sees the experience as one of crabsim's major problems today (2026-12-11).
- An MU loaded on a carrier is drawn visibly on it, never disappearing (carriers round, 2026-12-10).
- In Marcus's words, from the UI vision round (2026-12-12 and 13, ADR 0037):
  - "building with an agent is the main way. but hand modelling still is equally important ... also model exploration is very important. It must be easy for the user to verify and validate the model"
  - "I'd like to give non simulation experts a simple UI where they see whats really relevant for them and dont overload them and as they keep working with crabsim they can explore more detailed features or a simulation expert can also easily dive deeper."
  - "i found finding results difficult, but also the current color scheme and layout feels very unpolished, e.g. the contrast and fontsize often is difficult to read. i like the canvas but we might a creative way of managing all the windows"
  - Windows: "i want to have both options like on windows, i can either maximize a window or keep it resizable and they stack on each other"
  - "light is ok but i want dark as default"
  - Hover: "a short text on hover is fine, one or two sentences max", and a "? button in the window when i open an object. The user can then click on it and gets a short explanation"
  - Of the mockups, "i like A the most currently", with the rail of steps as its own feature in A and B's dock on the left.

## Decisions

- The window is Bevy with egui panels (ADR 0006).
- Every state has one colour throughout the app.
- 2026-12-13, ADR 0037: the window is a workbench. A top bar (model, command palette, run controls with step back and forward, Animate and a run settings menu), an icon rail (Study, Models, Libraries, History, Settings) switching the left panel for finding things, the canvas, a bottom dock for working through things (What the model must do, Results, Runs, Log) and the chat docked right. Docks fold and maximize; object windows float, maximize and stack. Results have one home; verifying and validating happen in the main window, with verdict badges on the canvas. Inspector and Agents tabs go; the Statistics and Status windows become dock tabs. One window with depth revealed in place, no simple or expert mode. Dark by default, 14 px text at least, WCAG AA. crabsim's terms everywhere, hover text of one or two sentences, a ? button for explanations. Vim keys stay as the expert layer, shown in the palette.
- 2026-12-15, spec #297's leftover (issue 292's first ask): two tabs, not one Results home. Results is the live session at shown time; Runs browses the results store, the open model's runs by default (All models, a search), a chosen run's results on the right laid out like Results, an experiment's table there too. Object windows keep their own statistics, no link into Results. Run ids in the agent's chat messages link to Runs; an operation for the agent to switch the window itself, and agent reports, are the architect's backlog. Verdict badges on the canvas for not met and undecided lines, from each stage's latest check, with a Verdicts toggle beside Paths.
- 2026-12-17, ADR 0038 amended (issue 327): the Code group's On change is a table, one row per observed attribute with its function and that function's `with`; inherited rows show their class; a replaced or `off` row can be restored; the numbered `when` rows of 2026-12-16 go.
- What a study is and the libraries that replace the Classes panel are rounds of their own across borders, logged with the architect (2026-12-13).

## Lessons

- `ui/src/main.rs` held 10,857 lines and 181 functions on 2026-12-11: every window, tab, dialog and the chat's drawing. Logic that lives in the plain-Rust modules can be tested without a window; drawing in `main.rs` can't.
- The UI isn't built in CI, and clippy had errors in it that predate CI (2026-12-08). Building it in a cloud session needs `apt-get update` and then `libasound2-dev libudev-dev`.
- The trial recordings are in the project's files under `trials/`, each with its chat log (`chat-*.acp`) and models. They mainly tested agents: Marcus watched and corrected in chat there, which says little about how he builds by hand, so don't read his whole workflow from them.
- Marcus decides the window's feel from pictures, not descriptions. Clickable mockups on a Design canvas artifact worked: one board per direction, the same scenario (the seat line) in the same moments, with shared parts imported (`dc-import`) so a change lands everywhere. A thread's preview card can't play a prototype; it has to be opened in its own tab.
- The real window runs in a cloud session for screenshots (2026-12-14): `apt-get install xvfb mesa-vulkan-drivers libxkbcommon-x11-0 imagemagick xdotool`, `Xvfb :99 -screen 0 1600x1000x24 &`, run `target/ui/crabsim-ui` with `DISPLAY=:99`, `xdotool windowfocus` before typing, move the pointer before each click (egui misses a click without a hover first), and `import -window root` to capture. Never `pkill -f crabsim-ui`: it matches the shell that runs it. A model with code needs its module built into `code/<module>.wasm` first, with `crabsim-guest` by path.
- The canvas stacks by z in `main.rs` with little room (2026-12-14): MUs at 0.2, the searched outline and the connect handle at 0.2, the hovered at 0.22, the selected at 0.25, the box select at 0.3. Anything drawn above the MUs has to fit under the outlines, or it covers them: carried loads (ADR 0036) go 0.001 a level, capped at 16.
- 14-point text pushes rows that fitted at egui's 12.5 out of their room: the top bar's second row and the chat's header overlapped. The window's own tests (`unreadable_in_the_chat`) only catch it when their context is styled as the window's is (`styled()` in `main.rs`'s tests).
- egui sizes a resizable `Panel` by what was drawn in it last frame and keeps that as its size, so a panel whose contents are short shrinks to them and stays small (the bottom dock on an empty Log, 2026-12-14). Fill the panel (`set_min_height(available_height())`) and keep the size the user dragged to as the window's own, not egui's.
- Anything drawn over the canvas as an egui `Area` (the Paths bar, badges) has to give way while the bottom dock is maximized, or it covers the dock's tabs: check `ui.bottom.maximized()` (2026-12-15).
- The engine's `ObjectKind` is not what an object is: it reports an IndexingTable, AssemblyStation and DisassemblyStation as `Station` (2026-12-15, a Disassembly station's window said "Station" and listed a Station's states). Anything the window says about an object's type takes the built-in class from the model file: `workspace.model().instances[id].class` and `Workspace::built_in_of`.
- xdotool's `key ctrl+Down` in one call can arrive too fast for egui to see the modifier; `keydown ctrl`, `key Down`, `keyup ctrl` works for screenshots of key handling.
- A form that checks what is typed against the model file's own reading should call one public check in `crabsim-model` (such as `observer_entry_problem`) rather than copy its rules into the window, and check again at the end of the frame the field changed in, or the commit of that frame goes out with the last frame's verdict (2026-12-16, the observer form).
- Anything new along the canvas's foot, such as the window bar (issue 336), shares that space with the key line (`key_line`, an `Area` at the canvas's bottom minus 30), must give way to the maximized dock, and a window maximized to the canvas must stop above it or it hides the bar. Decide all three before drawing (review of ADR 0040, 2026-12-21).
- An observer's rows change one at a time (`edit_model` on `on_change.<attribute>`), so the On change table bypasses `Form::value`/`matches` and asks for its own `AttributeChange` per row; a refusal comes back as `on_change.<attribute>`, so the field matching a refusal to its attribute has to take the row paths too (issue 338, PR 4, 2026-12-21).
- Typing into a field under Xvfb needs `xdotool windowfocus` first even when a click already focused it in egui, or the keys go nowhere (2026-12-21).
