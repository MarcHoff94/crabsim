# The layout file

A **layout** (ADR 0046, spec issue 416) says where a line has to fit. It is a file of its own that models name, so variants of a line can stand in the same one, and a run never reads it. This page describes the file, version 1, and a model's `layout`. It holds drawings to look at and the hall crabsim checks models against. The operations on layouts are below (PR L2).

## Where layouts are

- A layout is `layouts/<name>.json` in the models folder. Its name is its file's, so a file isn't renamed without the models that name it.
- Its drawings are DXF files in `layouts/drawings/`, which layouts can share. crabsim never changes them. How the window reads and draws them is in [drawings.md](drawings.md).
- A layout is told from a model by its content: it has a `layout_version`, and a model a `format_version`. So an older model file in a folder that happens to be called `layouts` stays a model (`is_layout`). Reading one as the other gives one problem, saying which it is.

## The file

```json
{
  "$schema": "../layout-file.schema.json",
  "layout_version": 1,
  "description": "Hall 3 as built",
  "drawings": [
    { "file": "machines.dxf" },
    {
      "file": "hall 3.dxf",
      "unit": "cm",
      "scale": "1:100",
      "base_point": { "x": 345678.5, "y": 5512345 },
      "position": { "x": -2.5, "y": 1 },
      "rotation_degrees": 90,
      "strength": "40%",
      "layers_off": ["Dimensions"]
    }
  ],
  "hall": {
    "outline": [
      [0, 0],
      [72, 0],
      [72, 48],
      [0, 48]
    ],
    "wall_height": 8,
    "pillars": [
      { "size": [0.5, 0.5], "every": [12, 12], "from": [12, 12], "to": [60, 36] },
      { "size": [0.3, 0.4], "at": [30, 18], "height": 3 }
    ],
    "keep_clear": [
      { "name": "Aisle", "area": [[0, 30], [72, 30], [72, 34], [0, 34]], "up_to": 4 }
    ],
    "clearance": 0.5
  }
}
```

- `layout_version` is required, and is 1.
- `$schema` and `description` are optional, as in a model file.
- `drawings` is optional, the first drawn lowest.
- `hall` is optional, and so is everything in it.

Of a drawing, only `file` is required:

- `file` is the DXF's name in `layouts/drawings/`, without a folder. A layout shows a file once, so its name says which drawing is meant.
- `unit` is what the drawing's coordinates are in: `mm`, `cm`, `dm`, `m`, `km`, `in` or `ft`. Left out, it is the one the DXF names (`$INSUNITS`). It is given where the DXF names none, or a wrong one, so it goes before the DXF's.
- `scale` is `1:1` when left out, as CAD drawings nearly always are. `"1:100"` with the unit `cm` means that 1 cm on the drawing is 100 cm in the hall. It is text only: a plain `100` could mean either way round.
- `base_point` is the point of the drawing that lies at `position` and that it turns about, in the drawing's own coordinates and unit, `0, 0` when left out. A site plan's coordinates can be thousands of kilometres from its zero, and with its lower left corner as the base point, `position` and `rotation_degrees` stay small numbers a person can read. It is written down rather than worked out from the drawing each time, so a newer version of the DXF that reaches further lands where the old one did.
- `position`, in metres, and `rotation_degrees`, counter-clockwise, say where the base point lies in the layout and how the drawing is turned about it. Both are 0 when left out.
- `strength` is how strongly it is drawn, from `"0%"` to `"100%"`, which it is when left out.
- `layers_off` lists the layers switched off, by their names in the DXF, which know no capitals. Every other layer shows, so a layer that a newer version of the DXF adds does too.

`Drawing::in_layout` works out where a point of a drawing lies in the layout, for whoever draws or measures it.

Saving writes one canonical form, as for a model: keys in the order above, what is at its default left out, and each point of the hall on one line.

## The hall

The hall is data rather than a picture, since a DXF doesn't say that a square is a pillar. Its lengths are in metres, or text with a unit (`"600 mm"`), in the layout's own coordinates, and its points and sizes are `[x, y]`. A hall of which only the pillars are known has only those.

- `outline` is the inside of the walls, corner by corner, either way round. It may have any shape that doesn't cross itself. A list that ends where it began, as many programs write it, is read without its last corner.
- `wall_height` is for a view. Nothing is checked against it.
- `pillars` lists pillars of one size each, their sides along the layout's axes: a single one with its middle in `at`, or a grid with one `every` so far, `from` its first to `to` its last. `size` is required, since specifications leave it out: who writes the hall asks for it, or says in the `description` what is assumed. A round pillar is written as the square around it. Without a `height` they reach the roof.
- `keep_clear` lists named areas where no object may stand, each of any shape, `up_to` a height or all the way.
- `clearance` is the distance objects keep from the walls and the pillars, 0 when left out. It doesn't count for areas, which are drawn as large as they have to be, nor between objects.

A hall has at most 10,000 pillars, and an outline or area at most 1,000 corners.

### What doesn't fit

`Model::misfits` compares every object that has a position with the hall, its shape being the one the overlap warnings use: a conveyor's band along its path, anything else the rectangle of its dimensions. A `Misfit` says which object, with what of the hall, how far and where. There is at most one for the walls, one for the pillars, naming the worst and counting the others, and one for each area. `Model::misfits_of` does the same for one object, for a change that moved only that one.

- **Walls:** how far the object reaches out of the hall, or how close it is where the hall has a clearance.
- **Pillars:** how far the object has to move to be out of the pillar, or how close it is.
- **Areas:** how far it reaches in, or, where it crosses the area from one side to the other, how many square metres it takes.
- **Heights:** an object stands from its `z` to its height above that. One that is over a low pillar or over an area's `up_to` is out of its way, and a climbing conveyor only from where it is high enough. What lies wholly under the floor is out of an area's way but not of a pillar's.

It is a warning on the object, never a problem, and the model runs all the same.

### In the window

The Layout panel's Hall section (`ui/window/src/window/hall_section.rs`, spec issue 416, L6) sets all of it, under the open model or in a layout shown alone:

- **Typed:** the outline's length and width as a rectangle and where its lower left corner lies, the clearance, the wall height, and the values of each entry in the list of pillars and areas. An outline or area of another shape shows how many corners it has, and is changed in the file or by an agent; an area of any shape can still be moved.
- **Add pillars** asks for their size and the distance between them, and fills the hall with a grid that starts one distance from its lower left corner and leaves the walls free: 72 by 48 m with one every 12 m gives 5 by 3. Without a distance it is a single pillar. Without an outline it fills what the model takes.
- **Move on the canvas** has a press take hold of a pillar, a whole grid or an area; an object on it is not in the way. In a layout shown alone that needs no button. Meanwhile `u` and Ctrl+R step through the layout's history and Delete takes out the entry chosen.
- **What doesn't fit** has a red outline on the canvas, says why on hover, and is listed in the section. Objects are judged where they are drawn, so an object, a pillar or the whole layout being dragged shows it at once (`OutOfPlace` in `ui/window/src/hall.rs`).
- **Find it in the drawing** (`ui/window/src/finding.rs`, `finding_window.rs`, L11) opens a window with the drawing's layers and what each holds. The user ticks which show the walls, the pillars and the areas, and sees at each tick what was found, drawn on the canvas over the drawing and in words, with every note `read_drawing` gives. Pointing at a layer shows it alone. No layer is ticked beforehand, since a name is only a guess. **Use it as the hall** saves it as one change, which Undo takes back; Cancel, Esc and Stop looking leave everything as it was.
  - What was found takes the place of the hall's own outline, pillars or areas, each only when something of its kind was found, and the window says what goes. A tick keeps the hall's own pillars and areas beside it instead; those found again aren't there twice, and an area whose name is taken gets a number.
  - The clearance and the wall height stay. A pillar or area found where the hall has the same one keeps the height it was given, so a drawing can be read again after a change.

- **Agreed layout rules** keep agents from changing a hall ("Operations" below), so the panel says so under the layout's name while the open model has any. The user changes it as before, and rules about the hall are judged again in What the model must do once a drag ends.

### The layout figures

`Model::layout_figures` works out what describes a model's layout without a run: `floor_space_m2`, `floor_length_m` (along x) and `floor_width_m` (along y) of the rectangle around all objects along the model's axes; `cross_conveyors`; `curves`, the segments of conveyors' paths that bend; `overlaps`, the pairs of objects taking the same floor, also where one passes under the other; `collisions`, those of them that would run into each other; and `out_of_place`, the objects that don't fit in the hall, or none when no hall is known. Objects without a position count for no figure about places. Layout rules are expectations on these figures and on the size of MUs, judged without a run: "Layout rules" in [model-file.md](model-file.md).

## A model's `layout`

```json
"layout": { "name": "hall 3", "position": { "x": 4, "y": 2.5 }, "rotation_degrees": 90 }
```

`position`, in metres, and `rotation_degrees`, counter-clockwise, say where the layout's zero lies in the model and how the layout is turned about it. Both are 0 when left out. The model's own objects stay where they are, so the layout is what moves (`LayoutUse::in_model`). The model file's format version stayed 5.

## Checks

`crabsim_model::load_layout` reads a file and returns the `Layout` or every problem in it at once, each with a JSON Pointer, and never panics; `Layout::check` gives the same for one built in code. Names of layouts and drawings are names a file can have on every system: no `/`, `\`, `:`, `*`, `?`, `"`, `<`, `>` or `|`, no space at either end and no full stop at the end.

What depends on the folder is a warning, never a problem, since neither stops a run:

- **A layout that isn't there,** can't be read or has problems: `Model::layout_warnings`, at `/layout/name`. It takes the project the layout is in (a `TreeFolder`, such as a models folder), which `Model::warnings` doesn't know. `Model::layout_in` gives the layout itself, or this warning.
- **An object that doesn't fit in the hall:** `Model::layout_warnings` too, at the object.
- **Pillars outside the hall's outline:** `Layout::warnings`, at the entry in `pillars`.
- **A drawing whose DXF isn't there:** `Layout::warnings`, at the drawing's `file`.

## Operations

A layout is a file like a model's to every operation that takes a path: `claim_model`, `release_model`, `copy_model`, `delete_model`, `undo_model`, `redo_model`, `get_history`, `adopt_model`, `validate_model`, and the user's `take_model` and `revoke_claim` take `layouts/hall 3.json`. So one editor changes a layout at a time, and its changes have a history and can be taken back, exactly as with a model (ADR 0011, ADR 0017). Three operations are its own (`catalogue/src/layouts.rs`), and `draw_model` (`catalogue/src/draw.rs`) shows one:

- **`get_layouts { path? }`** gives every layout, or one: its `name`, `path`, `file_hash` and `description`, its `drawings` and its `hall` as `set_layout` takes them, the models that stand in it (`used_by`), its problems and warnings, and `changed_outside` when it must be adopted first. `files` are the DXF files in `layouts/drawings/`.
- **`set_layout { path, description?, drawings?, remove_drawings?, hall?, expected_hash? }`** makes the layout or changes it. A drawing is named by its `file`: one the layout shows already keeps what is left out, and another is added on top. All of a call applies or none, and unlike a model a layout is never saved with problems. With `from`, a DXF is copied into `layouts/drawings/` first: an agent's from its drafts folder, the user's from anywhere. Another file of that name is replaced only with `replace: true`, since other layouts may show it. A DWG is refused, saying to save it as DXF. In `hall` a part given (`outline`, `wall_height`, `pillars`, `keep_clear`, `clearance`) replaces that whole part, one left out stays, and `[]` or 0 removes it; what is wrong with one comes back at its pointer in the file, and pillars without a size with "ask for it, or write in the layout's `description` what is assumed". The hall's form is `syntax`'s kind `hall` and the format's topic `layouts`.
- **`use_layout { path, layout, position?, rotation_degrees?, expected_hash? }`** has a model stand in a layout that is there, or with `""` in none. It is a change of the model, like any change operation. The place stays when left out, and starts at 0 for another layout.
- **`draw_model { path, around?, drawings? }`** gives a picture from above, a PNG, of a model in its layout's hall, of the area around some of its objects, or of a layout's hall alone, and with `drawings` the CAD drawings too. What is where and in which colours comes from `crabsim-top-view` (`ui/top-view/`), which the window's canvas draws from as well, so the two can't drift apart; `catalogue/src/paint.rs` puts it into pixels. What a still picture needs is added: a ruler in metres, objects' edges, so those that touch or overlap are told apart, red outlines around what doesn't fit, and names that never cover each other, those without room counted. Its longest side is at most 1,568 pixels. A model with problems is drawn as far as it can be read. The answer says the area shown, the scale and `out_of_place`. The PNG is in the output's `image` in Base64, which a front-end takes out (`take_image`): `crabsim-mcp` gives it as an image in the answer, and `crabsim call` writes it to `.crabsim/images/<model>.png` and gives its `file`.
- **`read_drawing { path, file?, walls?, pillars?, keep_clear?, full? }`** (PR L10, `catalogue/src/drawings.rs`) reads a DXF the layout shows. Without layers it tells what each holds; with layers named it gives the hall found in them. See "A hall from a drawing" below.

**What doesn't fit, told to agents:** `validate_model` gives a warning for each object. A wrong hall, or one in the wrong place, puts nearly every object outside it, so where more than ten objects don't fit with the same part (the walls, the pillars, one area), the five worst are given and the rest in one warning with their `count`, saying to check the hall first when they are more than a third of the model. The window, which marks each object, gets every one. `describe_model`'s `floor` gives the layout figures, and counts those out of place.

A layout models stand in isn't deleted: the refusal names them. No operation renames one (copy it, have its models use the copy, delete it), changes the order of its drawings or deletes a DXF. Connecting a model to another layout doesn't outdate its scenarios' checks, since no run reads a layout. Changing a layout changes it for every model that stands in it.

**What an agreed layout rule keeps from agents** (ADR 0046, PR L8, `catalogue/src/layout_rules.rs`): an agent held to a rule could otherwise move the pillar instead of the station. So once a layout has a hall and a model with any agreed layout rule stands in it, only the user changes the layout, whichever operation it is: `set_layout`, undoing, redoing, adopting or deleting it, or replacing a DXF it shows, also through another layout. The same holds for where that model stands (`use_layout`, or writing the whole file). To propose another hall, an agent copies the layout, changes the copy and asks the user to have the model stand in it. Before there is a hall nothing can be judged against it, so an agent may still draw the first one and put a model in it. What the rules themselves do is in `docs/design/model-file.md`, "Layout rules".

**What they cost:** nothing in a run. `get_layouts` reads every model file in the folder to say who stands in what, about 100 ms for ten models of 1.7 MB (`what_layouts_cost_beside_large_models_and_drawings`, a debug build in the container, 2026-12-24), so a front-end that draws calls it away from its drawing thread, as it does `set_layout` with `from`, which copies the DXF. `draw_model` takes 0.2 s for a model of 56 objects and 1 s for one of 5,000, in a debug build.

## A hall from a drawing

A DXF doesn't say that a square is a pillar, so somebody names the layers and confirms what was found (ADR 0046). `read_drawing` changes nothing; `set_layout` takes its `hall` as it is.

**What the layers hold** (`layers`): for each the number of lines, closed polylines, circles, hatches, texts and so on, blocks taken apart, with the most common blocks and sizes of what is closed, and some texts. 24 closed shapes of 0.5 x 0.5 m are pillars, whatever the layer is called.

**What is found** (`catalogue/src/hall_finder.rs`), all from what is closed: closed lines, circles, hatches and fills, and what single lines and arcs close together where their ends meet within 5 mm. Lines that end by themselves, such as a grid's axes, count for nothing.

- **`walls` give `outline`:** the largest closed line that takes at least half of all that is on the layers. Of walls drawn by both their sides it is the inner one, and of one drawn as a wide line its inside. Where nothing closes around the hall, as with a gate left open, it is the rectangle around all of it, and a note says so.
- **`pillars`:** the rectangle around each group of closed shapes that touch, so a profile, its plate and the hatch in it are one pillar. More than 3 m or less than 40 mm is left out and counted in a note. A round pillar is the square around it, and one turned against the axes the rectangle around it, which a note says. Sizes and places less than 5 mm apart are the same. Pillars standing evenly, three or more, become one entry with `every`.
- **`keep_clear`:** each closed shape of 0.1 m² or more that isn't within another, named by the text in it on its own layer or else by the layer. Curves become corners at most 2 cm off.

Everything is in the layout's metres, where the drawing lies in it, so the drawing's unit, scale and place are set first. A drawing that names no unit is refused, with its size in its own units. What is given can always be saved: an outline that crosses itself becomes the rectangle, an area that does is left out, both with a note.

**For agents** more than 50 entries of pillars or areas are cut to the first 50 with a note, and more than 60 layers told by name alone, unless `full` is given. The window gets everything.

**Cost:** the whole DXF is read at each call: 0.14 s for one of 100,000 lines, with crabsim's start, through the release CLI in the cloud container, and 0.5 s of work to look for walls, pillars and areas in all of its lines; 10,000 pillars, in a grid or anywhere, take 0.2 s (2026-12-25). A front-end that draws calls it away from its drawing thread, as the window does: with 100,000 lines and 10,000 pillars it shows what was found 0.2 s after a tick, no frame waiting.

**Not there:** walls drawn as several wide lines, pillars drawn as wide rings, 3D bodies, and heights, which a drawing seen from above doesn't give.

## The JSON Schema

`models/layout-file.schema.json` is generated from mirror types in `model/src/schema.rs` (`LayoutFile`), and `model/tests/layout_file.rs` keeps it from drifting from the reader. After changing the format, write it again with:

```bash
cargo test -p crabsim-model --test layout_file -- --ignored write_the_layout_schema_file
```
