# Frontend specialist's memory

## Direction

Marcus's. Agents propose changes in a PR or reply, and never edit this section themselves.

- The frontend is about the user's experience: an application that is easy to find one's way around. Marcus sees the experience as one of crabsim's major problems today (2026-12-11).
- There is no clear vision yet of how crabsim's window should look in the end. It is worked out with Marcus in a design round before larger UI work is built (2026-12-11).
- The first job is a review of today's window against the trial recordings, for where people and agents lost their way, as the input to that round.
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
- What a study is and the libraries that replace the Classes panel are rounds of their own across borders, logged with the architect (2026-12-13).

## Lessons

- `ui/src/main.rs` held 10,857 lines and 181 functions on 2026-12-11: every window, tab, dialog and the chat's drawing. Logic that lives in the plain-Rust modules can be tested without a window; drawing in `main.rs` can't.
- The UI isn't built in CI, and clippy had errors in it that predate CI (2026-12-08). Building it in a cloud session needs `apt-get update` and then `libasound2-dev libudev-dev`.
- The trial recordings are in the project's files under `trials/`, each with its chat log (`chat-*.acp`) and models. They mainly tested agents: Marcus watched and corrected in chat there, which says little about how he builds by hand, so don't read his whole workflow from them.
- Marcus decides the window's feel from pictures, not descriptions. Clickable mockups on a Design canvas artifact worked: one board per direction, the same scenario (the seat line) in the same moments, with shared parts imported (`dc-import`) so a change lands everywhere. A thread's preview card can't play a prototype; it has to be opened in its own tab.
