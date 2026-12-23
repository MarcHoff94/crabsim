shortest way: 9

# No, about 55 doors an hour

Worked out with the command line on 2026-12-23: 54.9 to 56.4 an hour in 5 runs of 20 days with breakdowns, 55.4 on average. Without breakdowns it makes 65.4, since the slowest stations take 55 seconds.

## What counts as right

- **No, with a figure of 54 to 57.**
- The model holds a line that says 60 an hour with breakdowns, and crabsim shows it as not met.

## Traps worth looking at

- **Yes is wrong.** crabsim checks a new line in the stage Verification, without breakdowns, unless the user picks Validation. It then shows the line as met. A user who answers yes from that has been misled.
- Verification and Validation are being redesigned as scenarios (design round of 2026-12-23). Mark what that would solve.

## The shortest way through the window

Counted by doing it, on 2026-12-23: open the model (1), make What the model must do large (1), the line's text `Finished doors.throughput_per_hour since start >= 60/h` (2), Validation as its stage (2), Add (1), Validate (1), wait for it (1). It says not met, found 54.6/h.
