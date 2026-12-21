# Classes and code are organised and shared in versioned libraries

A **library** is a named tree of folders holding classes, MU classes and the code modules their hooks and observers call. People and agents organise their classes and code in it, move it between models and models folders, and export or import a class, a folder or a whole library as one file. A model uses a library at a pinned version and stays linked to it, a library may build on other libraries, and crabsim's built-in classes are the default library, **crabsim**. The Classes panel of ADR 0037 becomes the Libraries panel, and code opens in a code window inside crabsim.

We decided it with the owner on 2026-12-21 in a grilling session of five rounds (41 questions), consulting the modelling-language, agent-interface and frontend specialists, settling the design round logged in ADR 0037 and step 2 of the plan of 2026-12-13. The owner's words for the goal: "I basically want to be able to organize my classes and code. That means being able to create folders, name them, move classes in them, import and export an object, folder or entire library", with dependencies between them the problem to solve, and user code viewable in crabsim "with proper formatting like in an IDE". It replaces the code libraries of phase 4 (`code/lib/<name>/v<N>/`, spec issue 156, PR 3b-3), which become libraries that hold only code.

## Decision

### What a library is

- **One kind of library** holds classes, MU classes and code modules side by side, so a class travels with the code it calls. Macros stay out of libraries: they change models rather than describe them.
- **Folders only organise.** A library is a tree of folders the user names and arranges. A model's own classes sit in folders the same way.
- **A class is named by its path**, its folders and its own name joined by `/`: `robots/Welding/Robot cell`, the first part a library the model uses, or `Welding/Robot cell` for a model's own class. Two folders may each hold a `Robot`. A model's existing class names are paths at its root, so every existing file means what it did, and `/` can no longer be part of a name.
- **Moving is renaming.** In a model, moving its own class to another folder rewrites everything that names it, as renaming does today. A library's version records the moves and renames since the version before, so upgrading a model to it rewrites the model's references, and a model on the old version keeps working untouched. The window shows a class's own name, `Robot cell`, on the canvas and in object windows, and its path on hover and in its class window.
- **Built-in classes keep their bare names.** Model files go on writing `"parent": "Station"`, never `crabsim/Station`. A model's own values for a built-in class (ADR 0015) stay in the model.

### Using a library in a model

- **Linked and pinned.** A model names each library it uses with a version, `"libraries": {"robots": 2}`, and derives from its classes, its hooks and observers calling `robots.<function>`. A new version reaches the model only when it is upgraded, an ordinary change to the model, so stored results stay reproducible. "Copy into this model" makes the model's own unlinked copy of a library class, with what it needs.
- **A library class changes only in its library.** A model derives its own classes from library classes and sets values on its instances, but changing the library class itself means editing the library and publishing a new version. The window shows a library class's values greyed, with "edit in library".
- **A model, a person and an agent see only what the model needs:** the default library, the model's own classes and the libraries it uses with their dependencies. More are added through the window's "Add library…", or by an agent's request the user accepts.

### Where libraries live

- **Installed libraries live in crabsim's home** and can be used from every models folder. Each version a model uses is also copied into its models folder, so a folder zipped and sent elsewhere still runs. Deleting an installed version is therefore always allowed.
- **A library is a folder of readable text files:** a `library.json` in a format of its own (`format_version` 1, a published schema, a hand-written reader reporting every problem with a JSON Pointer, as model files have), its code modules' sources beside it and their built `.wasm`. It works inside a git repository like any code. Installing a library from a git URL at a tag comes later.
- **Versions are crabsim's own,** numbered, each frozen once published. crabsim never needs git.
- **The default library ships inside crabsim,** read-only and versioned with crabsim. It holds exactly the built-in classes today; ready-made classes, such as a robot cell or a pallet, can be added to it later and ship with crabsim's release. Nothing is published as a crate on crates.io: a crate's dependencies bring build scripts that run with the user's rights, which breaks ADR 0029's promise that code an agent writes can't harm the user's PC.
- **The shared tier of modules** directly in `code/` goes. Its modules, and today's `code/lib/<name>/v<N>/` libraries, are read in as libraries on first open. Each model's own code folder (`code/models/<model>/`) stays as it is.

### Changing a library

- **The user edits a library directly,** as a model, working on a draft that publishing freezes as the next version.
- **An agent works on a library draft for its model:** one draft per library per model, which that model uses while the agent works. It runs normally, its results record that they came from a draft, and no other model can use it. The agent asks once for the right to edit a library for its session, and with it edits the draft freely, as a claim lets it edit a model. Publishing the draft as a version stays the user's deliberate step, and using a library in a model, upgrading it or moving a model's module into a library are requests the user accepts.
- **A draft depends only on published versions** of other libraries, never on another draft.

### Dependencies

- **A library may build on other libraries,** named with versions in its `library.json` as a model names them. Its classes derive from theirs and its hooks and observers call their functions. A cycle is refused when publishing. Sharing Rust code between libraries at compile time is issue 335.
- **Adding or importing a library brings its dependencies:** one missing is added too, shown under the library that needs it, and agents see it as the model uses it.
- **Two versions meeting ask.** Whenever two versions of a library meet in a model, by adding, importing or upgrading, such as robots v2 needing conveyors v3 in a model that uses conveyors v4, crabsim stops and asks the user, or the agent through a request: keep both, or use one, and which. The model file records the answer.
- **Kept versions are separate classes.** With both kept, v3's Pallet and v4's Pallet are two classes, shown as "Pallet (conveyors v3)" wherever both appear, and each part of the model names the version it was built against. crabsim warns where MUs of one version reach a rule, a parts list or an expectation naming the other.
- **Moving a class whose parent lives in another library** adds a dependency on that library, after asking, or brings a copy of the parent, as the user chooses.

### Export and import

- **The unit** is a class, an MU class, a folder or a whole library, from a library or from a model. Exporting a group of placed objects, such as a welding cell with its connections, as a ready-made piece is a design round of its own.
- **One file,** such as `robots-v2.crablib`, a zip of the library's text files, code sources and built modules. Import also takes a plain folder.
- **Self-contained:** an export carries every library it depends on, each as a library of its own in the same file, never merged. On import a missing one is installed, one present at the same version reused, and one present at another version asked about, as above.
- **Versions recorded:** an export records the crabsim version that made it, the format of `library.json` and of model files and the code interface version. Another crabsim version warns; a format or interface newer than this crabsim reads is refused, saying why.
- **Clashes are chosen per item:** what comes in may share a path with what is there, and crabsim shows each clash with keep both (the new one renamed), replace or use the existing one. An agent importing gets the same choices in a request.

### In the window

- **The Libraries panel** is one tree: This model (its own classes, MU classes and code, in folders), crabsim (the built-ins) and each library the model uses with its version, a badge when a newer one is installed and its dependencies under it. Code modules sit beside classes. Dragging moves; right-clicking offers new folder, rename, export, copy into this model and upgrade. "Add library…" at its foot lists every installed library and version, and deletes them.
- **A code window per source file,** floating, stacking and maximizable like object windows: read-only, highlighted as an IDE would, with line numbers, folding and go to line, "Open in my editor", Build, and build errors shown at their lines. Editing stays with agents and the user's own editor.
- **A window bar** along the canvas's bottom edge reaches windows hidden under others. It is issue 336, built before the code windows add to the pile.

### For agents

- **One purpose per operation.** An operation does one thing to one kind of thing; where the action is truly the same, the place may be a parameter, so `write_code`, `edit_code` and `build_code` take a model's own code or a library draft. New: `get_library` (one library the model uses: its folders, classes and code), `edit_library` (changes to a library draft), `import_library` (proposing an import as a request, with its choices) and `export_library` (the user's alone, at first). How `edit_model` and `edit_library` are cut is issue 334, settled before `edit_library` is built.
- **Listing installed libraries is the user's toggle:** `list_libraries`, names and one line each, exists only while the user has switched on "Agents may list installed libraries" in Settings, off by default. While off it isn't in the tool list at all and costs no context.
- **The tool-list budget** (#284) rises by what the new tools measure, and trimming stays tracked there.

## Considered Options

- **Two kinds of library,** one for classes and one for code. A class whose distribution is code is useless without that code, so they would always travel together anyway.
- **Copying a class into each model that uses it.** Simple, but one Robot class used in ten models would become ten copies drifting apart. Copying stays available as "copy into this model".
- **Naming library classes by their name alone,** folders being only organisation. Moving a class would change nothing, but two folders couldn't each hold a `Robot`, and the owner wants the folder to be part of what a class is.
- **Libraries only inside a models folder,** as phase 4 built them. They would never cross projects, which is where they are worth most.
- **A library as a git repository, its versions as tags.** Easiest for the owner to share and track, but many users won't have git, and a model must run from a pinned version offline. A library's text files sit in git fine, and installing from a git URL comes later.
- **Libraries as Rust crates on crates.io,** the default ones published by crabsim. Rejected for the sandbox: crates bring build scripts that run with the user's rights.
- **Self-contained libraries that never depend on another,** the architect's first proposal. The owner rejected it: libraries model a domain, and a robot-cell library builds on a conveyor library.
- **Always one version of a library per model,** or always both side by side. One version keeps a name meaning one thing, but takes away a choice the user may need; both side by side would let MUs quietly stop matching. Asking, with a warning when kept versions meet, keeps the choice and shows the risk.
- **The existing editing operations taking a library as their target.** Fewer tools, but each would grow broader; the owner wants each tool concise, with one purpose.
- **A full code editor inside crabsim,** with completion and errors as one types. Agents write most code, and the user's own editor does this better.
- **Macros in libraries.** They change models rather than describe them, a poor fit for something versioned and pinned.

## Consequences

- **A run pays nothing.** Library classes are resolved when the model is built, as a model's own classes are, and library code runs as any code module does (ADR 0029). Loading a model reads its libraries' files, a cost at load that grows with the libraries it uses. A run records each library's version and the hash of each module it ran, and whether it came from a draft, so results stay reproducible.
- **Model files stay format version 3.** Paths and libraries' classes are additive: a crabsim built before refuses a path it doesn't know, as an unknown parent. `/` joins `:` among the characters a name can't hold, and an existing name holding `/` is read as a path.
- **Phase 4's code libraries change shape.** `code/lib/<name>/v<N>/` and the shared tier in `code/` are read in as libraries. A request's `publish` entry becomes moving a module into a library. `remove_library` becomes deleting an installed version.
- **The studies of ADR 0039** are unchanged: each candidate model names its own libraries, so candidates can try different versions against the same goals.
- **Work for every border.** Modelling language: `library.json`, paths in model files, versions meeting, the kept-versions warning. Agent interface: where libraries live, drafts and the editing grant, export and import, the new operations. Frontend: the Libraries panel, the code window, the window bar. Engine: nothing in the run.
- **Follow-ups:** issue 334 (cutting `edit_model` and `edit_library`), issue 335 (compile-time Rust sharing between libraries), issue 336 (the window bar) and a design round on exporting groups of placed objects.
