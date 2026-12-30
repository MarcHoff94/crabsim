# The crabsim file

How a project lies in one crabsim file, `Seat line.crabsim` ([ADR 0049](../adr/0049-a-project-is-one-crabsim-file.md), spec issue 478). The code is `catalogue/src/crabsim_file.rs`, with `file_lock.rs` and `safety_copies.rs` beside it. What each choice costs is in [performance-trade-offs.md](performance-trade-offs.md).

## In the file

One SQLite database with `application_id` `crab` (0x63726162) and the format's version, 1, in `user_version`:

| Table | Holds |
|---|---|
| `about` | `needs`: the first crabsim that reads this version, which an older one names as it refuses the file |
| `contents` | Every content once, by its SHA-256: its size and its bytes, compressed (zlib) |
| `files` | The tree a models folder has, under the same paths: a path, its content, and when it changed in ns |
| `versions`, `entries` | The undo history, whose versions name contents |
| `runs`, `observations`, `statistics` … | The results, table by table as in a models folder's `results.sqlite` (`catalogue/src/results-tables.md`) |

- **A model's text is byte for byte what the models folder has.** It is kept once with its history, so a save writes one new content and changes one row. A content goes when neither a file nor a version names it. The history's limit of 50 MB (ADR 0017) counts compressed bytes here, so it reaches back further than in a models folder.
- **A path is one file whatever its capitals,** as on Windows, on every computer. No file is called as a folder is. There are no empty folders.
- **Drafts of libraries thrown away** lie under `.crabsim/discarded-drafts/`, for undo. They belong to the history: a copy without the history leaves them out.
- **What `query_results` may read** is the results. The project's files and their history are refused there by name (`NOT_RESULTS`).

Whoever changes a table, the results' among them, raises `FILE_VERSION`. Until spec 478's steps F4 to F8 are merged the format may change without one.

## Outside it

- **Beside it:** `~$Seat line.crabsim` while it is open, a lock naming the computer and the user, and SQLite's `-wal` and `-shm`, which go as the last program closes it. CSV files, exports and `.crablib` files lie beside it too: `ModelsFolder::root` is the folder it lies in.
- **In its work folder,** `files/<name>-<hash of its path>/` in crabsim's home, which `ModelsFolder::crabsim_folder` gives: claims and the edit state, process locks, code unpacked to be built, agents' drafts and pictures, the format's files, files a run's code wrote, and safety copies. What an operation or an agent's text calls `.crabsim/` is this folder.

## Saving

- **A step is one transaction** with its history (`Step`): the old step or the new one, whatever happens. It begins at the first change, so a step that is refused before wrote nothing and held nobody up. The thread making it reads what it changed, everyone else what was saved before.
- **SQLite writes through its log,** which is moved into the file after each save. On a network drive it uses the older journal, since the log can't be used there.
- **A run's figures** go in 2,000 at a time with 3 ms between, so other programs save in between. The row in `observations` comes last: an observation without one isn't finished, crabsim's own reads leave its figures out (`store::FINISHED`), and the next program to open the store removes them.

## Opening

- **A file may come from a stranger.** Its tables must be exactly crabsim's own, so it brings no trigger, view or table of its own, and a damaged one is refused with why and where the newest safety copy is. SQLite's own check of a whole file (`quick_check`) isn't made, since it takes seconds.
- **Someone else has it open,** on another computer or as another user, or it can't be written: crabsim looks at a copy in the work folder (`Looking`). Everything reads and runs, runs aren't kept, and what would change it is refused as `only_looking`. Several programs of one user on one computer share it as they share a models folder. A lock left by a crash counts for nothing, as the operating system holds it.
- **Safety copies** are made behind the opening: the tree without results and history, at most one in ten minutes and none if nothing changed, the last 5 kept (`safety_copies`).
- **A tree handed out doesn't keep the file open** (`InFile` holds it weakly): a model still in memory after the file closed finds nothing there.
