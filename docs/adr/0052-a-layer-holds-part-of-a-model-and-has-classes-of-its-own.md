# A layer holds part of a model, and has classes of its own

A **layer** is an object on the canvas that holds other objects: stations, conveyors, tables, lists and further layers, to any depth. The model itself is the outermost one, `root`. A layer can be made into a class and placed many times, MUs pass its border through **ports**, and every object can be reached from everywhere by a path. Before a run crabsim turns all of it into the flat list of objects the engine has today. Not built yet.

We decided it with the owner on 2027-01-01, in a grilling session of four rounds (23 questions), and specified it in [spec issue 506](https://github.com/MarcHoff94/crabsim/issues/506). It takes the place of the round on exporting groups of placed objects that ADR 0040 left open.

What we knew before deciding:

- **A model is one flat list of objects,** each name unique. Nothing groups them but their place on the canvas.
- **Real models repeat themselves.** The seat line of the owner's trial of 2026-12-07 has the same block of 12 objects four times, a split, two machines side by side and a merge: 48 of its 124 objects. Two of the blocks are mirrored. They differ in their process time, a text given to code, and the next station their cross conveyors name.
- **The owner's problem was the layout:** a group built once stands at several places of one hall, each with other pillars around it, and its class knows none of them.
- **Names are mostly written with spaces:** 96 of the seat line's 124 objects, and 131 of the 197 of the network the window is measured with. None has a dot.

## Decision

### What a layer is

- **A layer holds whatever a model can,** also only tables and lists. The user fills one directly or makes a class of it.
- **A placed layer inherits everything inside from its class,** each value and each position by itself. Moving one machine in one place cuts the inheritance of that position alone. Adding or removing objects or connections takes a derived class, so a placed layer never has another structure than its class unseen.
- **A layer class can have settings,** the user's own attributes (ADR 0044). Objects inside take them as `layer.cycle_time`, also while a run goes.
- **A run doesn't know layers.** They are resolved as the run is built, as classes are. What the engine gets from this decision, a port that decides itself, settings changed during a run and a layer's statistics, costs only the layers that use it.

### Names and paths

- **Names hold letters, digits, `_` and `-`,** no spaces and no dots: those of objects, layers, ports, classes, folders, libraries and table columns. The owner: "it reads weird" with spaces. Names of scenarios, and descriptions, stay free text.
- **An older model is converted,** `Machine A` becoming `Machine_A` wherever the file names it, and what was agreed stays agreed. Code isn't changed: crabsim lists where an old name stands in it.
- **A path joins names with dots:** `Machine_A` in the same layer, `Pair_1.Machine_A` inward, `~.Store` one layer outward, `root.Hall_A.Pair_1.Machine_A` from the top. It means the same in code, rules, tables and expectations.
- **A name is looked for in its own layer alone.** One that isn't there is a mistake, never looked for further out.

### Ports

- **Connectors pass a layer's border through ports,** any number of them, named by the class. Outside connects to ports only, so the inside can change without breaking it. Code moves an MU to any object in any layer, without one.
- **A port is in or out,** as its first connection makes it, never both, with a symbol for each. Without connections it is undecided.
- **The user may limit a port's incoming and outgoing connections,** each by itself. There is no limit by default.
- **The object an MU comes from decides** among all ways behind a port, by default. A port can be set to decide itself: it then counts as one way and shares its MUs out by a distribution of its own.
- **A port is nothing more.** It takes no time and holds no MUs. A lift is a Station connected with ports.
- **Routing crosses the border:** a cross conveyor's exit may name a port, which stands for all that is reached through it, and a work plan's step may name a layer, which stands for any Station in it.

### Floors

- **A layer lies on the floor around it,** in its real size, turned or mirrored. Only the outermost layer needs a layout, and every object is checked against it where it really stands.
- **A layer may have a floor of its own** instead, with a layout or none. That is a deliberate choice: what stands around it isn't checked for it any more.
- **Icon or contents** is a choice for the view alone, for either kind.
- **A class opens alone or in one of its places,** with the hall, the drawings and the neighbours around it. A change to the class is checked at all its places.
- **AGVs (ADR 0051) ignore a border on the same floor.** They drive into a layer with a floor of its own through a port that lies in a driving area on both sides.
- **Their fields see across borders.** A field sees every vehicle on its floor, whichever driving area it is in. It goes on along the way through a port onto the other floor, and a vehicle passing a port takes up room on both floors until its rear is through. Where the way leads into a Station, the field ends.

### Around it

- **Statistics of a layer are off by default,** a switch on each: MUs in and out, throughput, MUs inside and the time through it. An expectation naming one of them has it measured by itself. Shares of time stay with the Stations.
- **Loose objects become a layer** where they stand, each connection over the new border getting a port. A layer can be dissolved again, and 12 loose objects replaced with a layer of a class, after seeing what differs.
- **A layer class can go into a library** with all it holds, as long as it names nothing outside itself. What it needs from there is a setting that points to it.
- **Agents do all of it** through the operations they know, with paths as names. A model is described one layer at a time.

## Considered Options

- **"Submodel" as the name.** Claude's proposal, since a drawing has layers too. The owner prefers layer, which also fits one that only holds data. A drawing's are called drawing layers.
- **Plant Simulation's "frame".** Known to its users, but a frame is a part in the owner's own seat line.
- **"Door", "gate" or "interface" for a port.** Port is the word of other modelling tools, such as Simulink.
- **Looking a name up in the layers around** when its own has none. Shorter to write, but a new object of that name would silently change what code means.
- **Connections straight to any object inside.** No ports to draw, but every change inside would break what is connected outside.
- **A port always counting as one way,** Claude's proposal, so that a fourth machine inside changes nothing outside. The owner wants the object before it to decide by default, and the other as a choice.
- **Ports with a passage time and a limit of vehicles,** to model a lift. The owner wants ports as simple as possible, and a Station does it.
- **A field ending at a port,** the vehicle stopping before it until the other side is free. Simpler, but every passage would cost a stop that a real vehicle doesn't make.
- **Adding objects to a single placed layer.** Nobody would see that it differs from its class.
- **Keeping layers in the run,** each with a list of its own. Every move over a border would cost more, and the engine would need paths.

## Consequences

- **The model file becomes format version 6,** for the names and for what layers add. Libraries' files get a new version too. A published library version stays as it is and is read with its names converted.
- **Everything that goes over a model's objects** has to say whether it means those of one layer or all of them. Lines about a class, `every Press`, mean all, in every layer.
- **A problem in a class shows once,** with the places it concerns, not once for each.
- **The random numbers** of loose objects stay when they become a layer. An object of a layer class draws from a stream made from its place's and its own, so placing another layer changes no other object's.
- **A model's names change once** with the conversion. Results of earlier runs are matched to the new names.
- **Performance:** the run's events cost what they cost in the flat model. Building a run costs one pass over the resolved objects. Each is measured against the flat model in the build.

## Amends

- **ADR 0008:** a layer's settings can change during a run, and reach every object that takes them.
- **ADR 0012:** how an object in a layer class gets its random numbers.
- **ADR 0014:** a connection's end may be a port.
- **ADR 0016:** a port can have a distribution.
- **ADR 0025:** a destination may be a layer, and an exit may name a port.
- **ADR 0040:** names hold no spaces and no dots. Layer classes can be in libraries, which settles exporting groups of placed objects.
- **ADR 0046:** a model can hold several layouts, one for each layer with a floor of its own.
- **ADR 0051:** driving areas, fields and right of way across layers.
