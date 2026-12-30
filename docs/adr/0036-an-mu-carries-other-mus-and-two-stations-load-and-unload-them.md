# An MU carries other MUs, and two stations load and unload them

Carrying is one concept: an MU can carry other MUs, nested to any depth. Joining is loading parts onto a main MU, which leaves carrying them, and unloading takes them off again. A pallet with its product and a frame with its trim set are the same thing. A carried MU keeps its identity, class and departure time, and is always drawn on its carrier. Loads live in a side table of the run, from carrier to what it carries, so an MU stays 16 bytes and a model without carrying pays nothing per event. Conveyors, and every other object, see only the carrier.

An MU class may have a capacity, a number of MUs given as x, y and z, which only arrange its places for drawing (x by y in a layer, z layers). crabsim is a material-flow simulator, so no footprint or size is checked. A class without a capacity carries nothing.

Two new object types load and unload, both on the Station's code underneath (process time, failures, load and unload times, states), as the Indexing table is on the MultiStation's:

- An **Assembly station** takes a main MU, by entrance or by MU class, and parts by entrance or by class, each part entry with a count (a number, or an int attribute of the main MU) and optionally a `match` on an MU attribute. Parts wait upstream in their predecessors' lines, and the station takes a part only once its main MU is in. A part that doesn't match is refused and waits. A Buffer then offers its next ready MU, but a conveyor offers only its front MU, so a mismatch there blocks the line, and the gridlock that follows is wrong modelling for the modeller to fix. With `start: all_parts` the work starts once every part is in and takes the station's time, or that plus the parts' own times, as chosen. With `start: each_part` each part's work starts as it arrives and takes its entry's time, or the station's. While it waits for parts it is Waiting for parts, which isn't busy.
- A **Disassembly station** takes a carrier, works for its process time, and takes off what its unload entries name: by class, or by an MU attribute at any depth of the load (an attribute set by the Source, such as the line a part came from, does what an entrance would), each entry taking 1, up to n, or all, and sending them to an exit by number. The parts leave first, the carrier last, and the station is Blocked until all have gone. What no entry takes off stays on the carrier.

A Drain stays as it is: it deletes the MU with everything on it, and counts the MUs entering. A loop keeps its carriers by putting a Disassembly station before the Drain, sending the carrier back and its product into the Drain. A Source's `limit` makes N MUs and then stops for good, so a closed loop has exactly N carriers, and sweeping the limit finds how many it needs. crabsim works out no "carriers needed" figure.

MUs get user attributes (issue 198), declared on an MU class as int, float, bool, time or text, with a default, in a second side table, so only classes declaring them pay. They are set by the default, a Source's `mu_values`, `from: sequence` (1, 2, 3 per Source) or user code. Rules and process-time lines read `mu.<attribute>`, `mu.load` and `mu.load.<class>`, and expectations read them as `entering_mu.` with the same names. MU attributes aren't interventions, since an MU isn't part of the model. Attributes on objects come later.

We decided it with the owner on 2026-12-10 and 2026-12-11, in the design round on carriers and joining (issues 235, 236 and 198), after the trials of 2026-12-02 and 2026-12-07. In the seat-line trial the agent married a frame and a trim set with user code that paused a Drain, so the trim set was deleted rather than joined. In the battery-factory and seat-line trials carriers came from Sources with an interval of 0 and left at Drains, so a line always had as many as it wanted, and the number of carriers, a real design figure, couldn't be asked about.

## Considered Options

- **A new MU made from the parts,** a frame and a trim set becoming a Seat. Parts would lose their identity and lead time. A class change on joining can come later if a trial needs it.
- **A slot in every MU for what carries it.** Simpler lookups, but every MU in every model would grow from 16 bytes.
- **Joining as attributes of a Station.** Less to build, but the owner didn't want the Station to become one object with every function, as users and agents see it.
- **Parts held in places of the Assembly station.** Parts waiting upstream reuse the waiting lines (ADR 0018) and keep the station to one MU.
- **Starting MUs on a loop's conveyors and Buffers.** Not needed yet: a Source's limit gives a loop its carriers, and it can be swept.
- **A Drain that counts what its MUs carry.** The owner wanted the Drain kept simple, with carriers kept out of it by a Disassembly station.
- **A capacity by size,** the parts' footprints checked against the carrier's. crabsim simulates material flow, not geometry.
- **Warnings for loads that can't happen.** The owner preferred expectations, which agents and users write where they care.

## Consequences

- Models without carrying stay within ±2% on the benchmark. Loading, unloading and reading a load are lookups in the side table, done by the two stations, a Drain deleting a carrier, rules reading a load, code and the decision record.
- `Loaded` and `Unloaded` occurrences, recorded only when asked for, let the Picture draw a load, and a full state gives each held MU's load.
- Figures per MU class: `mus` (mean and most in the run) and `empty_share` (the time-weighted share of its MUs carrying nothing).
- User code gets `Mu::set`, `Mu::load_onto(carrier)`, `Mu::unload_to(object)` and `Mu::load()`.
- A part list that can't fit its carrier's capacity is a model problem. A count read from an attribute that turns out too big is a run error naming the carrier and the station.

## Amended on 2026-12-23, in the design round on types (ADR 0044)

Objects get attributes of the user's own too, declared on a class as MU attributes are, and both take their types from crabsim's one list, in which text is called `String`.

## Amended on 2026-12-30 (ADR 0051), not built yet

A vehicle pool's vehicles pick up and set down MUs at any object, without an Assembly or Disassembly station. Loads, capacities and nesting stay as decided here.
