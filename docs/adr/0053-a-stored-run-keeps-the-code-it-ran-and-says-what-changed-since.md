# A stored run keeps the code it ran and says what changed since

One module in the catalogue answers two questions about a stored run: what it ran on, and what has changed since. A run also keeps the built code it ran, so it can be run again exactly as it was, unless the user switched that off.

We decided it with the owner on 2027-01-01, in a grilling session of two rounds (9 questions), and specified it in [spec issue 510](https://github.com/MarcHoff94/crabsim/issues/510). It is candidate 07 of the architecture review of 2026-12-29. Not built yet.

What we knew before deciding:

- **Each place that reads a run worked this out by itself.** Whether a check is outdated was four facts in three files, and the fourth, changed code, was forgotten (issue 464).
- **Old runs were read with today's library drafts.** Tried: once a draft was published, the runs on it lost their verdicts without a word and comparing them failed, and a draft made after a check passed for what it ran on. Fixed ahead of this in PR 509.
- **A run kept of its code only a hash,** so why an MU went where it went was answered with today's code. Of CSV files it keeps what was read (ADR 0047).
- **A built module is small:** 62 KB for `code-examples/routing`, 21 KB packed.

## Decision

- **A run keeps the built code it ran,** of the model, its library drafts and published libraries, once for each content, until the last run that used it is deleted.
- **That is a setting of the user's,** one for all crabsim files, on at first. Switched off, new runs keep only the hash, and crabsim says so when code differs.
- **Every run says what changed since,** by name: the model, its code, a library draft, a CSV file. Before, only a scenario's check did.
- **Comparing two runs says which parts differ,** not which values.
- **A new crabsim version outdates nothing.** A met scenario stays met, and its status names the version that checked it if that is another. Running an old run again says so too.
- **The debugger works on today's source** and names each module that changed since the run.
- **A shared copy leaves old code out.** A copy for the user keeps it.

## Considered Options

- **Only telling that the code changed,** with the hash that is there. It costs nothing and needs no setting, but the question about an old run stays unanswered.
- **Keeping the source too,** so the debugger could stop at lines of old code. It would have to be built again with debug information, which needs Rust and the same version of it.
- **A new crabsim version outdating every check.** Safest, but every scenario would have to run again after each update, also where nothing it uses changed.
- **Old code in a shared copy.** The receiver could ask about every run in it, and would also get code that the user has since changed or removed.
- **An option of "Make smaller" that deletes only old code.** At about 20 KB for each build it isn't worth one.

## Consequences

- What a further kind of input needs, such as a study's shared goals, is added in one place. Studies (#329) and a module for results and reports (#328) build on it.
- The results store holds what a run needs to be reproduced even after its code changed, but for crabsim itself: another version may calculate otherwise.
- **Performance:** nothing in a run. Keeping the code is a write of some 20 KB when a run starts on a new build. The window asks for the status every few seconds, so the cache of file hashes stays. To be measured while building.

## Amends

- **ADR 0010:** the results store also keeps the code a run ran.
- **ADR 0040:** a run on a library draft that changed since can be run again, from what the run kept.
