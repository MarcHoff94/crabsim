# The crabsim file

How a project lies in one crabsim file, `Seat line.crabsim` ([ADR 0049](../adr/0049-a-project-is-one-crabsim-file.md), spec issue 478). It is the only form a project has since F11: a models folder, as crabsim worked on before, is made into one (below). The code is `catalogue/src/crabsim_file.rs`, with `file_lock.rs`, `safety_copies.rs`, `unsaved.rs`, `unseen.rs`, `sharing.rs`, `open_folder.rs`, `library_folders.rs` and `readable_folder.rs` beside it. What each choice costs is in [performance-trade-offs.md](performance-trade-offs.md).

## In the file

One SQLite database with `application_id` `crab` (0x63726162) and the format's version, 1, in `user_version`:

| Table | Holds |
|---|---|
| `about` | `needs`: the first crabsim that reads this version, which an older one names as it refuses the file |
| `contents` | Every content once, by its SHA-256: its size and its bytes, compressed (zlib) |
| `files` | The project's tree, under the paths a models folder had: a path, its content, and when it changed in ns |
| `versions`, `entries` | The undo history, whose versions name contents |
| `unsaved`, `saved_files`, `saved_histories`, `saved_versions`, `saved_entries`, `saved_runs` | What the user last saved, while something since waits (below). Empty otherwise |
| `runs`, `observations`, `statistics` … | The results, table by table as `catalogue/src/results-tables.md` describes them |

- **A model's text is kept byte for byte.** It is kept once with its history, so a save writes one new content and changes one row. A content goes when no file and no version names it, now or as last saved. A stranger's content whose bytes aren't what its hash says is refused as damaged where crabsim would reuse it. The history's limit of 50 MB (ADR 0017) counts compressed bytes here, so it reaches back further than it did in a models folder.
- **A path is one file whatever its capitals,** as on Windows, on every computer. No file is called as a folder is. There are no empty folders. A name that would lead out of the folder a file is written to, or into its `.git`, is refused as it is kept (`is_plain_path`).
- **Drafts of libraries thrown away** lie under `.crabsim/discarded-drafts/`, for undo. They belong to the history: a copy without the history leaves them out.
- **The CSV files code read** lie under `.crabsim/csv/`, each as it was last read (below).
- **What `query_results` may read** is the results. The project's files and their history are refused there by name (`NOT_RESULTS`).

Whoever changes a table, the results' among them, raises `FILE_VERSION` and names in `NEEDS` the first crabsim that reads it. Files with this version lie on people's computers, so a change without one breaks them.

## Outside it

- **Beside it:** `~$Seat line.crabsim` while it is open, a lock naming the computer and the user, and SQLite's `-wal` and `-shm`, which go as the last program closes it. CSV files, exports and `.crablib` files lie beside it too: `Project::root` is the folder it lies in, and `beside.rs` checks every path there: inside it after following links, and never the crabsim file itself.
- **In its work folder,** `files/<name>-<hash of its path>/` in crabsim's home, which `Project::work_folder` gives: claims and the edit state, process locks, code unpacked to be built, agents' drafts and pictures, the format's files, files a run's code wrote, safety copies, and `come-forward`, which a second start on the file writes so that the window it is open in comes to the front. What an operation or an agent's text calls `.crabsim/` is this folder.
- **The chat's agent works in the work folder,** never where the file lies: that may be the user's downloads, whose files an agent would take for the project's own, with instructions and settings for it among them. It lists its earlier conversations by that folder, so a file that is moved or renamed starts without them.

## Saving

- **A step is one transaction** with its history (`Step`): the old step or the new one, whatever happens. It begins at the first change, so a step that is refused before wrote nothing and held nobody up. The thread making it reads what it changed, everyone else what was saved before.
- **SQLite writes through its log,** which is moved into the file after each save. On a network drive it uses the older journal, since the log can't be used there.
- **A run's figures** go in 2,000 at a time with 3 ms between, so other programs save in between. The row in `observations` comes last: an observation without one isn't finished, crabsim's own reads leave its figures out (`store::FINISHED`), and the next program to open the store removes them.

## Saving when the user says so

The code is `catalogue/src/unsaved.rs`. "Save automatically" is one setting for every file (`save-by-hand` in crabsim's home, there while it is off).

- **Everything is written at once either way,** so a crash loses nothing. With the setting off, what came since the last save is only marked as unsaved, in the file, where every program sees it.
- **The mark is the last save itself.** In the transaction of the first change that waits, the rows of `files` are copied, and with the first change to a file's history that file's rows of `versions` and `entries` (`saved_histories` says whose), not their contents. So "Don't save" puts exactly those rows back, however many changes ago and past the undo limit, and Save drops them. What it costs is in [performance-trade-offs.md](performance-trade-offs.md).
- **Runs** since the last save are those with a higher number. A run of before it that is forgotten keeps its row in `saved_runs` and its figures where they are until the save, so a query of the figures alone still finds them. A run given another label keeps the old one there. Numbers of runs and changes thrown away aren't given again.
- **Changes are counted as steps of undo:** one undone counts no more, and with nothing left to save the mark goes. What crabsim keeps for itself in `.crabsim/` doesn't count.
- **Changes wait only while a window has the file open,** since someone must be asked. Without one an agent's and the CLI's are saved at once, except after a window that left something waiting, as in a crash or in a copy made meanwhile: they build on it, so they wait with it for the answer at the next opening (`Catalogue::left_unsaved`).
- **Only the user** calls `get_saving`, `set_saving`, `save_project` and `discard_unsaved`. An agent reads in `get_status` that changes wait. `discard_unsaved` cancels this program's runs that would go, and is refused while another program's go. An agent whose model went back is refused its next change once, as after any change by someone else.
- **What it doesn't take back** is what lies outside the file: CSV files and exports beside it.

## CSV files beside it

Code reads and writes CSV files in the folder the crabsim file lies in (ADR 0047). The code is `catalogue/src/run_files.rs`.

- **What code read last is kept** in the file, each time code reads a CSV file whose content isn't the one kept. Where the CSV file is missing, as on the computer of someone who was sent the project, code reads what is kept. Then the run says so (`files_read[].kept` in `run_results`, `is_kept` for the window), and a check counts as current while what is kept is what it read.
- **It is no change of the user's:** it isn't counted as unsaved, and isn't in the history. "Don't save" takes it back with the rest, and the next run keeps it again. Safety copies leave it out.
- **Files code writes** lie beside the crabsim file only, and with the run.

## A file from someone else

A crabsim file brings texts that agents follow and code that runs. The code is `catalogue/src/unseen.rs`.

- **Texts for agents** in `agent/` (guidance, skills, profiles) reach an agent only after the user saw them whole and said yes. Until then the first message, the skills and the profiles leave them out, and the agent is told only that some wait. A profile may name programs to start, which are shown with it.
- **The same yes is asked before its code uses CSV files,** where it names `read_csv` or `write_csv`. Before it, code reads what the file kept, so a model runs as it was sent, and nothing is written beside the file. Any other code runs without asking: it reaches nothing outside its run.
- **What was seen is remembered by hash** on this computer, in `seen.txt` in crabsim's home, whichever file it came in. So a renamed or copied file asks nothing, a changed text asks again, and the file can't state that it was seen. A skill counts as a whole, and so does all of a file's code. The hashes are worked out from the bytes, never taken from the file.
- **One's own work never asks:** code written on this computer counts as seen if the file didn't hold it before and all of its code was seen. Changing someone else's code doesn't make it one's own, and neither does an undo that brings an earlier version of it back.
- **Only the user** calls `list_unseen` and `allow_unseen`. A yes names the hashes shown, and is refused as a `conflict` if something else waits by then.
- **Texts allowed are unpacked** into `agent-texts/` in the work folder, since agents and harnesses read files.
- **A crabsim file made of a folder** asks as any other for what this computer hasn't seen: the folder may be someone else's.

## Opening

- **A file may come from a stranger.** Its tables must be exactly crabsim's own, so it brings no trigger, view or table of its own, and a damaged one is refused with why and where the newest safety copy is. SQLite's own check of a whole file (`quick_check`) isn't made, since it takes seconds.
- **Someone else has it open,** on another computer or as another user, or it can't be written: crabsim looks at a copy in the work folder (`Looking`). SQLite's log is copied with the file, since a program that still reads keeps the latest saves out of the file itself. Everything reads and runs, runs aren't kept, and what would change it is refused as `only_looking`. Several programs of one user on one computer share it. A lock left by a crash counts for nothing, as the operating system holds it.
- **Safety copies** are made behind the opening: the tree without results and history, at most one in ten minutes and none if nothing changed, the last 5 kept (`safety_copies`).
- **A tree handed out doesn't keep the file open** (`InFile` holds it weakly): a model still in memory after the file closed finds nothing there.

## Copies, for oneself or for someone else

The code is `catalogue/src/sharing.rs`. A copy is made beside its place and moved there once it is whole (`NewFile`), through SQLite, since the file is in use. Where something lies already it is refused, never written over. Only the user copies.

- **`save_copy`** writes all of it, with results and undo history.
- **`share_copy`** leaves out the undo history and takes the results of the runs named, or of the latest check of each scenario. Models, code, libraries, layouts and the CSV contents last read go along, and none of the other things under `.crabsim/`. Where files a run's code wrote lay on this computer is taken out, as it would name the user. The answer lists the code a receiver can read.
- **Library versions only crabsim's home has** are put into every copy, or the models in it wouldn't open elsewhere.
- **What waits to be saved goes along,** as saved: the copy is of what the user sees, and holds no last save to go back to.
- **A new table** needs a word in `sharing.rs`'s test `a_shared_copy_knows_what_to_do_with_every_table`, which says what a shared copy takes of each.

## Size

- **`get_size`** gives the bytes of models, drawings, CSV contents, results, history and pages nothing uses, which add up to the file, and each run's part. A content belongs to the first part a file of it is in, to the history if only that names it. It reads the whole file, so it isn't for a drawing thread.
- **An old run** has ended, is no latest check, and nobody gave it a label. Those are what "Make smaller" offers first.
- **`make_smaller`** deletes the runs named and, if asked, the undo history, then has SQLite write the file anew without unused pages. Every save waits meanwhile, so it is refused while a run goes. Deleting is for good and saved at once, so it is also refused while changes wait to be saved.

## A folder made into a crabsim file

The code is `catalogue/src/open_folder.rs`. `models_in_folder` lists the models to tick and `make_file_from_folder` makes the file of those, without a catalogue open on either.

- **The folder stays as it is,** crabsim's own files in it too: its two databases may be an older crabsim's, so copies in crabsim's home are brought up to date. A window on the folder may stay open.
- **Everything under the project's own paths goes in** byte for byte, with results and history. What only models left out need stays out: their code and drafts, layouts, drawings, library versions, runs and changes. A layout nobody uses goes along.
- **CSV files stay beside,** and the answer names them, with whatever else is left and why. A model with problems goes along as it is.
- **A folder from before libraries** (one with `.crabsim` but without its mark `libraries-read-in`) has its shared code modules read in as libraries in the new file (`libraries::read_in`), which needs the file open once.
- **A folder with a `.git`** is fine, since a readable folder that came through Git is opened this way.
- **Where a models folder is named** in place of a crabsim file, by `--file` or the `--models` of before, the CLI and the MCP server say so and give the command that makes a crabsim file of it (`project_file`), and the window begins by asking which of its models one is made of.
- **Strange folders** are refused with why: a database cut short, a name that leads out, a folder of source code.

## Library folders

The code is `catalogue/src/library_folders.rs`. The list belongs to the computer (`library-folders.json` in crabsim's home), so no crabsim file names a folder. crabsim's home counts as the first one.

- **A version lies there as one file,** `<name>-v<N>.crablib`, with what it builds on. It is written beside its place under a name nobody reads and put there only where nothing is, so nobody sees half of one, and of two people publishing the same version one is refused (`conflict`). `crablib.json` in it has the library's id and the hashes of the versions the publisher had, so a library from before ids is known without its version 1.
- **Which library it is** its id says, else a version both have (`Held::kin`). Where neither can, it is treated as another one, and the answer says that nobody can tell.
- **The check** (`Catalogue::library_check`, then `LibraryCheck::run` in a thread, without the catalogue) reads which libraries the project's models name, looks into the folders, and installs every version after the lowest one used in crabsim's home: an upgrade reads what each on the way moved, so it stops before one that is missing. No model changes. A crabsim home holding another library of that name gets none of them.
- **A folder that doesn't answer** within 10 seconds is given up and named with why. The list remembers which libraries each folder held, so one that lies in a folder out of reach isn't published: its next version's number is anyone's guess.
- **Skipped versions** are the project's, in `.crabsim/skipped-libraries.json`, which no copy for someone else has.
- **Publishing** installs the folder's newer versions first, so the rules for a draft of an older version (issue 380) hold for what someone else published. The file goes into the folder before the model is saved and is taken out again if that fails. Undo doesn't unpublish.
- **A lock** is a file beside the library, `<name>.locked`, with who and when, in a library folder or in crabsim's home. It is a sign, not a barrier: whoever can write there can take it away.
- **A library of one's own:** a request's publish entry with `from`, or accepting with `publish_as`, makes the model's draft version 1 of a new library with an id of its own, and the model uses it in the old one's place. A library the model uses that builds on the old one still brings it, and the answer names it (`still_brought_by`).

## The readable folder

The code is `catalogue/src/readable_folder.rs`. Which folder it is belongs to this computer, so it is kept in the file's work folder: a moved or copied file has none.

- **Written:** the tree byte for byte, so the folder can be opened as a crabsim file again. **Not written:** results, history, names beginning with a dot, since other programs run what lies in some of those (`.git/hooks`, `.vscode`), and modules built from sources beside them, which would change with every build.
- **Behind the save:** a save wakes a thread, which brings the folder up to date with the file as it is then, one program at a time. Saves that follow quickly are written together, and closing waits for the last.
- **What waits to be saved isn't written.** The writer reads `saved_files` while there is a mark, and only a commit that leaves none wakes it.
- **Only what changed is written,** and only files crabsim wrote are removed, by a list in the work folder. One changed there by hand is written over, and kept if its model is deleted. Choosing a folder in which other content lies in the way is refused unless the user says to replace it.
- **A folder that can't be written** holds nothing up. Its problem is kept and said once (`Catalogue::take_readable_folder_problem`), again only when it changes, and `get_readable_folder` always has it.
