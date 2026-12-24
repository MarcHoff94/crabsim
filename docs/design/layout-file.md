# The layout file

A **layout** (ADR 0046, spec issue 416) says where a line has to fit. It is a file of its own that models name, so variants of a line can stand in the same one, and a run never reads it. This page describes the file, version 1, and a model's `layout`. It holds drawings to look at and the hall crabsim checks models against. Which operations change layouts, and the claims and history around them, belong to the catalogue (PR L2).

## Where layouts are

- A layout is `layouts/<name>.json` in the models folder. Its name is its file's, so a file isn't renamed without the models that name it.
- Its drawings are DXF files in `layouts/drawings/`, which layouts can share. crabsim never changes them.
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

### The layout figures

`Model::layout_figures` works out what describes a model's layout without a run: `floor_space_m2`, `floor_length_m` (along x) and `floor_width_m` (along y) of the rectangle around all objects along the model's axes; `cross_conveyors`; `curves`, the segments of conveyors' paths that bend; `overlaps`, the pairs of objects taking the same floor, also where one passes under the other; and `out_of_place`, the objects that don't fit in the hall, or none when no hall is known. Objects without a position count for no figure about places.

## A model's `layout`

```json
"layout": { "name": "hall 3", "position": { "x": 4, "y": 2.5 }, "rotation_degrees": 90 }
```

`position`, in metres, and `rotation_degrees`, counter-clockwise, say where the layout's zero lies in the model and how the layout is turned about it. Both are 0 when left out. The model's own objects stay where they are, so the layout is what moves (`LayoutUse::in_model`). The model file's format version stayed 5.

## Checks

`crabsim_model::load_layout` reads a file and returns the `Layout` or every problem in it at once, each with a JSON Pointer, and never panics; `Layout::check` gives the same for one built in code. Names of layouts and drawings are names a file can have on every system: no `/`, `\`, `:`, `*`, `?`, `"`, `<`, `>` or `|`, no space at either end and no full stop at the end.

What depends on the folder is a warning, never a problem, since neither stops a run:

- **A layout that isn't there,** can't be read or has problems: `Model::layout_warnings`, at `/layout/name`. It takes the models folder, which `Model::warnings` doesn't know. `Model::layout_in` gives the layout itself, or this warning.
- **An object that doesn't fit in the hall:** `Model::layout_warnings` too, at the object.
- **Pillars outside the hall's outline:** `Layout::warnings`, at the entry in `pillars`.
- **A drawing whose DXF isn't there:** `Layout::warnings`, at the drawing's `file`.

## The JSON Schema

`models/layout-file.schema.json` is generated from mirror types in `model/src/schema.rs` (`LayoutFile`), and `model/tests/layout_file.rs` keeps it from drifting from the reader. After changing the format, write it again with:

```bash
cargo test -p crabsim-model --test layout_file -- --ignored write_the_layout_schema_file
```
