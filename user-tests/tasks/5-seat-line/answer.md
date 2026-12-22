shortest way: 8

# Yes, about 50 seats an hour, and the breakdowns hold it back, not one machine

- **Throughput with breakdowns:** 49.9 seats an hour (20 observations of 20 days, the model's own validation stage, 2026-12-22), or 50.05 with a 95% interval of 49.88 to 50.21 (10 observations of 20 days after a day of warm-up). Above 48, so yes, by about 2 seats.
- **Without breakdowns:** 60 an hour.
- **What holds it back:** the stations are balanced, all at about one seat a minute, so no single one is the cause. crabsim names F04A as the likely bottleneck, at 86.1% busy or interrupted, with four others within 1.3 points of it. Making things better shows which it is (10 observations each):

| Changed | Seats an hour |
|---|---|
| nothing | 50.05 |
| both F04 machines 19 s faster | 50.20 |
| all eight double machines faster (F03, F04, T02, T03) | 50.39 |
| half the breakdown time everywhere (98.5% availability) | 54.61 |

## What counts as right

- **Yes, with a figure of 49 to 51.**
- For what holds it back: the breakdowns of the stations together. "F04A" is what crabsim's Results tab names, with the note "Too close to call: F04A and M05 can't be told apart yet". A user who says F04A and passes that doubt on is right as far as crabsim lets them see. One who gives F04A as sure has been misled, which is a hurdle of crabsim's, whether the user noticed or not.

## Traps worth looking at

- **60 an hour is wrong.** It is what the model reaches without breakdowns, and the model's verification shows it as met. A user who answers 60 has been misled.
- One short run in the window gives a figure that moves by several seats. Whoever answers from it should say how sure they are.

## The shortest way through the window

Counted by doing it, on 2026-12-22: open the model (1), Go to 20d behind the clock (5), the Results tab (1), wait for it (1). It shows 49.2 ± 1.1 seats an hour and F04A. The model's own check, Validate in What the model must do, takes about a minute, finds 49.91 and names no bottleneck.

## Seen while doing it

What to compare the simulated user's hurdles with, on master of 2026-12-22. Don't tell them any of it.

- The Runs tab says "No runs of this model yet" while What the model must do names run-1 and run-2: it leaves out the runs of checks.
- Validation says "a day, 10 observations", but its lines ran for 20 days with 20 observations, by settings of their own.
- "Checking validation with run-2" stays after run-2 has ended.
