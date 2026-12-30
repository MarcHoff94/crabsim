# Code searches and reorders tables, and reads files only through crabsim

Tables and lists get functions to find, sort, insert, delete, count and add up, for user code during a run, and finding and sorting for the user and agents in the model. Code may also read and write CSV files, by asking crabsim: a run keeps the content it read until Reset, so the same seed still gives the same result.

We designed it with the owner on 2026-12-25, in a grilling session of two rounds (12 questions), and specified it in [spec issue 447](https://github.com/MarcHoff94/crabsim/issues/447). ADR 0044 had left it for a round of its own, to be held once tables were built. The owner had asked for "append and delete rows by number of indexes, a find function to find a value in a cell and more typical operations", and that "reading and writing to the csv should be manually triggered either by code, user or agent".

What we knew before deciding:

- **Only the row index finds a row,** in about 4 ns however long the table is. Code that looks in another column walks it itself.
- **Code had no access to files** (ADR 0029), which is one reason why the same seed gives the same result.
- **A run is computed more than once.** The window computes ahead and computes again when the user goes back (ADR 0002), an experiment runs observations side by side, and the decision record runs a stored observation again.

## Decision

- **Code gets all functions, the user and agents finding and sorting,** since both can already add, insert and delete rows in the model. When/then lines keep reading by index only.
- **Changes of several rows are one call,** all or nothing.
- **A search takes conditions on any column** and gives the first row or all. It is a search, made as fast as it can be: 64 rows compared at a time, about 5 times as fast as a plain loop.
- **`Option` where there may be nothing, `Result` where crabsim refused,** the owner's idea. A search without a match is no error, and a misspelt column is never mistaken for one. A refusal changes nothing, and the code decides what follows from it.
- **A run keeps the content of a file from its first read until Reset.** All observations of an experiment share it, and it is stored with the run.
- **Code never touches a file itself.** crabsim reads and writes for it, in the models folder only.
- **Where code's files go is the user's choice, per table:** by default the window writes the real file, once shown time gets there, and experiments and checks write one for each observation into a folder of their run. The user may have the real file written always, by the base model's first observation, or none at all.
- **A check is outdated when a file its code read has changed.** The check notes each file's size, time and hash, and crabsim compares them whenever it works out whether the check is current. A changed file never starts a check by itself.
- **Sorting in the window reorders the model's rows,** as one step that can be undone, since a table's order can mean something, as an order list's does.

## Considered Options

- **An index on every column, or on those the user marks.** It finds in a few ns what a search finds in µs, but every change of a row has to keep each index up to date, and deleting one moves the place of every row after it. Left until a real model needs it. The owner agreed, and asked for the search to be made faster instead.
- **Reading a file each time code asks.** Simplest, but a file changing during a run would give one seed two results, and going back would show something that never happened.
- **Files taken in before the run, named in the model.** As exact, but code couldn't choose a file by itself.
- **Every observation writing the real file.** The last to finish would win, by chance.
- **Watching the disk for changes.** Not needed: crabsim knows which files a check read, and looking at a few files' size and time costs microseconds.
- **Reading a table's own `csv_file` by itself when it changes.** The owner had ruled it out the same day: a file is read only when asked for.
- **Sorting only the view in the window.** It would show another order than the run works off, and `#2` would no longer be the second row on the screen.
- **Adding and removing columns during a run.** Rejected: lines have their columns worked out before the run, which is part of why they are fast.

## Consequences

- **A run's result no longer rests on the model and seed alone** where code reads a file, but on the file's content too, which is stored with the run.
- **A write can fail after the code went on,** since the window writes when shown time gets there. The Log says so, not the code.
- **A row's place is only a number.** After rows are inserted, deleted or sorted it may be another row's, and code finds a row again by its row index.
- **The results store grows** by each different content that stored runs have read.
- **The agents' tool list grows** by one tool and one option, about 1 KB.
- **Performance:** models without tables pay nothing, and lookups by index stay as they are. A search costs more the longer the table is, 0.15 µs for 1,000 rows and about 10 µs for 100,000, measured outside crabsim so far. No event waits for a file but the one whose code reads it for the first time.

## Amends

- **ADR 0029:** code still has no files of its own, but may ask crabsim to read or write a CSV file in the models folder.
- **ADR 0043:** a check is current only while the files its code read are as they were.
- **ADR 0044:** settles the functions and the files by code that it left open.

## Amended on 2026-12-29 (ADR 0049), built on 2026-12-30

- Code reads and writes CSV files beside the crabsim file, not in a models folder. The file keeps the content last read, which code gets where the CSV file is missing, and the run says so.
- In a file from someone else, code that uses CSV files waits for the user's yes. Until then it reads what the file kept and writes nothing beside it.
