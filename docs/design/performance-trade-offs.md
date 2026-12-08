# Performance trade-offs

Every performance trade-off crabsim makes, and every idea that could make it faster, in one place. The owner asked for it on 2026-11-27. `CLAUDE.md` says to keep it up to date.

**Keeping it:** a change that costs speed or memory on any model, or that leaves speed on the table on purpose, gets an entry under "Trade-offs made", newest first, in the same commit. Each entry says:
- what was chosen, and what it was chosen over;
- what it costs, on which scenarios, measured how and against what;
- who decided, and when.

An idea for something faster goes under "Ideas", with what it would gain and what it would cost, and moves to the ledger once it's built or turned down. An entry that turns out wrong is corrected, not deleted.

**Measuring** (`CLAUDE.md`'s "Measure", the method of `first-profile.md`):
- **Wall time:** `cargo bench --bench reference`, alternating the two builds round by round, comparing medians. On the owner's first PC, rounds of one build differ by about ±1.5%. In the cloud container (4 cores) they differ by ±3% and sometimes 20%, so differences under about 3% there are noise.
- **Instructions:** callgrind, `valgrind --tool=callgrind`, which is installed in the container where `perf` isn't. It counts instructions deterministically, whatever else is running, so it settles small differences that wall time can't. `--cache-sim=yes --branch-sim=yes` adds simulated cache misses and mispredicts. The simulated caches aren't the real processor's, but they point to code layout when instructions barely change and time does.
- **Results:** a performance change must not change results. Hash every occurrence and the final state of the reference models against `master`, as the user code PRs did.

## Trade-offs made

### Load and unload times, spec issue 256's PR 1 (2026-12-08, ADR 0034)
- **Chosen:** a Station's load and unload times in a boxed `Handling`, `None` without them, so a `SingleStation` grows by one pointer and checks it at each entry (`take_in`, the rest in the cold `load_or_work`), at each finish (`MUExit`, the rest in the cold `handled`) and as it passes an MU on (`pass_on`, the rest in the cold `unload`). The statistics keep `time_loading` and `time_unloading`, 16 bytes more in every object's `ObjectStatistics`, which first grew `ModelObject` from 592 to 608 bytes: on the 6,006-object model, callgrind counted 8% more simulated first-level data-cache misses (670.8M to 724.6M) and 1.25% more instructions. So no object grows: a Buffer's histogram bar width, which its boxed fill keeper already held, is no longer a field of its own, a SingleStation keeps its starting MU as an id rather than a whole MU, and a Station with capacity its starting MUs as a boxed slice rather than a `Vec`; `ModelObject` is 592 bytes again, with a Buffer still the largest object. Chosen over handling inside the process time, which the owner turned down in the design round. A separate event type for the end of handling, so `MUExit` checks nothing, was tried: 14M instructions more on the demo, not fewer, so it was dropped.
- **Cost,** callgrind, demo, a year (`reference --bench --reps 1 --scenario demo-headless`): `master` 13,020.7M instructions, this branch 13,104.2M (+0.64%): the Station's event handler +41M, `ModelObject::enter` +23M, `SingleStation::pass_on` +16M. A first version cost +1.6%, mostly because `Source::update_statistics` stopped being inlined; it is `#[inline(always)]` now, as the Station's is (issue 204). Wall time in the container, 5 repetitions, one round each: demo 15.18 against 15.53 M events/s, buffered line 13.62 against 13.62, conveyor line 9.39 against 9.35, cross line 10.27 against 10.78, crowded Buffer 10.26 against 10.87; the 6,006-object model swung from 3.8 to 5.3 M events/s between rounds of the same build, too noisy to say anything. Every scenario ran the same events and left the same MUs.
- **Decided by** the owner (load and unload times as states of their own, ADR 0034), measured by Claude.

### A cross conveyor held up by a standing rear is blocked (2026-12-08, issue 231)
- **Chosen:** each replan of a cross conveyor notes whether, holding no MU of its own, the rear of the MU it handed over stands on it (`Cross::held_up`, a bool in the boxed `Cross`, so no object grows), and `process_state` reads it. Nothing else on the per-event path changed, and no event is added: the conveyor after it already wakes it whenever its straddling MU moves differently.
- **Cost:** none measurable. Cross line, a year, 5 repetitions per round in the container, alternating: this branch 8.95 and 9.05 M events/s, `master` 9.02 and 9.17, the same 303,778,559 events and MUs left; the difference is within the container's noise. The flow doesn't change, only the statistics: on the seat-line trial both Drains count the same MUs as before.
- **Decided by** the owner (fix the statistics and the rule), measured by Claude.

### A Station's statistics update inlined again, the slowdowns profiled (2026-12-07, issue 204)
- **Chosen:** `#[inline(always)]` on `SingleStation::update_statistics`, which was inlined into the Station's event handler and entry until PR 135 (spec issue 133's PR 2) and has been a call since, from every event and every entry.
- **How it was found:** callgrind (`--cache-sim=yes --branch-sim=yes`), on a throwaway example that runs a demo model 30 simulated days, built at `b6f9804` (before PR 135), `f15c194` (PR 135), `1d879a0` (before PR 1a, #158), `5b64f96` (PR 1a) and `master` (e23d9e8), in instructions: demo 973.9M, 1,006.8M (+3.4%), 1,040.6M, 1,066.3M (+2.5%), 1,091.3M; buffered line 3,437.7M, 3,498.8M (+1.8%), 3,621.5M, 3,690.0M (+1.9%), 3,784.0M. Simulated instruction-cache misses are a few thousand in every build, so code layout in the instruction cache isn't it; simulated branch mispredicts rose with each (PR 135: demo 7.82M to 8.69M, mostly indirect; PR 1a: 9.03M to 10.52M, mostly conditional), which would cost more wall time than the instructions alone, but valgrind's predictor is too simple to say where.
  - **PR 135:** the extra instructions are `SingleStation::update_statistics` no longer inlined (called 1.66M times in the 30 days, about 88M instructions with its call), with the dispatch of `process_mu_entrance` through `ModelObject` and `try_to_move_to_successor` growing by 17M and 15M.
  - **PR 1a:** `SingleStation::pass_on` became a function of its own (21M), and `advance_bounded`'s loop grew by 8M (the check for hook calls after each event). Inlining `pass_on` again was tried: 1.8M instructions more and more mispredicts, so it stays.
- **Gain** of the inlining, callgrind, 30 days: demo 1,091.3M → 1,071.1M (−1.8%), mispredicts 9.91M → 9.16M (−7.6%); buffered line 3,784.0M → 3,747.0M (−1.0%); conveyor line, 10 days, −0.2%. Wall time in the container, 7 alternating rounds of a year each: demo 1,085 against 1,038 ms (median, −4.3%), buffered line 3,291 against 3,336 ms (+1.4%), both within the container's noise, so the owner's first PC should confirm it with `cargo bench --bench reference`. An inline attribute changes no result.
- **Not explained:** the rest of both slowdowns is spread thin, as the earlier profiles found, and a further 2.3% of instructions came on the demo between PR 1a and `master` (rules, watches, the decision record and the MU table's writes, each recorded above).
- **Decided by** Claude, profiling issue 204.

### Saving a model file sorts its connections in n log n (2026-12-07, issue 106)
- **Chosen:** `crabsim_model::write` sorts the connections by keys worked out once each (`sort_by_cached_key`), each instance's place found in a map built once, with the names borrowed, over `sort_by_key` with a key that found each place by a linear search and cloned two names on every comparison, which was quadratic in the instances.
- **Gain,** `get_attributes_and_edit_model_on_6006_objects` (2.3 MB, 429 copies of the demo, release, median of 7, in the container): `edit_model`'s one `set_attribute` 382 ms → 202 ms, `get_attributes` 242 → 89 ms, undo and redo unchanged (they write the text back without saving). Callgrind of one `edit_model` call put 50% of its instructions in that sort. The order of the saved connections is the same, so every saved file is the same text.
- **What is left,** one `edit_model` call timed by phase with a temporary build: reading the file and loading it 51 ms; the draft (saving the model, parsing it into JSON), applying the change, and loading the result 105 ms; saving it 42 ms; the change history keeping both texts 55 ms; the edit state's hashing 4 ms. Each SHA-256 of the file takes a few ms with the processor's SHA instructions; callgrind showed hashing at 20% only because valgrind hides them. Applying each change to the loaded model rather than loading it again, as the handoff plans with the 3D view, is what would take most of the rest.
- **Decided by** Claude, profiling issue 106.

### The window's frames capped and egui's delayed repaints kept for later (2026-12-07)
- **Chosen:** in the window (`ui/`), no two frames begin less than `FRAME_INTERVAL` (about 1/60 s) apart, by sleeping at the start of a frame (`cap_frames`, `crabsim_ui::pace::Frames`), over trusting vsync, which doesn't cap frames on the owner's PC, or a reactive update mode alone, which Bevy's event loop leaves at once for any redraw asked for. And a repaint egui asks for later, such as a cursor's blink, wakes the window at that time through a thread (`pace::Alarm`) rather than becoming bevy_egui's redraw at once. The window's spinners are crabsim's own (`spinner` in `main.rs`), drawn as egui's but turning a step every `pace::SPINNER_FRAME` (100 ms) instead of asking for every frame, over egui's `Spinner`, which asks for a frame at once each time it is drawn.
- **Cost:** an input arriving within 16.7 ms of the last frame's beginning waits for the rest of it; a halted window pays nothing. The engine and headless runs are untouched.
- **Gain,** measured on the owner's first PC with a temporary frame counter and a repaint asked for every 500 ms, as a blinking cursor does: 180 frames a second in view and 780 minimized before, at about 600 change ticks a frame; 3 or 4 a second after, once egui's start-up animations end. While an agent works, its spinner draws about 10 frames a second rather than 60 (worked out from `SPINNER_FRAME`, not measured). The trials before it drew enough frames to wrap Bevy's change ticks in about 34 minutes.
- **Decided by** Claude, fixing what the seat-line trial's analysis found (handoff, "How it got here", 2026-12-07).

### The decision record, spec issue 162's PR 6 (2026-12-01)
- **Chosen:** decisions made on the cold path rules and code already take, noting what they read through the same code that decides, given a note that does nothing while nobody records (`decisions::Note` for `()`); recorded as a small `OccurrenceKind::Decided { mu_id, at }` with the decision itself in a list beside the occurrences, in the context's `Extras` (`EventContext::record_decision`, `SimulationRun::take_decisions`), over a boxed decision inside the occurrence. `get_decisions` runs a stored observation again rather than any run storing decisions.
- **Cost on models without rules or code: nothing on the per-event path.** Every occurrence and the final state hash identical to `master` for 27 runs: the demo, the buffered, conveyor and cross lines, a model with rules and process-time lines recorded with `Recording::ALL` (which leaves decisions out), and the four model files, seeds 0, 7 and 123, 20 days each.
- **Found and fixed:** the first version boxed the decision inside the occurrence, which gave `OccurrenceKind` drop code. In three alternating rounds of the full benchmark on the owner's first PC, every run recording anything was slower, decisions or not: demo-dropped −9.8, −15.9 and −16.4% (mean −14.0%), demo-kept −12.6%. A throwaway experiment wrapping the box in `ManuallyDrop` (leaking it, for the measurement only) brought demo-dropped to −0.8 and −1.3%, so the drop code was the cost. With the decisions beside the occurrences, back-to-back pairs gave demo-dropped +1.4, −5.6 and +1.2%, and demo-headless +2.1, −1.2 and +1.3%.
- **Before the merge, not settled:** three full alternating rounds after the fix ran on a noisy evening, single pairs swinging ±10% both ways: means demo-headless −1.8%, 10 years +1.4%, large-headless −4.3% (pairs −9.2, +2.3, −5.9), demo-kept −1.2%, demo-dropped −1.6%, large-dropped +1.1%, buffered-headless −2.0%, conveyor-line −3.7% (pairs 0.0, −7.5, −3.7), cross-line +2.7%, crowded-buffer +1.6%. Nothing these scenarios run changed, so they point at noise, but they don't show the ±2% the spec asks for: the owner asked to run the benchmark later, on a quiet PC.
- **Settled after the merge, within the spec's ±2%:** on 2026-12-01 on the owner's first PC, quiet but for a browser, the benchmark's own binaries built at `master` before #216 (ce2b146) and after it (94976e2), five alternating rounds of the full benchmark, 5 repetitions each and the order swapped each round, comparing the medians of the rounds, in events/s: demo-headless −0.2% (16.87M against 16.90M), 10 years +0.1%, large-headless +0.3%, demo-kept −2.2%, demo-dropped −1.0%, large-dropped −0.2%, buffered-headless +0.6%, conveyor-line +0.1%, cross-line +0.4%, crowded-buffer −0.1%. Events, MUs left, allocations and occurrences per event and peak heap are identical in every scenario. Single pairs still swung by up to 9%, a disturbance slowing one build's whole run in a round, which the medians leave out. demo-kept alone, its pairs going from +9.1 to −7.1%, ran again in eight alternating rounds of 9 repetitions: −1.0% (10.62M against 10.73M), 7 of the 8 pairs slower (−0.6 to −2.5%, one +0.8%). So runs that record are about 1% slower (demo-kept and demo-dropped −1.0% each), and headless runs are unchanged. The cause wasn't looked for: an occurrence gained only a variant, staying the same size, and `Recording::ALL` one bit masked out. A full run of the benchmark takes about 5¼ minutes on this PC.
- **Cost of the record when asked:** at each decision, one `RecordedDecision` with a list of what it read, and a `Decided` occurrence; a live session asks for it, so an animated window pays it on models with rules or code. Not measured: no scenario has either.
- **Decided by** Claude while building; the owner asked to leave the benchmark for later, and it was run after #216 merged, on 2026-12-01.

### A conveyor takes MUs only by retry while any wait, the merge fix (2026-11-30)
- **Chosen:** `Conveyor::accepts` looks through the conveyor's line for whoever offers (`flows::waiting_ahead_of`), refusing anyone not answering a retry while others wait, over running the `Room` event among the retries, ahead of everything else at its instant, which would have added a check to the event queue's comparison on every event of every model and left a feeder needing less room getting ahead (ADR 0018, amended).
- **Cost:** only where a conveyor or cross conveyor is offered an MU: a short look through its line, usually empty. Models without conveyors run none of it. Every occurrence and the final state of the demo, the buffered, conveyor and cross lines, seeds 0 and 7 and deterministic, 2 days, hash the same as `master`. Instructions (cachegrind, 10 simulated days, `demo::conveyor_line` and `demo::cross_line`): +0.28% on the conveyor line (5,742M against 5,727M) and +0.26% on the cross line (8,796M against 8,773M). Wall time, the benchmark's own binaries alternating with `master`'s in the container, medians of 5 repetitions in round 1 and 3 in rounds 2 to 4, in events/s: conveyor line 6.08M, 5.82M, 6.21M, 6.28M against 6.08M, 6.34M, 6.05M, 6.36M (mean −1.8%, pairs 0, −8.2, +2.6, −1.3%), cross line 7.04M, 6.87M, 7.14M, 7.22M against 6.82M, 7.10M, 6.90M, 7.19M (mean +0.9%), and the demo, whose path didn't change, +2.0%, so within the container's noise. Round 1's other scenarios were within it too, with identical events and MUs left everywhere.
- **Decided by** Claude while fixing the merge the owner's chat trial found.

### Process times by MU and which MUs an object takes, spec issue 162's PR 5 (2026-11-28)
- **Chosen:** a Station's time rules decided by whoever hands it an MU, on a cold path entered only when the run has them (`EventContext::decides_times`, one check at each move, `model_object::enter_deciding_time`), so a Station's entry and `ModelObject::enter` are as they were, kept inlined with `#[inline(always)]` on `SingleStation::take_in`, `MultiStation::take_in` and `ModelObject::process_mu_entrance`. The time rules and the watches live in the run's event context behind one pointer (`Extras`, and the run's `RunExtras`), not on the Stations, so no object grows (592 bytes) and the context stays 256 bytes. A watch is checked inside the check recorded moves already make, one flag for user code and watches (`beyond_recording`), so a run that watches nothing pays nothing for them.
- **Cost on models without them:** one check at each move. Every occurrence and the final state of the demo, the buffered, conveyor and cross lines (seeds 0 and 7, 2 days, and the demo deterministic) and the model files in `models/` hash the same as `master`, `conveyor-line.json` once MU kind ids are masked: its Tote, the built-in MU's size, now has a kind of its own. Instructions (cachegrind, the benchmark's own scenarios, 1 year): demo-headless -0.05%, demo-kept -0.24%, buffered-headless +0.67%. Wall time, the benchmark's own binaries alternating with `master`'s in the container, medians of 3 repetitions, means of 3 pairs: demo-headless +0.3%, large-headless -2.0% (pairs -2.4, -5.8, +2.3; -0.1% in the round before, with the same code on the move path), demo-kept -1.0%, demo-dropped -0.6%, large-dropped -1.7%, buffered-headless -1.6%, conveyor-line +1.0%, cross-line +4.2%, crowded-buffer -1.1%. `master` itself varied by about 4% between runs of large-dropped.
- **Tried first, and dropped:** a box for the time rules on every Station, which grew `ModelObject` from 592 to 600 bytes (the size test caught it before anything was measured); then the time rules in the context with the decided time read back by every Station's entry, which lost the inlining of a Station's entry and of `ModelObject::process_mu_entrance` into the move loop: about 1% more instructions on the demo, and 1.5 to 5.4% more wall time on most scenarios (demo-kept -4.4%, large-dropped -5.4%); `cg_diff` of two cachegrind runs put it in `take_in`, `ModelObject::process_mu_entrance` and the move loops. With the inlining back, large-dropped was still about 5% slower, which the context growing from 248 to 264 bytes and the run from 576 to 672 explained: one pointer for both brought it back within noise.
- **Cost of time rules:** at each move into a Station that has them, its lines, each condition reading statistics as they stand, as a distribution rule's do; and a stretch's buckets rolled with the rules'. **Cost of a watch:** a binary search among the watched objects and a list comparison at each move into one, only in runs judging expectations. Not measured: no scenario has either.
- **Decided by** Claude while building, against the spec's ±2%.

### Bounds and reference figures, spec issue 162's PR 4 (2026-11-28)
- **Chosen:** bounds worked out on request outside any run (`Model::expectation_bounds`, among `Model::warnings` and in `get_status`), from the model alone: a maximum flow (Dinic's, in whole MUs, without recursion) through what lies upstream of each figure's object, a shortest way (Dijkstra's) for lead times, loops by Tarjan's algorithm, and contradictions by a hash of what each expectation reads. A tolerance is one more field of a parsed line, judged after the run as any verdict is.
- **Cost on runs: none.** Nothing on the per-event path changed, and a run reads no bound.
- **Cost of working them out,** release build in the container, measured once each: 429 copies of the demo (6,006 objects) with five expectations, three of them `every` over a class of 429 to 3,003 instances, 69 ms for the bounds and 177 ms for all of `validate_model`'s warnings; a single line of 3,000 Stations with `every Station.working_share`, about 1.1 s, since each Station's flow is over everything before it. `get_status` keeps the bounds of its last 8 models by their hash, so the window, reading the status every few seconds, works them out once per change.
- **Decided by** Claude while building.

### Rules, spec issue 162's PR 3 (2026-11-28)
- **Chosen:** rules as one more `Distributing` kind on code's cold path, deciding without allocating (`Ruled::order` and `values` reused), and a stretch's 60 buckets kept by the rules that read it, rolled by the run before an event that reaches the next boundary. The statistics keeper is as it was.
- **Cost on models without rules: one comparison an event** (`stretch_next`, `SimTime::MAX`), and the new match arms. Every occurrence and the final state of the demo, the buffered, conveyor and cross lines over 2 days hash the same as `master`. Instructions (cachegrind, 10 simulated days): about +0.7% on the demo and +0.4% on the buffered line with the buckets in the keeper and the check in the run loop. Wall time with the buckets in the rules, the benchmark's own binaries alternating with `master`'s in the container, medians of 9 repetitions (3 for the cross line), means of the pairs: demo headless -0.6% (5 pairs), buffered line +1.6% (5), demo kept +1.0% (3), 6,006 objects -1.0% (3), cross line -1.8% (3). The container's noise is a few percent between runs of one build, so these are within it, the cross line nearest the ±2% the spec allows.
- **Tried first, and dropped:** the buckets in `StatisticsKeeper`, behind a pointer, with its capacity narrowed to 32 bits so no object grew. A check on each change of state cost 2.2 to 2.5% of instructions (callgrind put it all in `update_statistics`); moved to the run loop, instructions came to +0.4 to +0.7%, but the demo still ran about 4% slower in five alternating pairs, which only the keeper's changed layout explains. Putting the keeper back as it was brought it within ±2%.
- **Cost of a rule:** its lines per decision, each condition reading statistics as they stand (a `read` of the keeper, a copy of its totals), and `smallest`/`largest` one read per successor and a sort. Not measured: no scenario has rules.
- **Decided by** Claude while building, against the spec's ±2%.

### WebAssembly hooks, PR 2 (2026-11-27, spec issue 156)
- **Chosen:** a plain WebAssembly module with a hand-written interface, run by wasmtime, rather than a component under a WIT world (`code-interface.md`). The reason was checkpoints, not speed: a component's memory can't be read through wasmtime's API, so it couldn't be copied.
- **Cost on models without code: none.** The engine's per-event path is unchanged: PR 2 added only `HookRun::seed` and `stream` and made `TriggerPoint::ALL` public. A model without code builds exactly as before (a test compares every occurrence and the final state), and the host crate is never on its path.
- **Cost of a call,** `cargo bench -p crabsim-code --bench calls`, the demo for 30 days with a distribution hook at each of its 3 forks answering default, against the same model without code, best of 3 in the container: about 190 ns a call in WebAssembly and 178 ns natively, so simulated time a wall second falls from 26.4M to 17.4M. Two and a half events' worth, where the spec expected about one.
- **Where it goes:** callgrind puts most of it in the engine's path for code (`move_by_code`, the hook checks at every move once a model has any hook, `run_calls`), and about a sixth in the host's `Code::call`. wasmtime's own call is about 15 ns, the difference between WebAssembly and native.
- **Decided by** Claude while building; the owner confirmed on 2026-11-27, dropping the component model, after a measurement in wasmtime 51 (scratch benchmark, 10 million calls, median of 5): an empty call 14 ns as a plain module against 43 ns as a component, each read from crabsim about 2 ns against about 26 ns, so a component would cost about 15% more on a hook that reads nothing and 50 to 100% more on real ones. A component's checkpoint through `save_state`/`restore_state` was 15 µs against 26 µs at 100 bytes, but 57 µs against 26 µs at 64 KB and about 1.05 ms against 350 µs at 1 MB, and would lose any state its author forgot to save.

### Every run knows where each MU is (2026-11-27, spec issue 156, PR 1b)
- **Chosen:** a table of the object holding each MU (`src/locations.rs`), in every run, so that user code, the window, the catalogue and agents find an MU by its id alone (`SimulationRun::location_of`). The owner chose it over a table kept only in runs with user code, which would cost other runs nothing, "for now, to see what it costs".
- **How it's built:** a window over the MU ids, a move one bounds check and one write. It grows while at least half its slots hold an MU, so a crowded model stays in it at most 8 bytes per MU. Stray long-stayers and starting MUs go to a map. A Drain takes its MUs out, so memory stays flat.
- **The first version moved every MU past 4,096 ids to the map.** The `crowded-buffer` benchmark scenario (about 50,000 MUs in a Buffer at once) showed that cost 22% more instructions and a third of the speed there, against 4.3% for the growing window.
- **Cost against the branch without the table** (callgrind instructions):

  | scenario | instructions |
  |---|---|
  | demo, 30 days | +2.36% |
  | buffered line, 30 days | +2.61% |
  | conveyor line, 7 days | +0.39% |
  | `crowded-buffer`, 30 days | +4.26% |

  Wall time on `crowded-buffer` was −1.6% (6.91M against 7.02M events/s). Peak memory there was 4.2 MB against 3.7 MB, and on other scenarios unchanged.
- **Where the cost is:** mostly in the move itself (`try_to_move_to_successor`) and in a Drain taking each MU out. Models with conveyors pay less because their events do more work.

### Conveyors' and cross conveyors' hooks (2026-11-27, spec issue 156, PR 1b)
- **Chosen:** hooks on conveyors and cross conveyors at their Front, Booking point and Rear trigger points, with a rear event queued only for hooks that ask for the rear.
- **Cost on models without hooks:** within ±2% of `master`, alternating, medians of 3 rounds in the container: conveyor line −0.8%, cross line −1.8%, demo −0.9%, buffered line +3.8%. Results are unchanged.
- **The first version was 4 to 8% slower on the conveyor scenarios,** for code layout rather than work: only 0.7% more instructions, but 57% more simulated instruction-cache misses, in `offer`, `replan` and `hand_over`. Fixed by:
  - the code path's copies of `reserve_with_strategy` wrapped in `ByCode`, so the hot copy keeps one caller and stays inlined into `offer`;
  - what conveyors do for code moved into cold functions behind one `has_hooks` check;
  - a conveyor's state for code in one boxed `ForCode`;
  - the rear event checked in the arm for stale tickets.
- **Decided by** the owner's rule from PR 1a: the spec's ±2%.

### User code's engine, PR 1a (2026-11-26, spec issue 156)
- **Chosen:** hooks on objects without geometry, with calls made right after the event rather than through the queue.
- **Cost:** models without hooks run 4 to 8% slower than before (alternating on the first PC: demo headless −7.9%, 6,006 objects −3.6%), outside the spec's ±2%. The owner accepted it for now, to be looked at once PR 2's WebAssembly path gives the hot path its final shape.
- **What was found, fixed and ruled out** is in the handoff's "User code (PR 1a)". The cost was spread evenly over every hot function rather than in one place.

### Conveyors' paths, PR 135 (2026-11-22, spec issue 133)
- **Cost:** models without conveyors run 2 to 4% slower than before it (demo headless 12.46M against 12.87M events/s), and no single change explains it. Each suspect taken out alone left the gap, which points to code layout.
- **What was fixed:** the first version was 11.5% slower, because every move asked which MU it offered. Only a conveyor asks now, in a cold function.
- The handoff's "Conveyors (spec issue 133)" has the details.

### Smaller decisions recorded elsewhere
- **The CLI asks git where its checkout is at every start** (`crabsim_catalogue::OutOfDate::now`, issue 228), as the MCP server does at its start, to warn of an out-of-date build. One `git rev-parse` took a median of 4.1 ms (at most 7.5 ms in 20) in the Linux container on 2026-12-07; an agent calling `crabsim call` once per operation pays it each time. Nothing at all when git or the checkout is gone. Decided by Claude, building the issue as written.
- **A conveyor's start coming free has no event of its own** (`clears_at`, `short_until`). An event per MU entering made `conveyor-line` 20% slower in simulated time (`conveyor.md`).
- **Each MU's length along the belt is kept on the belt** (`OnBelt::along`), so a replan reads no MU kind. Reading it each time had made the conveyor line slower in every round (handoff, "Conveyors").
- **A Station of capacity 1 stays a `SingleStation`,** the cheaper path, so models without capacity can't get slower (handoff, build step 7).
- **An MU is 16 bytes** (ADR 0027), its departure time and kind packed in one word. That limits a run to about 8,900 years.
- **Models without work plans pay one comparison per MU entering an object** (`MoveableUnit::is_routed`) and a table lookup per MU made (handoff, "Conveyors").
- **Measuring periods cost one comparison per event** (`docs/design/statistics.md`).
- **Scheduling without a `Vec` per event** (PR 126) took allocations per event to 0 and made demo headless 45% faster and 6,006 objects 23% (handoff, build step 7).

## Ideas

- **Bounds of a line in one pass:** where nothing upstream of an object splits its MUs between successors, the maximum flow into it is the least of the paces on the way, plus what is held, which one pass in flow order gives for every object at once. It would take `every` over a long line from about 1.1 s for 3,000 Stations to a few milliseconds (spec issue 162, PR 4). Worth it if a real model is that large and the status or validation feels slow.

- **Pooling or copy-on-write memory for code's instances,** asked to be explored by the owner on 2026-11-27.
  - A checkpoint of a run with code makes a fresh instance and copies the module's memory into it. Measured with wasmtime 51 in the container, most of that is first-touch page faults on the fresh memory, about 1.4 µs per 4 KB page: 26 µs for 64 KB and about 350 µs for 1 MB, where the copy alone is 1.3 µs and 40 to 50 µs. A Rust module's default 1 MB stack puts real modules near the 1 MB figure.
  - wasmtime's pooling allocator keeps memories mapped between instances, and a copy-on-write snapshot would share pages until written. Either would make checkpoints, and Reset, with code much cheaper.
  - Cost: the pooling allocator reserves address space up front and caps instances per engine; copy-on-write needs wasmtime's memory images or our own mapping.
  - Measure with a live session's checkpoints on a model with code, before and after.

- **Make a code distribution's call cheaper in the engine** (PR 2's measurement above).
  - Check for hooks only at objects that have them, rather than at every move of a model that has any (`note_entry`, `moved_hooked`).
  - Skip the `Decided` event's second pass through the move for a default answer, which tries the built-in strategy straight away.
  - Gain: up to most of the 190 ns a call, measured with `cargo bench -p crabsim-code --bench calls` and callgrind.
- **Don't clone the host's shared `Arc` on every call** in `Code::call`, a pair of atomic operations per call. Small.

- **Keep the MU table only in runs with user code.**
  - Gain: about 2.4% of instructions on models without conveyors, 0.4% with them, back for models without code.
  - Cost: `location_of` for the window, the catalogue and agents searches the run's state, slower the more MUs the run holds.
  - The owner chose to keep it in every run for now.
- **Find PR 1a's 4 to 8% and PR 135's 2 to 4%.**
  - Both look like code layout.
  - A sampling profiler with hardware counters would settle them: samply and the Windows Performance Toolkit are installed on the first PC.
  - In the container, callgrind's simulated caches point the way, as they did for PR 1b.
  - Planned once PR 2 has given the hot path its final shape.
- **Statistics cost about 7 to 12% of a headless run** and haven't been tuned (handoff, "What's left on the per-event path").
- **A Buffer's exits that find it already blocked** are 11% of the buffered line's events (same place).
- **Order each object's fields** so that those every event reads share cache lines. Needs a profile counting cache misses first.
- **Put the event context's fields for user code behind one boxed `Option`.** PR 1a and 1b grew `EventContext` (`calls`, `rears`). Its size was ruled out alone in PR 1a, but together with other changes it may still matter.
- **The MU table without its live count.**
  - The count steers only when the window moves MUs to the map. It costs about 0.1% of instructions on the demo, one increment per MU made and one decrement per MU leaving.
  - A rule based on the window's length alone could drop it, at the risk of moving MUs to the map too early in a crowded model.
