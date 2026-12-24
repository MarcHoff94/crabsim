# The layout file

A **layout** (ADR 0046, spec issue 416) says where a line has to fit. It is a file of its own that models name, so variants of a line can stand in the same one, and a run never reads it. This page describes the file, version 1, and a model's `layout`. For now a layout holds its drawings; the hall comes with PR L4. Which operations change layouts, and the claims and history around them, belong to the catalogue (PR L2).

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
  ]
}
```

- `layout_version` is required, and is 1.
- `$schema` and `description` are optional, as in a model file.
- `drawings` is optional, the first drawn lowest.

Of a drawing, only `file` is required:

- `file` is the DXF's name in `layouts/drawings/`, without a folder. A layout shows a file once, so its name says which drawing is meant.
- `unit` is what the drawing's coordinates are in: `mm`, `cm`, `dm`, `m`, `km`, `in` or `ft`. Left out, it is the one the DXF names (`$INSUNITS`). It is given where the DXF names none, or a wrong one, so it goes before the DXF's.
- `scale` is `1:1` when left out, as CAD drawings nearly always are. `"1:100"` with the unit `cm` means that 1 cm on the drawing is 100 cm in the hall. It is text only: a plain `100` could mean either way round.
- `base_point` is the point of the drawing that lies at `position` and that it turns about, in the drawing's own coordinates and unit, `0, 0` when left out. A site plan's coordinates can be thousands of kilometres from its zero, and with its lower left corner as the base point, `position` and `rotation_degrees` stay small numbers a person can read. It is written down rather than worked out from the drawing each time, so a newer version of the DXF that reaches further lands where the old one did.
- `position`, in metres, and `rotation_degrees`, counter-clockwise, say where the base point lies in the layout and how the drawing is turned about it. Both are 0 when left out.
- `strength` is how strongly it is drawn, from `"0%"` to `"100%"`, which it is when left out.
- `layers_off` lists the layers switched off, by their names in the DXF, which know no capitals. Every other layer shows, so a layer that a newer version of the DXF adds does too.

`Drawing::in_layout` works out where a point of a drawing lies in the layout, for whoever draws or measures it.

Saving writes one canonical form, as for a model: keys in the order above, and what is at its default left out.

## A model's `layout`

```json
"layout": { "name": "hall 3", "position": { "x": 4, "y": 2.5 }, "rotation_degrees": 90 }
```

`position`, in metres, and `rotation_degrees`, counter-clockwise, say where the layout's zero lies in the model and how the layout is turned about it. Both are 0 when left out. The model's own objects stay where they are, so the layout is what moves (`LayoutUse::in_model`). The model file's format version stayed 5.

## Checks

`crabsim_model::load_layout` reads a file and returns the `Layout` or every problem in it at once, each with a JSON Pointer, and never panics; `Layout::check` gives the same for one built in code. Names of layouts and drawings are names a file can have on every system: no `/`, `\`, `:`, `*`, `?`, `"`, `<`, `>` or `|`, no space at either end and no full stop at the end.

What depends on the folder is a warning, never a problem, since neither stops a run:

- **A layout that isn't there,** can't be read or has problems: `Model::layout_warnings`, at `/layout/name`. It takes the models folder, which `Model::warnings` doesn't know.
- **A drawing whose DXF isn't there:** `Layout::warnings`, at the drawing's `file`.

## The JSON Schema

`models/layout-file.schema.json` is generated from mirror types in `model/src/schema.rs` (`LayoutFile`), and `model/tests/layout_file.rs` keeps it from drifting from the reader. After changing the format, write it again with:

```bash
cargo test -p crabsim-model --test layout_file -- --ignored write_the_layout_schema_file
```
