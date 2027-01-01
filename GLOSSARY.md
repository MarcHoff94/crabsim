# crabsim

A discrete-event simulator for modelling any material flow, such as a factory line, as real things that handle moveable units.

## Language

### Running a simulation

**Simulation run**:
One execution of a model, from its Init until it is reset or discarded.

**Init**:
The first step of every simulation run: time is set to 0, every object's init is called and the first events are generated. This fixed part cannot be changed, and users may later add their own behaviour after it.

**Start**:
The control that begins or continues advancing time, doing Init first if it has not happened yet.

**Halt**:
The control that stops shown time advancing while everything the user sees stays exactly as it is. Start continues from there.
_Avoid_: Pause, Stop (Paused and Stopped are interruptions of a material-flow object)

**Reset**:
The control that returns every object to its default state, ready for a new simulation run. The objects stay in the model. If the user chose to keep changes, settings changed by interventions, such as a process time, first become the new default state, while momentary interventions such as a Pause are dropped. This fixed part cannot be changed, and users may later add their own behaviour after it.
_Avoid_: Init, delete, clear

**Headless run**:
A simulation run advanced as fast as the machine allows, with no live session or view attached. It is not a separate mode: live sessions and views are optional layers on top of a simulation run.
_Avoid_: Fast mode, batch mode

**Model description**:
The objects of a model and how they connect. One description can build any number of simulation runs.

**Model file**:
A model description written as text, which people and agents can read and write directly. It holds the model only: settings of a simulation run, such as its seed and length, are not part of it.

**Canonical form**:
The one way crabsim writes a model file, so that saving, loading and saving again gives the same file. A file written by hand may be reformatted the first time crabsim saves it.

**Experiment**:
A model with chosen attribute values and a defined random seed, run as one or more observations.

**Observation**:
One simulation run of an experiment. Observations of one experiment differ only in their seeds, which all follow from the experiment's seed.
_Avoid_: Replication

**Paired runs**:
Two runs with the same seed and the same number of observations, so that observation *k* of one can be compared with observation *k* of the other. An instance with the same stream in both models then drew the same random numbers, which gives the difference a far narrower interval than either run alone, and is what makes comparing two variants of a model cheap.
_Avoid_: Matched runs

**Stream**:
The number an instance gets when it's placed in a model, which together with the run's seed gives its random numbers. It stays whatever else changes in the model, so only changing the seed changes an instance's random numbers, unless the user changes its stream on purpose.
_Avoid_: Object seed (the seed belongs to the run)

**Study**:
An optional folder inside a crabsim file holding `study.json` beside its candidate models: a brief, agreed premises, shared scenarios, expectations and requests, an optional baseline model and candidate models judged against those shared goals (ADR 0039). Parameter variations of a single model are experiments with variants instead.
_Avoid_: Simulation study

**Baseline**:
The main model of a study, declared by the user as the as-is reference: validated against real-line reference figures when available and used as the reference column when comparing candidates.

**Candidate**:
A model file inside a study's folder, judged against the study's shared goals and its own expectations. Branching one from the baseline keeps random streams paired while leaving behind the lines about the real line that only the baseline must meet.
_Avoid_: Variant (an experiment's variant)

**Distributed simulation**:
Running many simulation runs, such as observations, at the same time across CPU cores. Each simulation run stays on one thread; a single run is never split up.

**Live session**:
A simulation run controlled while it goes, on its own thread. It takes Start, Halt, Reset and a speed, and reports occurrences, state, its status and errors.

**Picture**:
What the user currently knows about a simulation run at shown time, rebuilt from a full state and occurrences. It says what is where and since when, and nothing about how that is drawn.
_Avoid_: Drawing (a CAD file in a layout)

**Instant**:
One point in simulation time and everything that happens at it. Instants are as far apart as the events make them.
_Avoid_: Time step, tick

**Computed time**:
How far a simulation run has got. In a live session it can be ahead of shown time.

**Shown time**:
How far a live session has released results to the user. Everything the user experiences follows it, including Halt and errors.

**End time**:
A simulation time set on a live session at which the run halts by itself, exactly there, such as 30d. Start is refused there until it is moved or cleared. It isn't an intervention: it changes when a run stops, not what happens in it.
_Avoid_: Stop time (Stopped is an interruption by hand)

**Time mode**:
How shown time passes between instants: continuously at the session's speed, or skipping, where shown time jumps over the rest of a long gap. It changes nothing in the simulation run.

**Checkpoint**:
A saved copy of a simulation run's complete state at one instant, from which the run can continue exactly as it would have.
_Avoid_: Undo, snapshot

**Intervention**:
A change made from outside to a simulation run in progress, such as switching a Pause on or off or changing an attribute. Every attribute a user can set can also be changed by an intervention. It takes effect at shown time and discards any future already computed. The same seed and the same interventions give the same result.

**Speed**:
How much shown time passes per unit of wall time in a live session. Changing it never makes shown time jump.

**Animation**:
A live session releasing what happens at the chosen speed, so a view can draw every move and change of state. With animation off, the session computes as fast as the machine allows with no speed limit, and a view shows only the time and the objects' states a few times a second. Going back and stepping still work, and results are the same either way.
_Avoid_: Headless run (that has no live session at all)

**Zero-time loop**:
Events that keep happening without simulation time advancing. A simulation run reports it as an error rather than looping forever.

**View**:
One way of drawing a model and its picture. The 2D view is for building and debugging, and the 3D view is for showing and watching. Both show the same model.

**Inspector**:
The short summary of the selection docked beside the canvas: what it is, what it's doing and its key figures, each attribute in one line. Everything else about an instance is in its object window. ADR 0037 removes it: the object window and the Results tab take its place.
_Avoid_: Properties panel

**Workbench**:
The layout of crabsim's window (ADR 0037): the canvas in the middle, the icon rail and the left panel on the left, the bottom dock under the canvas and the chat docked on the right, with the model, the command palette and the run controls in the top bar.
_Avoid_: Mode (there is one window, with depth revealed in place)

**Icon rail**:
The column of icons on the window's far left that switches what the left panel shows: Study, Models, Libraries and History. Clicking the active icon folds the panel away.
_Avoid_: Activity bar, toolbar

**Left panel**:
The panel beside the icon rail for finding things: the study's steps, the project's models, the libraries of classes and the model's history.
_Avoid_: Sidebar, left column

**Bottom dock**:
The tabs under the canvas for working through things that need width: What the model must do, Results, Runs and Log. It folds to its tabs and can be maximized.
_Avoid_: Panel, console

**Dock**:
A part of the window fixed to one of its edges, the left panel, the bottom dock and the chat, each resizable by its edge, foldable and maximized by a double-click on its tabs or header.
_Avoid_: Pane

**Command palette**:
The box in the top bar, opened with Ctrl K, that finds every object, command and result by name, takes `:` lines, and shows each command's key.
_Avoid_: Search bar, command line (the `:` line it takes)

**Object window**:
A window with everything about one instance: its state, what it holds, its statistics and every attribute, which can be changed there. Any number can be open, one per instance, and each stays with its instance through renames, moves and runs until the instance is removed. They float over the canvas, can be resized or maximized, and stack like desktop windows, the newest in front, and a ? button in each explains its object in a few lines (ADR 0037).
_Avoid_: Popup, detail view

**Statistics window**:
A window with a run's results at shown time: each Drain's throughput and lead time, the likely bottleneck, and every Station's and Buffer's figures.
ADR 0037 moves it into the bottom dock as the Results tab, the one home of results, with the runs and the experiments beside it.
_Avoid_: dashboard

**Status window**:
A window of its own on the system, which can go on a second screen, saying where the open model stands: its scenarios with their verdicts and conditions, the next step and whose move it is, the requests waiting for the user's answer, what the model must do (the agreed lines by scenario, with their verdicts), the user's own lines, and the requests that stand or were set aside.
ADR 0037 moves it into the bottom dock as the What the model must do tab, and who holds the model into the chat's header.
_Avoid_: dashboard

**Code window**:
A window showing one source file of a code module, read-only: highlighted as an IDE would, with line numbers, folding and go to line, Open in my editor, Build, and build errors at their lines (ADR 0040). It floats, stacks and maximizes like an object window.
_Avoid_: Code editor (editing stays with agents and the user's own editor)

**Window bar**:
The row along the canvas's bottom edge, shown while two or more windows are open, with a button for each open window in the order opened; a click brings that window to the front, also when it is hidden under others (ADR 0040, issue 336).
_Avoid_: Taskbar (the operating system's)

**Compare & Report window**:
A dedicated OS window for comparing stored runs, experiments of one model, or candidates in a study side by side against a reference run, and authoring a report whose figures and verdicts come directly from the results store (ADR 0039).

**Layout**:
A file in the project saying where a line has to fit: its **drawings** and its **hall**. A model stands in at most one, several models can share one, and it has no effect on results (ADR 0046), except that vehicles in a driving area drive around its hall's walls and pillars (ADR 0051).
_Avoid_: Layout for where a model's objects stand: say their placement

**Drawing**:
A CAD file (DXF) in a layout, shown under the model at its real size with its own colours and drawing layers. crabsim checks nothing against it. What a CAD program calls its layers is always a **drawing layer** here, since a layer is part of a model (ADR 0052).
_Avoid_: Layout image, picture (what the user knows about a run)

**Hall**:
The part of a layout crabsim checks a model against: the outline, the pillars, the areas kept clear and the distance to keep. An object that doesn't fit gets a warning.
_Avoid_: Building, facility

**Area kept clear**:
A named part of the hall where no object may stand, such as an aisle or the space before a door, up to a height if it has one.

**Floor space**:
The rectangle around all of a model's objects, in square metres.
_Avoid_: Footprint (an MU's length and width)

**Dimensions**:
An object's real size in metres: length, width and height, plus its rotation around the vertical axis. For a Source, Station, Buffer or Drain they are visual only and have no effect on results: MU moves stay instant whatever the distance. Only vehicles in a driving area drive around them, so there they do count (ADR 0051). A geometry-aware object, such as a conveyor, reads its own dimensions and path, and what it can take depends on them.

**Default state**:
The state a material-flow object is in before a simulation run's Init, as configured by the user, including any starting MUs.

**Occurrence**:
Something that happened in the model at a point in simulation time, such as an MU moving or an interruption beginning.
_Avoid_: Event (events are the simulator's internal schedule)

### Material flow

**Moveable Unit (MU)**:
An item that travels through the modelled material flow. Its identity is unique across the whole model.
_Avoid_: Part, product, item

**MU class**:
What an MU is, kept in the class library beside the object classes. It gives the MU its size, a footprint of length and width in metres, and later other values, such as its driving values (a vehicle) or what it can carry (a pallet). Every Source is set to one MU class, and every MU it creates is of that class. The Source may change values of the MUs it creates, but never picks no class.
_Avoid_: MU type

**Booking point**:
A point in an MU's footprint. When it crosses from one geometry-aware object to the next, the MU officially moves: until then it belongs to the first, though it may already take up space on both.
_Avoid_: Transfer point

**Destination**:
Where an MU is meant to go next: an instance, or a class standing for any of its instances. It is the current step of the MU's work plan, or a Station's detour while the MU is on it. An object whose distribution strategy is by destination sends the MU towards a successor from which the destination can be reached (ADR 0025).

**Work plan**:
The steps an MU of an MU class goes through, in order, each a destination and optionally a process time, which a Source may replace for its own MUs. An MU entering a Station its current step names is worked on for the step's process time, or the Station's own without one, and moves on to its next step when it leaves. At a Station its step doesn't name, it is worked on for the Station's own time and counts as off plan (ADR 0026).
_Avoid_: Routing (a conveyor's path), recipe

**Detour**:
A destination a Station sends its MUs to before they carry on with their work plan, such as Rework. It is cleared when the MU reaches it.

**Current step**:
The step an MU is on: what its detour names while it has one, otherwise what its work plan's current step names, and none without a plan or past its last step. Expectations and rule lines read it as `step`, by the class or instance it names, such as `Mill.entering_mu.step in Welding, Deburr` (ADR 0026, ADR 0030).

**Geometry-aware object**:
A material-flow object whose results depend on real sizes and paths, such as a conveyor, which cannot take an MU wider than itself. It reads the MU's size. A Source, Station, Buffer or Drain is not one: they take any MU.

**Material-flow object**:
Anything in the model that handles MUs and represents a real thing: a Source, Station, Buffer or Drain.
_Avoid_: Station (when meaning any object), node

**Source**:
A material-flow object that creates MUs.

**Station**:
A material-flow object that works on MUs for a process time. It is one machine, even when its capacity lets it work on several MUs at once.
_Avoid_: ParallelStation, parallel machines

**Dummy Station**:
A Station with a process time of 0. It takes no time, and is there so that something can happen as an MU passes, such as user code at a hook.

**Buffer**:
A material-flow object that holds MUs without working on them, optionally for a dwelling time, up to its capacity or without limit. It passes on one MU at a time, chosen by its exit strategy among those whose dwelling time is over. It is idle when empty, holding, or blocked.

**Drain**:
A material-flow object that takes MUs out of the model, each with everything it carries.

**Assembly station**:
A material-flow object that loads parts onto a main MU, which then leaves carrying them, such as a trim set onto a seat frame. It takes the main MU by entrance or by MU class, and then each part entry's count of parts, by entrance or by class, optionally matching an attribute of the main MU. Parts wait upstream until it takes them. It starts work once all parts are in, or on each part as it arrives. While it waits for parts it is Waiting for parts (ADR 0036).
_Avoid_: Joining station, marriage station

**Disassembly station**:
A material-flow object that takes MUs off a carrier and sends each to an exit by number: by class, or by an attribute at any depth of the load, 1, up to n or all of them. The parts leave first and the carrier last. Put before a Drain, it keeps a loop's carriers out of the Drain (ADR 0036).
_Avoid_: Unloading station (unloading is a Station's handover)

**Carrier**:
An MU carrying other MUs, such as a pallet or a frame with its parts on it. Any MU whose class has a capacity can be one. Every other object sees only the carrier, and a Drain deletes it with its load.
_Avoid_: Container, pallet (when meaning any carrier)

**Load**:
The MUs a carrier carries directly, each keeping its identity, class and departure time, and drawn on it. A carried MU may carry others in turn. Read as `mu.load` and `mu.load.<class>`.

**Carrier capacity**:
How many MUs an MU class's carriers can carry, given as x, y and z, which only arrange the places for drawing: x by y in a layer, z layers. No size is checked.

**MU attribute**:
A value of the model's own on each MU, declared on its MU class with a type (any that is a single value, ADR 0044) and a default, set by a Source's MU values, numbered by a Source in sequence, or set by user code. Rules read it as `mu.<attribute>` and expectations as `entering_mu.<attribute>` (ADR 0036).
_Avoid_: Label, tag

**Limit** (of a Source):
How many MUs a Source makes before it stops for good. A loop of carriers gets exactly that many.

**Capacity**:
How many MUs a Station or Buffer can hold at the same time. A Station's is a whole number from 1, and 1 by default: one machine working on that many MUs at once. A Buffer's may be unlimited, which is what a new Buffer has: it then takes every MU and grows as far as it's filled (ADR 0019).

**Start**:
When a Station with a capacity above 1 begins work on its MUs: individual, each MU on its entry, or batch, all of them once the Station is full, after which it takes no MU until it is completely empty.

**Connection**:
The way from one material-flow object to another along which MUs pass. It is a thing of its own in a model, with its own properties: its exit, its place in the order its object offers MUs to its successors, its entrance, its place among the connections into the object it leads to, and a description. Moving along it takes no time: travel time belongs to objects such as a conveyor. The exception is a connection by vehicle, which takes as long as the vehicle does (ADR 0051).
_Avoid_: Edge (the graph view's word), link

**Successor**:
An object a connection leads to from a given object. The object it comes from is the successor's predecessor.

### Conveyors

**Conveyor**:
A geometry-aware object that carries MUs along its path from its start to its end, holding as many as fit along its length, as wide as its width allows. MUs enter only at its start and leave only at its end. Its direction is set before a run. An MU never runs into the one ahead of it: when that one stops, it stops too, whatever its own conveyor is doing.
_Avoid_: Belt, track (vehicles drive on a track by themselves)

**Accumulating**:
What a conveyor does with the MUs behind one that stops. **Accumulating**, the default: they close up to it, keeping the gap, and stop one by one while the rest move on. **Non-accumulating** (`accumulating` false): every MU on the conveyor stops as a whole when its first can't leave, wherever it is, and they all start again together, as far apart as they were.

**Drive**:
What moves the MUs on a conveyor: its own drive moves every MU on it at its constant speed, as a belt or roller conveyor does, an MU standing while it is held back and moving at that speed again at once (ADR 0028). MUs that drive themselves are vehicles, on a track or in a driving area (ADR 0051).

**Path**:
The line a conveyor's MUs follow, made of segments joined without kinks, any of them rising or falling. Only its length, and the limits it sets, such as its tightest bend and steepest incline, affect results: a path that breaks its conveyor's `min_radius` or `max_incline` can't run.

**Segment**:
One piece of a path: a straight, an arc, a transition curve or a helix, each of which may rise or fall. Its length is in plan, as it is laid out from above, and the conveyor's length counts each segment in 3D, rise included. A path starts at its conveyor's position, heading along its rotation.

**Transition curve**:
A segment whose bend changes evenly along its length (a clothoid), from the bend the segment before it ended with to a radius it names, or back to straight, so a curve can begin and end without a jolt. Optional: a straight may also run directly into an arc.

**Direction**:
Which way a conveyor's MUs travel along its path: forward, from its first segment to its last, or backward. Its start and end are where its MUs enter and leave, so they swap with its direction. It is set before a run.

**Attach**:
To move and turn an object, and set its height, so that its end meets a connected neighbour's: a conveyor's start onto the end of the one before it, or a Station's centre half its length past a conveyor's end. Nothing requires neighbours to meet: attaching is how the user lines them up when they want to.

**Straddle**:
An MU straddles two geometry-aware objects while its footprint is on both. It belongs to the one its booking point is on, and moves at the slower of the two speeds unless one is interrupted, when the one it belongs to decides.

**Cross conveyor**:
A geometry-aware routing object with four sides, holding one MU at a time. Each exit side lists the destinations it takes. An MU whose next destination one or more exit sides list leaves by one of them, chosen by the cross conveyor's own distribution strategy: it stops at the centre for the switch time and leaves sideways, keeping its orientation. Any other MU passes straight through to the side opposite the one it came in by, without stopping.
_Avoid_: Diverter, transfer unit

**Crosswise**:
How an MU lies after a cross conveyor turned it: across its way, its width along it and its length across. It stays so on the conveyors after it until another cross conveyor turns it again, or an object without geometry takes it and passes it on lengthwise.

**Side**:
One of a cross conveyor's four physical sides: front, back, left or right. Connections attach to sides. A side with incoming connections is an entry side, one with outgoing connections an exit side, never both.
_Avoid_: Entrance, exit (a connection's place in an order)

**Receiving**:
What an object without geometry, such as a Station, is doing between accepting an MU from a conveyor and that MU's booking point arriving, or from a Station unloading and its unload time ending. It is a state of its own, with its own colour and share of time. Its place is taken from the acceptance. A transfer once begun always finishes, even if that object is interrupted meanwhile.

**Load time**:
How long a Station takes to take in each MU it is handed, such as a robot or a person putting it into the fixture, before its process time begins. The Station is **Loading** meanwhile, a state of its own with its own colour and share of time, which the likely bottleneck counts as busy. An interruption makes the loading wait.

**Unload time**:
How long a Station takes to hand a finished MU over, which begins only once a successor takes the MU: the Station is **Unloading** and the successor Receiving until it ends. A state of its own, with its own colour and share of time, which the likely bottleneck counts as busy. Like every transfer, once begun it always finishes. Handling, loading and unloading together, is never part of the process time, which is the work alone.
_Avoid_: Handling time inside the process time

**Indexing table**:
A machine whose places move on together, a place at each index, as a rotary table does: MUs are loaded at its load place, worked on at each place for that place's own process time, and unloaded at its unload place, which may be the load place, an MU then going once round. It indexes once every place's work is done, its unload place is empty and its load place filled, or with its load place empty if no MU waits, a gap going round. It is one machine, so a failure stops all of it. In a model it is the class `IndexingTable`, and it reports as a Station.
_Avoid_: Station (of the table's places), rotary Station

**Place**:
One position on an Indexing table, holding at most one MU, with its own process time, 0 for a place that only carries. Counted from 1.
_Avoid_: Station (crabsim's own object), nest

**Index time**:
How long an Indexing table takes to move its places on. **Dwell time** is its longest place time, and its **cycle** the dwell time and the index time: a full table passes on one MU a cycle. In a run, its mean cycle runs from one indexing's end to the next's and its mean dwell is the part before the indexing began (`mean_cycle_time_s`, `mean_dwell_time_s`), longer than its times make them while it waits for MUs or for its unload place to empty.

**Reversible conveyor**:
A conveyor whose direction can change during a run, its MUs slowing, stopping and moving back, and its two ends trading places as start and end.

**Switch time**:
How long an MU turning at a cross conveyor stands at its centre before leaving sideways, such as a lift raising it onto cross rollers.

**Release time**:
How long a cross conveyor takes no MU after one that turned has left, such as its lift going back down. 0 by default.

**Turntable**:
A cross conveyor whose exit sides turn the MU (`turns`), so it leaves lengthwise where it would otherwise leave crosswise: it stands at the centre for the **turn time** too, after the switch time when it leaves sideways, 2 s by default. An MU already lengthwise passes without turning.

**Orientation**:
How an MU lies, **lengthwise** or **crosswise**: crosswise after a cross conveyor sends it out sideways, until a turntable or another cross conveyor turns it again or an object without geometry takes it, which passes MUs on lengthwise. Lines read it of each MU entering an object (`entering_mu.orientation`) and rules as a condition (`orientation = crosswise`).

### Vehicles

Decided in ADR 0051, not built yet.

**Vehicle**:
An MU that drives itself, such as an AGV, a shuttle or a transfer car: its MU class has driving values. It carries other MUs as any carrier does, and a conveyor moves it like any MU.
_Avoid_: AGV (one kind of vehicle), transporter, robot

**Driving values**:
How a vehicle drives, a table on its MU class: top speed, acceleration, braking, pick time and drop time, each for carrying nothing, any load or MUs of one class.
_Avoid_: Motion limits, dynamics

**Trip**:
One drive of a vehicle from standing to its next stop: it speeds up, cruises and brakes evenly, slowing down for corners, zones and others on the way.
_Avoid_: Move (takes no time), route

**Hard braking**:
The stronger braking a vehicle uses when something is suddenly in its way, beginning after its **reaction time**. Its other braking is for planned stops.
_Avoid_: Emergency stop (a button people press)

**Curve speed** and **turning speed**:
The two ways a vehicle takes a corner: driving through a bend at its curve speed, in metres a second, or stopping and turning on the spot at its turning speed, in degrees a second.

**Track**:
A geometry-aware object that vehicles drive along, following its path from end to end and keeping their distance. It has no speed of its own. Several meet at their ends to split and join. One driven in **both directions** changes direction only when it is empty.
_Avoid_: Conveyor (moves the MUs itself), rail, lane

**Driving area**:
Floor on which vehicles drive freely, the shortest way around the objects, pillars and walls there: an outline, or a layout's whole hall. The user says for each class or object whether vehicles drive around it.
_Avoid_: Hall (what a layout has), zone (a part of a driving area)

**Spot**:
A named point in a driving area where a vehicle can stand, such as a parking spot. A **handover spot** is where it stops beside an object to pick up or set down.
_Avoid_: Place (a position on an Indexing table), node, stop

**Zone**:
A part of a driving area with a rule of its own: no entry, a speed limit, one-way, or at most so many vehicles, as VDA 5050 has them.
_Avoid_: Area kept clear (no object may stand there, but vehicles may drive), field

**Field**:
What a vehicle's sensor watches ahead of it, a row of a table on its MU class, such as a warning field or a protective field. Another vehicle in it makes this one slow down, stop or call a function.
_Avoid_: Zone (lies on the floor), sensor

**Give way**:
What one of two vehicles does that would meet or block each other: it waits, or goes around. A vehicle that can't move never does. Otherwise it is the one whose trip started later, unless the driving area says the empty one or a function decides.
_Avoid_: Priority

**Vehicle pool**:
A number of vehicles of one class that carry out transport orders together, with their parking and the rule for which vehicle takes which order.
_Avoid_: Fleet, dispatcher

**Transport order**:
A job for a vehicle of a pool: **pick** these MUs here, **drop** them there. A connection by vehicle places one for each MU leaving along it, and user code may place any.
_Avoid_: Order alone where an order list (what a Source makes) could be meant, mission

**By vehicle**:
A connection along which a pool's vehicles carry the MUs, so it takes as long as they do.

### Classes

**Attribute**:
Anything about a class or instance that a user can set, such as a process time, a capacity or the choice of exit strategy, or read during a run. The ones only read are **read-only**: an object's `state`, each state as a yes/no attribute of its own (`failed`, `blocked`, …) and `mus`, the MUs it holds. Any attribute can be observed (ADR 0038). Each has a type. How an object works inside is hidden: users change attributes, and later add behaviour only at defined hooks.
_Avoid_: Parameter

**Own attribute**:
An attribute the user declares on a class, with a type and a starting value, such as `Tool wear`. On an MU class it is an MU attribute. Written `own_attributes` in a model file. Lines, code and tables read it, and code may change it during a run (ADR 0044).
_Avoid_: Custom attribute, user-defined attribute, variable

**Class**:
What an object in the model is, a material-flow object or a table. Source, Station, Buffer and Drain are built-in classes, those of the default library, and users make their own by deriving from them, in a model or in a library, each named by its class path. A model can also change a built-in class's values for itself alone, with a class of the built-in's name and no parent, which everything built on it inherits.

**Instance**:
A material-flow object or table placed in a model, made from a class. Its name, position and connections are its own, and every other attribute, including its dimensions and look, it can inherit.

**Derived class**:
A class made from another class, which stays linked to it: it inherits every value it hasn't set itself, including any later change to its parent. Classes can be derived from derived classes.

**Duplicate**:
A copy of a class or instance with no link to the original.
_Avoid_: Derived class (that stays linked)

**Inheritance**:
Taking a value from the parent class rather than setting it, decided separately for each attribute. Setting a value cuts the inheritance of that one value. A change to a class reaches every instance and derived class whose inheritance of that value isn't cut, during a simulation run too.

### Types and tables

**Type**:
What a value has to be, from one list for attributes, parameters of code and columns of tables: `Int`, `Float`, `Bool`, `String` and `Enum`; the measures `Time`, `Length`, `Speed`, `Share` and `Angle`; the pointers `Object`, `Class` and `Function`; the collections `List` and `Table`. A value of the wrong type is refused. The type says what comes out, not how it is given: a `Time` may be a fixed value, when/then lines, a function's answer or a table's cell (ADR 0044).
_Avoid_: Data type, format, kind (an MU's kind is the engine's)

**Enum**:
A type that is one word from a fixed list, such as a Station's start, `individual` or `batch`. crabsim has its own, an object's state among them, and users define theirs, such as a colour.
_Avoid_: Choice, option list

**Pointer**:
A value that names something in the model rather than being data itself: an object on the canvas, a class, or a function of a code module. Renaming what it names renames it too.
_Avoid_: Reference, link, path

**Table**:
An object that holds data in rows and typed columns, such as cycle times or orders. It is made from the built-in class `Table` or one derived from it, has an icon on the canvas and opens in a window, and inherits its columns and its rows separately. It has no connections and holds no MUs. A cell may itself hold a list or a table. An own attribute may hold one too.
_Avoid_: Data table, table file, spreadsheet

**List**:
A table's simpler sibling: an object, or an own attribute, holding values of one type in order.
_Avoid_: Array, queue

**Row index**:
The column of a table whose entries find its rows, the first unless another is chosen, each entry in it only once. With the columns' headings it finds a cell without searching: `Cycle times[this, mu.class]`, column first. A place by number is written with `#`.
_Avoid_: Key, primary key

**Condition** (on rows):
What a search in a table compares each row with, such as `Status = open and Due < 8:00`. It may name any column, unlike a lookup, which reads one cell by index, and it costs more the longer the table is (ADR 0047).
_Avoid_: Filter, query

**CSV file** (of a table):
A file beside the crabsim file whose rows are read into a table, or written from it, only when the user, an agent or code asks for it. The rows always lie in the model, and the table remembers the file's name. A run keeps the content its code read until Reset (ADR 0047), and the crabsim file keeps the content last read, for a computer where the CSV file is missing (ADR 0049).
_Avoid_: Linked file, data source

**Order list**:
A table a Source works off: which MU class, how many and from when, in the order of its rows.
_Avoid_: Delivery table, schedule

### Layers

Decided in ADR 0052, not built yet.

**Layer**:
An object that holds other objects, layers among them: part of a line, or only tables and lists. The model itself is the outermost one, `root`. A layer class can be placed many times, each placed layer inheriting what is inside. A run knows no layers.
_Avoid_: Submodel, frame, group, drawing layer (a CAD file's)

**Port**:
A named point on a layer's border that connectors go through. Its first connection makes it an **in port** or an **out port**, never both. It takes no time and holds no MUs. By default the object an MU comes from decides among the ways behind it, or the port decides itself.
_Avoid_: Door, gate, interface, entrance and exit (a connection's places in an object's order)

**Path** (of an object):
How an object is named from elsewhere, names joined by dots: `Pair_1.Machine_A` inward, `~.Store` one layer outward, `root.Hall_A.Store` from the top. A bare name means the same layer, and nothing is looked for further out.
_Avoid_: Address, class path (folders, joined by `/`)

**Floor of its own**:
What a layer may have instead of lying on the floor around it: another storey or hall, with a layout or none. Nothing around it is checked for it.
_Avoid_: Level

**Layer setting**:
An own attribute of a layer, which objects inside take as `layer.<name>`, such as a cycle time set once for two machines.
_Avoid_: Parameter

### Libraries

**Library**:
A named tree of folders holding classes, MU classes and the code modules their hooks and observers call, which people and agents use to organise their classes and code and to share them between models and projects (ADR 0040). A model uses a library at a pinned version and stays linked to it; a library may build on other libraries. Folders only organise, but they are part of a class's path. Macros are never in a library.
_Avoid_: Package, crate, plugin

**Default library**:
crabsim's built-in classes, as the library called **crabsim**: read-only, shipped inside crabsim and versioned with it. Model files name its classes bare, `Station`, never `crabsim/Station`.
_Avoid_: Standard library, core library

**Class path**:
A class's full name: its folders and its own name joined by `/`, starting with its library's name for a library class, such as `robots/Welding/Robot cell`, or with its folders alone for a model's own class, such as `Welding/Robot cell`. Moving a class to another folder changes its path, so it is a rename. The window shows a class's own name, with its path on hover, and as much of its path as tells two of the same name apart where both appear. No single name may hold `/`.
_Avoid_: Path alone (the line a conveyor's MUs follow)

**Library version**:
A library frozen as it was published, numbered 1, 2 and so on, which models pin by number. It records the moves and renames since the version before, so upgrading a model to it rewrites the model's references. Each version a model uses is copied into its crabsim file.
_Avoid_: Release, tag

**Library draft**:
The unpublished next version of a library that the user, or an agent for one model, is working on. A model using a draft runs normally, its results saying so; publishing it as a version is the user's step. An agent edits one only with the user's grant for its session, and a draft depends only on published versions. The user can also throw one away, the model going back to the version it started from; an agent asks for that with a request.
_Avoid_: Draft alone, draft line (a request's proposed line), drafts folder (an agent's files to load, `.crabsim/drafts/`)

**Library dependency**:
Another library, at a version, that a library builds on: its classes derive from that library's and its code calls that library's functions. Adding or importing a library brings its dependencies. Where two versions of one library meet in a model, crabsim asks whether to keep both, which are then separate classes, or to use one.
_Avoid_: Requirement (a request's lines are what a model must do)

**Installed library**:
A library in crabsim's home, usable from every crabsim file of the user's, though a model's Libraries panel and its agent show only the libraries the model uses, and Add library… lists them all. An agent can list the installed libraries only while the user allows it in Settings.

**Library folder**:
A folder set once per PC, such as one on the company drive, in which libraries lie as library files, one for each version (ADR 0049). crabsim looks there for newer versions of the libraries a project uses, and publishes the next version of a library lying there into it. A crabsim file never names it.
_Avoid_: Library path

**Library id**:
What tells a library from another of the same name (ADR 0049), the same in every version and on every computer. crabsim gives it, and never takes two libraries of one name but different ids for each other. People see it only in that crabsim says so.

**Locked library**:
A library with a mark beside it, naming who locked it and when, to which crabsim publishes nothing until someone unlocks it. A draft of it can become a library of one's own, under another name.
_Avoid_: Read-only library, frozen library

**crabsim's home**:
crabsim's own folder for the user, outside every crabsim file (`CRABSIM_HOME`, else `crabsim` in the local data folder), holding the Rust that builds code, the user's own agent files, the installed libraries and each crabsim file's work folder.
_Avoid_: Work folder (one crabsim file's part of it)

**Library file**:
One file, such as `robots-v2.crablib`, holding an exported class, MU class, folder or library with every library it depends on, each kept as its own library, and the versions of crabsim, the formats and the code interface that made it.
_Avoid_: Archive, bundle

### Starting work

**Batch start**:
A Station's work begins only once it is full, and all its MUs are worked on together.

**Individual start**:
A Station's work on each MU begins when that MU enters.

### Moving MUs

**Move**:
An MU passing from one material-flow object to the next. It takes no simulation time, so it is shown as an instant jump. Transport that takes time would be its own material-flow object, such as a conveyor.

**Push**:
The object holding a finished MU sends it to a successor that can accept it. This is the current flow concept.

**Pull**:
A successor that can receive an MU chooses which MU it wants from its predecessor. Planned, not yet part of the model.

**Exit strategy**:
The rule for which MU leaves an object next. By default, the earliest finished MU leaves first, with ties broken by entry order. A Buffer's is **first in, first out**, the default, or **last in, first out**, each among the MUs whose dwelling time is over.

**Distribution strategy**:
The rule for which successor receives the MU that is leaving, set per Source or Station as its `distribution` (ADR 0016). **Round robin**, the default, offers each MU to the successors in turn. **Weighted** ranks the successors by a weight, such as each one's best route onward to a Drain by process time, and offers the MU to the best one that can take it, those ranking equal taking turns. **By destination** narrows the successors to those from which the MU's next destination can be reached along the connections, and then round robin or weighted chooses among them. An MU with no destination left, or one no successor reaches, is offered to every successor. An object may instead have a distribution hook, user code choosing one successor, holding the MU or leaving the choice to its strategy (ADR 0029).

**Macro**:
A named list of commands in the command line's language, run as `@name` with arguments for its `$1`, `$2` and so on. Macros live in `macros.json` beside the models, each with its author. An agent's macros last for its work and are then archived, unless the user keeps one.

**Warning**:
Something in a model that can run but is probably a mistake, such as an object no Source reaches. `validate_model` and the window's Validate button list warnings beside problems. Unlike a problem, a warning never stops a run.

### Timing

**Process time**:
How long a station needs to work on one MU if nothing interrupts it. A work plan's step may give its own, and a Station's may depend on the MU through when/then lines, such as Frames 30 s and everything else 20 s, its own time being their default (ADR 0030).

**Completion time**:
The moment a station finishes working on an MU: its entry time plus the process time, moved later by the time the station spends interrupted during that work.
_Avoid_: Exit time (an MU can finish but still have to wait before it can leave)

**Dwelling time**:
How long a Buffer holds each MU, counted individually from that MU's entry. By default it keeps running while the Buffer is interrupted, and `stop_freezes_dwelling` freezes it instead.
_Avoid_: Process time (a Buffer does no work)

### Interruptions

**Interruption**:
A cause that interrupts a material-flow object: a failure, a stop by hand or a pause, from most to least serious. Interruptions can overlap. Every type of object can be interrupted (ADR 0020).

**Failure**:
An unplanned interruption whose timing is random, drawn from one of the object's failure profiles. Its state is Failed. Failures, stops and pauses are independent of each other.
_Avoid_: Breakdown, fault

**Failure profile**:
One named source of failures on an object, such as "Tool wear" or "Jam", with its own availability, repair time, time basis and random stream. An object can have several, each name unique within it, and they are independent: their clocks and their failures don't affect each other.

**Stopped**:
An interruption a person starts and ends by hand, as an intervention, to see what happens if an object breaks down now. It counts as a failure against availability and in the statistics, and random failures carry on underneath it.
_Avoid_: Forced failure (its old name), Pause (planned, and does not count against availability)

**Pause**:
A planned interruption commanded from outside, such as a shift break or scheduled maintenance. It does not count against availability.
_Avoid_: Planned failure

**Interrupted**:
The state of a material-flow object while at least one interruption is active. A whole Station is interrupted at once, whatever its capacity. A Station's work freezes, a Source's next creation moves later, a Buffer takes and releases nothing, and a Drain refuses MUs.
_Avoid_: Stop, Down

**Availability**:
The share of time an object is not failed, counting only time on its time basis plus time failed, for each failure profile on its own basis. Stopped time counts as failed, and pauses do not count against it.

**Achieved availability**:
The availability a simulation run actually produced, as opposed to the value configured for the object.

**Time basis**:
The kind of time that counts down to a failure profile's next failure: simulation time, working time or processing time. Stations and Sources offer all three, Buffers and Drains simulation and working time.

**Simulation time**:
The default time basis: all time counts, whatever the object is doing.

**Working time**:
A time basis where all time counts except while the object is paused, including time spent idle or blocked.

**Processing time**:
A time basis where only time spent busy counts, once however many MUs are in work. A Source is busy while it waits out its interval.
_Avoid_: Process time (how long one MU takes, not a basis for failures)

### Measuring

**Statistics**:
The fixed-size numbers every material-flow object keeps about a simulation run. They are always on, and their size does not depend on how long the run is.

**Busy**:
The state of an object doing its work: a Station working on at least one MU, a Source waiting out its interval. A Station with a capacity above 1 is busy in one of three ways that don't overlap: full, with every place in work; not full, with free places and nothing waiting to leave; and partly blocked, working while a finished MU can't leave, which outranks the other two. A conveyor is busy in the same three ways, since what fits on it is its capacity: full when no MU could enter at its start, not full when one could, and partly blocked when its first MU waits at the end while others still move. The likely bottleneck, a Station or a conveyor, counts only busy and full.
_Avoid_: Processing (Processing time is a time basis)

**Fill histogram**:
How long a Buffer held each number of MUs, in 64 bars. Each bar covers one number of MUs until more come than the bars reach, and then twice as many, or as many as the model sets, the last bar then taking everything beyond. It gives a Buffer's median fill.

**Holding**:
The state of a Buffer with at least one MU in it, none of which is kept from leaving: each is still in its dwelling time. A Buffer does no work, so it is holding rather than busy, with its own colour. In the statistics its holding time is kept where other objects keep busy time.

**State note**:
A model's own explanation of what one state means for a class or instance, such as Blocked meaning "the robot waits for the conveyor". It is inherited like any attribute and shown beside crabsim's fixed definition of the state, never instead of it. It cannot change what is measured or the state's colour.

**Blocked**:
The state of an object holding an MU that is ready to leave but that no successor can accept. It waits in line at each of its successors, and the line is ordered by how long each predecessor's MU has been ready to leave, whichever object holds it (ADR 0018).

**Idle**:
The state of an object that is not busy, blocked or interrupted. A partly filled batch start Station waiting to start is idle.

**MU time**:
MU count multiplied by time, kept per MU state: busy, blocked, waiting to start or interrupted. Unlike an object's state, which is one at a time, it shows what each MU in a multi-MU object is doing. Judge utilisation and bottlenecks from it.

**Bottleneck**:
The object limiting a material flow: what is upstream of it is mostly blocked, and what is downstream of it is mostly starved.

**Upstream**:
Every object that can pass MUs to a given object, directly or through any number of others.

**Downstream**:
Every object a given object can pass MUs to, directly or through any number of others.

**Starved**:
Having empty capacity because no MU has arrived.

**Lead time**:
How long an MU spends in the model: from leaving its Source until entering a Drain. A starting MU counts from Init.
_Avoid_: Cycle time, throughput time

**Exit interval**:
The time between two consecutive MUs entering the same Drain.
_Avoid_: Takt (a target, not a measurement)

**Throughput**:
How many MUs per hour a Drain takes over the time measured, from the start or the last time statistics were cleared, such as after a warm-up, up to now: so a line making exactly 60 an hour reads 60, and the figure falls while no MUs arrive.

**Warm-up**:
The start of a simulation run, left out of the statistics by clearing them when it ends. Clearing statistics changes nothing else in the run.
_Avoid_: Reset (that returns every object to its default state)

**Measuring period**:
A stretch of simulated time whose figures count as one sample, so that one simulation run gives a confidence interval from the spread between its periods. Its length is a setting of the run, not part of the model, and an hour by default.
_Avoid_: Batch (a batch start is a Station starting work on several MUs at once)

**Recording**:
Keeping the occurrences of chosen kinds from a simulation run. It is opt-in, and it is the only way to get data per MU.

### User code

**User code**:
Code a user, or an agent they ask, attaches to a model to decide and act where crabsim's own rules don't reach, such as which successor an MU goes to. It runs inside crabsim's sandbox, sees the run through addresses and changes it only through actions (ADR 0029).
_Avoid_: Script, plugin, macro (a list of commands that changes a model file)

**Code module**:
A compiled WebAssembly file in a model's own code folder or in a library, holding functions that hooks name. The user compiles it, from Rust with the `crabsim-guest` crate, or later any language that compiles to WebAssembly, and crabsim reads it and never writes it. It declares its functions and their parameters, and the version of crabsim's interface it was built against. Its sources may sit beside it, so people and agents can read what ran, in a code window.
_Avoid_: Library (a tree of classes and code modules), plugin, DLL

**Hook**:
A point in a simulation run where a function of a code module runs, named on a class or instance with its parameters and inherited as a whole, except an observer's rows, which add up. Every object that holds an MU has three: **on entry**, as an MU comes in; **on exit**, as it leaves; and **distribution**, which chooses the successor. A Station also has a **process time by code**, asked once for each MU as it enters how long it is worked on. The model has four more: before and after Init, and before and after Reset, around crabsim's own. An object or MU class may also have an **observer**. A hook runs alone, and any hook its actions set off runs after it, at the same time.
_Avoid_: Callback, event (an engine internal), trigger

**Observer**:
User code called when an attribute it watches changes, rather than asking on a timer: a row of `on_change`, on an object or an MU class, naming one attribute and the function called at every change of it, given the old and new value. An object observes each attribute at most once; an instance adds its own rows to its class's, replaces one by writing a row on the same attribute, or switches one off with `off`. Calls follow the event, object by object in the order it changed them. Nothing calls at Init (ADR 0038, amended).
_Avoid_: Listener, subscription, watch (an expectation's limit on entering MUs)

**Trigger point**:
Where along an MU a hook runs: its **front**, its **booking point**, the default, or its **rear**, entering or leaving, chosen by flags on the hook. At an object without geometry the three are the start of Receiving, the handover and the MU's rear leaving the conveyor before it, and all three are the same instant between two objects without geometry. A code distribution may be moved to another trigger point than its object's, at the user's own risk.

**Hold**:
What a distribution hook may answer instead of a successor: the object keeps the MU until code moves it. Its other answers are one connected successor, which the MU then waits for alone, and **default**, which leaves the choice to the object's distribution strategy.

**Action**:
A change user code asks crabsim to make to the run, such as moving an MU, setting a process time, pausing an object or calling the code again at a later time. crabsim checks it and carries it out with its own code, as if the engine had done it, or refuses it and says why. Code changes nothing in a run any other way.
_Avoid_: Command (a line in the command language), intervention (a change from outside the run)

**Address**:
How user code, the command line and `e` name a value, such as `Station 1.process_time`, `self.successors[2]` or `mu.destination`. In user code, an object is given as a hook's parameter, an instance's name checked when the model is built, and its values are read through typed functions such as `process_time()`, each giving a copy at that moment; writing goes through an action.
_Avoid_: Path (a conveyor's line)

**Fuel**:
How much work a call of user code may do, counted in WebAssembly instructions, the same on every machine. A call that runs out ends the run with an error naming its hook, object and MU. A run reports the fuel its code used, apart from its results.

### Agreeing and checking

**Request**:
The only way an agent proposes what a model must achieve (ADR 0030, amended 2026-11-28): the user's words exactly, or the agent's own suggestion with its reason, an agent's restatement in precise terms, its draft lines and the agent that wrote it. It waits for the user's answer, and is then accepted, declined or, once later requests replaced all its lines, superseded. Whether an accepted one is met or broken is what crabsim's latest checks say, never written into the model. It stays in the model as the record of why its lines exist.
_Avoid_: Requirement (SysML's word for an expectation), task, ticket

**Draft line**:
A line a request proposes, written as an expectation is, possibly replacing or removing an agreed one. crabsim checks it and judges it, but it counts in no scenario until the user accepts its request, when it becomes an expectation with the same id.
_Avoid_: Draft alone, proposed expectation

**Answer**:
What the user says to a request: **accept** it whole, **ask for changes** with a comment, which the agent then works into the same request, or **decline** it with a reason, after which it stays, folded away. Only the user answers, and an answer is no change to the model: checks stay current and the agent isn't refused for it.

**Superseded**:
An accepted request all of whose lines later requests replaced or removed. It names the request that did it.

**Expectation**:
A check of a model that crabsim judges on its own, agreed with the user: a figure at the end of a run, such as "Station A busy at least 70%", or a limit during it, such as "Buffer X never holds more than 20". It names an object, a class with `every` or `mean`, or the model, and counts in one or more scenarios. The user's own are agreed as written; an agent's come as draft lines of a request. Only the user changes an agreed one, and an agent proposes a change through another request.
_Avoid_: Requirement, test, assertion, constraint

**Premise**:
An agreed boundary assumption in a model file or study that is not a numeric figure check, such as "3 shifts; raw material never starves". Users write or edit premises directly, while agents propose, change or remove them only through user-accepted requests.
_Avoid_: Un-agreed note, assumption (an expectation's own field)

**Figure**:
Something crabsim measures, with its unit, such as a Station's working share, a Drain's throughput or the MUs a Buffer holds: since start, now, over the last stretch of a length, or as a limit at every moment. One vocabulary of figures, named as the results store names them, serves expectations, the results store, rules and code (ADR 0030).
_Avoid_: Metric, KPI

**Limit**:
An expectation that holds at every moment of a run, such as "Buffer X never holds more than 20", written with `always` (`Buffer X.mus always <= 20`), or for every MU entering an object, such as "Mill only works MUs whose current step is Welding or Deburr", written with `entering_mu` (`Mill.entering_mu.step in Welding, Deburr`). crabsim says when and by which MU it was first broken.
_Avoid_: Constraint, threshold

**Reference figure**:
An expectation from the real line, such as "Drain takes 4,100 parts a day, ± 3%", with where it came from: written with `=` and a tolerance after `±`, such as `Drain.throughput_per_hour since start = 4100/d ± 3%`, and met once the 95% interval lies within it.

**Tolerance**:
How far from a reference figure's value the model's may lie: in the figure's own unit, such as `± 30s` or for a share `± 5%` in points, or a percentage of the value for any other figure, such as `± 3%` on a rate.

**Bound**:
What crabsim works out about an expectation from the model alone, without a run, such as the most MUs a Drain can get from Stations' process times: certain, never a guess. An expectation beyond its bound can't be met, which crabsim warns of before anything runs.
_Avoid_: Estimate, limit (a Limit is an expectation)

**Verdict**:
What crabsim says of an expectation: **met**, **not met**, **undecided**, when an experiment's 95% interval straddles its limit and more observations would tell, or **error**, when it couldn't be judged. In a single run or a live session, met so far.

**Layout rule**:
An expectation about the model itself rather than a run, such as "no curves" (`model.curves = 0`) or at most so much floor space. It counts in no scenario and is judged after each change. Once agreed, an agent can't change a fixed size or add a curve against it (ADR 0046).

**Overlap** and **collision**:
Two objects overlap when they take the same floor seen from above, also when one passes under the other. They collide when neither does, so they would run into each other. Two connected objects may meet at their ends, which is neither.

**Scenario**:
The conditions a model is checked under, defined by the user or proposed by an agent in a request: a name, a length, a warm-up, a number of runs and the changed values that differ from the model's, such as "Without breakdowns" or "A bad month". Each expectation names the scenarios it counts in and gets a verdict in each. A scenario is met when every expectation in it is. It replaces the stages verification, goal and validation (ADR 0043).
_Avoid_: Stage, phase, run (one started job, such as `run-3`), variant (an experiment's change to try out)

**Changed value**:
A row of a scenario saying which objects have which attribute at which value there, fixed (`94%`) or relative to each object's own (`-10%`), such as `Production station except M05`, `availability`, `94%`. It may also give an object another one, such as a Source another order list or MU class, and change an attribute of the user's own. The window shows a scenario's as one table, a row for each object or class and a column for each attribute. A class reaches every object of it, also those with a value of their own. The model itself doesn't change.
_Avoid_: Override (an instance's own value over its class's), intervention (a change during a run)

**Check**:
The runs of one scenario that judge its expectations, kept in the results store. It is current while neither the model nor the scenario nor its expectations changed since. A check never changes the model.
_Avoid_: Test

**Rule**:
A decision written as when/then lines that crabsim reads in order, such as "when the MU's class is Frame, to the one of Line A and Line B holding fewest MUs", for where an MU goes or how long a Station works on it. Between the built-in strategies and user code: readable and checkable as the built-in ones are, without a program.
_Avoid_: Script, code, policy

**Decision record**:
What a run asked for it records of each decision by a rule or by user code: the MU, what the decision read with the values it found, and its answer, such as "line 2 held: Line A was busy 62% of the last 30 minutes, Line B 48%, so to Line B". Off unless asked for: the window keeps it while a run is animated, and an agent reads it for a stored run, which crabsim runs again to get it.
_Avoid_: Trace, log

### Working with agents

**Agent**:
An AI that uses crabsim through its operations, either from a harness outside crabsim, such as a coding assistant, or in crabsim's chat, which hosts an existing agent rather than being one (ADR 0031). It acts from outside a simulation run, as a person does.

**Chat**:
The panel in crabsim's window where the user talks to a hosted agent, docked beside the canvas or popped out into a window of its own. It shows everything the agent does, takes the user's answers to requests on cards, and speaks to the agent over the Agent Client Protocol (ADR 0031).
_Avoid_: Assistant, copilot (names of other products)

**Conversation**:
One exchange between the user and a hosted agent in the chat, from New conversation until the next, kept by the agent so it can be resumed. One runs at a time.
_Avoid_: Session (an agent's session with crabsim, which its claims belong to), thread (a request's comments)

**Operation**:
One thing crabsim can do for a person or an agent, such as validating a model or starting a simulation run. Anything a person can do is an operation an agent can use too. Each operation that changes a model does one thing to one kind of thing, such as adding instances or connecting them, and takes a list of them. A model may have problems between two of them: `validate_model` lists them, and runs need it passed (ADR 0041).
_Avoid_: Tool (the word one agent protocol uses for an operation), command (what a live session takes)

**Editor**:
The user or the one agent currently allowed to change a model file through crabsim's operations. An agent becomes one by a claim, and the user can take the editor right at any time, which pauses the agent's claim.
_Avoid_: Lock, owner, text editor (a program such as a code editor)

**Claim**:
An agent's hold on one model file, which it needs for every change: granted at once if nobody holds the file, refused otherwise. It says the agent's **goal** and what it is **doing** now, which the agent updates as it goes. It ends when the agent releases it, its process ends, it stays unused for too long or the user revokes it. While the user has taken the right, it is **paused**.
_Avoid_: Edit queue (there is none), lock

**Change history**:
A model file's changes in order, by the user and by agents, each with its author, its time and what it did. It is kept in the crabsim file, so it is still there after a restart. A file keeps its newest changes, and a deleted file's history goes with it.
_Avoid_: Edit log, version history

**Undo**:
Taking back the latest change in a model file's change history, after which the file is exactly as it was before it. **Redo** brings an undone change back, until the next change to the file. The user undoes anyone's changes, and an agent only its own latest ones. Never used for a simulation run, where an earlier instant is reached by going back.
_Avoid_: Revert, go back (what a live session does), checkpoint

**User**:
The one person working with a crabsim file, through either the UI or the CLI, who controls who edits its model files. Only one window can have a crabsim file open at a time: opening it again brings that window to the front, and a second file opens in a window of its own.
_Avoid_: Agent (never a user)

**Crabsim file** (ADR 0049):
One file, such as `Seat line.crabsim`, holding everything a project needs: its models as readable text, their code, the library versions they use, layouts with drawings, results and undo history. One window works on one crabsim file, and it is what a person sends to someone else. crabsim's operations work on it alone, and on CSV files, exports and library files beside it.
_Avoid_: Project file, package, model file (one model's text)

**Project**:
What a crabsim file holds, as crabsim's operations and texts name it: its files have paths in it, such as `line.json` or `code/sorter.wasm`.
_Avoid_: Study (one folder of candidate models in it)

**Models folder**:
What a project was before crabsim files (ADR 0049): a folder of model files with crabsim's own `.crabsim` folder in it. crabsim no longer works on one, but makes a crabsim file of it, leaving the folder as it is.
_Avoid_: Project, readable folder

**Work folder**:
A crabsim file's own folder in crabsim's home, for what doesn't belong in the file: claims, agents' drafts and pictures, code unpacked to be built, and safety copies. Texts for agents call it `.crabsim/` (ADR 0049).
_Avoid_: The folder the crabsim file lies in, models folder

**Safety copy**:
A copy of a crabsim file's models, code, libraries and layouts, without results and history, which crabsim keeps in the work folder as the file is opened, to go back to if the file is ever damaged (ADR 0049).
_Avoid_: Backup, a copy made with Save a copy or Share a copy

**Unsaved changes**:
The changes and runs in a crabsim file since the user last saved it, while "Save automatically" is off. They are in the file already, so a crash loses none, and are marked there. "Don't save" throws them away, back to the last save.

**Readable folder** (ADR 0049):
A folder the user may choose for a crabsim file, into which each save writes its models, code, libraries and layouts as plain files, so that Git shows what changed. crabsim never reads changes back from it.
_Avoid_: Models folder, export

**Job**:
A simulation run started through the operation catalogue: the observations of one experiment, run in the background with an id, such as `run-3`, that can be asked for its status, cancelled and read.
_Avoid_: Task, batch

**Quick run**:
A job an agent starts to try its model out before it has passed `validate_model`, marked as quick in the results store and the Runs list. Any other job, a scenario's check or a study's runs need the model to have passed `validate_model` since the last change to it or what it runs (ADR 0041).
_Avoid_: Test run (a run of crabsim's own tests), draft run

**Results store**:
The part of a crabsim file that keeps every job's settings, what it ran on and its results, for people and agents alike, until they are forgotten.

**What a run ran on**:
Everything a stored run's results rest on: its model, the code modules and library versions or drafts it used, the CSV files its code read, and the crabsim version. crabsim keeps it with the run and says what of it has changed since (ADR 0053).
_Avoid_: Inputs, snapshot

**Report**:
A saved comparison recipe in the results store (chosen runs, a reference run, figure columns and user- or agent-attributed narrative sections) whose figures, intervals, paired or Welch differences, verdicts, premises and reproducibility hashes crabsim renders directly into standalone HTML and Markdown under `reports/` (ADR 0039).

**Skill**:
Written instructions that teach an agent one kind of task with crabsim's operations, such as finding the bottleneck of a model. crabsim ships some as defaults the user can replace or turn off, in the open `SKILL.md` format, loaded by the agent only when needed (ADR 0035).

**Agent folder** (ADR 0035):
A folder the user names once per computer, holding the skills and agent files of the harnesses they use, laid out as a project folder of those harnesses, and crabsim's agent profiles. crabsim passes them on unchanged. A crabsim file never names it, and holds a skill, agent file or profile only once the user puts it in.
_Avoid_: Library folder (libraries), work folder, `agent/` (where a crabsim file and crabsim's home keep texts for agents)

**Agent file**:
A file in a harness's own format that describes an agent that harness can hand work to, such as `.claude/agents/reviewer.md`. crabsim passes it on to that harness alone and never translates it.
_Avoid_: Agent profile (crabsim's own, for its chat), subagent

**First message**:
What crabsim tells an agent before anything else: what crabsim is, how to pilot it, where to learn it, and that its job is to pin down what the system must do and may not do as requests. It is added to the agent's own prompt, never replacing it, and is the MCP server's instructions. crabsim's is a default the user can add to or replace (ADR 0035).
_Avoid_: System prompt (the agent's own, which crabsim never replaces), note

**Agent profile**:
A Markdown file naming an agent to start in the chat, the skills and exactly the tools it gets, and its first message. crabsim ships one, "crabsim"; the user's own replace it by name (ADR 0035).
_Avoid_: Agent (the AI itself), persona

### Testing with a simulated user

**User test**:
A run in which a simulated user tries to reach a goal through crabsim's window alone, followed by its report. It reviews crabsim from a user's view, and doesn't check that features still work (ADR 0042).
_Avoid_: Trial (the owner's own recorded modelling work, `docs/trials.md`), UI test

**Simulated user**:
An agent that plays a person meeting crabsim for the first time. It sees the window's picture and has a mouse, a keyboard and a notebook, and crabsim's source isn't on the machine while it plays (ADR 0042).
_Avoid_: Tester, test agent

**Character**:
Who a simulated user plays: the engineer, who has simulation experience and can program but knows no particular tool, or the planner, who has never simulated.
_Avoid_: Persona, role

**Hurdle**:
Something that stopped, slowed or annoyed a simulated user, noted with a picture as it happens. The thread leading the test repeats those that matter, and only a repeated one counts as confirmed.
_Avoid_: Finding (what crabsim notes about a run), bug (a hurdle may also be a design that confuses)
