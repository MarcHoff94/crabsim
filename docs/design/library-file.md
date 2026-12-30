# The library file

A **library** (ADR 0040) is a named, versioned tree of folders holding classes, MU classes and the code modules their hooks and observers call. Each version is a folder of readable text: a `library.json`, its code modules' sources and their built `.wasm` beside it. This page describes `library.json`, format version 2 (spec issue 339, PR M2). Where libraries live, drafts and publishing belong to the catalogue (PRs A1 to A3); how a model uses a library is PR M3.

## The file

```json
{
  "$schema": "./library-file.schema.json",
  "format_version": 2,
  "name": "robots",
  "version": 2,
  "id": "3f0c9a1e5b7d42868e1f6c0b9d2a7e54",
  "description": "Welding robots and their cells",
  "crabsim": "0.1.0",
  "libraries": { "conveyors": 3 },
  "enums": { "Weld": ["spot", "seam"] },
  "folders": ["Painting"],
  "classes": [
    { "name": "Welding/Robot cell", "parent": "Station", "attributes": { "process_time": "00:00:40", "on_entry": { "code": { "function": "robots.count" } } } },
    { "name": "Welding/Fixture pallet", "parent": "conveyors/Pallet", "attributes": { "work_plan": [{ "at": "Welding/Robot cell" }] } }
  ],
  "code": ["robots"],
  "moves": [{ "from": "Robot cell", "to": "Welding/Robot cell" }]
}
```

- `format_version` is required, and is 2. Version 1, before enums and shares written as `"97%"` (ADR 0044), is read too, and a version saved from it is version 2. Any other is refused.
- `name` is required: lowercase letters, digits and `_`, starting with a letter, at most 64 characters, as a code module is named. A model names the library by it and puts it before the library's classes' paths: `robots/Welding/Robot cell`.
- `version` is required, a whole number from 1. A published version is frozen.
- `id` is optional: what tells the library from another of the same name (ADR 0049), 32 hexadecimal digits in lowercase, the same in every version. crabsim gives it when a version is published, a new library a random one, and nobody writes one by hand. A library from before ids has the first 32 digits of its version 1's hash (`library_id`, `version_hash`), which every computer works out alike however the version was built and whatever line ends Git gave its files, and its next version states it. Every file of the version counts by its path and content but a module built from sources beside it, the `Cargo.toml` and `Cargo.lock` a build writes, and what systems and editors leave behind (names beginning with `.` or `~$`, ending with `~`, `Thumbs.db`, `desktop.ini`); while one can't be read, nobody can tell the id. The hash is part of the format: changing how it is worked out would give every such library another id. A library installed in crabsim's home under the project's library's name, but with another id, is never read for it (`LibraryPlaces::installed_as`). An older crabsim refuses a file that has one.
- `description` is optional. `crabsim` is the crabsim version that published it, given when it is published.
- `libraries` is optional: the libraries it builds on, each with the version it uses, as a model file's `libraries`. It can't name itself. Its classes derive from theirs by path, `conveyors/Pallet`, and its hooks call their functions.
- `enums` is optional: the enums it defines, as a model file's (see "Types" in `model-file.md`). Its own classes name them plainly, `Weld`, and models and libraries using it `robots/Weld`.
- `folders` is optional and works as a model file's (see "Folders and paths" in `model-file.md`): only folders no class's path names, sorted.
- `classes` is optional: classes and MU classes in exactly the form a model file writes them, one reader for both, each named by its path inside the library, `Welding/Robot cell`, never with the library's own name in front.
- `code` is optional: its code module, for now one, named like the library, `["robots"]`, whose functions models, other libraries and the library's own classes call as `robots.<function>`, as phase 4's code libraries were called (spec issue 156). The format keeps a list so a library can hold more modules once the code host can name them apart.
- `moves` is optional: each class moved to another folder or renamed since the version before, `from` its path then, `to` its path now, so upgrading a model to this version rewrites the lines naming it (PR M3).

Saving writes one canonical form: the fields in the order above, empty lists left out, classes as a model file writes them.

## Checks

`crabsim_model::load_library` reads a file and returns the `Library` or every problem in it at once, each with a JSON Pointer and a message, and never panics; `Library::check` gives the same for a library built in code.

- The fields above, each checked as it is read; an unknown field is a problem naming the closest known one.
- **Paths and folders** as in a model file: every part a name, `@` reserved, a class and a folder never sharing a path, and no folder at the root named like a library it builds on.
- **A library never refines a built-in class.** A class named `Station` at its root is a problem: only a model gives its own values for a built-in (ADR 0015). `Welding/Station` needs a parent, as in a model.
- **Parents** are its own classes, built-in classes, or classes of a library it builds on, named with that library's name in front. A cycle among its own classes is a problem.
- **Its own classes' attributes** suit the built-in class at the root of their chain, and lines read as they do in a model file (rules, process-time lines, observers' tables, work plans). Attributes of the user's own (`own_attributes`) are checked as in a model, but name no object, and an `Object<class>` names one of its classes or of a library it builds on. A class deriving from another library's class, and every line naming a class of one, is checked where a model uses both, which has them (PR M3). A destination in a work plan is one of its classes or another library's, never an instance: a library has none.
- **Its own name** is never a folder at its root, since a model puts it in front of every class's path.
- **Moves:** version 1 has none, since there is no version before it. Each move's `to` is a class of this version and its `from` is not, `from` and `to` differ, and no two moves start at the same path.

## Used by a model

A model names a library and its version in `libraries`; `load_with_libraries` links its classes into the model under its name (see "Using libraries" in `model-file.md`). Lines in a library's classes name its own classes by their paths in it; linking puts the library's name in front of each. A library can therefore have no folder at its root named like itself.

A library pins one version of each library it builds on: its `libraries` entries are numbers, never the model's `{"version", "kept", "uses"}` object, as keeping or swapping versions where they meet is the model's choice (PR M4). Linked at a kept version, its classes are `conveyors@3/<path>` and its module `conveyors@3`; a library building on a kept version has its names and calls of it given that name.

## The JSON Schema

`models/library-file.schema.json` is generated from mirror types in `model/src/schema.rs` (`LibraryFile`), and `model/tests/library_file.rs` keeps it from drifting from the reader: every file the reader accepts passes it, and shape mistakes fail both. After changing the format, write it again with:

```bash
cargo test -p crabsim-model --test library_file -- --ignored write_the_library_schema_file
```
