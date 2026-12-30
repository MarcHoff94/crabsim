# One module saves every file with an undo history

One module in the catalogue opens a file for a change, checks what would be saved and saves it: model files, a model's library drafts, layouts and a model's own code. It writes all files of a step or none, and each file is always whole, the old one or the new one. The operations keep what they change and how they word it.

We decided it with the owner on 2026-12-29, in a grilling session of two rounds (11 questions), after an architecture review of the whole codebase, and specified it in [spec issue 475](https://github.com/MarcHoff94/crabsim/issues/475). The owner chose it first of ten candidates, and would rather have larger refactors now than when crabsim is bigger.

What we knew before deciding:

- **Ten functions write a model or layout file,** and each orders the claim, the loading, the checks, the writing and the history by itself. The check of layout rules had to be put into 7 files (d34c673).
- **The copies went wrong.** Using a library loaded the model without its library drafts, and an undo that failed halfway left the file and its history apart. Both were fixed the same day (PR 470), each in its own copy.
- **A file could be cut short,** since it was written in place. Tried: `adopt_model` and then undo bring the last saved text back.
- **Studies will bring one more kind of file** (ADR 0039), which would have been the eleventh copy.

## Decision

- **One way in for all four kinds of files,** each kind with its own checks. Results, settings and published libraries stay outside. A study's `study.json` joins when studies are built, and nothing is built for it before.
- **Nothing else changes** for the user or agents: every check and message stays as it is, but for the points below.
- **A file is written beside its place and swapped in.** If one file of a step can't be written, those already swapped go back.
- **Another program holding the file** makes crabsim try again for up to a second, never on the drawing thread. Then the save is refused, naming the reason, and everything stays as it was.
- **A step that can't be kept in the undo history is still saved** (ADR 0017), but the answer and the window say that it can't be undone. Before, only the log did.
- **`adopt_model` keeps accepting a value of the wrong type,** from agents too, and lists it. This is deliberate: see below.
- **A step belongs to one model,** with its library drafts and code. No step changes several models.
- **Saving is tested on Windows too,** on GitHub, since swapping a file that is open behaves differently there.

## Considered Options

- **Only sharing the writing,** as an earlier check of an outside review advised. It keeps files whole, but not the next forgotten check or the next wrong way of loading.
- **Refusing agents a wrong type in `adopt_model`,** as every other way in does. Recommended first and dropped when the owner asked how it would work: crabsim can't keep an agent's own tools from the file, and a refused file can't be changed through crabsim, so an agent without file tools would be stuck. Adopted, the model doesn't run until the value is right, and the agent can mend it with crabsim's operations.
- **Repairing a step at the next start,** for crabsim being stopped between the swaps of two files, such as a model and its library draft. Each file is whole then, but they may not fit each other. Left out as very unlikely.
- **Writing into the file when it can't be swapped.** It would work more often on Windows, and could cut the file short again.
- **One step over several models.** Undo would have to know about histories of several files that others may have changed since.

## Consequences

- A new check, or a new kind of file, is added in one place, and the exceptions stand in one table.
- **Performance:** nothing in a run. Writing 3.4 MB took under 2 ms in the cloud container, in place, swapped, and swapped with a flush to the disk alike.
- If a model with all that belongs to it becomes one packed file later, which a round of its own is to look at, this module is the place that changes.

## Amends

- **ADR 0017:** a history that can't be written still never fails a saved change, but crabsim now says that the step can't be undone.

## Amended on 2026-12-29 (ADR 0049), built on 2026-12-30

- This module saves a step as one transaction in the crabsim file, instead of swapping files. A step is there whole or not at all, also when crabsim is stopped in the middle, which the considered option of repairing a step was about.
- `adopt_model` is gone, and with it the one operation that saved a value of the wrong type: nothing but crabsim changes a model. A models folder made into a crabsim file may still bring such a value, and an agent can mend it.
