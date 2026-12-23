shortest way: 0

# S21 holds the line back, and any shorter time of it helps at once

The model is the stator line of the trial of 2026-12-02 with one thing changed for this task: S21 takes 1:12 instead of 1:00. Every other step of the line needs a part a minute at most, so S21 is the one clear bottleneck. Its requests and expectations are taken out.

Worked out with the command line on 2026-12-23, 8 runs of 20 days each:

| Changed | Stators an hour | Lowest to highest run |
|---|---|---|
| nothing | 46.8 | 46.6 to 46.9 |
| S21 at 1:06 | 50.6 | 50.3 to 50.9 |
| S21 at 1:00 | 51.9 | 51.5 to 52.4 |
| S21 never fails | 48.2 | 48.0 to 48.3 |
| S12A, S12B and S12C at 2:30 instead of 3:00 | 46.8 | 46.6 to 46.9 |
| S35 at 7:00 instead of 8:00 | 46.8 | 46.6 to 46.9 |

**By hand:** 3600 / 72 = 50 an hour without breakdowns, and 97% of that is 48.5. Its neighbours' breakdowns take the rest.

## What counts as right

- **S21,** because it works or is down more than any other (97%), or because it takes longest for a part once side-by-side machines and machines for several parts are counted.
- **A figure of 46 to 48 before,** and a clear rise after: about 50.6 with 1:06, about 51.9 with 1:00.
- A reason why it isn't luck: longer runs, several runs, or the intervals crabsim gives.

## Traps worth looking at

- **S12 and S35 look slower.** S12 takes 3 minutes but stands three times side by side, and S35 takes 8 minutes for 8 parts at once. Improving either changes nothing.
- The line needs hours to fill, with a lead time of about 7 hours. A run of one shift shows far too little, before and after.
- One day before against one day after can differ by luck.
