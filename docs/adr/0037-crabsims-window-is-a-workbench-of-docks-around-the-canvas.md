# crabsim's window is a workbench of docks around the canvas

crabsim's window is a **workbench**: the canvas in the middle, an **icon rail** on the far left that switches the **left panel** (for finding things), a **bottom dock** under the canvas (for working through things), and the chat docked on the right. The top bar holds the model, the **command palette** and the run controls. Results have one home, the bottom dock's Results tab, and verifying and validating happen inside the main window, in its "What the model must do" tab. Object windows float over the canvas and stack like desktop windows, and each can be maximized. The window is dark by default.

We decided it with the owner on 2026-12-12 and 2026-12-13, in the design round on the window's vision, run by the frontend specialist. The owner reviewed three clickable mockups of the seat line from the trial of 2026-12-07 (a workbench, a canvas-first window and a guided path of steps), chose the workbench, and kept the guided path's steps and the canvas-first window's icon rail inside it. The mockups are on the design canvas "crabsim UI directions" (https://claude.ai/artifact/CcU7kAMMkcDAbVATJLFxVz), board A2.

The round started from a review of today's window: a two-row top bar of about 25 controls, up to six banners, a left column, the canvas, a right column of four tabs (Inspector, Paths, Agents, Runs), the chat as a second right panel or a window of its own, floating windows for each object and class and for Statistics, Log, Performance, Keys, Validation and an experiment's table, and the Status window as a separate window on the system. Results showed in five places. The owner named finding results, a look with poor contrast and small type, and windows piling up as what hurt most, and said he barely used the right column, the Agents tab least of all.

## Decision

- **Who it's for.** Building with an agent is the main way, and building by hand, exploring a model and verifying and validating it are just as important. The users are broader than simulation engineers: their main task is agreeing targets, constraints and premises with the agent. There is **one window, with depth revealed in place**: the first view shows what matters, and every figure or object opens a level deeper, down to every attribute and the keys. There is no simple mode or expert mode.
- **The top bar** holds the crabsim mark, the open model, the command palette, and the run controls: Init, step back, Start or Halt, step forward, Reset, the shown time (clicked to go to another), the speed, Animate on or off, a menu of run settings (seed, end time, measuring period, Keep changes, skipping gaps) and the chat's fold.
- **The icon rail** on the far left switches the left panel between Study, Models, Libraries and History, with Settings at its foot. Clicking the active icon folds the panel away and gives the canvas the room.
- **The left panel** is for finding things: the study's steps, the folder's models, the libraries of classes to drag onto the canvas, and the model's history.
- **The bottom dock** is for working through things that need width, as tabs: What the model must do, Results, Runs and Log. It folds to its tabs.
- **The chat** is docked on the right and folds into a narrow strip. Who holds the model, taking it over and releasing it move into the chat's header, and the model's history into the History panel.
- **Every dock can be maximized** by double-clicking its tabs or header, and resized by its edge.
- **Object windows float** over the canvas, can be resized or maximized, and stack like windows on the desktop, the newest in front.
- **Results have one home**, the Results tab: a run's key figures with their intervals, the bottleneck with its neighbours, the stations' table, the runs and the experiments with their variants. Figures on the canvas and in an object window link into it.
- **What the model must do** is a tab of the main window, with the next step, Verify and Validate, the agreed lines with their verdicts, the premises the agent keeps, and the user's own lines. A line that isn't met also shows as a badge on the canvas, on the objects it's about.
- **The command palette** (Ctrl K) finds every object, command and result by name, takes the command line's `:` lines, and shows each command's key. The vim-style keys stay, as the expert layer, and the palette is where they are found.
- **The look** is dark by default, with a light theme. Text is at least 14 px, and text and controls meet WCAG AA contrast (4.5:1). States keep one colour each throughout the window (the palette itself is issue 196's), and MUs are coloured by their class.
- **Words.** The window uses crabsim's terms (MU, Station, Drain) everywhere. Hover text is one or two sentences at most. A **? button** in an object window, and in each tab, gives a short explanation on a click.
- **The study's steps** (Goals, Model, Verify and validate, Experiments, Results) show in the Study panel, each with its status and the next step, a click opening its view. What a study is, and the libraries that replace the Classes panel, are design rounds of their own across borders, logged with the architect.

## Considered Options

- **A canvas-first window** (the canvas fills the screen, with floating drawers and a command palette). The owner kept its icon rail and palette and chose docks over floating drawers.
- **A guided path of steps** as the window's spine. The owner liked the steps and kept them as the Study panel, not as the whole window.
- **A simple mode and an expert mode.** Rejected: two windows drift apart and double the work. Depth is revealed in place instead.
- **Explanations on hover.** Rejected: hover text stays short, and explanations are behind ?.
- **Plain words in the first layer** ("part", "machine"). Rejected: files, agents and the glossary speak one language, and two vocabularies would confuse people when they talk to the agent.
- **A floating panel for the selection that replaces its content** rather than windows. The owner wants windows that can be maximized or kept resizable and stack, as on the desktop.

## Consequences

- The Inspector tab and the Agents tab go. The Statistics window becomes the Results tab, and the Status window, which was a window of its own on the system, becomes the What the model must do tab. The Paths tab's views move to the canvas's own controls, which the build spec settles.
- The `t` keys are renumbered to the docks' tabs and the rail's panels, and the palette lists them.
- The build is split into PRs inside the frontend border, the look first (palette, type, contrast, themes) since it fixes the most visible pain, then the docks, then the Results and What the model must do tabs, then the palette, then the object windows' maximizing and ? button. Issues 196, 291 and 292 fold into it.
- The window reaches models, runs and results only through the catalogue, as before (ADR 0007). Nothing in the engine changes, and nothing is drawn while the window is idle, as before.
- "Simulation study" in the glossary means several experiments of one model today. The owner's study, a set of expectations with the model swapped underneath, needs that entry settled in its own round.
