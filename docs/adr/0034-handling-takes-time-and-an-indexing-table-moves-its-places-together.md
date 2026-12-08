# Handling takes time, and an indexing table moves its places together

A Station has a load time and an unload time, each a time of the move rather than of the work: unloading begins only once a successor takes the MU, loading once the Station takes one, each in a state of its own, Loading and Unloading, which the bottleneck rule counts as busy. An Indexing table is a class of its own in the model, run on the Station-with-capacity code: a list of places, each with its process time, a load place and an unload place, and an index time; it indexes once every place's work is done, its unload place is empty and its load place filled, going round with a gap when no MU waits. A cross conveyor can turn an MU on a side exit, with a turn time, so it leaves lengthwise, and an MU's orientation is a figure.

We decided it with the owner on 2026-12-08, in the design round on handling machines (spec issue 256), after the trials of 2026-11-29 to 2026-12-07. In the stator trial a step needing a 60 s pitch with a long process time couldn't be modelled: a Station of capacity 6 in `Batch` mode can't load while it works, and in `Individual` mode its places don't move on together. In the same trials agents took handling off the process time, which made unloading start before anyone could take the MU, and asked the owner to watch the animation to see which way round an MU left a cross conveyor.

## Considered Options

- **Handling in the process time,** as agents did. Unloading would begin before a successor could take the MU, and nobody could see how much of a Station's time went on handling.
- **Handling counted as working.** Simpler statistics, but a line couldn't ask how much time goes on handling.
- **An indexing table as a new start mode of a Station with capacity.** Less to build, but its places each need their own time, which a Station with capacity doesn't have, and a model file would hide what the object is.
- **The industry's "stations" for a table's positions.** Manufacturers say stations, index time and dwell time, but a Station is crabsim's own object, and the owner chose words that stay clear to agents: places.
- **A turntable as an object of its own.** A cross conveyor already has the handover, sides and statistics; one that turns, with one entry and one exit, is a turntable.

## Consequences

- Load and unload times of 0 are today's behaviour, and must cost a model without them nothing measurable on the hot handover path.
- The window gets two state colours and the glossary two states; the results store two shares of time.
- An indexing table's failures stop the whole table; failures at single places can come later.
