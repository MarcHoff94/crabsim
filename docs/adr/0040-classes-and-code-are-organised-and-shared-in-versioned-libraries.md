# Classes and code are organised and shared in versioned libraries

_Amended on 2026-12-21 (issue 334, ADR 0041): there is no `edit_library`. The class operations of ADR 0041 work on a library draft too, and a draft's dependencies change by a request._

_Amended on 2026-12-28 (issue 380): the user can throw a library draft away, and an agent can only ask for it by a request. The model goes back to the version the draft started from, in one step undo takes back. A draft published after a later version came out takes over where that version moved classes, in the new version and the model, and none of its other changes._

_Amended on 2026-12-29 (issue 339, question 3): crabsim builds a published version's code again from its frozen sources, keeping its number, once a model calls it where only a newer build serves, such as an observer's. What is frozen is the version's files, not its built module: see "Results stay reproducible"._

A **library** is a named tree of folders holding classes, MU classes and the code modules their hooks and observers call. People and agents organise their classes and code in it, move it between models and models folders, and export or import a class, a folder or a whole library as one file. A model uses a library at a pinned version and stays linked to it, a library may build on other libraries, and crabsim's built-in classes are the default library, **crabsim**. The Classes panel of ADR 0037 becomes the Libraries panel, and code opens in a code window inside crabsim.

We decided it with the owner on 2026-12-21 in a grilling session of five rounds (41 questions), consulting the modelling-language, agent-interface and frontend specialists, settling the design round logged in ADR 0037 and step 2 of the plan of 2026-12-13. The owner's words for the goal: "I basically want to be able to organize my classes and code. That means being able to create folders, name them, move classes in them, import and export an object, folder or entire library", with dependencies between them the problem to solve, and user code viewable in crabsim "with proper formatting like in an IDE". It replaces the code libraries of phase 4 (`code/lib/<name>/v<N>/`, spec issue 156, PR 3b-3), which become libraries that hold only code.

## Decision

### What a library is

- **One kind of library** holds classes, MU classes and code modules side by side, so a class travels with the code it calls. Macros stay out of libraries: they change models rather than describe them.
- **Folders only organise.** A library is a tree of folders the user names and arranges. A model's own classes sit in folders the same way.
- **A class is named by its path**, its folders and its own name joined by `/`: `robots/Welding/Robot cell`, the first part a library the model uses, or `Welding/Robot cell` for a model's own class. Two folders may each hold a `Robot`. A model's existing class names are paths at its root, so every existing file means what it did. `/` can no longer be part of any name a line can name: a class, an MU class, a folder, a library or an instance. A model's top-level folder can't share its name with a library it uses, as a module of its own code can't today.
- **Moving is renaming.** In a model, moving its own class to another folder rewrites everything that names it, as renaming does today. A library's version records the moves and renames since the version before, so upgrading a model to it rewrites the model's references, and a model on the old version keeps working untouched. The window shows a class's own name, `Robot cell`, on the canvas and in object windows, and its path on hover and in its class window. Where two classes of the same name appear together, as in a Source's menu of MU classes or the command palette, each adds as much of its path, or its version, as tells them apart. An instance placed takes the class's own name, `Robot cell 3`.
- **Built-in classes keep their bare names.** Model files go on writing `"parent": "Station"`, never `crabsim/Station`. A model's own values for a built-in class (ADR 0015) stay in the model: a class refines a built-in only when its whole path is the built-in's bare name at the model's root, so `Welding/Station` with no parent is a problem, and a library never refines a built-in.

### Using a library in a model

- **Linked and pinned.** A model names each library it uses with a version, `"libraries": {"robots": 2}`, and derives from its classes, its hooks and observers calling `robots.<function>`. A new version reaches the model only when it is upgraded, a change the user makes or accepts, so stored results stay reproducible. "Copy into this model" makes the model's own unlinked copy of a library class, with what it needs.
- **A library class changes only in its library.** A model derives its own classes from library classes and sets values on its instances, but changing the library class itself means editing the library and publishing a new version. The window shows a library class's values greyed, with "edit in library".
- **A model, a person and an agent see only what the model needs:** the default library, the model's own classes and the libraries it uses with their dependencies. More are added through the window's "Add library…", or by an agent's request the user accepts.

### Where libraries live

- **Installed libraries live in crabsim's home** and can be used from every models folder. Each version a model uses is also copied into its models folder, so a folder zipped and sent elsewhere still runs. Deleting an installed version is therefore always allowed.
- **A library is a folder of readable text files:** a `library.json` in a format of its own (`format_version` 1, a published schema, a hand-written reader reporting every problem with a JSON Pointer, as model files have), its code modules' sources beside it and their built `.wasm`. It writes its classes in the same form as a model file's `classes`, so one reader and one `syntax` serve both. It works inside a git repository like any code. Installing a library from a git URL at a tag comes later.
- **Versions are crabsim's own,** numbered, each frozen once published. crabsim never needs git.
- **The default library ships inside crabsim,** read-only and versioned with crabsim. It holds exactly the built-in classes today; ready-made classes, such as a robot cell or a pallet, can be added to it later and ship with crabsim's release. Nothing is published as a crate on crates.io: a crate's dependencies bring build scripts that run with the user's rights, which breaks ADR 0029's promise that code an agent writes can't harm the user's PC.
- **The shared tier of modules** directly in `code/` goes. Its modules, and today's `code/lib/<name>/v<N>/` libraries, are read in as libraries on first open. Each model's own code folder (`code/models/<model>/`) stays as it is.

### Changing a library

- **The user edits a library directly,** as a model, working on a draft that publishing freezes as the next version.
- **An agent works on a library draft for its model:** one draft per library per model, which that model uses while the agent works. It runs normally, its results record that they came from a draft, and no other model can use it. The agent asks once, by a request, for the right to edit a library for its session, and with it edits the draft freely, as a claim lets it edit a model. The grant is held with the agent's claim on the model, shown with it, and ends or pauses with it. Publishing the draft as a version stays the user's deliberate step, which an agent may propose by a request, and using a library in a model, upgrading it or moving a model's module into a library are requests the user accepts. An agent's change to a model's `libraries` outside a request is refused, as a change to agreed lines is.
- **A draft depends only on published versions** of other libraries, never on another draft.

### Dependencies

- **A library may build on other libraries,** named with versions in its `library.json` as a model names them. Its classes derive from theirs and its hooks and observers call their functions. One module's code never calls another module's: the code host has no such call, and sharing Rust code between libraries at compile time is issue 335. A cycle is refused when publishing. Upgrading applies the recorded moves and renames of a library's dependencies too, everywhere a model names a class.
- **Adding or importing a library brings its dependencies:** one missing is added too, shown under the library that needs it, and agents see it as the model uses it.
- **Two versions meeting ask.** Whenever two versions of a library meet in a model, by adding, importing or upgrading, such as robots v2 needing conveyors v3 in a model that uses conveyors v4, crabsim stops and asks: keep both, or use one, and which. The user answers in a dialog. An agent's operation is refused with the choices as data, and the agent proposes its choice in a request, which the user may change before accepting. The model file records the answer, including a version used in place of the one a library pins.
- **Kept versions are separate classes.** With both kept, v3's Pallet and v4's Pallet are two classes, shown as "Pallet (conveyors v3)" wherever both appear, and each part of the model names the version it was built against. crabsim warns where MUs of one version reach a rule, a parts list or an expectation naming the other. Their code modules are separate too: each `conveyors.<function>` resolves to the version that part of the model names, and the code host knows the two under names of their own, as its log lines and Performance window show them. How the model file names a kept version, in every place that names a class (parents, MU classes, rules, expectations, observers, work plans, exits, parts and unloading), is settled in the modelling-language build spec, and the character it uses is reserved in names together with `/`.
- **Moving a class whose parent lives in another library** adds a dependency on that library, after asking, or brings a copy of the parent, as the user chooses.

### Export and import

- **The unit** is a class, an MU class, a folder or a whole library, from a library or from a model. Exporting a group of placed objects, such as a welding cell with its connections, as a ready-made piece is a design round of its own.
- **One file,** such as `robots-v2.crablib`, a zip of the library's text files, code sources and built modules. Import also takes a plain folder.
- **Self-contained:** an export carries every library it depends on, each as a library of its own in the same file, never merged. On import a missing one is installed, one present at the same version reused, and one present at another version asked about, as above.
- **Versions recorded:** an export records the crabsim version that made it, the format of `library.json` and of model files and the code interface version. Another crabsim version warns; a format or interface newer than this crabsim reads is refused, saying why.
- **Clashes are chosen per item:** what comes in may share a path with what is there, and crabsim shows each clash with keep both (the new one renamed), replace or use the existing one. An agent importing is refused with the clashes as data and proposes its choices in a request, which the user may change before accepting. The file it imports must lie inside the models folder.

### In the window

- **The Libraries panel** is one tree: This model (its own classes, MU classes and code, in folders), crabsim (the built-ins) and each library the model uses with its version, a badge when a newer one is installed and its dependencies under it. Code modules sit beside classes. Dragging onto a folder moves a class of the model's own or of a draft; dragging a class onto the canvas places an instance of it, as today. Right-clicking offers new folder, rename, export, copy into this model and upgrade. "Add library…" at its foot lists every installed library and version, and deletes them. What derives from what, today the panel's tree, moves to the class window: its parent and its derived classes, each a link. The Macros list stays in the panel under the tree, since macros belong to the models folder.
- **A code window per source file,** floating, stacking and maximizable like object windows: read-only, highlighted as an IDE would, with line numbers, folding and go to line, "Open in my editor", Build, and build errors shown at their lines. It reloads when its file changes. Editing stays with agents and the user's own editor. Which highlighter (egui's own, or syntect's editor-grade one at a cost in size and build time) is the owner's choice in the build, with screenshots of both.
- **A window bar** along the canvas's bottom edge reaches windows hidden under others. It is issue 336, built before the code windows add to the pile.

### For agents

- **One purpose per operation.** An operation does one thing to one kind of thing; where the action is truly the same, the place may be a parameter, so `write_code`, `edit_code` and `build_code` take a model's own code or a library draft. New: `get_library` (one library the model uses: its folders, classes and code), `import_library` (proposing an import as a request, with its choices) and `export_library` (the user's alone at first, a deliberate exception to ADR 0007). A library draft is changed by the class operations of ADR 0041, which work on a draft as `write_code` does, so there is no `edit_library` (issue 334).
- **What an agent sees is the model's:** `get_code` gives a model's own code and the code of the libraries it uses, nothing more, and `undo_code`, `adopt_code` and debugging take a library draft as the place too.
- **Listing installed libraries is the user's toggle:** `list_libraries`, names and one line each, exists only while the user has switched on "Agents may list installed libraries" in Settings, off by default. While off it isn't in the tool list at all, and a call is refused, over MCP and the CLI alike.
- **The tool-list budget** (#284) rises by what the new tools measure with the toggle on, the worst case, and trimming stays tracked there.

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

- **A run pays nothing.** Library classes are resolved when the model is built, as a model's own classes are, and library code runs as any code module does (ADR 0029), one instance per module a hook or observer names, its memory capped at 64 MiB, so memory stays flat however long the run. Loading a model reads its libraries' files and compiles the modules its hooks and observers name, a cost at load that grows with the libraries and dependencies it uses. Each kept second version adds its module's memory to a live session's checkpoints.
- **Results stay reproducible.** A run records each library's version and the hash of each module it ran (results store tables, next version). A published version is frozen, so its number is enough while the models folder keeps its copy, and a copy a model or a stored run names is never deleted. A run from a draft also stores the draft's `library.json` text and a hash of its files, and running it again, for a decision record or a debugger, is refused, saying why, once the draft no longer matches.
- **A version's built module can be replaced, its sources never** (owner, 2026-12-29). The code interface grows, and a module built before an addition can't serve what the addition brought (ADR 0038, ADR 0044). crabsim then builds the version again with its pinned Rust, before a run (one started on the window's canvas too), in `validate_model` or in `build_code`, and only for a model that needs it: every other module runs as it did. The number stays, and each run records the hash of the module it ran, as before. A module built again can behave otherwise, since it reads what the older one didn't (a Station waiting for parts read as idle before) and says what its functions give back, which a hook is then checked against. So a scenario's check that ran the older module is outdated, in every model of the folder that uses the version, and a stored run is run again on the module as it is now, as its notes say. The version's copies in the models folder and in crabsim's home are kept alike, another models folder's is left alone until it needs a newer build, and an import tells two copies of a version apart by their files, not by how they were built.
- **Accepting can change the model.** An answer to a request has never counted as a change. Accepting a use, upgrade or version choice rewrites the model, so it counts as one, and an agent holding the claim reads the model again.
- **Model files stay format version 3.** Paths and libraries' classes are additive: a crabsim built before refuses a path it doesn't know, as an unknown parent. `/` becomes a character no class, MU class, folder, library or instance name can hold, as does the character for a kept version once its spec settles it. An existing class or MU class name holding `/` is read as a path, and an existing instance name holding `/` is a problem reported at its place, with a rename offered.
- **Phase 4's code libraries change shape.** `code/lib/<name>/v<N>/` and the shared tier in `code/` are read in as libraries. A request's `publish` entry proposes publishing a library draft, and a new entry proposes moving a model's module into a library. `remove_library` becomes deleting an installed version, the models folder's copies staying while a model or a stored run names them.
- **The studies of ADR 0039** are unchanged: each candidate model names its own libraries, so candidates can try different versions against the same goals.
- **Work for every border.** Modelling language: `library.json`, paths in model files, versions meeting, the kept-versions warning. Agent interface: where libraries live, drafts and the editing grant, export and import, the new operations and requests, the results store. Frontend: the Libraries panel with its dialogs for versions meeting, clashes and Add library…, library values greyed with edit in library, request cards with choices, the editing grant and the listing toggle in Settings, a draft mark on results, the code window and the window bar. Engine: nothing in the run; the code host already loads several modules, given names of their own.
- **Left for the build specs:** whether checks made on a draft count toward a stage, what a click on edit in library opens, the name a hook's code is given for a library MU class, and the editor command behind Open in my editor.
- **Follow-ups:** issue 334 (cutting `edit_model` and `edit_library`), issue 335 (compile-time Rust sharing between libraries), issue 336 (the window bar) and a design round on exporting groups of placed objects.

## Amended on 2026-12-29 (ADR 0049), built on 2026-12-30

- The versions a model uses are copied into its crabsim file. Library folders, set once per PC, join crabsim's home as places where libraries live, each library has an id, and one can be locked.
- Where this ADR says models folder, read the crabsim file, except that a `.crablib` an agent proposes to import lies beside the crabsim file, and an export is written there.
- `adopt_code` is gone, since nothing changes code from outside. Phase 4's code libraries are read in as a crabsim file is made of their folder, which itself stays as it is.
- A library can also start from a draft of another: "Publish as my own library" makes the draft version 1 of a new one, with an id of its own.

## Amended on 2027-01-01 (ADR 0052), not built yet

Names of classes, folders and libraries hold letters, digits, `_` and `-`, no spaces and no dots: `robots/Welding/Robot_cell`. A published version stays as it is and is read with its names converted. A layer class goes into a library with all it holds, if it names nothing outside itself, which is how a group of placed objects is shared.

## Amended on 2027-01-01 (ADR 0053), not built yet

- A run keeps the code of the library drafts and versions it ran on, so its observations can be run again after a draft changed or was published.
