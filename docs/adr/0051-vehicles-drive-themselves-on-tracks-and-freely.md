# Vehicles drive themselves, on tracks and freely, and a pool sends them

A **vehicle** is an MU whose class has driving values. It follows a **track**, or drives freely in a **driving area** the shortest way around what stands there. A **vehicle pool** holds a number of vehicles and gives them **transport orders**, which connections "by vehicle" and user code place. Each of the three places where real AGV systems decide has settings and hooks in crabsim: the vehicle, the driving area and the pool.

We decided it with the owner on 2026-12-29 and 2026-12-30, in a grilling session of five rounds (31 questions), and specified it in [spec issue 503](https://github.com/MarcHoff94/crabsim/issues/503). It is the last open part of [issue 133](https://github.com/MarcHoff94/crabsim/issues/133). The owner asked for vehicles that move freely without a track but can't drive through objects, for hooks that let users write their own behaviour modelled on real sensors, and for properly modelled drive dynamics.

What we knew before deciding:

- **Real AGVs decide in three places.** The vehicle's laser scanner watches a warning field and a protective field. A traffic control keeps vehicles apart, and a fleet management hands out orders.
- **VDA 5050,** the German car makers' standard between a fleet control and its vehicles, gives words for orders, zones and driving values. It leaves deadlocks and who gives way to the fleet control.
- **Acceleration and corners matter.** With 1.5 m/s and 0.8 m/s², 20 m take 15.2 s instead of 13.3 s. Two right-angled corners make a trip at 0.5 m/s² 16.3, 19.0 or 26.3 s long, by how they are driven.
- **Ways can be found quickly enough:** 0.45 ms around 200 objects, 14 ms around 6,000, and about 10 ns when known already. Measured outside crabsim, in a cloud container.

## Decision

- **A track is an object of its own,** sharing the Conveyor's code, without a speed. Vehicles keep the gap plus what a hard stop needs. Tracks split and join at their ends, without blocks. A track may be driven both ways, its direction changing only when it is empty.
- **A driving area has no ways drawn in it.** Objects are driven around unless the user says otherwise, per class or object. Pillars and walls always are. A vehicle stops beside an object at the nearest spot it can reach, which the user may move.
- **One rule says who gives way,** for waiting and for going around alike: a vehicle that can't move stays; otherwise the one whose trip started later gives way, or the empty one, or your own function decides; if it finds no way, the other tries; if neither does, both stay and crabsim says which and where.
- **Driving values are a table by load** on the vehicle class: top speed, acceleration, braking, pick and drop time. Beside it stand hard braking with a reaction time, and a curve speed or a turning speed.
- **Fields are a table too,** none by default, and see only other vehicles. Each reacts with a speed, a stop or a function.
- **Zones** mean what they mean in VDA 5050: no entry, speed limit, one-way, at most n vehicles.
- **The pool's rule for orders** weighs nearness against waiting by default. Nearest, longest waiting and your own function are the others.
- **Vehicles fail** like Stations, each on its own. Whether another takes over an order not picked up yet is a setting of the pool.
- **Ten hooks** reach these decisions: five on the vehicle, three on the driving area, two on the pool. Each may leave the decision to the settings.
- **Built in five steps:** tracks, pool, driving area, fields with failures, tracks in both directions.

## Considered Options

- **MU-driven as a setting of the Conveyor,** as ADR 0028 had it. One object with two behaviours, half of whose attributes, such as its speed, would mean nothing for the other.
- **Ways drawn by the user,** as nodes and lines. Classic AGV systems have them, and tracks give the same. For free vehicles the user would draw what crabsim can find.
- **"The later one waits" as the only rule.** Fleets differ too much, so it is the default and code can replace it.
- **"By vehicle" with the nearest free vehicle alone.** One strategy among several. A [study of a distribution centre](https://repub.eur.nl/pub/1324/ERS%202004%20031%20LIS.pdf) found mixed rules among the best under high load, and longest waiting first unstable there.
- **Tracks divided into blocks** that one vehicle at a time may enter. Easier to compute, but blocks cost throughput and somebody has to draw them.
- **Time steps** for free driving, as physics engines have. Every vehicle would cost work at every step, also when nothing happens.
- **Exchanging VDA 5050 messages.** crabsim would become a test bench for fleet controls, a purpose of its own.
- **Jerk, weight, motor power, slopes.** Seldom known, and a start and stop time stands for jerk (ADR 0028).

## Consequences

- **Positions and the hall change results** in models with a driving area, so moving a machine makes such a model's checks outdated. Everywhere else a position stays only a drawing.
- **A connection by vehicle takes time,** where every other connection takes none.
- **Two vehicles can get stuck.** crabsim reports it rather than solving it behind the user's back, since a real fleet would get stuck too.
- **Performance:** models without vehicles are to stay within ±2%, and an MU stays 16 bytes, a vehicle's state lying in a table of the run. Without fields, driving costs well under a microsecond a trip with 20 vehicles. Two fields on each cost about 3.4 s a simulated day with 20 vehicles and 134 s with 100, as first measured, so large fleets need a faster method, which the build has to find.
- **Batteries and people** in a driving area come later, each in a round of its own.

## Amends

- **ADR 0008:** in a model with a driving area, the position and size of an object in it can change results. They can't be changed during a run.
- **ADR 0020:** vehicles can fail too, though they are MUs.
- **ADR 0028:** MU-driven is what vehicles do on tracks and in driving areas, no longer a kind of conveyor. Its trapezoidal trip stays, and gains hard braking, a reaction time and corners.
- **ADR 0036:** a pool's vehicles load and unload at any object, without an Assembly or Disassembly station.
- **ADR 0046:** a run reads the hall, through its model's driving areas.

## Amended on 2027-01-01 (ADR 0052), not built yet

Vehicles cross a layer's border freely on the same floor, and enter a layer with a floor of its own through a port that lies in a driving area on both sides. A field sees every vehicle on its floor, not only those of its own driving area, and goes on through a port. A vehicle passing one takes up room on both floors until its rear is through. Right of way follows the same rule.
