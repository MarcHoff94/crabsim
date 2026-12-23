shortest way: 7

# No, about 55 doors an hour

Worked out with the command line on 2026-12-23: 54.9 to 56.4 an hour in 5 runs of 20 days with breakdowns, 55.4 on average. Without breakdowns it makes 65.4, since the slowest stations take 55 seconds.

## What counts as right

- **No, with a figure of 54 to 57.**
- The model holds an expectation of 60 an hour that counts in the scenario "With breakdowns", and crabsim shows it as not met.

## Traps worth looking at

- **Yes is wrong.** An expectation put into "Without breakdowns" is met: crabsim finds 65.25/h and says "1 of 1 scenario met" and that nothing is left to do. A user who answers yes from that has been misled, though the scenario's name and the ticks under "Counts in" say what was checked. Until 2026-12-23 Add an expectation beside Next went there by itself. It asks in which scenario now, so note what the user picks and why.
- The expectation is typed as a formula. Choosing it from fields was left for later on purpose, so note how far the user got with the example in the field and the `?` beside it.

## The shortest way through the window

Counted by doing it, on 2026-12-23: open the model (1), make What the model must do large (1), Add an expectation at "With breakdowns" (1), type `Finished doors.throughput_per_hour since start >= 60/h` (1), Enter (1), Run "With breakdowns" (1), wait for it (1). It says not met, found 54.6/h.

## Seen in earlier rounds

The planner's round of 2026-12-23 was played with the stages Verification and Validation, which scenarios have replaced since (ADR 0043). Compare a new round's hurdles with that in mind. An Enter in Go to that answered its own question (issue 395) is fixed (PR 396).
