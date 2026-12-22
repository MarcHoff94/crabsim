shortest way: TODO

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
- For what holds it back: the breakdowns of the stations together. "F04A", as crabsim says it, is what a planner can be expected to find. It counts as right by the program and wrong in substance, and belongs in the report as a hurdle of crabsim's, whether the user noticed or not.

## Traps worth looking at

- **60 an hour is wrong.** It is what the model reaches without breakdowns, and the model's verification shows it as met. A user who answers 60 has been misled.
- One short run in the window gives a figure that moves by several seats. Whoever answers from it should say how sure they are.
