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

### A stored run keeps the built code it ran (2027-01-01, ADR 0053, spec issue 510, not built yet)
- **Chosen:** room in the crabsim file for answers about old runs: each built module a run ran is kept once, until the last run that used it is deleted. Over keeping only its hash, which can't be run again. The user can switch it off.
- **Cost:** `code-examples/routing`'s module is 62 KB, 21 KB packed, for each build that a run used. Nothing per event. What starting a run and reading the status cost is to be measured while building.
- **Decided by** the owner in the design round.

### Vehicles planned without time steps, and fields that cost most (2026-12-30, ADR 0051, spec issue 503, not built yet)
- **Chosen:** a vehicle's place between two changes of speed is a formula, and events happen only where something changes. Over time steps, which would cost work for every vehicle all the time. Ways around objects are kept once found. Fields are off by default.
- **Measured** in throwaway programs outside crabsim, in the cloud container, a hall of 70 × 70 m (150 × 150 m for 100 vehicles), every vehicle always driving:

| | 5 vehicles | 20 vehicles | 100 vehicles |
|---|---|---|---|
| Meetings worked out at a trip's start | 0.4 µs | 1.8 µs | 8.7 µs |
| Two fields on each, a simulated day | 0.1 s | 3.4 s | 134 s |

- **Finding a way:** 0.12 ms around 50 objects, 0.45 around 200, 2 around 1,000, 14 around 6,000 (280 at worst). A known one takes about 10 ns.
- **Open:** fields in large fleets need a faster method, such as looking only at vehicles nearby. Models without vehicles are to stay within ±2%.
- **Decided by** the owner in the design round, who had these figures. The build measures them again in the engine.

### What a live session computes ahead is bounded by its memory too (2026-12-29)
- **Chosen:** a live session stops computing ahead at 64 MB of occurrences and decisions (`buffer_bytes`), beside the limit of 100,000 instants. An instant holds everything at one time, so on a model where many things happen at the same moment the limit on instants alone bounded nothing: 40 equal lines of 50 Stations (2,080 objects) took 1.2 GB more every second, until the window was killed. Headless runs and races compute nothing ahead, so nothing changes there.
- **Measured** in the cloud container, in a throwaway program that reads a session every 16 ms as the window does, `master` against this change, that model and the same with unequal process times:

| | before | after |
|---|---|---|
| Equal lines at 60×, peak memory | past 7 GB after 6 s, still growing | 100 to 117 MB, flat over 20 s |
| Equal lines at 2,000× for 5 s | 5.0 GB | 0.2 GB |
| Equal lines at 8,000× for 5 s | 2.4 GB | 0.4 GB |
| Unequal lines and the demo at 60× | 100 and 92 MB | the same |

- **Speed:** the same within the noise: shown time against the speed asked for at 60× to 1,000,000×, Go to with and without animation (such as a day of the unequal lines, 2.7 and 2.6 s).
- **Shown time moved less evenly with a full buffer,** which that model only now has: a session then looks at the clock every `TICK`, 16 ms before, beside a view reading every 16 ms, and 5 to 6 of 207 reads at 8,000× found the time of the read before. `TICK` is 8 ms now, and none did. It costs a playing session no processor time that could be measured (the demo at 60×).
- **Decided by** Claude, fixing a bug.

### A crabsim file on Windows: a trial before it is built (2026-12-29, ADR 0049, spec issue 478 F1)
- **Asked:** whether one SQLite file with models, history and results saves a change within 50 ms on Windows, or the build stops. Measured by a throwaway program, `trials/crabsim-file` at commit 7276600, twice in each place on GitHub's Windows Server 2025 machines and once on the owner's PC (Windows 11, SSD, virus scanner on), beside 500 MB of results, with the history full at its 50 MB. The numbers leave out checking the model and writing it as JSON, which cost the same either way.
- **One save of a 3.4 MB model,** median in ms, until it is moved into the file, `today` being the model's file swapped in and the history's database (ADR 0048):

| Way | Owner's PC | Fast disk | with the virus scanner on | Network share, on the same machine | Slow cloud disk | Cloud container |
|---|---|---|---|---|---|---|
| Today | 33 | 35, 64 | 50, 36 | 50, 55 | 108, 125 | 13 |
| Log (WAL), the text as it is in the file and in the history | 48 | 58, 77 | 56, 55 | 68, 76 | 187, 289 | 16 |
| The same, the history compressed | 34 | 35, 48 | 31, 35 | 46, 45 | 139, 205 | 14 |
| **Log, the text kept once and compressed** | **10** | **6, 9** | **5, 7** | 10, 7 | 51, 60 | 6 |
| Older journal, the text as it is | 31 | 30, 41 | 26, 35 | 47, 43 | 232, 304 | 9 |
| Older journal, kept once and compressed | 10 | 6, 9 | 5, 7 | 12, 8 | 46, 68 | 6 |

  A 2.3 MB model takes about two thirds of it, a small one 1 ms, and 20 to 40 ms on the slow disk, whose every flush takes 4 to 8 ms. Compressing 3.4 MB takes 4 to 6 ms, reading it back 4 to 7 ms. The trial's text shrinks to 317 kB, the 3.4 MB network model to 40 kB.
- **Flushing only when the log is moved in** (`synchronous = NORMAL`) gains nothing over a save's whole time.
- **Everything at once,** window, agent, a run and back-to-back queries over every result as four programs, fast disk, log with compressed texts. A small model's run: the window's save 7 to 9 ms, 95% under 40 ms, the longest 50 to 96 ms. A run that stores 78,000 figures an observation, as 6,000 objects do: 95% 0.4 to 0.7 s and at most 1.1 s, since one file has one writer. With 2,000 figures a transaction, 3 ms between them and a waiting program asking every millisecond: 95% 60 to 120 ms, at most 0.3 s, the observation taking twice as long to store. With results in a file of their own: 95% 20 to 55 ms, at most 0.2 s. On the slow disk all of it can take seconds. On the owner's PC 95% took under 15 ms, 515 ms, 49 ms and 17 ms in the same order. Reading a model took 3 to 7 ms on the fast disk and the PC, at most 0.3 s.
- **While queries follow one another without a gap,** the log can't be started afresh and grew to between 0.2 and 1.2 GB in 12 s of the large run. It went once a program that may write closed the file last; after one that may only read, as `query_results` does today, `-wal` and `-shm` stay beside the file.
- **On a network drive** the log isn't an option: one of two rounds ended in an I/O error (`SQLITE_IOERR_IN_PAGE`), on one machine. With the older journal every save and every read waits for a query, 2 to 8 s in the trial.
- **Opening** 500 MB takes 70 to 130 ms from the fast disk, once 460 ms, and 4 to 15 ms again; the safety copy of the models 30 to 70 ms, once 126 ms. Checking the whole file (`quick_check`) takes 9 to 14 s there and up to 92 s on the slow disk, so it isn't for every opening. A compacted copy takes 2 to 4 s.
- **Killed in the middle of a save** 2,700 times on Windows, no save was torn or lost and every file opened. A copy made with Explorer's means while crabsim saves twice a second was damaged up to 3 times in 40, with either journal, so "Save a copy" goes through SQLite.
- **In OneDrive's folder** on the owner's PC, 172 saves in 4 minutes in a 64 MB file: none refused, median 13 ms, longest 48 ms, no second copy made. Whether OneDrive was uploading meanwhile wasn't seen, nor was a network drive on another computer tried.
- **For F4:** the texts as they are miss the 50 ms on GitHub's fast disk and just keep it on the owner's PC (median 48, 95% 53 ms). Kept once and compressed they are faster than today, but only crabsim can read them in the file. The trial's 50 MB of history holds about 15 steps of that model as it is and about 160 compressed.
- **Decided by** the owner (2026-12-29): kept once and compressed, so the build goes on with F2.

### Looking for newer library versions costs a run and a save nothing (2026-12-30, ADR 0049, spec issue 478 F9)
- **Chosen:** the check runs in a thread as a project opens, installs what it finds, and holds nothing up. Over asking the folders whenever libraries are listed, which would wait for a network drive each time. A version published since is seen at the next check.
- **Measured** (`how_long_a_check_takes`, `catalogue/tests/library_folders.rs`, release, cloud container, once, the folder on the same disk) on a project with a model of 14,000 Stations and 30 small ones, using 20 libraries that lie in the folder in 5 versions each: 29 to 32 ms to find which libraries the models name, nearly all of it reading the models' texts, so it doesn't belong on the window's drawing thread either. Then 5 ms with nothing to install, and 43 ms installing 80 versions. **Not measured:** a network drive, whose own time comes on top, one listing and a small read per library.
- **A folder that doesn't answer** costs the check 10 s at most, and as much an attempt to publish a library that lay there. Someone who names no folder pays the reading of one small file when publishing.
- **A model whose library is only in crabsim's home** has the library's id worked out on each read, a hash of its version 1 if it is from before ids. With the project's own copy, which every model saved by crabsim has, nothing is worked out.
- **Decided by** Claude, within ADR 0049.

### The window does everything about a crabsim file off its drawing thread (2026-12-30, ADR 0049, spec issue 478 F8)
- **Chosen:** opening, making, saving, throwing away, sharing, copying, the size and making smaller each run on a thread, and the window goes on drawing with a line saying what goes on. Over calling them in a frame, where they take 0.3 to 5 s on a file of 340 MB. What it costs is that their answers come some frames later, and one meant for a project no longer open is dropped.
- **What waits to be saved** is asked again only when the file's stamp changed, at most every 300 ms, on a thread too. The mark in the title can lag by that much.
- **A second file is a second process,** over several projects in one window: its own memory, about that of a first window, for a window that never waits for another's work and can't lose it.
- **Measured** in the cloud container (4 cores), optimised, the slowest frame of each on 2,080 objects in a crabsim file: a move 23.3 ms (24.1 ms in a models folder), Save 2.7 ms, the size 3.6 ms, Share a copy 1.6 ms, nothing going on 1.1 ms. `the_window_goes_on_drawing_on_a_large_file` prints them.
- **Decided by** the frontend's specialist, by the owner's rule that the window runs smoothly.

### Copies, the size and the readable folder of a crabsim file (2026-12-30, ADR 0049, spec issue 478 F5)
- **Chosen:** whatever reads or writes the whole file does so only when the user asks. A save costs one look for a file more, and with a readable folder it wakes a thread that writes what changed, for which nobody waits.
- **Measured** (`how_long_copies_take`, `catalogue/tests/sharing.rs`, release, cloud container, one round) on a file of 339 MB: a model of 14,000 Stations, a drawing of 60 MB, which packs to under 30 MB, and 60 runs with 2.1 million figures.

| | Time |
|---|---|
| `get_size` | 0.36 s, then 0.25 s |
| `save_copy`, 325 MB | 0.7 s |
| `share_copy` without results, 30 MB | 0.2 s |
| `share_copy` with half the runs, 187 MB | 3.2 s |
| `make_smaller`, half the runs deleted | 4.6 s |
| `make_smaller`, nothing to delete, 181 MB | 0.6 s |
| Choosing a readable folder, all of it written | 0.29 s |
| A folder of the same texts and drawing made into a file | 0.7 s |

- **A change of that model** took 423 ms at the median with and without a readable folder, nearly all of it checking the model. The folder was up to date 2 ms after the last of 21.
- **None of these belongs on the window's drawing thread.** While `make_smaller` writes the file anew, every save waits, 0.6 s here, so it is refused while a run goes.
- **Turned down:** having SQLite give unused pages back little by little (`auto_vacuum`), which costs every save extra pages for something asked for once in a while. Copying only the changed part of a file, as nothing in it says what a copy already has. Writing the readable folder within the save, which a slow or missing drive would hold up.
- **Decided by** Claude, within ADR 0049.

### A crabsim file keeps what code read of CSV files (2026-12-30, ADR 0049, spec issue 478 F7)
- **Chosen:** each time a run's code reads a CSV file, its content is compared by hash with the one kept, and kept if it is another, packed before the file is held for writing. Before that crabsim looks whether all of the file's code was seen on this computer. An experiment reads a file once for all its observations, so nothing changes on the per-event path, and a models folder does none of it.
- **Measured** (`how_long_keeping_a_csv_file_takes`, `catalogue/src/saving.rs`, release, cloud container):

| CSV file | Not kept yet | The same as kept | Changed |
|---|---|---|---|
| 1.2 MB (100,000 rows) | 7.5 ms | 0.8 ms | 7.7 ms |
| 12 MB | 74 ms | 10 ms | 71 ms |
| 119 MB | 0.72 s | 0.11 s | 0.71 s |

  Each program's first look at a file kept earlier also unpacks and hashes it once, since the hash a stranger's file states isn't trusted. That is not measured apart. Whether code was seen took 0.1 to 0.5 ms the first time for 10 modules of 5 MB in all, just written and so still in memory, and 0.03 ms after.
- **Size:** the file grows by each CSV file's compressed content, once. Safety copies leave it out.
- **Decided by** the owner (ADR 0049: the content last read is kept). How is Claude's choice.

### The first unsaved change copies a few of the project's rows (2026-12-30, ADR 0049, spec issue 478 F6)
- **Chosen:** with "Save automatically" off, the first change after a save copies the rows of the tree, and the first change to each file those of its undo history, without the contents, so that "Don't save" goes back exactly. Every other change costs a few lookups. With the setting on, a change costs one look for the setting's file.
- **Measured** (`how_long_the_first_unsaved_change_takes`, `catalogue/src/saving.rs`, release) in a project of 100 small models with 200 changes each, 20,000 steps of history, medians of whole operations with reading and checking the model:

| | Saved at once | First unsaved change | The next | Save | "Don't save" |
|---|---|---|---|---|---|
| Cloud container | 2.4 ms | 2.7 ms | 2.3 ms | 0.7 ms | 2.2 ms |
| GitHub's Windows machine, `D:`, which is like a PC's own disk | 2.9 ms | 3.6 ms | 2.7 ms | 1.0 ms | 3.4 ms |
| The same, copying every file's history at once | 2.3 ms | 20 ms | 2.6 ms | 15 ms | 74 ms |
| That on the Windows machine, while another measurement ran | 5.6 ms | 64 ms | 6.4 ms | 35 ms | 252 ms |

- **Turned down:** copying every file's history at once, which was simpler and missed the 50 ms of a save on Windows. Going back through the undo history, which ends at the undo limit.
- **"Don't save" with many results** also deletes the figures of the runs that go, which takes as long as forgetting them.
- **Decided by** Claude, within ADR 0049.

### A crabsim file saves a step as one transaction (2026-12-30, ADR 0049, spec issue 478 F4)
- **Chosen:** texts kept once by their SHA-256 and compressed with zlib's fastest level, the log moved into the file after each save, a run's figures 2,000 at a time with 3 ms between, and programs that wait for one another asking every millisecond. Nothing changes on the per-event path.
- **One save** with its history (`how_long_a_save_takes`, `catalogue/src/saving.rs`, release, cloud container, 40 saves each), without reading and checking the model, which cost the same in both:

| Copies of the demo | In a folder: median, 95%, longest | In a crabsim file |
|---|---|---|
| 6 kB | 0.5, 0.7, 0.9 ms | 0.6, 0.7, 0.7 ms |
| 2.3 MB (6,006 objects) | 11, 13, 17 ms | 7, 8, 12 ms |
| 3.4 MB | 17, 19, 24 ms | 11, 13, 16 ms |

  **On Windows** (GitHub's machine), the limit being 50 ms:

| Copies of the demo | In a folder: median, 95%, longest | In a crabsim file |
|---|---|---|
| 6 kB, on `D:`, which is like a PC's own disk | 0.8, 1.0, 1.0 ms | 0.8, 0.9, 0.9 ms |
| 2.3 MB | 27, 38, 43 ms | 7, 7, 11 ms |
| 3.4 MB | 47, 54, 71 ms | 10, 18, 18 ms |
| 3.4 MB on `C:`, a slow disk over the network | 115, 190, 249 ms | 39, 53, 89 ms |

  In the cloud container a step of undo on 3.4 MB took 5.6 ms in the folder and 4.5 ms in the file, opening the project 7 and 9 ms, and reading that model the first time 0.5 and 2.2 ms, as it is unpacked.
- **Memory:** the contents read or written last are kept unpacked, up to 32 MB in each program (`REMEMBERED`), so an operation doesn't unpack a large model each time.
- **A safety copy** is made on a thread of its own as the file opens. A program that ends sooner waits for it.
- **One observation is stored at a time** in a program (`Shared::storing`). With each thread storing its own, another's piece filled the 3 ms left for a save, and on GitHub's slow Windows disk a save once waited 7.6 s. The longest save beside a run of 12 observations of 3,000 objects, with an agent and queries (cloud container, unoptimised, 6 rounds each): 16 to 130 ms before, 14 to 24 ms after. The file has one writer, so storing them side by side gained nothing.
- **An observation counts once its row in `observations` is there,** which goes in last, so every read of figures asks for it (`FINISHED`): a lookup in a small table, not measured apart.
- **Decided by** Claude, after the owner's choice in the trial above.

### Model files are written beside and swapped in, and flushed first (2026-12-29, ADR 0048, spec issue 475 PR S1)
- **Chosen:** each file of a step is written in `.crabsim/saving/`, flushed to the disk and renamed over the old one, which a hard link keeps until the whole step is saved. Chosen over writing in place, which could leave a file cut short. Nothing changes on the per-event path or in a run.
- **Cost,** `the_change_operations_on_6006_objects_and_a_line_built_in_five_calls` (`catalogue/tests/edits.rs`, release, cloud container), `master` against this change, medians of four alternating rounds: on 6,006 objects (2.3 MB) an agent's change of one value 355 → 353 ms, the user's 217 → 216 ms, a whole write 234 → 232 ms, all within the noise. An undo, which loads nothing, 5.5 → 6.0 ms. The demo built in five calls 6.6 → 7.7 ms, about 0.2 ms a save. A computer's own disk may take longer to flush than the container's, a few milliseconds a file; not measured.
- **Opening and checking in one place** (PR S2) reads the file once less a change. On the same test no difference beyond the noise, which was about 10% that day. **The other operations** (PR S3), S2 against S3 on that test, medians of three alternating rounds, all within the noise: adopting 953 → 959 ms, an agent's undo 227 → 239 ms, an answer 122 → 127 ms, a copy 77 → 82 ms, a deletion 2.8 → 2.2 ms, which reads the file once less. An agent's undo reads both models for the layout rules, which the user's, 6 ms, doesn't.
- **A file another program holds open** is tried again every 20 ms for up to 1 s, with the edit state's lock held, so other changes in the folder wait as long. The window makes none of them on its drawing thread.
- **Decided by** the owner (issue 475), measured by Claude.

### A cross conveyor's choice of exit reads the MU's attributes (2026-12-29)
- **Chosen:** as it picks an exit, a cross conveyor asks each successor through `accepts_with`, with the run's context, as every other move does. Before, an Assembly station matching its parts by an attribute refused every part there, so none was sent to it.
- **It costs** a line of cross conveyors 0.15% more instructions, because the compiler no longer inlines the choice, and nothing elsewhere. **Measured** with callgrind in the cloud container, 10 simulated days: cross line 9.002 to 9.016 billion, conveyor line, demo and buffered line unchanged (2,242 instructions fewer each). Forcing the choice inline cost more, 0.24%.
- **Turned down:** one `accepts` for both, which takes the context everywhere. It cost the conveyor line 0.10 to 0.18% and the cross line 0.22 to 0.23%.
- **Decided by** Claude, fixing a bug.

### Finding, sorting and code's files in the window (2026-12-29, ADR 0047, spec issue 447 F5)
- **Chosen:** a search looks through a table's cells on the drawing thread, for at most 4 ms a frame (`A_FRAME`), rather than on a thread of its own. A run's cells are read from its state, which a thread would need a copy of, and the cells in view are marked at once either way. The price is up to 4 ms on each of the few frames it takes.
- **Sorting** is worked out on a thread, shown as soon as it is known and saved behind it, as a cell typed is. The order is worked out a second time when it is saved, on the rows as they are then, so that nobody's change in between is lost.
- **Files code writes** go to the disk on a thread of their own, only the newest content of a file that waits. A run waits for them on the drawing thread before it starts, as it may read them: usually nothing, at worst one file of up to 256 MB.
- **A stored run's results** are read behind the drawing thread, and again every 3 s while a run that read files shows, since only looking at the files tells that they changed.
- **Measured** in the cloud container on a table of 100,000 rows and 4 columns in a model of 3,000 Stations (`ui/window/tests/tables.rs`, `long_table`): a text found or not in 6 frames of 4 ms, 23 ms in all, in a run's rows 28 ms; sorted by a number in 3 ms and by a text in 8 ms (53 ms where every row has another text, F3), shown in 2 ms. Handing over a file of 2 MB takes 0.06 ms of a frame. **In the real window**, under software rendering, with that model open: the slowest frame 23 ms while typing a search and going through matches, 35 ms when the sorted rows are taken in, 45 ms when they are undone, against 5 to 9 ms with nothing going on.
- **Decided by** ADR 0047 (Marcus, 2026-12-25: neither may cause a noticeable delay). How it is spread out is Claude's choice.

### Files that code read are kept with the run, and looked at with every status (2026-12-29, ADR 0047, spec issue 447 F4)
- **Chosen:** a run keeps the content of each file its code read, once for each content, so that get_decisions and the debugger see what the run saw. And a scenario's check goes outdated by a changed file, which every reading of the status finds out by the file's size and time, rather than by watching the folder. The ADR's choice, Marcus, 2026-12-25.
- **It costs** nothing in a model without code and nothing per event. **Measured** in the cloud container, release build, a line whose code reads 100,000 orders (900 KB) before Init, 10 observations of 8 hours each, against the same model without code, and against a file of 100 orders:

  | | without code | 100 orders | 100,000 orders |
  |---|---|---|---|
  | checking the scenario, the module compiled among it | 24 ms | 95 ms | 143 ms |
  | get_status | 0.80 ms | 0.90 ms | 0.89 ms |
  | get_status the first time after the file was saved again as it was | 0.86 ms | 0.95 ms | 1.8 ms |
- Reading the content again happens only where size or time differ, once for each new size and time. Hashing 900 KB takes about 0.9 ms of the 1.8.
- **Code modules too** (issue 464, 2026-12-29): each reading of a status also looks at the size and time of the modules a check ran and of the model's own sources, and hashes a module once for each size and time, in each crabsim process.
- **Not done:** compressing the contents in the store. A run on another content of a file keeps another copy, as long as the run is kept.

### Searching a table (2026-12-28, ADR 0047, spec issue 447 F1)
- **Chosen:** a search goes through the column's cells, 64 rows at a time without a branch among them, rather than keeping an index on further columns, which would find in a few ns but make every change dearer. It is written in safe Rust that the compiler turns into instructions on two cells at once, the processor's oldest, rather than by hand for newer ones.
- **Two conditions** are compared in one pass over both columns that keeps nothing, after the first alone has shown that a block could match, and an equality goes first. Which rows of a block match is worked out only for blocks that have one. The first version kept a mask of matching rows for every block and was slower than a plain loop: 107 µs instead of 83 for 100,000 rows. Two columns had to be written four rows side by side: folded over one row at a time, the compiler leaves them one by one, four times as slow.
- **Measured** in the cloud container with `cargo bench --bench tables -- searches`, ns a search for what only the last row has, best of 5, beside a plain loop over the same cells:

  | Rows | 10 | 1,000 | 100,000 |
  |---|---|---|---|
  | a loop over the cells | 7 | 613 | 60,800 |
  | the first that is | 43 | 166 | 12,500 |
  | a loop, two columns | 11 | 935 | 94,000 |
  | the first of two, the first holding for every row | 89 | 496 | 49,400 |
  | the first of two, one rare | 85 | 238 | 12,400 |
  | an entry of the row index | 39 | 38 | 38 |
  | how many are | 42 | 203 | 18,000 |

  From WebAssembly a call adds 0.15 µs, or 0.4 for two conditions: 0.3 µs for 1,000 rows and 12.7 for 100,000 (`cargo bench -p crabsim-code --bench tables`). Reading the whole column into the module, the only way before, took 7 and 765 µs.
- **Changes of several rows,** µs, a table of three columns whose entries are far apart, so hashed:

  | Rows | 1,000 | 100,000 |
  |---|---|---|
  | the first row taken | 0.1 | 1 |
  | a row deleted in the middle | 3 | 1,000 |
  | 1,000 rows appended at once, room made for them | 72 | 4,800 |
  | 1,000 rows inserted in the middle at once | 43 | 960 |
  | every second row deleted at once | 13 | 2,100 |
  | sorted by one column | 51 | 4,700 |

- **Cost:** none where no code searches. A lookup by index is as fast as on `master`: 3.0 ns by place or class, 6.0 by an attribute and 9.4 to 9.8 of 100,000 rows, and 23 to 25 ns by a number from WebAssembly, on both builds. Models without tables run the same instructions as on `master`, six reference scenarios within 0.002% (callgrind).
- **Fuel:** a search costs a call one instruction for eight cells, about what it takes, so code that searches 100,000 rows over and over ends after about 800 searches in one call. The functions there were before cost what they did.
- **Decided by** Marcus, who asked for the search to be optimised and for lookups by index to stay as fast (round of 2026-12-25); how, by Claude.

### A model's form for code's CSV files, and finding its rows (2026-12-29, ADR 0047, spec issue 447 F3)
- **Chosen:** what code reads and writes goes straight between the file's text and the run's numbers (`CodeFilesForm`), rather than through the model's own value of each cell as `rows_of_csv` and `csv_of_rows` do. Both ways of reading share the reader of lines and of a cell's text, so they take the same files. A text without quotes, and every time, is read without an allocation.
- **Measured** in the cloud container, 100,000 rows of 4 columns, one of them text (3.2 MB), best of 7, with `cargo test --release -p crabsim-model --lib how_long_codes_files_take -- --ignored --nocapture`:

  | ms | for code | for a user or agent | before, for both |
  |---|---|---|---|
  | read | 22 | 30 | 65 |
  | written | 21 | 101 | 170 |

- **Finding and sorting a model's rows** (`rows_where`, `rows_in_order`) builds the engine's cells from the columns named alone, on every call, and keeps nothing between calls. On 100,000 rows a condition takes 1.5 ms on a column of numbers, 3.6 on two columns and 15 to 17 on one of texts, and sorting 4 to 6, or 53 by texts (`--test find how_long_a_long_table_takes`).
- **Cost:** a second way to write a cell, held to the first by tests. For models without code or without tables: none, since the form is only made where both are there.
- **Could be faster, not done:** keeping the cells built while a table stays as it is, for a search that is typed letter by letter.
- **Decided by** Claude, building the spec.

### CSV files read and written by code (2026-12-28, ADR 0047, spec issue 447 F2)
- **Chosen:** a file is read inside the event whose code asks for it first, and kept as its bytes until Reset, once for all the runs that share it. Every `read_csv` works out the rows from those bytes again. A write works out the file's text in the call, since only that says whether a CSV file can hold the rows, and the disk is written later by whoever advances the run.
- **Measured** in the cloud container, in a throwaway program, 100,000 rows of 4 columns, one of them text (about 3 MB): the engine's own part of a read is 2.3 ms, checking each cell and indexing the rows, and of a write 0.3 ms. The rest is the form's: 13 ms and 22 ms for the simplest that would do, 65 ms and 170 ms with the model's `rows_of_csv` and `csv_of_rows` as they are, which make a value of each cell and read a written file again to check it.
- **Cost, for the models without files:** none. Six reference scenarios run the same instructions as on `master`, within 0.001% (callgrind).
- **Memory:** a checkpoint shares every file with the run until it writes one anew, and counts them whole, so a run writing long files often keeps fewer checkpoints. A live session computes no further ahead once 64 MB of files wait for shown time.
- **Fuel:** one instruction for eight bytes, far less than it takes, so that a hook may read a long file: 80 MB in one call.
- **Could be faster, not done:** keeping the cells of a file beside its bytes, for 20 observations reading one long file, or code reading the same one at every shift.
- **Decided by** Marcus, that a run keeps what it read and writes at shown time (round of 2026-12-25); the rest by Claude.

### A scenario's table in the window (2026-12-28, ADR 0044, spec issue 403 T17)
- **Chosen:** what a scenario changes, line by line, is worked out from the file's rows beside the window, once per change of the model, and only the lines in view are drawn. Likely mistakes are read apart and come later, since `Model::warnings` is the slow part. A cell typed is checked and written as rows beside the window too, showing at once.
- **Measured** in the cloud container with `cargo test -p crabsim-window --profile ui --test smooth -- --nocapture scenarios_table`, a model of 3,000 Stations and a scenario of 200 rows:

  | | |
  |---|---|
  | beside the window: what the scenario changes | 169 ms |
  | beside the window: likely mistakes | 662 ms |
  | beside the window: the rows for a cell typed | 123 ms |
  | on the drawing thread: the lines, once per change or fold | 2.1 ms |
  | on the drawing thread: 60 lines' cells, each frame | 0.14 ms |
  | on the drawing thread: one value for 3,000 objects | 8.9 ms |

  In the real window on that model, scrolling, clicking and typing keep a frame under 21 ms. The frame that takes in a saved change takes 33 to 55 ms, of which the table's part is under 5 ms and the rest is what every change of such a model costs.
- **Cost:** a typed cell shows its value at once, but what comes of it, such as 49.5 s beside +10%, only once the change is saved and read again beside the window, and a warning after that.
- **Decided by** Claude, by Marcus's rule that the window is smooth and a delay needs a good reason.

### Order lists in the window (2026-12-28, ADR 0044, spec issue 403 T15)
- **Chosen:** an order list is a table to the window, so its grid costs what a table's does. A row typed is looked at alone rather than the whole list again. What a Source's fields need of its list, which classes its orders make, is read once per change of the model, by walking its rows. In a run, the rows Sources are at are looked up each frame in the state the window has anyway.
- **Measured** in the cloud container with `cargo test -p crabsim-window --profile ui --test orders -- --nocapture long_list`, best of 3, a model of 3,000 other objects and a list of 99,999 orders that 1,000 Sources work off:

  | On the drawing thread | |
  |---|---|
  | the list opened | 1 ms |
  | the marks of the rows Sources are at, each frame of a run | 0.02 ms |
  | an order typed, checked | under 0.01 ms |
  | all orders pasted | 50 to 60 ms |
  | a Source's fields read, once per change | 8 to 9 ms |

- **Cost:** an order typed is saved in 0.4 to 0.5 s and a Source's `orders` in 0.3 s, both beside the window, since the whole model is loaded and checked again (T11, below). The order shows at once.
- **Decided by** Claude, by Marcus's rule that the window is smooth and a delay needs a good reason.

### Order lists in model files: every product followed on its own (2026-12-28, ADR 0044, spec issue 403 T14)
- **Chosen:** what a check, a warning or a bound says about a Source with an order list, it works out for every MU class that has an order, by reading the list's rows each time it is asked, rather than keeping a summary of them that every change would have to renew. Every class the list may name gets an MU kind in the run, ordered or not, since code and users add orders during a run.
- **Measured** in the cloud container, release, best of 7, with 100,000 orders of 50 classes in a plain table and as an order list that 20 Sources work off, before 3,000 Stations:

  | | Plain table | Order list |
  |---|---|---|
  | load | 100 ms | 89 ms |
  | check | 33 ms | 35 ms |
  | warnings | 47 ms | 94 ms |
  | build the run's description | 65 ms | 68 ms |
  | the mix reaching the Stations (`mix_reaching`) | 6 ms | 134 ms |

  With one Source and 100 Stations the warnings take 10 ms rather than 7 and the mix 3 ms.
- **The mix, for every model:** it took 12.7 s in the case above, and 208 ms without order lists, since each class looked up every object's successors and values again. They are looked up once for all classes now (`Ways` in `routes.rs`). A needed line asks for the mix whenever the model's status is read.
- **Cost, for the models without order lists:** none beyond looking whether a Source has `orders`.
- **Decided by** Claude, building #403's T14.

### Order lists behind the check for a Source's limit (2026-12-25, ADR 0044, spec issue 403 T13)
- **Chosen:** a Source working off an order list has a limit of 0, so it leaves the path every Source takes at the check for its limit, which each makes anyway, and makes its MUs on a cold path of its own. How far it has come lies beside the run's tables rather than in the Source. Its rows are read again for each MU, rather than an order copied as it begins, so that a change by code or by hand holds from the next MU on.
- **Cost, for the models without order lists:** instructions against `master` (callgrind, 15 days, 3 for the crowded buffer, 2 hours for the 6,006 objects): demo +0.10%, demo with occurrences +0.07%, buffered line +0.04%, conveyor line +0.01%, cross line +0.01%, crowded buffer +0.11%, 6,006 objects +0.08%. Every scenario's final state, with two seeds, and every occurrence of the demo is the same as `master`'s.
- **Cost, for a Source with one:** 24 to 26 ns an MU, of about 115 in all from Source through Station to Drain, with an MU an order, the dearest, and the same for 10, 1,000 and 100,000 orders (`cargo bench --bench tables`, cloud container). That includes what any run with tables pays to look for an MU's time as it enters (`decides_times`).
- **Events:** a Source waiting for a start has at most one event queued for it, and one more at a time its list changes, however many cells code sets then. Without that, code setting a cell every second while a Source waits would queue an event each time until the start.
- **Decided by** the engine specialist, building what the owner agreed in the spec.

### Tables in the window (2026-12-25, ADR 0044, spec issue 403 T12)
- **Chosen:** a table's grid reads the rows the window has in memory anyway, shares them without a copy and draws only those in view. A cell typed shows at once and is saved beside the window, those typed meanwhile together. An entry typed into the row index is compared with the others in one pass rather than all of them put into a map. `get_attributes`, which a table's window asks for its other attributes, counts rows over 1,000 without writing them out first.
- **Measured** in the cloud container with `cargo test -p crabsim-window --profile ui --test tables -- --nocapture long_table`, best of 3, a model of 3,000 Stations and a table of 100,000 rows and 4 columns:

  | On the drawing thread | Before | Now |
  |---|---|---|
  | the table opened | | under 0.1 ms |
  | its other attributes read (`get_attributes`) | 72 ms | 2 ms |
  | the rows in view, each frame | | 0.01 ms |
  | a cell typed, checked and shown | | 2 ms |
  | an entry of the row index checked | 26 ms | 3 to 6 ms |
  | all 100,000 rows copied | | 22 to 33 ms |
  | 100,000 rows pasted | | 94 to 105 ms |

- **Cost:** the save of one cell of such a table takes 1.0 to 1.4 s beside the window, since the whole model is loaded and checked again (T11, below). Until then the cell shows, and what needs it saved, such as a run, waits. A paste of 100,000 rows is a tenth of a second on the drawing thread: each of its 400,000 cells is read as its column's type before anything changes, so that a wrong one is named and nothing is half pasted. Reset waits for the run's last state on the drawing thread in a model with code and tables, because what the tables hold is known only once the run stands still.
- **Left:** `query_model`'s `class_tree` still writes a class's rows before counting them. The window of a class that declares an attribute of type Table with a very long table to start from gets all its rows with the declaration.
- **Decided by** Claude, by Marcus's rule that the window is smooth and a delay needs a good reason.

### A table's rows are always in the model file (2026-12-25, ADR 0044, spec issue 403 T11)
- **Chosen:** a CSV file is read or written only when a user, an agent or code asks for it, so the rows of a table lie in the model file however many there are. This replaces rows left in a CSV file, which T10 read at every load and T11 compared at every read of the model. Each cell a change leaves is checked for its column's type before and after it, so that a wrong one is refused.
- **Cost:** a model with a very long table is slower to open and save than with its rows in a file of their own. With 100,000 rows of 4 columns, loading took 132 ms rather than 99 and saving 117 ms rather than under 1 (T10, below). In return, no file is read and compared to know whether a model kept in memory, a check or a run is current, and a run's model is its text alone.
- **Measured** through the operations in the cloud container, optimised without LTO, median of 7, on a line of three objects with a table of 2 columns. Taken before the CSV files went, on models that had none, and not again since:

  | Operation | 10 rows | 5,000 rows | 100,000 rows |
  |---|---|---|---|
  | `validate_model` | 0.1 ms | 1.9 ms | 36 ms |
  | `get_rows`, 50 of them | under 0.1 ms | 0.1 ms | 1.2 ms |
  | `get_attributes` | under 0.1 ms | 2.7 ms | 55 ms |
  | an object moved | 1.3 ms | 21 ms | 495 ms |
  | `set_cells`, one cell | 1.7 ms | 28 ms | 749 ms |
  | `get_status`, with a check | 0.7 ms | 8 ms | 257 ms |

- **Left:** any change of a model with a table of 100,000 rows loads and checks all of them, twice, and `get_status` reads the model of the last check back each time it is asked, which the window does every 3 seconds away from its drawing thread. Keeping the mark of a check beside its run, or checking only the table a change touches, would take most of both away. Worth it once a real model has a table that long.
- **Decided by** Marcus, that a CSV file is read and written only when asked for; the rest by Claude, building the spec.

### Tables in model files: checked cell by cell, and every lookup followed before the run (2026-12-25, ADR 0044, spec issue 403 T10)
- **Chosen:** a table's cells are read into typed values and checked one by one as the model is loaded, and each lookup is held against the rows for every MU class that may arrive, so a missing cell is found before the run. The tables are indexed once for a whole check, and the attributes of every object worked out once with them, rather than at every lookup. Rows could also lie in a CSV file at first, which the entry above took out again.
- **Measured** in the cloud container, release, best of several, on a table of 100,000 rows and 4 columns (2.4 MB of JSON):

| | Rows in the model file | In a CSV file |
|---|---|---|
| load | 132 ms, 31 of them parsing the JSON | 99 ms |
| check | 44 ms | 41 ms |
| warnings | 16 ms | 16 ms |
| save | 117 ms | under 1 ms |
| build the run's description | 52 ms | 52 ms |
| rename a class in it | 22 ms | not carried into the file |

  A table of 1,000 rows loads in 0.7 ms.
- **Cost, for the models without tables:** none measured. 3,000 Stations load in 57 to 58 ms (58 to 96 before), check in 32 (49 to 52) and warn in 60 to 75 (93), best of 15 twice each, with another build beside it: checks are quicker because what they look up in the model is now looked up once. The engine's path for each event is unchanged.
- **Left:** a window changing one cell of such a table loads, checks and saves the whole model, some 0.3 s in the background. Checking one table alone would take most of it away; the window's part (T12) should measure first.
- **Decided by** Claude, building #403's T10.

### Tables found by index, every name a place before the run (2026-12-25, ADR 0044, spec issue 403 T9)
- **Chosen:** a table's cells are numbers, column after column in one array, and everything a line names in a table is worked out before the run into a place. An MU's class finds its row by one array read, the row of the nearest class above it already written there. An object, a class, a text (kept as its place in the run's list) and whole numbers close together find theirs in an array too, checked to lie within it, and only numbers far apart or with a fraction go through a hash of one multiplication. Chosen over one hash index for every kind of entry, which is what the numbers far apart cost below, and over looking up the class tree as an MU comes in.
- **Measured,** in the cloud container (`cargo bench --bench tables`, `cargo bench -p crabsim-code --bench tables`), nanoseconds a lookup, best of 5, visiting rows all over the table:

| Row found by | 10 rows | 1,000 | 100,000 |
|---|---|---|---|
| its place | 3 | 4 | 4 |
| the MU's class, or the class above it | 3 to 4 | 3 | 2 to 3 |
| an object, a text or a number | 6 | 5 | 9 |
| numbers far apart, hashed | 6 | 7 | 21 |
| *from code, WebAssembly:* its place, kept from before | 9 | 10 | 25 |
| an object, a class, the MU or a number | 13 to 36 | 13 to 42 | 12 to 16 |
| a name written as text | 93 | 95 | 95 |
| a whole column in one call, each cell | 14 | 6 | 5 |
| *from code, natively:* any but a name | 2 to 11 | 2 to 12 | 2 to 52 |

  The steps don't grow with the rows; what 100,000 rows add is the memory being read outside the processor's caches. The spread between kinds of entry from WebAssembly is the machine's noise, with other work running beside it. In a whole run, a Station's process time read from a table costs **10 to 28 ns an MU** over the same time written in the line, of 172 ns an MU in all, and no more on 100,000 rows than on 10.
- **Cost, for the models without tables:** instructions against `master` (callgrind, 60 days, 15 for the conveyors, 5 for the crowded buffer, 4 hours for the 6,006 objects): demo +0.15%, demo with occurrences +0.15%, buffered line +0.12%, crowded buffer +0.12%, 6,006 objects +0.12%, conveyor line +0.10%, cross line +0.13%. Every occurrence and object state of those models over 10 days (an hour for the 6,006 objects), with two seeds, is the same as `master`'s.
- **Cost, for the models with tables:** a table's rows are held once however many checkpoints there are, and copied once each time code changes them after a checkpoint: 8 bytes a cell and up to 4 a row for its index. Deleting a row moves those before or after it, whichever are fewer, so the first or last costs nothing more. An entry far outside the numbers in the row index works the index out again, a step for each row.
- **Left:** a cell's place where neither the MU nor the run can change it (`Cycle times[this, #2]`) could be read once at Init rather than per MU, at the price of watching for changes. Code finding a cell by an object makes two calls into crabsim, one for the row and one for the cell, which one import could join for about 5 ns.
- **Decided by** Claude, building #403's T9, for Marcus's rule that access by index is as fast as possible from the first version.

### A process time by code replaces the time an MU entered with (2026-12-24, ADR 0044, spec issue 403 T5)
- **Chosen:** a Station whose process time code gives takes its MU as ever, with its own time or its lines', and the function is called right after the event, as every hook is; its answer begins the work again and voids the first exit. Chosen over the Station waiting, without a time, for the answer: that would have put a third kind of entry into `take_in`, which every model runs, and a state in between for interruptions, handling times and parts to know of.
- **Cost, for the models that use it:** one stale exit in the queue and a second `WorkStarted` for each MU, and the call. With a function giving each Station's own time back at all 12 Stations of the demo, 30 days ran at 13.5M simulated seconds a wall second in WebAssembly and 16.0M natively, against 29.9M without code: **163 and 118 ns an MU**, where a distribution's call that decides nothing costs 172 and 154 (`cargo bench -p crabsim-code --bench calls`, cloud container, best of 3).
- **Cost, for the models that don't:** none measured. Instructions against `master` (callgrind): demo +0.01%, demo with occurrences -0.07%, 6,006 objects +0.01%, buffered line -0.00%, conveyor line and cross line +0.00% and +0.01% (15 days), crowded buffer +0.20%. Six rounds alternating the builds gave best rates between -1.7% and +1.8%, and +14% on the cross line, with medians further apart both ways, the container's noise. Every occurrence and object state of the demo, buffered, conveyor and cross lines over 10 days, with two seeds, is the same as `master`'s.
- **Decided by** Claude, building #403's T5, within the spec's "one call per MU at the objects that use it" and its ±2%.

### Objects' own attributes in the context's extras (2026-12-24, ADR 0044, spec issue 403 T5)
- **Chosen:** the values lie in flat arrays by object in `EventContext`'s boxed extras, beside MU attributes, chosen over a list in each object, which would have grown every object, or over a map, slower to read. Reading one finds its object's place and looks through that object's own few attributes.
- **Cost:** a model that declares any runs like one with MU attributes or time lines: every MU entering takes the path that looks for a time (`decides_times`), **+4.0% instructions** on the demo with one attribute at one Station (callgrind, 30 days). A model that declares none pays nothing (above). A checkpoint copies 16 bytes an attribute, and the texts are shared until a run adds one.
- **Left:** a flag of its own for time lines would take the 4% away, at the price of one more thing to keep right on the hot path.
- **Decided by** Claude, building #403's T5.

### Layout rules judged by the window itself, beside `get_status` (2026-12-25, ADR 0046, spec issue 416 L9)
- **Chosen:** after each change of the model, and of its hall once a drag ends, the window judges the layout rules on a thread of its own (`judge_layout_rules` in `ui/window/src/window.rs`), though `get_status` judges them too. Chosen over waiting for the status, which on a very large model comes seconds after a change and doesn't name the objects the canvas marks. A rule marks at most 20 objects one by one, since each mark is an area of egui's; more are in the chip and can be selected all at once.
- **Cost:** a rule's verdict shows 0.05 to 0.1 s after the change is saved. The judging itself takes 1 to 2 ms for eight rules on the trial network (197 objects, 3.6 MB) and 15 to 27 ms on 5,000 objects. The frame that asks for it copies what the window holds of the model, 3 to 5 ms on the network and 5 to 16 ms on 5,000 objects, once a change. Dragging an object on either took as long a frame with the rules as without (median 9 to 11 ms). With about 60 marks on the network a frame took 2 to 3 ms longer, which the limit of 20 came from. Measured in the cloud container under software rendering, `First` to `Last`. Nothing is judged while neither What the model must do nor the verdict badges show, and nothing in a run.
- **Decided by** Claude, for Marcus's rule that the window runs smoothly.

### Layout rules judged with each change an agent makes (2026-12-25, ADR 0046, spec issue 416 L8)
- **Chosen:** each change by an agent or in the CLI judges a model's agreed layout rules before it answers, rather than only when the status is asked for, so the agent learns at once what its change broke. The rules it may not break even for a moment are judged on the model before the change too, but only where one isn't met after it. The verdicts are kept for the last 8 models by their text and their layout's, so the change's answer and the status after it judge once. The window's own changes judge nothing.
- **Cost:** nothing for a model without a layout rule, and nothing in a run. With all seven kinds of rule 8 ms a change on the trial network of 197 objects (L7's measurement of the judging, optimised build), most of it for the MU class's size. A model with libraries is judged each time, since a library's draft changes without the model's text.
- **Decided by** Claude, building #416's L8.

### The whole DXF read again at each tick of a layer (2026-12-25, ADR 0046, spec issue 416 L11)
- **Chosen:** finding a hall in the window calls `read_drawing` at each tick, which reads the file from its start, on a thread of its own. Chosen over keeping the drawing's parts between ticks, which would hold a copy of every shape while the window is open and add a second way to find a hall beside the agents' one.
- **Cost:** what was found shows about 0.2 s after a tick for 100,000 lines and 10,000 pillars, and up to 0.6 s when walls, pillars and areas are looked for in every layer (measured for `read_drawing`, L10). No frame waits. Measured in the cloud container on the trial network (3.6 MB) with that drawing, frames of the real window (`First` to `Last`, software rendering), the longest of each: opening the window 17 ms, pointing at layers one after another 11, ticking 25, using 10,000 pillars as the hall 37, saving them 26, undoing it 29.
- **Left:** if a real drawing takes longer, `crabsim_dxf`'s parts of the last file read could be kept in the catalogue for as long as its time and size stay the same.
- **Decided by** Claude, for Marcus's rule that the window runs smoothly.

### Objects judged against the hall a few milliseconds a frame (2026-12-25, ADR 0046, spec issue 416 L6)
- **Chosen:** the window judges each object where it is drawn, those that moved in the same frame, and after a change of the model or the hall every object again, at most 4 ms a frame, what was known of the others staying until their turn. Chosen over judging on a thread of its own, whose answer would lag behind what is dragged in the usual model, where all of it takes under a millisecond. In `crabsim-model`, an object's rectangle is compared with each entry of pillars before anything else, over an index of the pillars, which would have to be kept for a hall that changes while it is dragged.
- **Cost:** in a model of thousands of objects with thousands of single pillars, the red outlines come over the next 15 frames or so after a change. Nothing in a run, which never reads a layout. Measured in the cloud container, best of five: the trial network's 197 objects against a grid 0.4 ms; 5,000 objects against 10,000 single pillars 56 ms, 719 without the comparison first. Frames of the real window (work of the drawing thread, `First` to `Last`, software rendering): on the network an object dragged 6 ms in the median without a hall and 7 with one, a grid or an area dragged 6 to 7, the longest frame 35 without and 29 with; on the 5,000 Stations with 10,000 pillars 15 ms while one of them is dragged, the longest 41.
- **Decided by** Claude, for Marcus's rule that the window runs smoothly; the modelling-language agent reviewed the comparison.

### Drawings under a model: a reader of crabsim's own, and lines on the graphics card (2026-12-24, ADR 0046, spec issue 416 L3)
- **Chosen:** `crabsim-dxf`, a DXF reader of crabsim's own that goes through the file once and keeps lines and triangles only, over the libraries `dxf` and `dxf-tools-rs`, which keep every entity (figures in [drawings.md](drawings.md)). Each file is read on a thread of its own, its lines are given to the graphics card a few a frame and drawn a pixel wide as they are, over drawing them into a picture (blurred when zoomed) or drawing only those in view (work for the drawing thread at every move).
- **Cost:** about 2,600 lines of reader to look after. A frame with 100,000 lines under the model costs the window's drawing thread about 1 ms more than one without, measured in the cloud container on the demo and on the trial network, and the graphics card every line of it, in view or not, 28 bytes for each end. Nothing without a drawing but a look at whether there is one, and nothing in a run, which never reads a layout. Gained against `dxf`: 100,000 lines in 0.12 s and 10 MB rather than 0.39 s and 183 MB, and hatches, which it can't read.
- **Left:** a drawing in view whole at a million lines draws them all, though most fall on the same pixels. Thinning them by how close one looks would be an idea if a real drawing is that large. The line widths a drawing names aren't drawn.
- **Decided by** Claude, for Marcus's bar of 100,000 lines within a second and moving around that stays smooth. Not yet measured on Marcus's PC.

### The window's lists worked out when they open, and only the rows in view drawn (2026-12-24, ADR 0044 and 0045, spec issues 403 T4 and 408 V1)
- **Chosen:** a field that opens a list asks for the list's entries only when it opens (`pick.rs`, `Entries`), keeps them shared rather than copied, narrows them as one types and draws the rows in view. The fields of a value's type are made when the window reads the model, not each frame, and what a value says in a folded header and whether something waits for Apply is worked out once per change. A work plan draws the steps in view, each as high as its list takes it to be. Chosen over a menu holding every name, which egui lays out whole each frame, and over a filter run on another thread, which nothing here needs.
- **Cost:** the types themselves: an object's window on the demo is drawn in 0.32 ms a frame rather than 0.20. Nothing on the per-event path. Measured in the cloud container by `what_the_fields_cost` (`CRABSIM_MEASURE=<model file>`), before being ADR 0044's T3 without the kept model texts below, after with them. Making an object's window: demo 1.36 to 0.40 ms, the trial network with a work plan of 65,535 steps 292 to 14 ms, 3,000 objects 162 to 4.2 ms, most of it gained by the kept texts. Drawing the network's MU class window: **1,581 to 0.37 ms a frame**. A list of 3,000 objects opens in about 1.3 ms, costs 0.04 ms a frame while open and 0.6 to 1.7 ms a letter typed.
- **Left:** opening the window of an MU class with 65,535 steps still takes 70 to 140 ms once, most of it `get_attributes` copying the plan. Whole lists of names stay on the drawing thread, since even the largest takes a fraction of a frame.
- **Decided by** Claude, for Marcus's rule that the window runs smoothly.

### The window saves changes away from its drawing thread (2026-12-24)
- **Chosen:** a change made in the window is saved on a thread of its own (`ui/window/src/saving.rs`), one after another in the order asked for, each on a light copy of the workspace that also reads the saved file and builds its description, so the drawing thread only takes the result over. An object moved or placed is drawn at once, and goes back with the reason if it is refused. A run, undo and a typed line wait for what is being saved, a run doesn't start after a refused change, and closing the window waits too. Chosen over only making a change cheaper, which would still grow with the model. After a change, what the open object and class windows show, what Validate finds and what stands beside the scenarios' rows (`Facts`) are read the same way (`Workspace::read_behind`), what was there staying until then.
- **Cost:** a thread for each change, a copy of the model and its description for each change and each reading (about 2 ms each on the trial network with a work plan of 65,535 steps), and a change that isn't a move or a new object shows once it is saved, 0.2 to 0.3 s there and in the next frames on the demo. Nothing on the per-event path. Gained, the longest frame's work on the drawing thread in the real window on that network, in the cloud container with nothing else running: a move 328 to 348 ms before and 23 to 28 after, a Station placed 409 and 29, a removal 245 and 24, undo 246 and 27; a move with the MU class's window open 639 and 53, and with Validate open too 805 and 49. Before, a second frame of 170 to 280 ms followed most of them.
- **Left:** on that network, opening the model and opening an object's window are still read on the drawing thread, as is a change an agent makes, and a row of a scenario being typed is looked at there, about 20 ms for each version of it. The work of a change itself is the same: it is written as JSON, read, saved and read once more.
- **Decided by** Claude, for Marcus's rule that the window runs smoothly.

### What several selected objects share is read away from the drawing thread (2026-12-29)
- **Chosen:** the Selected objects window reads the values of every object selected on a thread of its own (`ui/window/src/several.rs`), as the object and class windows do after a change, and gives a reading up at its next object once others are selected. The values of the objects selected before keep their place until then, taking nothing. Chosen over only making the reading cheaper, which would still grow with the selection.
- **Cost:** a thread and a copy of the model and its description for each selection, 2 to 3 ms on the drawing thread, and the values show some frames after the selection. Nothing on the per-event path. Measured in the cloud container, `ui` profile, on the drawing thread: 50 objects of one kind in the trial network 2.2 ms, their values showing after 64 ms; 1,000 of 3,000 Stations 2.6 ms, showing after 75 to 130 ms. Before, the drawing thread did all of it, 48.5 and 120 ms on another cloud machine.
- **Left:** each object's values are still asked for one at a time, about 1 ms each on the trial network.
- **Decided by** Claude, for Marcus's rule that the window runs smoothly.

### The model texts last read are kept with their models (2026-12-24)
- **Chosen:** the catalogue keeps the last two model texts it read with their models and hashes (`catalogue/src/reading.rs`), found again by comparing the text, so one change in the window no longer reads the same file about seven times. A change to folders alone is made to the classes' names, and its text is the last save's with other folders (`folders_alone`, `saved_with_folders`); the model is kept with it, which a debug build checks against reading the file. After any other change the file is read once more rather than keeping the model just saved, since a save leaves out values that equal their default and sorts some lists, and a kept model that differed would show as a change by the user. A model that uses libraries isn't kept, since a library's files can change while the model's text doesn't. The change history adds up the lengths of its texts without reading them (`OCTET_LENGTH`). Chosen over making each change away from the drawing thread, which every gesture's refusals would have to wait for.
- **Cost:** memory for two texts and their models in each process with a catalogue, and two texts more for their hashes, about 13 MB of text on a 3.4 MB model, the same however long runs are; nothing on the per-event path. Gained, in the cloud container on the trial network with a work plan of 65,535 steps, the drawing thread's time for the change and picking it up: a folder added or removed 560 ms before and about 40 ms after, an object moved 750 and 230 ms, an object added 890 and 310 ms, a step of undo 610 and 160 ms, an object's values read 110 and 1 ms (medians of 5, both builds measured in one go). On the demo each takes 1 to 2 ms, from 3 to 4.
- **Left:** a change to more than folders still writes the model as JSON, reads the result once, saves it and builds it for the engine, 230 to 310 ms there, since then away from the drawing thread (above).
- **Decided by** Claude, for Marcus's rule that the window runs smoothly; the agent-interface and modelling-language agents reviewed it.

### A run that ends its own warm-up (2026-12-23, ADR 0043, spec issue 386 S4)
- **Chosen:** `SimulationRun::set_warm_up` clears a run's statistics at the end of a warm-up, for a live session that plays a scenario, which nothing outside stops there. Until then the end of the warm-up stands where the next measuring period's end does, so the comparison each event already makes finds both. Chosen over the live session watching for the time, which would split its slices, races and replays at it. Experiments and checks still stop and clear from outside.
- **Cost:** no comparison more per event, one time more in `SimulationRun`. In the cloud container, alternating the builds three rounds of 3 repetitions each: the demo's year took 1.28, 1.27 and 1.27 s before and 1.25, 1.28 and 1.29 s after; two days of the 6,006-object model 9.7, 8.3 and 11.1 s before and 8.2, 9.5 and 8.0 s after, which is the machine's noise. Events, results and memory are the same.
- **Decided by** Claude, building #386's S4; the engine agent reviewed it.

### A class change in a library draft writes the draft before reading the model (2026-12-22, ADR 0040 and 0041, spec issue 353 PR E6)
- **Chosen:** a class operation given `library` writes the draft's `library.json` and then reads the model with it, as every reader finds drafts on disk, putting the old text back if the change is refused, rather than teaching the model crate to read a library held in memory. Undo looks up the other files of each step's group with one query per group.
- **Cost:** one extra write of the draft (a few KB) per call and one more on a refusal; the model is read once as for any change. A step of undo costs one more small query. Not measured; nothing on the per-event path.
- **Decided by** Claude, building #353's E6.

### A library's older module is found by what it declares (2026-12-29, ADR 0040, spec issue 339 question 3)
- **Chosen:** before a run, each library module whose functions the model names as an observer's or for a process time is read for the interface it was built with (`Library::addition_of`), from its declarations alone, rather than by compiling it, which loading does right after. Copies of a version are compared, by hashing their files, only once one is found too old.
- **Cost:** 19 µs for a module of 62 KB in the cloud container, in a build without optimisation, against 79 ms to load it there. A model without such calls to a library reads nothing more. Building one again takes seconds, once. Nothing on the per-event path.
- **Decided by** Claude, on the owner's yes to building versions again.

### Library imports compare whole folders, and a change with problems is read once more (2026-12-22, ADR 0040 and 0041, spec issues 339 PR A3 and 353 PR E4)
- **Chosen:** an import tells a version installed with the same files from a clash by hashing both folders (`version_hash`, what a build writes left out since issue 339's question 3), and a `.crablib` is unpacked into `.crabsim/` before it is read. A change operation whose result has problems reads that result once more, with the libraries it uses, to count connections that can never be right (out of a Drain, into a Source, to itself), as do `write_model` with problems and an agent's `adopt_model`.
- **Cost:** an import reads every file of each version twice (a library's sources and built module, tens to hundreds of KB). The extra read happens only on a call whose result has problems, and costs about what the call's own check of the result costs. Neither was measured, and neither is on the per-event path.
- **Decided by** Claude: the first building #339's A3, the second for Marcus's rule that no one may give a Drain a successor.

### The window asks where a model stands away from its drawing thread (2026-12-23, ADR 0043, spec issue 386 S3)
- **Chosen:** `get_status`, `run_scenarios` and the chat's request cards are read on a thread of their own (`ui/window/src/behind.rs`), one question about the open model at a time and once more when it changed meanwhile, rather than on the drawing thread as before. The tab shows the last answer until then. What stands beside a scenario's rows (`Facts`) is worked out on the drawing thread, once for each version of the model while the tab shows, on a copy without expectations, whose bounds are the slow part.
- **Cost:** what the tab shows can be a moment behind the model, which it says from 0.7 s on, and a thread is started for each question. Measured in the cloud container on 3,000 Stations with five scenarios of 400 changed values each and one `every` line: the status after a change took 1.0 s and, with the runs due at opening, up to 3.2 s, now away from the drawing thread. Left on it were the change itself (250 ms) and `Facts` (175 to 270 ms, then 0.03 ms a row a frame), both away from it since 2026-12-24 (above). Nothing on the per-event path.
- **Decided by** Claude, building #386's S3.

### Bounds worked out for each scenario (2026-12-23, ADR 0043, spec issue 386 S2)
- **Chosen:** `get_status` and `validate_model` work out what each scenario comes to, its model with its values and its lines' bounds, for every scenario on its own, and `get_status` keeps the last 8 models' by hash, so reading the status again costs nothing until the model changes. A scenario's own values decide its bounds, such as an interval 10% shorter, so one can't stand for another.
- **Cost:** once per change of the model, times its scenarios. On a line of 3,000 Stations with a throughput line and an `every` line, `crabsim call get_status` took 1.5 s with one scenario and 7.0 s with five (release build, one measurement each on a cloud machine; reading the file is 0.1 s of it). Nearly all of it is `every` over a long line, which is slow for one scenario already (see "Bounds of a line in one pass" below, which would take it away here too). Nothing on the per-event path: a run of a scenario is a run of a model with other values.
- **Decided by** Claude, building #386's S2.

### The validated mark worked out when asked (2026-12-22, ADR 0041, spec issue 353 PR E5)
- **Chosen:** the mark that a model passed validate_model is compared when an agent runs or checks it, by hashing the file's text and every file of its own code and library drafts, rather than cleared by each change, build or draft write, which would need every writer to know of it.
- **Cost:** per agent's `start_run`, `run_scenarios` and `validate_model` with a path, reading those files once: nothing for a model without code, a few KB of sources and each module's `.wasm` (tens to hundreds of KB) for one with code. Not measured; nothing on the per-event path.
- **Decided by** Claude, building #353's E5 as the spec settles it ("compared when asked for").

### One change operation per action, each call a whole save (2026-12-22, ADR 0041, spec issue 353 PR E4)
- **Chosen:** agents change a model through the change operations, one an action taking a list (`add_instances`, `connect`, `set_instance_values` and the rest), each call loading the file, applying its changes, saving it with whatever problems they leave and counting them for `valid` and `problems`. Chosen over one `edit_model` batch for agents, which made a model in one write but a long tool description and one refusal for the whole batch (ADR 0041). Nothing changes on the per-event path or in a headless run.
- **Cost,** `the_change_operations_on_6006_objects_and_a_line_built_in_five_calls` (`catalogue/tests/edits.rs`, release, in the container): on 429 copies of the demo (6,006 objects, 2.3 MB) an agent's `set_instance_values` of one value takes 414 ms (median of 7), the user's the same call 268 ms and the user's `edit_model` of one `set_attribute` 299 ms, so the operation costs what the batch did; an agent's call adds about 140 ms for its claim, the agreed lines' comparison (`agreeing::touches`) and `next`, as its `edit_model` batches did before. The owner's battery line of 2026-12-02 (85 instances, 89 connections, 8 classes) built from an empty model in five calls (`add_classes`, `add_instances` twice, `connect`, `set_model_description`) takes 25.6 ms (median of 5) against 4.3 ms as one `edit_model` batch: each call pays the load, save, history and edit state once more. A whole model is better written with `write_model` or a `file`, which the descriptions say.
- **Decided by** the owner in the edit tools round (#334, ADR 0041, Q1), measured by Claude.

### Saving a model file orders its keys in one pass of its own (2026-12-22, ADR 0041, spec issue 353 PR E1)
- **Chosen:** `write` builds the JSON and then passes it through `form::fixed_form`, the one place that knows the order of the keys, which the fixed form of a model with problems needs too. Chosen over leaving the order in `write.rs` and keeping a second list for files with problems, which could drift. A map already in order is only looked at, and only one out of order is built again.
- **Cost,** `Model::save` on 6,020 instances and 7,740 connections (430 copies of the demo, 2.2 MB, release, 60 saves a time, three times each in turn, in the container): median 18.4, 19.0 and 18.4 ms before, 18.9, 19.5 and 17.9 ms after, no difference beyond the noise. Nothing per event or per run.
- **Decided by** the modelling-language specialist building E1; Marcus reviews it in the PR.

### A path's centreline has a most number of points (2026-12-22, spec issue 353 PR E1)
- **Chosen:** at most 100,000 points along an arc or a helix and 1,000 along a transition curve, and at most 2,000 panels in a transition's integral, down from 100,000. A valid file with a helix of 1e300 turns made drawing it panic for want of memory. Chosen over refusing such a path, which is a change to what a file may say.
- **Cost:** past about 270 turns at 1 degree a point, a drawn helix's points lie further apart, and a transition turning through hundreds of turns is worked out less exactly. No path of a real conveyor comes near either.
- **Decided by** the modelling-language specialist building E1; Marcus reviews it in the PR.

### Opening a models folder looks for one mark file (2026-12-22, ADR 0040, spec issue 339 PR A2c)
- **Chosen:** `Catalogue::open` checks for `.crabsim/libraries-read-in`; a folder crabsim opened before without it has its phase 4 code read in as libraries once (`libraries::read_in`), a new folder is only marked. Chosen over checking `code/` on every open, which would read in modules a user puts there later, and over reading in on demand, which every operation reading code would have to ask for.
- **Cost:** one file check per open; the read-in itself, once per folder, copies each version and reads each model file. Nothing per event or per run. Not measured.
- **Since crabsim files** (2026-12-30, spec issue 478 F11) opening a project looks for nothing: the mark is asked for once, when a crabsim file is made of a folder.
- **Decided by** the agent-interface specialist building A2c; Marcus reviews it in the PR.

### A model finds its library drafts by looking in `libraries/` each time it is read (2026-12-22, ADR 0040, spec issue 339 PR A2)
- **Chosen:** every catalogue read of a model file lists the models folder's `libraries/` and looks for `<library>/drafts/<model>/library.json` (`libraries::drafts_of`), so the model reads its drafts in place of the versions they started from. Chosen over recording the drafts in the model file (a format change for something the folder already says) and over a cache (a draft made or removed outside crabsim would be missed).
- **Cost:** one directory listing and a file check per library in `libraries/`, per model read, before any run starts; nothing per event, since the draft's classes are linked at build as a version's are. Not measured: no library folder in the reference scenarios.
- **Added 2027-01-01:** where the model has a draft its last check didn't run on, `get_status`, which the window asks for every few seconds, compares the draft's files with the version's (`same_version`), a few small files of each. Not measured; nothing for a model without drafts.
- **Decided by** the agent-interface specialist building A2; Marcus reviews it in the PR.

### Observer rows call in the order objects changed, with old and new values (2026-12-21, ADR 0038 as amended, issue 338 PR 1)
- **Chosen:** an observer is rows, one attribute and one function each, and a call carries the attribute's old and new value. After an event the run looks at the observed objects in the order the event's occurrences first name them, the event's own object where first named or first, rather than sorting them by id: each object is taken once through a mark per round (`Observing::take_note`), no sort and no dedup. After a call of code it puts the objects in the order code changed them, from the occurrences recorded since the call began and what it kept of process times set and MU attributes' calls (`order_after_code`), then looks at every other observed object as before. Within an object the rows are found by a short linear search per changed attribute (`Observer::function`), only when its values changed. The old and new value are read during the call through three new imports (`change_int`, `change_float`, `change_text`), so a call's four numbers stay as they were. All of it is on the cold path only runs with observers take.
- **Chosen over** sorting by id as before (the owner wants calls in the order values change), and over calling code in the middle of an event's step as each value is written (the round's choice: code would see an event half done).
- **Cost on a model without observers:** none. Callgrind, a year (`reference --bench --reps 1 --scenario …`), `master` (a719df5) against this branch: demo-headless 13,355,056,151 → 13,355,052,055 instructions, buffered-headless 46,973,265,028 → 46,973,260,935, the same events and MUs left.
- **Cost with observers,** the seat line of the observer benchmark (project files `observer-bench/`, the trial's model with the names-once split code, 8 Stations observed): form A, `when: ["state in failed, blocked"]` on `master`, against the same file on this branch, which builds it as rows on `failed` and `blocked` (what the table form will say). The same statistics after 30 days; 105,667 calls of the observer's function against 105,247, since a Station going from failed to blocked straight now calls both rows. Callgrind, 3 days: 5,521,688,045 → 5,451,521,408 instructions in all; without observers (form D) 4,746,257,616 → 4,666,620,169, the difference being start-up, which compiles a different module. Observing itself (A minus D) 775.4 M → 784.9 M instructions, +1.2%, or +0.17% of the run, about what the 420 more calls cost. Wall time, 30 days, median of 7 alternating rounds on a busy container: 6.21 s → 6.37 s for A and 5.25 s → 5.40 s for D, both within the container's noise (D's instructions are the same). So the table form is no slower than form A.
- **Decided by** Marcus in the observer table round (2026-12-17, issue 327), built from spec issue 338.

### Observers look only at the objects an event's occurrences name (2026-12-16, ADR 0038)
- **Chosen:** a run with observed objects records the occurrences that say where a value may have changed (`Recording::CHANGES`: moves, MUs made and leaving, work, handling, indexing, blocked, reserved, interruptions, motion, loads, waiting for parts) whatever else it records, and after each event reads only the observed objects among the event's own and those its occurrences name (`OccurrenceKind::objects`, `Observing::note_reported`, `look_reported`), then drops the occurrences it wasn't asked for (`SimulationRun::drop_unkept`). Such a run takes an event path of its own (`process_observed`, cold), so every other run's path is the one it had before observers. After a call of code, an intervention or anything else it still reads every observed object, so nothing is assumed about what code reaches. A cross conveyor taking in a conveyor's MU now records `Reserved` (it turned busy unreported), which the picture shows as busy rather than receiving. The engine's tests run in CI a second time with the `check-reports` feature, which checks after every event of every run that each object whose state, MUs or process time changed is named by one of its occurrences; without the cross conveyor's `Reserved` it fails at once.
- **Chosen over** reading every observed object after every event (PR 323), which grew with events times observed objects; noting every object an event reaches in `OtherObjects::get_mut` (PR 325's first version): exact by construction, but +1.35% on the demo and +1.37% on the buffered line without observers; looking only at an event's object and its neighbours, which assumes what reaches what, and Marcus rejected ("we don't know what our users build"); and two event loops, every object's code compiled twice, which he set aside.
- **Why:** the benchmark of `when` against an early return (2026-12-16, files in the project's `observer-bench/`): on the seat line with 8 observed Stations, reading them after every event was a third of the run's instructions, more than the calls of code.
- **Cost on a model without observers:** none measured. Callgrind, a year (`reference --bench --reps 1 --scenario …`), PR 323's branch (3c0363c) against this one: demo-headless 13,354,422,597 → 13,354,425,419 instructions, buffered-headless 46,973,103,679 → 46,973,108,099; the observers' check per event moved from the end of `process` to its start. Every scenario ran the same events and left the same MUs. The seat line without observers but with code: 3.77 G → 3.77 G instructions. Without `process_observed` the per-event `if` around the start of the reports cost +0.58% and +0.47%.
- **Gain with observers,** the seat line for 30 days (the trial's model in project files with the names-once split code, 8 observed Stations): wall time, median of 5 alternating rounds, PR 323 / the noting in `get_mut` / this: `when` on state 5.50 / 4.68 / 4.74 s, no `when` with an early return in code 5.74 / 4.92 / 4.97 s; callgrind for 3 days, start-up taken off, 5.72 / 4.10 / 4.54 G instructions and 5.97 / 4.35 / 4.79 G. It records every object's occurrences, not only the observed ones', and the cold path isn't inlined, which costs instructions more than time. The same results and the same calls of every function.
- **Decided by** Marcus, 2026-12-16, in the thread "Benchmark on_change when vs early return": the fix ("that rereading optimization must be done"), then this way of doing it ("go ahead with your recommendation").

### User code observes values rather than polling (2026-12-15, ADR 0038)
- **Chosen:** an observer (`on_change` on an object or an MU class) is called when a value it watches changes at an event: an object's state, the MUs it holds and its process time, and an MU's attributes, either at every change or as a condition on one turns true or false. The run keeps what it last saw of each watched object in a boxed `Observing` (`src/observers.rs`), `None` when no object observes, and after each event, and each code call, compares every observed object with what it saw, reading it through `glance` (fix A). An MU attribute is compared where code sets it. Chosen over hooks on failure and repair alone (Marcus widened them to any value), and over a flag per object read on every state change, which would put a branch in every object's code.
- **Cost on a model without observers,** callgrind, one repetition, this branch against `master` with PR 318 (850b2e0): demo-headless 13,323,320,812 → 13,354,422,488 instructions (+0.23%), buffered-headless 46,885,568,490 → 46,973,103,703 (+0.19%), conveyor-line 208,479,901,468 → 208,757,144,339 (+0.13%). What's left is one `Option::is_some` per event and the code's layout around it; nothing is read or kept.
- **Cost with observers:** a `glance` at every observed object after each event, a few comparisons each, which grew with the number of observed objects (built 2026-12-16: it looks only at those the event's occurrences name, the entry above), and a call per change or turn. A bare `state` on a busy Station is about two calls per MU, so the format and `syntax on_change` advise conditions. The gain is what polling cost: Marcus's seat line ran 30 simulated days in 23.8 s polling every simulated second against 4.7 s without polling (fix A's numbers); observers give it the reaction without the polling.
- **Decided by** Marcus, 2026-12-15, design round in the thread "Let user code observe states and attributes" (fix B of three).

### Code reads an object without building its state (2026-12-15)
- **Chosen:** user code's reads of an object (how many MUs it holds, what it is doing, the MU at a place, its statistics) go to three methods every object type answers from its own fields, `glance`, `held_mu` and `statistics_now`, through `HookRun::glance`, `held_mu` and `statistics`. Before, each read built the object's whole `ObjectState` (contents, every list, its statistics, a conveyor's positions) and dropped it, cached only while the code went on reading the same object. A test (`tests/glance.rs`) checks at every event of the demo, the buffered, conveyor and cross lines, Stations with a capacity and an Assembly station that the three agree with `report`. Chosen over caching every object's state for the call, which still builds each once.
- **Gain,** wall time, 30 simulated days of Marcus's seat line (a trial model whose code reopens or closes four splits every simulated second, reading about 30 objects each time), `master` against this branch in the same session: as written 38.0 s → 23.8 s; the same code looking objects up by name only once 21.2 s → 8.6 s; without the polling 5.7 s → 4.7 s. In callgrind, building and dropping the states had been about 58% of the run. The investigation is in the thread "Investigate user code performance".
- **Cost:** none on a run without code: the methods are called only by code's host, and the per-event path is unchanged (the seat line's older code, which reads nothing, ran 4.87 s and 4.70 s before against 4.90 s and 4.75 s after).
- **Decided by** Marcus, 2026-12-15, the first of three fixes he asked for (with hooks on failure and repair, so code needn't poll, and guidance for agents).

### Loads drawn on their carriers, carriers' PR 4 (2026-12-14, spec issue 235, ADR 0036)
- **Chosen:** `ModelDescription` keeps each carrier kind's x and y beside its capacity, for views only (`set_carrier_places`, `carrier_places`); the run never reads them, so the per-event path is untouched. The window walks its MU markers once more for loads only when some MU kind carries (`ViewState::carrier_places` empty otherwise), one look-up in the Picture's loads per marker drawn.
- **Cost:** none measured on a run: no engine path a run takes changed. In the window, one hash look-up per MU drawn in a model that carries, only while MUs are drawn (zoomed in and slow enough to follow).
- **Decided by** Claude while building, from the owner's wish in the design round that a load is seen on its carrier.

### Entering MUs' attributes and loads, carriers' PR 3c (2026-12-14, spec issue 235, ADR 0036)
- **Chosen:** two watches more (`Watched::Attribute`, `Watched::Load`), checked as every watch is, only in a run judging such a line; the values and loads they read are borrowed beside the watches in the boxed extras (`MuFacts`), so `Watching::check` takes them and nothing grows.
- **Cost,** callgrind, a year, PR 3b against this: demo 13,323.32M → 13,323.32M, buffered line 46,885.57M → 46,885.57M (both +0.00%): runs without watches never reach the change.

### MU class figures, carriers' PR 3b (2026-12-14, spec issue 235, ADR 0036)
- **Chosen:** each MU class's MUs in the run (`ClassCounts`, `src/mu_classes.rs`) counted only by a run asked to (`SimulationRun::count_mu_classes`): the catalogue and the CLI ask for a model that carries or has a line about an MU class. The counts sit in `EventContext`'s boxed extras, changed where a Source makes an MU, a Drain deletes one with its load and a carrier's load fills or empties, all behind the one `decides_times()` check or on carrying's own cold paths; every event of a run asked pays the extras' check at each move, as with time rules. Chosen over counting from every object's contents at the run's end, which gives no mean or maximum, and over counting in every run.
- **Cost,** callgrind, a year (`reference --bench --reps 1 --scenario …`), `master` against this branch (PR 2's numbers in brackets): demo 13,149.7M → 13,323.3M (+1.32%, [+1.30%]), buffered line 46,525.0M → 46,885.6M (+0.78%, [+0.75%]), 6,006 objects 39,160.8M → 39,572.4M (+1.05%, [+1.03%]), conveyor line 208,497.3M → 208,479.9M (−0.01%, [−0.01%]): this PR adds 0.02% or less, none of it on the per-event path. Every scenario ran the same events and left the same MUs.
- **Decided by** the spec's ±2%, met in instructions.

### MU attributes and matching parts, carriers' PR 2 (2026-12-14, spec issue 235, ADR 0036)
- **Chosen:** MU attributes in a side table (`MuValues`, every value an `f64`), made only for a model where some class declares one and kept beside the loads in `EventContext`'s boxed extras, so an MU stays 16 bytes; a Source and a Drain reach it behind the one `decides_times()` check, cold beyond it. Rules read an MU's attributes and load through `MuFacts`, on their cold path. An Assembly station judging a part's values is asked through `accepts_with`, which takes the context and reads the facts only for a Station that selects. A Buffer before such a station offers its next matching MU in a loop of its own (`pass_on_matching`, cold, moving through `move_among`), so `pass_on` keeps its move functions inlined and every other Buffer pays one check of a byte it shares with `stop_freezes_dwelling`: a Buffer is the largest object and grows no larger (592 bytes). Chosen over a field naming the MU offered out of turn, which grew every object by 8 bytes.
- **Cost,** callgrind, a year (`reference --bench --reps 1 --scenario …`), `master` against this branch, in instructions: demo 13,149.7M → 13,320.1M (+1.30%, PR 1 alone +1.22%), buffered line 46,525.0M → 46,875.5M (+0.75%, PR 1 +0.64%), 6,006 objects 39,160.8M → 39,564.9M (+1.03%, PR 1 +0.98%), conveyor line 208,497.3M → 208,472.0M (−0.01%, PR 1 +0.28%). Every scenario ran the same events and left the same MUs.
- **Two versions cost more first:** offering the next match from inside `pass_on` called `try_to_move_to_successor::<Buffer>` from a cold path too, which stopped it being inlined (+0.6% on the buffered line, the lesson PR 1 learned); then the check of a flag shared with `blocked` on every refusal (31.7M of them in a year of the buffered line) and the registers the cold call kept live cost +0.3%. Both went with the loop of its own.
- **Decided by** the spec's ±2%, met in instructions.

### Carriers and joining, PR 1 (2026-12-14, spec issue 235, ADR 0036)
- **Chosen:** loads in a side table (`Loads`), made only for a model where some MU kind has a capacity and kept in `EventContext`'s boxed extras, so an MU stays 16 bytes and a model without carrying pays one check per MU entering a Drain (`carries()`). Assembly and Disassembly stations are `SingleStation`s with a `Join` in the boxed `Handling`, so a Station without one pays nothing beyond the check it already made, and their work runs in cold functions (`take_in_handled`, `exit_handled`, `pass_on_handled`). An Assembly station takes only the MUs it names through a flag of its own (`selects`) that the move asks of every Station, which fits the Station's size by keeping its starting MU as an id; `ModelObject` stays 592 bytes. A Source's limit is one comparison per MU it makes. Chosen over carrier fields on every MU or a Station that grows.
- **Cost,** callgrind, a year (`reference --bench --reps 1 --scenario …`), `master` against this branch, in instructions: demo 13,149.7M → 13,310.5M (+1.2%), buffered line 46,525.0M → 46,823.9M (+0.6%), conveyor line 208,497.3M → 209,089.0M (+0.3%), 6,006 objects 39,160.8M → 39,543.2M (+1.0%). Every scenario ran the same events and left the same MUs. What is left is mostly in `ModelObject::enter` (+94M on the demo, +182M on the buffered line), which profiling without debug information didn't pin down. Wall time in the container, two alternating rounds of 3 repetitions: demo 9.24/9.56 against 10.11/7.51 M events/s, buffered 8.59/7.76 against 8.37/6.31, 6,006 objects 4.01/3.65 against 4.09/3.34, conveyor 5.92/5.09 against 5.46/5.47: rounds of one build differ by up to 25%, too noisy to say more than callgrind does.
- **The first version cost +3.0% on the demo:** the cold paths of the new stations called the same monomorphizations of the move code as the Station's hot path (`retry_move_to_successor::<SingleStation>`, `try_to_move_to_successor_with_strategy` with `OnlySuccessor`), which stopped them being inlined into the Station's event handler. Fixed with a strategy type of their own, `Among`, as `ByCode` did for user code; the handled paths moved into cold functions, and the Source's limit check into `create_mu`.
- **Decided by** the owner's rule from PR 1a: the spec's ±2%, met in instructions.

### The window's look, PR 1 of spec issue 297 (2026-12-14)
- **Chosen:** Inter and JetBrains Mono built into the window with `include_bytes!`, rather than egui's own fonts; each MU drawn as a framed square of its MU class's colour, one mesh per colour with the colours in its vertices, rather than one white square; the canvas's camera without a tone curve.
- **Cost:** the window's binary grows by 0.8 MB (238.7 to 239.5 MB in the `ui` profile, the two fonts), and its start by the fonts' parsing, once per egui context. An MU is four triangles instead of two, under the same single material, so the number of entities and draw batches is unchanged. Without the tone curve the camera skips a pass. The engine and headless runs are untouched.
- **Decided by** Claude while building, from ADR 0037's 14-point text and the owner's wish to tell MU classes apart (issue 196).

### Line breakpoints in user code, PR 3c-2 (2026-12-10, spec issue 156)
- **Chosen:** wasmtime's `debug` feature (guest debugging, which brings `async`) built into every crabsim, but `Config::guest_debug` and a debug handler only on the engine of a debugged run, which instruments its modules and calls them through `call_async`. Plain runs compile and call as before.
- **Cost on plain runs: none measured.** The calls benchmark (`cargo bench -p crabsim-code --bench calls`, 30 days of the demo, once each, in the container): `pass` as WebAssembly 172 ns a call against 168 on `master`, `cycle` 203 against 202, without code 14.7 M events/s against 15.2 M, all within the container's run-to-run noise.
- **Cost of a debugged run:** its modules built in the dev profile with debug information (no overflow checks or debug assertions, so they behave as release), and instrumented code; each call gets 100 times the fuel. Only `debug_start` makes one, so no stored run pays it.
- **Decided by** Claude while building.

### User code in the window, PR 4a (2026-12-09, spec issue 156)
- **Chosen:** log lines kept beside occurrences only when a recording names them, breakpoints checked only where code is called, and a live session's wall time measured only while its Performance window asks.
- **Cost on runs without them: none measured, none expected.** The per-event path is unchanged: the breakpoint check is in `make_calls`, which runs only for calls of code, and `Recording::includes` is unchanged. A live session checks one `Option` per slice of work.
- **Decided by** Claude while building.

### The log keeps every line computed ahead (2026-12-22)
- **Chosen:** a live session's log (`CodeLog`) counts its 10,000 lines up to shown time only, and keeps every line computed ahead on top, where both shared the 10,000 before and a chatty model's lines at shown time were dropped before the user saw them.
- **Cost:** memory, in a live session of a model whose code logs, never in a headless run: about 64 bytes and two short texts a line, so roughly 150 bytes, for as far as the session computes ahead (100,000 instants). A model logging one line an instant keeps about 15 MB, one logging more as many times that. Since 2026-12-29 it computes less far ahead where much happens at once (`buffer_bytes`). A race has no such limit: its lines count as ahead until it next reports shown time, every 250 ms, or later while its outputs wait to be read. It stays flat as the run goes on. Worked out from the type's size, not measured. An occurrence's path is unchanged.
- **If it ever matters:** let a session stop computing ahead at a number of lines as it does at a number of instants.
- **Decided by** Claude while fixing the Log tab.

### Counting code's calls, PR 3a (2026-12-08, spec issue 156)
- **Chosen:** every hook function's calls, fuel and wall time kept per object in the run's `Code` (`CallFigures`), for `get_performance` and the store's `performance` table. Calls and fuel are counted on every call. Wall time is read on one call in 16 (`TIMED_EVERY`, the first included) and scaled to the calls.
- **Cost on models without code: none.** Nothing on the engine's path changed; `Hooks::as_any` is read once after a run.
- **Cost a call:** about 98 instructions more, on top of about 900 in `Code::call` (callgrind, the calls benchmark for 2 days, its scenarios 3 times each: `Code::call` inclusive 164.6 M on `master`, 182.6 M with the counting, over about 183,000 calls; the whole benchmark +0.8%). Wall time in the container was too noisy to settle it: best of 3 alternating with `master`, the calls benchmark's events per second were 0 to 19% lower per scenario, and a build reading the clock around every call was about 20% lower on `pass`.
- **Tried first, and dropped:** reading the clock around every call, which made a call that does little about 20% slower in wall time.
- **Decided by** Claude while building.

### Turning cross conveyors, orientation and a table's cycles, spec issue 256's PR 3 (2026-12-09, ADR 0034)
- **Chosen:** a cross conveyor's turning sides are a bit per side and its turn time a field in the boxed `Cross`, so no object grows; the stop at the centre is worked out once as the MU is let in. Watching how MUs lie (`entering_mu.orientation`) passes whether the MU lies crosswise into the context's `moved`, inside the `watching` check moves already make, so a run watching nothing pays nothing more; rules take it as one more argument on their cold path. An Indexing table's cycles are counted in its boxed `Indexing` at each indexing's end, which only a table has.
- **Cost:** none measurable. Callgrind, a year (`reference --bench --reps 1`), against PR 2's head: demo 13,104.16M instructions before, 13,099.37M after (-0.04%); cross line 319,957.4M before, 320,439.7M after (+0.15%). Each ran the same events and left the same MUs.
- **Decided by** the owner (turning cross conveyors and orientation as a figure, ADR 0034; the table's cycle and dwell as figures for lines, 2026-12-09), measured by Claude.

### The Indexing table, spec issue 256's PR 2 (2026-12-09, ADR 0034)
- **Chosen:** an Indexing table runs on the Station-with-capacity code, `MultiStation`, with a boxed `Indexing`, `None` on every other Station: one check at each entry, entrance check, offer, place time and event, the table's own logic in cold functions, its two events of its own `MUExit`s with sentinel MU ids, so no event type is added and a queue entry stays 32 bytes. Each place in a `MultiStation` gained its position and its count of indexes (two `u16`s, in padding the place already had). The box's pointer would have grown `MultiStation` to 600 bytes, past a Buffer, and so every object; a `MultiStation` no longer keeps its capacity apart from its statistics keeper, which holds it, so `ModelObject` stays 592 bytes.
- **Cost:** none measurable. Callgrind, demo (whose oven is a Station of capacity 6), a year: 13,104.16M instructions before and after (13,104,156,535 against 13,104,162,598). The same events and MUs left.
- **Decided by** the owner (an Indexing table run on the Station-with-capacity code, ADR 0034), measured by Claude.

### Load and unload times, spec issue 256's PR 1 (2026-12-08, ADR 0034)
- **Chosen:** a Station's load and unload times in a boxed `Handling`, `None` without them, so a `SingleStation` grows by one pointer and checks it at each entry (`take_in`, the rest in the cold `load_or_work`), at each finish (`MUExit`, the rest in the cold `handled`) and as it passes an MU on (`pass_on`, the rest in the cold `unload`). The statistics keep `time_loading` and `time_unloading`, 16 bytes more in every object's `ObjectStatistics`, which first grew `ModelObject` from 592 to 608 bytes: on the 6,006-object model, callgrind counted 8% more simulated first-level data-cache misses (670.8M to 724.6M) and 1.25% more instructions. So no object grows: a Buffer's histogram bar width, which its boxed fill keeper already held, is no longer a field of its own, a SingleStation keeps its starting MU as an id rather than a whole MU, and a Station with capacity its starting MUs as a boxed slice rather than a `Vec`; `ModelObject` is 592 bytes again, with a Buffer still the largest object. Chosen over handling inside the process time, which the owner turned down in the design round. A separate event type for the end of handling, so `MUExit` checks nothing, was tried: 14M instructions more on the demo, not fewer, so it was dropped.
- **Cost,** callgrind, demo, a year (`reference --bench --reps 1 --scenario demo-headless`): `master` 13,020.7M instructions, this branch 13,104.2M (+0.64%): the Station's event handler +41M, `ModelObject::enter` +23M, `SingleStation::pass_on` +16M. A first version cost +1.6%, mostly because `Source::update_statistics` stopped being inlined; it is `#[inline(always)]` now, as the Station's is (issue 204). Wall time in the container, 5 repetitions, one round each: demo 15.18 against 15.53 M events/s, buffered line 13.62 against 13.62, conveyor line 9.39 against 9.35, cross line 10.27 against 10.78, crowded Buffer 10.26 against 10.87; the 6,006-object model swung from 3.8 to 5.3 M events/s between rounds of the same build, too noisy to say anything. The 6,006-object model in callgrind (`--scenario large-headless`): `master` 38,856.9M instructions and 670.8M first-level data-cache misses, this branch 39,054.0M (+0.51%) and 649.1M (-3.2%). Every scenario ran the same events and left the same MUs.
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
- **Chosen:** in the window (`ui/`), no two frames begin less than `FRAME_INTERVAL` (about 1/60 s) apart, by sleeping at the start of a frame (`cap_frames`, `crabsim_window::pace::Frames`), over trusting vsync, which doesn't cap frames on the owner's PC, or a reactive update mode alone, which Bevy's event loop leaves at once for any redraw asked for. And a repaint egui asks for later, such as a cursor's blink, wakes the window at that time through a thread (`pace::Alarm`) rather than becoming bevy_egui's redraw at once. The window's spinners are crabsim's own (`spinner` in `main.rs`), drawn as egui's but turning a step every `pace::SPINNER_FRAME` (100 ms) instead of asking for every frame, over egui's `Spinner`, which asks for a frame at once each time it is drawn.
- **Cost:** an input arriving within 16.7 ms of the last frame's beginning waits for the rest of it; a halted window pays nothing. The engine and headless runs are untouched.
- **Gain,** measured on the owner's first PC with a temporary frame counter and a repaint asked for every 500 ms, as a blinking cursor does: 180 frames a second in view and 780 minimized before, at about 600 change ticks a frame; 3 or 4 a second after, once egui's start-up animations end. While an agent works, its spinner draws about 10 frames a second rather than 60 (worked out from `SPINNER_FRAME`, not measured). The trials before it drew enough frames to wrap Bevy's change ticks in about 34 minutes.
- **Decided by** Claude, fixing what the seat-line trial's analysis found (handoff, "How it got here", 2026-12-07).

### The built-in strategies' decision record, spec issue 253's PR 2 (2026-12-08)
- **Chosen:** one check per move of whether the run keeps the decision record (`EventContext::records_decisions`, a bit of the recording), in `try_to_move_to_successor`, `retry_move_to_successor`, `try_to_reserve_successor` and a cross conveyor's choice of exit, which only then calls the cold `record_builtin` or `record_exit`, working out the order offered and each refusal before the move does, over compiling the move path twice, recording and not, which the spec held back in case the check cost more than ±2%.
- **Cost, measured with callgrind** in the container on 2026-12-08, the CLI's release build on the four reference model files, instructions of the whole command with the base (#261's branch) against this: demo 20 days +0.63% (720.2M to 724.8M), buffered line 10 days +0.43%, conveyor line 2 days +0.14%, cross line 2 days +0.14%. Wall time on the benchmark, the full run once each and then the scenarios that moved alternately with the base's binary: demo-kept −0.7 and −1.5%, demo-headless −4.0 and +6.2% (noise), conveyor-line −1.3 and +1.3%; large-headless swung from 6.4 to 11.5 s within one build's repetitions, so its wall time says nothing here, and its per-event path is the demo's. Events, MUs left and occurrences per event identical in every scenario. Within the spec's ±2%, so the check stays and the move path isn't compiled twice.
- **Cost of the record when asked:** a report of each refusing successor's state to say why it refused, and a `RecordedDecision` per attempt, retries included; only `get_decisions` and a live session's animated runs ask for it.
- **Decided by** Claude while building, by the spec's gate (the owner chose the gate in the design round of 2026-12-08). Worth timing on the owner's quiet PC with the full benchmark, alternating builds, as for #216.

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

- **Checkpoints counted as large as they are.** `checkpoint_bytes` guesses 64 bytes on the heap for each object. On 2,080 objects, checkpoints with a budget of 256 MB took about 590 MB, and with 128 MB about 290 MB (peak memory of a race, 2026-12-29). It stays bounded. Counting right would save that memory and leave fewer checkpoints, so going back would replay further.
- **Searching tables with newer instructions** (2026-12-28, spec issue 447 F1): the same loop written by hand for AVX2, four cells at once, took 8.8 µs instead of 12.5 for 100,000 rows and 82 ns instead of 140 for 1,000, in a throwaway program. It needs `unsafe` code and a check of the processor as it runs. Worth it once a model's run is mostly searches.
- **The least and most of each block of rows** kept beside a table's cells would let a search for a number or a time pass over blocks that can't hold it, 64 times fewer cells to look at where a column is nearly in order, as due times often are. Every change of a cell would have to renew them.
- **An index on further columns of a table** (ADR 0047, spec issue 447, 2026-12-25): a value in any marked column would be found in about 4 ns, as in the row index, rather than by a search of 0.15 µs for 1,000 rows and about 10 µs for 100,000. The cost: every change of a row keeps each index up to date, and deleting a row moves the places of those after it in every index. Entries may repeat there, so it can't be the row index's array as it is. Left at the owner's agreement until a real model searches long tables for each MU.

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
- **Compile a run's code modules once.** The CLI compiles each module twice (the model's description and the list of modules run), about 40 ms each for a 50 KB module in the container. A run in the window or the catalogue could also keep compiled modules between runs (wasmtime's cache or our own), so Reset and each observation start at once. Found 2026-12-15 in the thread "Investigate user code performance".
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
