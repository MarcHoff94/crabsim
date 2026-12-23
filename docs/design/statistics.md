# Statistics of material-flow objects

Agreed with the owner on 2026-11-06. **Built in step 4 for what today's model has:** see "Building it". Terms are defined in `GLOSSARY.md`. The reasoning behind the two hardest decisions is in ADR 0003 and ADR 0004.

## Principles

- Statistics are always on and fixed-size. Memory doesn't grow with simulated length, and they don't depend on occurrences.
- Statistics store raw whole-number values. Means, shares and MUs/h are methods, so nothing is calculated that nobody reads and same-seed runs can be compared with `==`.
- Everything of fixed size is read through `run.state()`, including after a run error.
- Per-MU data exists only through recording occurrences.

## What each object keeps

| | Source | Station | Buffer | Drain |
|---|---|---|---|---|
| MUs in / out | created / out | in / out | in / out | in / – |
| Busy time | waiting out its interval | working on at least one MU | holding: it has MUs and none is kept from leaving | – |
| Blocked time | yes | yes | yes | – |
| Idle time | – (it always holds an MU) | yes | yes | yes |
| Failed time, paused time | yes | yes | yes | yes |
| Number of failures, pauses, stops | yes | yes | yes | yes |
| Max contents, MU time | – | yes | yes | – |
| Time full | – | yes | yes | – |
| Lead time, exit intervals | – | – | – | yes |

Fields that don't apply to a kind stay at zero.

### Machine level: one state at a time

Each moment belongs to exactly one state, so the buckets add up exactly to the time since `statistics_since`. Overlaps are settled by priority, highest first:

- **Station and Source:** failed, paused, busy, blocked, idle.
- **Buffer:** failed, paused, blocked, busy, idle.
- **Drain:** failed, paused, idle.

Failed wins over paused, so failed time always holds the whole repair. A failure from t=20 to 30 and a pause from t=25 to 35 give failed 10s, paused 5s, and one stop from 20 to 35. Stopped time is failed plus paused and isn't stored.

Counts stay separate because a stop can't be worked out from the others: that example is one failure, one pause and one stop.

A Station with several MUs is busy while at least one is in work, which matches the Processing time basis. It's blocked when none is in work and a finished MU is waiting. It's idle otherwise, including a partly filled batch waiting to start.

Busy splits into three parts that don't overlap, built with Station capacity (spec issue 110, PR 2): `time_busy_not_full`, working with free places and nothing waiting to leave, `time_busy_partly_blocked`, working while a finished MU can't leave, which outranks the other two, and what is left, `time_busy_full()`, every place in work. Only a Station with a capacity above 1 has the first two, so with capacity 1 all busy time is full. They are stored for a Station with a capacity above 1 as `working_full_share`, `working_not_full_share` and `working_partly_blocked_share`. A Conveyor has the same three (spec issue 133, PR 4): full while its start is taken so that no MU of any size could enter, not full with room there, and partly blocked while the MU at its end waits for a successor and others still move. See `docs/design/conveyor.md`. The two fields grow every object by 16 bytes, which a `SingleStation` wins back by keeping the work left during a stop in the field that holds when its work completes.

### MU level: what each MU is doing

Machine-level time hides what's happening inside a multi-MU object, so utilisation and bottlenecks are judged from MU time. Each MU is in one state at any moment:

| Field | MU state | Station | Buffer |
|---|---|---|---|
| `mu_time_busy` | Being handled | In work | Dwelling |
| `mu_time_blocked` | Ready, can't leave | Yes | Yes |
| `mu_time_waiting` | Waiting to start | Partly filled batch | – |
| `mu_time_stopped` | Object is stopped | Yes (stop wins) | Yes (stop wins) |

- Average contents is the sum of the four, divided by measured time.
- Empty share is capacity × measured time, minus the four. So `ObjectState` also reports capacity.
- With capacity 1, both levels show the same picture.

Example: a capacity 2 Station over 100s has one slot working throughout, and the other holding a blocked finished MU for 60s and empty for 40s. Machine level says busy 100%, blocked 0%. MU level says busy 50%, blocked 30%, empty 20%.

`time_full` is the time spent at capacity. It describes how full the object is rather than what it's doing, so it isn't one of the state buckets and doesn't add up with them.

### How full a Buffer was

Built in PR 3 of build step 7 (spec issue 110). Mean, most MUs and the full share are in `ObjectStatistics`, which every object has. The fewest MUs and a histogram are a Buffer's alone (`FillKeeper` in the Buffer, reported as `ObjectState::fill`, `FillStatistics`), so no other object grows and others allocate nothing for them in a state.

- **The histogram** has 64 bars of time, about 0.5 KB, so its size doesn't grow with the run or the Buffer. Automatic, bar *i* holds *i* MUs, and when more MUs come than the bars reach, neighbouring bars merge and the width doubles, so bars always start at 0 and line up across observations. With `histogram_bar_width` the width stays and the last bar takes everything beyond.
- **The median** is weighted by time: the first bar whose time, with all below it, reaches half. It is exact while bars are 1 MU wide, and otherwise known to its bar, such as "4 to 7".
- **The fewest MUs** is the fewest held for any length of time, or held now, so emptying and refilling at one instant doesn't count.
- **Cost:** one comparison on a Buffer's events, as for `StatisticsKeeper`. Nothing for other objects.
- **Stored:** `mean_mus`, `min_mus`, `max_mus`, `median_mus` (the fewest MUs of the median's bar) and, with a limit, `full_share` among a Buffer's statistics, and the bars with any time in a `histograms` table. `run_results` gives a named Buffer's histogram as mean shares, merging observations whose automatic widths differ to the widest.

### Finding a bottleneck

No bottleneck figure is stored. Walk along the flow and compare blocked and starved shares. The bottleneck is where upstream objects are mostly blocked or full, and downstream objects are mostly starved. The catalogue's rule, which the window's Results tab and `find_bottleneck` share, ranks Stations by busy and full plus stopped time, so a Station with capacity that works half empty isn't taken for one.

- **Shifting bottlenecks:** read `state()` at two times and subtract, which gives the numbers for that period at no extra cost.
- **Branching models:** the comparison is harder to read there than on a line. A bottleneck report for those can come later and use the same numbers.

### Lead time

From the MU leaving its Source until it enters a Drain. A starting MU counts from Init (t=0). MUs still in the model at the end aren't counted, which the MUs-in and MUs-out counts make visible.

A Source creates an MU at the start of its interval, so counting from creation would add one interval to every lead time. Time waiting in a blocked Source shows up as the Source's blocked time instead.

`MoveableUnit` needs a new field for the time it left the Source.

Each Drain always keeps min, mean and max, stored as total, min and max, with the count being MUs in. Standard deviation isn't kept, because comparing seeds gives a better measure of spread.

**Percentiles:** exact ones are available from recording. If very long runs need them, add a log-scale histogram as an opt-in Drain setting: a few KB per Drain, within about 2%. It's stored on `ObjectState` only if asked for, since `state()` is copied after every slice of a live session. Not to be built until needed.

### Exit intervals and MUs/h

A Drain keeps its first and last exit time, and shortest and longest exit interval.

**MUs/h = MUs in / time measured × 3600s**, the time measured being since the run began or statistics were last cleared, such as after a warm-up.

- It runs up to the current time, so the rate falls while no MUs arrive and a jammed line can't look healthy.
- A line making exactly 60 an hour reads 60 over whole hours, and it is what `last <time>` reads over a stretch.
- Exits at 70, 130 and 190 give 57 MUs/h at t=190, 54 at t=200, 43 at t=250 and 3 at t=3,600.
- Start-up before the first exit counts, as part of the time measured: a warm-up leaves it out.
- It is 0 before the first exit, and has no value before any time is measured.
- **Changed on 2026-11-29, by the owner:** it was (exits − 1) / (now − first exit), which left start-up out without a warm-up, but counted the gaps between exits, so 1,440 MUs in 24 hours read 1,439 / 24 = 59.96 an hour for a line making exactly 60, which an expectation of 60 could never meet, and since start and `last` disagreed. It reads no state on the per-event path, so it costs nothing in a run. Results stored before it keep the old figure.
- The longest interval includes the one still in progress when read, so a jam shows there too. The shortest doesn't, because an unfinished interval could still grow.

### Achieved availability

**up / (up + failed)**, where "up" is the time counted on the time basis while not failed:

| Time basis | Up | Over 1000s: failed 100s, paused 200s, no overlap |
|---|---|---|
| Simulation time | Total − failed | 900 / 1000 = 90% |
| Working time | Total − failed − paused | 700 / 800 = 87.5% |
| Processing time | Busy time | With busy 400s: 400 / 500 = 80% |

The configured value is set as MTBF / (MTBF + MTTR), so this converges to it on every basis, which tests check (`each_time_basis_achieves_the_configured_availability_on_its_own_time`). Each failure profile reports its own up time and achieved availability on its own basis (`FailureProfileState::up`, `availability`), "failed" being that profile's own failures; the object's own availability stays on simulation time, counting every failure and stop. On working time, paused time that overlaps a failure counts as failed, as the statistics count it.

## Warm-up

The caller does `advance_to(warm_up)`, then `run.clear_statistics()`, then carries on, as every experiment and check does. A run nothing outside stops there, a live session's that plays a scenario (ADR 0043, spec issue 386 S4), does the same by itself, told before Init with `run.set_warm_up`: it clears its statistics once every event at that time is done, and its measuring periods begin then. The figures are the same either way.

- It costs nothing if never called, and can't affect random numbers or event order.
- It applies to the whole run. `RunState` gains `statistics_since`.
- It can become a live session command, and a headless entry point can accept a `warm_up` value that does these same steps.
- MUs already inside when statistics are cleared count towards MUs out and lead time when they leave, but not towards MUs in. So MUs in minus MUs out no longer equals contents after a warm-up.
- An MU's lead time is counted in full if it exits after the warm-up, even if it entered before.
- Clearing forgets the first and last exit, so no exit interval spans the warm-up, and MUs/h counts from the clear.

## Measuring periods

A run can measure in periods of a fixed length of simulated time (glossary: Measuring period), so that one run says how sure its figures are: each period's figures are one sample, and the spread between periods gives a 95% interval (Student's t). This is the batch-means method. Spec issue 87, PR 2, built it, with the owner choosing on 2026-11-11 to keep running sums in the run rather than each period's statistics in the live session.

- **A setting of the run:** `SimulationRun::set_measuring_period`, off by default, so a headless run measures nothing unless asked. Reset keeps it, like recording. Set during a run, periods start afresh from then. The window sets it only before Init or after Reset, an hour by default, beside the end time.
- **Periods start when statistics do:** at Init, and again whenever `clear_statistics` runs, so a warm-up is never inside a period.
- **A period ends after every event at its end time.** The run completes it when its clock passes the end, before the first later event, or when an advance leaves the clock at the end or later. So a run halted exactly at a period's end counts it, and a headless run read at that time has the same statistics the period closed with. MUs counted at Init itself fall before the first period.
- **Running sums, not snapshots:** each period's figures go into a `Spread` per figure and object (count, mean and sum of squared differences, by Welford's method), and the run keeps only the statistics at the last period end to subtract from. So memory doesn't grow with the run's length, which a list of per-period snapshots would break: about 10 GB for a simulated year of the 6,006-object model. The cost is that individual periods can't be read back, such as for a chart over time.
- **The figures:** MUs in per hour, and the busy (with its three parts), blocked, idle, failed, paused, stopped (failed or paused) and full-or-stopped shares of the period. Full-or-stopped, busy and full plus stopped, is what the likely-bottleneck rule ranks by. It and stopped have their own spreads, because a sum's variance needs the covariance, which separate spreads don't keep.
- **Per event:** one comparison of the next event's time with the end of the period in progress, which is the end of time without periods. Closing a period reads every object's statistics once.
- **Checkpoints and replay** need nothing of their own: the periods are part of the run, so a checkpoint holds them and replay closes the same periods again.
- **`RunState::periods`** reports the length, how many periods are complete and every object's figures.

The Results tab gives intervals once 5 periods are complete, says "Run longer" until then, calls the likely bottleneck too close to call while its not-idle interval overlaps the runner-up's, and notes when the period is shorter than 5 times the model's longest mean time between failures or repair time, since periods then follow each other too closely to be independent samples and the intervals come out too narrow.

## Per-MU data

`exits` and `exit_ids` are removed from the Drain. The run gets a setting for which occurrence kinds to record: none, all or chosen kinds. A live session records everything, and a headless run records nothing by default. `MuLeft` gains `lead_time`.

Recorded occurrences come back from each advance, and `AdvanceFailure` carries them through an error. See ADR 0004.

The uses of `exits` and `exit_ids` in `tests/simulation_run.rs` and `src/demo.rs` move to a helper that reads `MuLeft`.

## On `ObjectState`

`mus_left` is replaced by `statistics`. `ObjectState` also gains the object's capacity.

```rust
pub struct ObjectStatistics {
    pub mus_in: u64,               // Source: created. A starting MU counts at Init.
    pub mus_out: u64,
    pub time_busy: Duration,
    pub time_blocked: Duration,
    pub time_idle: Duration,
    pub time_failed: Duration,
    pub time_paused: Duration,
    pub time_full: Duration,
    pub failures: u64,
    pub pauses: u64,
    pub stops: u64,
    pub max_contents: u64,
    pub mu_time_busy: Duration,
    pub mu_time_blocked: Duration,
    pub mu_time_waiting: Duration,
    pub mu_time_stopped: Duration,
    pub drain: Option<DrainStatistics>,
}

pub struct DrainStatistics {
    pub lead_time_total: Duration, // count is mus_in
    pub lead_time_min: Option<Duration>,
    pub lead_time_max: Option<Duration>,
    pub first_exit: Option<Duration>,
    pub last_exit: Option<Duration>,
    pub exit_interval_min: Option<Duration>,
    pub exit_interval_max: Option<Duration>,
}
```

The struct is `Copy` and needs no allocation. Methods that depend on the run's time, such as MUs/h, take it as a parameter.

## Init, Reset and run errors

- **Init:** measuring starts at t=0, with `statistics_since` = 0. Starting MUs count towards MUs in. Before Init, everything is zero.
- **Reset:** clears all statistics and `statistics_since`. Extend the reset tests in `tests/simulation_run.rs`.
- **Reading:** statistics include the state in progress at the run's current time, without changing anything. `report(&self, now)` already takes that time. So the numbers at a given time are the same however the advance was split up.
- **After a run error:** the numbers run up to the clock's time at the error, including any partial effect of the failing event, like the rest of `state()`.

## Building it

State changes are scattered through the objects' event handling, so nothing tries to catch them where they happen. Each object tells its `StatisticsKeeper` what it ended up doing, at the end of everything it handles. Time doesn't move within an event, so this catches every change, and all time goes through one place. A new object has to do the same.

Pause and overlap are built on Stations only. Capacity above 1, dwelling time and the other time bases aren't built, so their numbers arrive with the domain work in step 7 of the build order. MU time follows from the machine state and the contents, which is exact at capacity 1 and has to change when one object can hold MUs in different states.

**Cost:** about 7 to 12% of a headless run's time, and 264 bytes per object. See `docs/design/first-profile.md`.

## Fit with the rest of the agreed design

This design was written alongside ADR 0002 rather than after it.

- **Time type:** `Duration` above stands for simulation time, which is now `SimTime`.
- **Recording:** the setting has to be changeable at any time, because replay turns it off and then back on.
- **Checkpoints:** statistics are part of an object's state, so a checkpoint covers them, and the restore-and-replay test should compare them too.
- **ADR 0004 after step 6:** a read-ahead live session stops sending state after every slice, which removes one of that ADR's reasons. The decision still stands, because a list on the Drain would also be copied into every checkpoint.

### Settled in step 6

1. **Live statistics at shown time.** On request, the session replays a copy of the run to shown time and reports its full state. So the numbers are exact for the instant on screen, nothing is added to the per-event path, and no engine logic is duplicated in a UI. It takes a few milliseconds, so ask a few times a second rather than every frame.
2. **Warm-up and going back.** In a live session, `clear_statistics` is logged like an intervention, so replay does it again, and going back behind it removes it.

## Tests

Through `SimulationRun`:

- The machine-level buckets add up to the time since `statistics_since`.
- The same seed gives identical statistics.
- The numbers don't change when an advance is split into slices.
- Average contents = throughput × lead time (Little's law), on a model at steady state.
- Achieved availability converges to the configured value.
- Reset and `clear_statistics` clear what they should, and nothing else.
