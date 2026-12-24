# The layout file

A **layout** (ADR 0046, spec issue 416) says where a line has to fit. It is a file of its own that models name, so variants of a line can stand in the same one, and a run never reads it. This page describes the file, version 1, and a model's `layout`. For now a layout holds its drawings; the hall comes with PR L4. The operations on layouts are below (PR L2).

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

## Operations

A layout is a file like a model's to every operation that takes a path: `claim_model`, `release_model`, `copy_model`, `delete_model`, `undo_model`, `redo_model`, `get_history`, `adopt_model`, `validate_model`, and the user's `take_model` and `revoke_claim` take `layouts/hall 3.json`. So one editor changes a layout at a time, and its changes have a history and can be taken back, exactly as with a model (ADR 0011, ADR 0017). Three operations are its own (`catalogue/src/layouts.rs`):

- **`get_layouts { path? }`** gives every layout, or one: its `name`, `path`, `file_hash` and `description`, its `drawings` as `set_layout` takes them, the models that stand in it (`used_by`), its problems and warnings, and `changed_outside` when it must be adopted first. `files` are the DXF files in `layouts/drawings/`.
- **`set_layout { path, description?, drawings?, remove_drawings?, expected_hash? }`** makes the layout or changes it. A drawing is named by its `file`: one the layout shows already keeps what is left out, and another is added on top. All of a call applies or none, and unlike a model a layout is never saved with problems. With `from`, a DXF is copied into `layouts/drawings/` first: an agent's from its drafts folder, the user's from anywhere. Another file of that name is replaced only with `replace: true`, since other layouts may show it. A DWG is refused, saying to save it as DXF.
- **`use_layout { path, layout, position?, rotation_degrees?, expected_hash? }`** has a model stand in a layout that is there, or with `""` in none. It is a change of the model, like any change operation. The place stays when left out, and starts at 0 for another layout.

A layout models stand in isn't deleted: the refusal names them. No operation renames one (copy it, have its models use the copy, delete it), changes the order of its drawings or deletes a DXF. Connecting a model to another layout doesn't outdate its scenarios' checks, since no run reads a layout. Changing a layout changes it for every model that stands in it, and agents may do so while no agreed layout rule uses it (ADR 0046).

**What they cost:** nothing in a run. `get_layouts` reads every model file in the folder to say who stands in what, about 100 ms for ten models of 1.7 MB (`what_layouts_cost_beside_large_models_and_drawings`, a debug build in the container, 2026-12-24), so a front-end that draws calls it away from its drawing thread, as it does `set_layout` with `from`, which copies the DXF.

## The JSON Schema

`models/layout-file.schema.json` is generated from mirror types in `model/src/schema.rs` (`LayoutFile`), and `model/tests/layout_file.rs` keeps it from drifting from the reader. After changing the format, write it again with:

```bash
cargo test -p crabsim-model --test layout_file -- --ignored write_the_layout_schema_file
```
