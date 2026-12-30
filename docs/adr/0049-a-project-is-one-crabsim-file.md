# A project is one crabsim file

A **crabsim file**, such as `Seat line.crabsim`, is one SQLite file that holds everything a project needs: its models as readable text, their code, the library versions they use, layouts with their CAD drawings, results and undo history. It is what a person works in, double-clicks and sends to someone else, and one window works on one file. It replaces the models folder. crabsim itself comes to customers as an installer that needs no admin rights.

We decided it with the owner on 2026-12-29, in a grilling session of five rounds (25 questions), and specified it in [spec issue 478](https://github.com/MarcHoff94/crabsim/issues/478). The owner's question was "what a crabsim file actually is and how we ship it later for the end customer to have the best and easiest solution".

What we knew before deciding:

- **A model file alone arrives incomplete.** Its code, libraries, layout and results lie beside it in the models folder.
- **The end customer is two people:** the planner who builds models, and whoever gets a finished model to open, watch and read. Both use the same crabsim, so there is no viewer to build.
- **Audacity made the same move** in version 3, from a project file with a data folder to [one database file](https://manual.audacityteam.org/man/updating_from_audacity_2.x_to_audacity_3.html), because users lost parts of their projects.
- **Several programs work on one project at once:** the window, an agent's `crabsim-mcp` and the CLI are separate processes.

One save of a 3.4 MB model beside 200 MB of other data, flushed to the disk, median, in a cloud container:

| Format | One save | A second process |
|---|---|---|
| SQLite | 10 ms | works |
| Zip, rewritten whole | 167 ms (10 ms with the model alone) | needs a lock of our own |
| redb 5 | 2 ms | refused |
| LMDB | 2 ms | not tried; its lock is a second file beside it |
| DuckDB | 83 ms | refused |
| One JSON text, with only 20 MB beside | 100 ms | needs a lock of our own |

## Decision

### The file

- **One file, always.** It is the working form, not only a package to send. Inside, it keeps the tree a models folder has: model texts, code, libraries, layouts. A model's text stays the JSON it is today, kept once, with its history, and compressed (the owner, 2026-12-29, after the trial on Windows), and is still changed only through operations (ADR 0011).
- **In it:** one or several models with code, scenarios and expectations, the library versions they use, layouts with drawings, results, undo history, the project's own texts for agents, and macros. **Not in it:** chats, settings, installed libraries, claims and what crabsim unpacks to build code. Those stay in crabsim's home.
- **One window opens one file.** crabsim starts with the recent files and New. Another file, such as one a customer sent back, opens in a second window. Nothing is merged between files.
- **Saving at once is a setting,** on at first, one for all files. Switched off, changes by the user and by agents, and runs, count as unsaved until the user saves. Closing asks, naming how many changes and runs would be lost, and a crash loses none. With no window open, an agent's changes are always saved.
- **Share a copy** leaves out the undo history and asks which results go along, the latest check of each scenario ticked. The receiver can read the code.
- **An older crabsim refuses a newer file,** saying which version it needs. A newer one opens every older file and converts it at the first change, after keeping a copy.
- **A damaged file** can be opened from a safety copy of its models, which crabsim keeps on the PC each time a file is opened.

### Around the file

- **Git gets a readable folder.** Git can store the file but shows no differences in it. An option per file, off at first, writes the readable texts to a folder at each save, which the user commits. A folder can be opened as a new crabsim file, which is also how today's models folders come over, untouched themselves.
- **CSV files lie beside the crabsim file,** so they can be changed in Excel. The file keeps the content last read, for a PC where the CSV is missing, and crabsim says when it uses that.
- **A file open on another PC** is shown with who has it open, and can be looked at or worked on as a copy. Files in OneDrive and on company drives are allowed.
- **Texts for agents in someone else's file wait for the user's yes.** A first message, skills and profiles could tell the receiver's agent what to do. Code needs no such yes: it runs in its sandbox (ADR 0029) and is built without build scripts.

### Libraries

- **The file always holds the library versions its models use.** Libraries also live on their own in **library folders,** set once per PC, such as one on the company drive. A file names a library by its name, a hidden id and its version, never by a path.
- **crabsim looks for newer versions in the background** when a file opens, and offers them. Nothing changes until the user says yes, and "Skip this version" ends the question.
- **A library changed in a file is a library draft** (ADR 0040), published back to its library folder by the user.
- **A published version never changes.** Publishing adds a new file for the next version. A library can be locked: crabsim then refuses to publish to it and offers "Publish as my own library". That prevents accidents, and real protection is the folder's write rights.

### Shipping

- **An installer for Windows,** for the user alone, without admin rights, which makes `.crabsim` files open with a double-click. It holds crabsim and an example file. Node.js and Rust are fetched when first needed, after asking, as today: Claude's agent, about 420 MB, has to be fetched anyway, so bundling Node.js (38 MB) as issue 201 planned saves little.
- **crabsim becomes open source.** The licence is open. The repository stays public.
- **Anthropic is asked** before the first release whether users may sign in with their own Claude subscription (ADR 0031).

## Considered Options

- **Working in a folder and packing one file to send,** the first recommendation. Models stay plain text on the disk, but there are two forms to explain, and a folder can lose parts. The owner prefers one file, and the readable folder for Git remains as an option.
- **A zip,** as Word and others use. Any archive program opens it, but it is rewritten whole at each save, which results make slow, and several processes would need a lock of our own. It would only suit a file without results and history.
- **redb and DuckDB** refuse a second process, and LMDB keeps a second file.
- **A path for each library, stored in the file,** the owner's first idea. The path doesn't exist on a customer's PC and shows them the folder names.
- **Installed libraries only, passed on as `.crablib` files by hand.** Simplest, but nobody hears of a new version.
- **Always saving at once.** Simpler, but people used to Excel expect to close without saving.
- **Copying models between files.** Dropped for a second window.
- **The Microsoft Store.** Free, and without a warning when installing, but the owner wants an installer.
- **Hiding code from the receiver,** and passwords on libraries. Not in the first version.

## Consequences

- **Performance:** nothing in a run changes. A save of a 3.4 MB model takes 10 ms on the owner's Windows PC, against 33 ms today. With the texts uncompressed, once in the file and once in the history, it took 48 ms, and 58 to 77 ms on GitHub's Windows machine, where the owner's limit was 50 ms. The numbers are in `docs/design/performance-trade-offs.md`.
- **SQLite writes through its log (WAL).** With its older journal, a save waited 1.8 s for a 2 s query, and 7 ms with WAL. While a file is open a second file lies beside it, so crabsim moves its content into the crabsim file after each save, and it goes when the last program closes the file. On a network drive WAL can't be used, and saves may wait for queries there.
- **A step is saved whole.** A model with its library drafts and code is one transaction, which closes the gap ADR 0048 left between the swaps of two files.
- **Other tools can't read or search a model directly.** Agents already use crabsim's operations. The CLI still runs a plain model text without a file, for scripts and tests.
- **Files grow** with results and history. The undo limit stays (ADR 0017), runs stay until deleted, and crabsim shows the size and offers "Make smaller".
- **The first release shows Windows' warning** for unknown programs. The [SignPath Foundation](https://signpath.org/terms) signs open-source programs for free once they are released.

## Amends

- **ADR 0010 and ADR 0017:** results and history move from databases in `.crabsim/` into the crabsim file.
- **ADR 0011 and ADR 0013:** what the user and agents work on is a crabsim file, not a models folder. Claims work as before.
- **ADR 0031:** Node.js isn't bundled with an installer.
- **ADR 0039:** a study is a folder inside a crabsim file.
- **ADR 0040:** library versions are copied into the crabsim file, and library folders join crabsim's home as places libraries live.
- **ADR 0046:** layouts and their drawings lie in the crabsim file.
- **ADR 0047:** code reads and writes CSV files beside the crabsim file.
- **ADR 0048:** its module stays the one way in, and saves a step as one transaction instead of swapping files.

## Built on 2026-12-30

All of spec issue 478 but the first release is built. How it works is in `docs/design/crabsim-file.md`. What building it added to the decisions above, for the owner to overrule:

- **Code from someone else also waits for a yes before it uses CSV files,** since the folder the file lies in may be Downloads. Any other code runs at once, as decided.
- **Saving a crabsim file, throwing unsaved changes away, copying, sharing and shrinking it, and choosing its readable folder are the user's alone,** never an agent's. Like claims, this is a deliberate exception to ADR 0007.
- **Nothing is adopted from outside any more** (ADR 0011).
- **The models folder is gone from the operations.** crabsim makes a crabsim file of one and leaves the folder as it is.

## Amended on 2026-12-30: texts for agents in the file

Until now a crabsim file had texts for agents only if it was made from a folder with them. Decided in the design round on skills and agents (ADR 0035's amendment of the same day, [spec issue 501](https://github.com/MarcHoff94/crabsim/issues/501), not built yet):

- **A skill, agent file or profile goes into the file only when the user puts it there,** from the agent folder. Copying in whatever was used, as with library versions, was rejected: a company's know-how could reach a customer unnoticed. "Share a copy" names what goes along.
- **It is changed in the folder, with the user's own editor,** and updated in the file when the user says so. The file's copy counts until then. crabsim gets no text editor.
