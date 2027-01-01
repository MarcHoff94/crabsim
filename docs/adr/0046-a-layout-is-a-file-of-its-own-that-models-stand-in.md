# A layout is a file of its own that models stand in

A **layout** is a file in the models folder that says where a line has to fit: CAD drawings to look at, and the **hall** crabsim checks against, which is an outline, pillars and areas kept clear. A model names the layout it stands in, and several models can share one. An object on a pillar gets a warning, a user can agree **layout rules** with an agent, such as "no curves", and an agent can look at a picture of what it built. A simulation run never reads any of it.

We decided it with the owner on 2026-12-24, in a grilling session of four rounds (23 questions), and specified it in [spec issue 416](https://github.com/MarcHoff94/crabsim/issues/416). It takes up issues 241, 243 and 238.

What we knew before deciding:

- **Most corrections in the trials were about the layout,** 11 of the owner's 26 messages. All four trial specifications or prompts asked for as little space as possible, and crabsim had no figure for it.
- **crabsim already warns** where objects overlap and where a conveyor's end doesn't meet its neighbour: 50 warnings on the first battery trial's final model today. What it doesn't know is the hall. Two stations of that model stand on pillars of the specification's 12 m grid.
- **There is no standard file for factory layouts.** Machine builders and simulation tools use DWG and DXF, German car makers DGN, building planners IFC. The [research](https://claude.ai/artifact/CoNkqXstRGV3cUFJH9WHmM) has the sources.
- **Reading a DXF is quick:** 100,000 lines in 0.2 s and a million in 2 s, with up to 1.7 GB of memory while reading, on made-up files of straight lines in a cloud container. Drawing them isn't measured yet.

## Decision

- **A layout is a file of its own,** in `layouts/`, listed in a Layout panel of the window and connected to a model there. The owner preferred this to a layout belonging to the open model. A model has at most one, and may shift and turn it to fit.
- **Changing a layout changes it for every model that uses it,** and the panel names them. Who wants another hall for one model copies the layout.
- **A drawing is shown as the CAD program shows it,** with its colours, line types, hatches and texts, under the model. Its layers can be switched on and off, and a slider makes it fainter, from 100%. A layout can hold several drawings. The DXF stays the customer's file, untouched beside the layout, so a newer version replaces it.
- **The scale comes from the file.** Where the DXF names no unit, the user gives unit and scale, such as 1:100 in cm, before the drawing shows. crabsim always says the size that results, since a file can name the wrong unit.
- **The hall is data, not a picture:** an outline, pillars as a grid or one by one, named areas to keep clear, and the distance to keep. A pillar's size is required, so an agent asks for it or says what it assumed. Walls, pillars and areas may have a height, for the 3D view to come and so that an overhead conveyor may cross an aisle. A person types or drags it, an agent writes it from a specification, and later crabsim reads it from a drawing's layers with the user confirming.
- **An object on a pillar, in an area kept clear, outside the hall or too close is a warning,** never refused.
- **Floor space is a figure:** the rectangle around all objects, in square metres.
- **Layout rules are expectations about the model itself.** They need no run and count in no scenario. crabsim judges them after each change and shows them in a Layout block above the scenarios. The first six: a fixed size for an MU class, no curves, nothing overlapping or crossing, everything inside the hall and clear of its pillars and areas, at most so many cross conveyors, at most so much floor space. Passing under another conveyor counts as crossing unless the user allows it, by agreeing on `model.collisions` instead of `model.overlaps`.
- **What an agreed rule does to an agent depends on the rule.** A change of a fixed size, or a curve, is refused at once. The others are judged, because moving objects one by one can break them for a moment. The user may break any, and it then shows as not met.
- **An agent may create a layout,** but only proposes changes to one that a model with an agreed layout rule uses. Otherwise it could move the pillar instead of the station.
- **Agents get a picture of the model,** drawn as the canvas shows it, whole or around an object, with the hall. An agent looks once before it shows the user a layout.
- **DXF first, IFC later.** DWG and DGN each belong to one vendor and wait.

## Considered Options

- **The hall inside the model file,** which the session settled first. Replaced by the owner's wish: variants of one line, and later a study's candidates, stand in the same hall, and copies of it would drift apart.
- **Drawings only,** without a hall. crabsim could check nothing, since a DXF doesn't say that a square is a pillar.
- **Machines and conveyors made from the drawing.** A drawing has no process times or routes, so most of the work would remain.
- **The drawing in one quiet grey.** Claude's proposal, to keep states easy to see. The owner wants the layout "with colors and everything", so there is a slider instead.
- **Refusing an object on a pillar.** A layout passes through such states while it is rearranged (ADR 0041).
- **Taking over one of the standards as crabsim's own file.** IFC describes whole buildings, LIF the tracks of driverless vehicles, and neither is a few lines a person or an agent writes right.
- **Relying on other MCP servers to read drawings.** Those found need a paid membership, a CAD program or only write DXF. The user can add them, and crabsim reads DXF itself.

## Consequences

- **Performance:** nothing in a run changes, and a run without a window never opens a layout. The window reads a drawing away from its drawing thread and never waits for it. The bar is 100,000 lines on screen within a second, with panning and zooming as smooth as without. It is measured on the owner's PC before the first step counts as done.
- **A layout file is changed like a model file:** through operations, by one editor at a time, with history and undo (ADR 0011, 0013, 0017).
- **The model file** gains the name of its layout with its shift and turn, and layout rules among its expectations.
- **The canvas already draws through a 3D camera** (ADR 0006), so drawings and hall lie on its floor. The 3D view is a round of its own.
- **Studies (ADR 0039)** can hold one layout for all candidates.

## Amends

- **ADR 0043:** an expectation about the layout counts in no scenario.
- **The layout image** planned in `docs/agents/handoff.md` becomes a layout's drawing. Pictures such as PNG aren't part of this.

## Amended on 2026-12-29 (ADR 0049), built on 2026-12-30

- Layouts and their drawings lie in the crabsim file, under the same paths, `layouts/` and `layouts/drawings/`.

## Amended on 2026-12-30 (ADR 0051), not built yet

A run reads the hall's outline and pillars, and where objects stand, in a model with a driving area, since vehicles drive around them. Changing them makes such a model's checks outdated. Models without one are as decided here.

## Amended on 2027-01-01 (ADR 0052), not built yet

A layer may have a floor of its own, with a layout of its own, so a model can stand in several. What lies on the floor around it is checked against the layout around it, at its real place.
