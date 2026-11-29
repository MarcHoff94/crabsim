# Blocked predecessors wait in line by how long their MU has been ready to leave

When a successor can't take an MU, the predecessor offering it joins that successor's line. The line is ordered by when each predecessor's offered MU became ready to leave, longest ready first, and those ready at the same instant in the order they joined. A predecessor whose MU moves gives up its place wherever it was listed, and if it has another MU ready, it waits on in the same lines by that MU's time. So the MU that has waited longest goes first, whichever object holds it.

With one MU per object this is the order crabsim had before: a predecessor joined the line when its MU became ready, at the back. It matters from the moment an object holds several MUs, a Buffer first and a Station with a capacity next.

We decided it on 2026-11-13 and 2026-11-15 in the design round for build step 7 (spec issue 110).

## Considered Options

- **A predecessor keeps its place until it's empty.** A full Buffer at the front of a line would send every MU it holds before anyone else gets a turn, and the others starve.
- **Taking turns per object:** after a predecessor's MU moves, it rejoins at the back. Simple and close to the old rule, but an MU that has been ready for an hour in a Buffer would wait behind one that became ready a second ago in a Station.
- **By MU**, chosen: it is what a modeller expects of a line in front of a machine, and it needs no setting.

## How it works

- **Ready to leave** means: for a Source, its interval has ended. For a Station, its work is finished. For a Buffer, the MU its exit strategy would pass on has dwelt its time. A Station that was stopped while blocked releases nothing during the stop, so its MU counts as ready again from the end of the stop, which is what happened before too.
- **A place has its own time.** A predecessor waiting at two successors can hold a different place in each line. When a successor has room, it sends a retry to everyone in its line, longest ready first. A predecessor whose retry is refused, because someone ahead took the room, is back in the place it had. One whose MU went in, or whose retry found it stopped, has lost that place.
- **A last in, first out Buffer keeps the place it has.** The MU it would pass on changes whenever a newer one becomes ready, but while it waits, its place stays that of the MU it was first refused with. Otherwise a stack that keeps receiving MUs would fall back in every line each time.
- **Retries still come first** at an instant, and still offer only the successor that sent them, so nothing reaches a free successor ahead of those waiting for it.

## Consequences

- An insert in order into a short list when a predecessor is refused, which is nearly always at the back, and one more small call when an MU moves. Nothing on other events. The first version made headless runs 3 to 4% slower on the owner's second PC, from a Station grown by 8 bytes, which every object pays, and the line's bookkeeping. After both were reduced, the merged version was 2.8% slower on the demo and 1.5% on 6,006 objects, measured on the first PC on 2026-11-17. Most of what remained was an allocation the old line had too: a Station pushes its exit onto the retries it gets back, and they were made exactly full. Made with room to spare, every benchmark scenario is faster than before this decision, the demo by 13%, with identical results (`docs/design/first-profile.md`, "After Buffer and waiting by MU").
- A model without Buffers gives exactly the results it gave before: every occurrence of the demo and of two other models, over 20 simulated days on three seeds, hashed the same as on `master`.
- Whether a stopped predecessor should keep its place, instead of rejoining at the back after its repair, is decided with stops in the second round of build step 7.
- Pull, where the successor chooses the MU, would replace this line with the successor's own rule.

## Amended on 2026-11-29: a conveyor takes MUs only by retry while any wait

The owner's chat trial that day found a merge in which one feeder almost never got a place: two conveyors leading straight into one conveyor in front of a slow Station, both always waiting. In a deterministic day `C in-A` fed about 1,440 MUs into it and `C in-B` about 4. "Retries still come first" didn't hold for a conveyor, since nothing happens at the instant its room comes: its MUs move, and its own `Room` event sends the retries. The MU close behind the one that just went in reaches the end of its own conveyor at that very instant, and its offer, an event queued before the `Room` event, found the room there and took it ahead of the feeder waiting in line, every time.

- **While predecessors wait in a conveyor's line, it takes an MU only from one answering its retry** (`flows::waiting_ahead_of`, in `Conveyor::accepts`, cross conveyors too). Anyone else offering is refused and joins the line, so the room goes to those waiting, longest ready first, as for every other object. A predecessor that is itself listed and offers again unasked keeps its place, and goes in at once when no one waits ahead of it.
- **A predecessor whose MU can never fit holds no one up:** a retry answered is accepted whoever waits, and the conveyor's `Room` event is for the first waiting predecessor that fits.
- **This changes results on purpose,** only where a conveyor has more than one predecessor waiting for it: a conveyor fed by one predecessor gives exactly the results it gave before. A feeder whose MU needs less room, a conveyor's entering front first beside an object without geometry's entering by its booking point, no longer gets in ahead of one waiting longer either.
- **Considered and dropped:** running a conveyor's `Room` event among the retries, ahead of everything else at its instant, which fixes the tie at the instant but costs a comparison in the event queue on every event of every model, and leaves the feeder needing less room getting ahead.
- **Decided by** Claude while fixing it, as what this ADR already said.
