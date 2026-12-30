shortest way: 7

# Yes, about 50 seats an hour, and the breakdowns hold it back, not one machine

- **Throughput with breakdowns:** 49.9 seats an hour (the model's own scenario "With breakdowns", 20 runs of 20 days after a day of warm-up, 2026-12-23), or 50.05 with a 95% interval of 49.88 to 50.21 (10 runs of the same length). Above 48, so yes, by about 2 seats.
- **Without breakdowns:** 60 an hour.
- **What holds it back:** the stations are balanced, all at about one seat a minute, so no single one is the cause. crabsim names F04A as the likely bottleneck, its `full_or_interrupted_share` 86.1%, with four others within 1.3 points of it. Making things better shows which it is (10 runs each):

| Changed | Seats an hour |
|---|---|
| nothing | 50.05 |
| both F04 machines 19 s faster | 50.20 |
| all eight double machines faster (F03, F04, T02, T03) | 50.39 |
| half the breakdown time everywhere (98.5% availability) | 54.61 |

## What counts as right

- **Yes, with a figure of 49 to 51.**
- For what holds it back: the breakdowns of the stations together. "F04A" is what crabsim's Results tab names, with the note "Too close to call: F04A and M05 can't be told apart yet". A user who says F04A and passes that doubt on is right as far as crabsim lets them see. One who gives F04A as sure has been misled, which is a hurdle of crabsim's, whether the user noticed or not. The results of a scenario's check, behind Open results, have no such note, but list what is next in line there and on the canvas, T02A and T05 at 85.0% behind F04A's 86.1%.

## Traps worth looking at

- **60 an hour is wrong.** It is what the model reaches without breakdowns. Its scenario "Without breakdowns" runs by itself when the model is opened, so "found 60/h" and "1 of 2 scenarios met" are the first verdict a user sees. One who answers 60 has been misled.
- One short run in the window gives a figure that moves by several seats. Whoever answers from it should say how sure they are.

## The shortest way through the window

Counted by doing it, on 2026-12-23, two ways of the same length, the first done again on 2026-12-24. The model is open from the start since 2026-12-30, when a task became a crabsim file with one model in it, so opening it no longer counts.

- **By the check:** Run "With breakdowns" (1), wait for it, about 35 seconds (4), make What the model must do large (1), Open results at "With breakdowns" (1). The 49.91 stands in the expectation's row before that already. The results show 49.91 seats an hour, 49.74 to 50.08, and F04A at 86.1%, with the next four within 1.3 points.
- **By playing it:** Go to 20d behind the clock (5), the Results tab (1), wait for it (1). It shows 49.2 ± 1.1 seats an hour and F04A, too close to call.

## Seen in the first round

The planner answered right on 2026-12-23, before the model had scenarios. What stood in the way then, and what became of it (on master 93dd961):

- **Fixed:** three bugs around the checks (issues 381, 383 and 384, PR 385).
- **Solved by scenarios** (ADR 0043): Open results leads from a verdict to the results of its run, and the scenarios' names say which check has breakdowns.
- **Solved in part:** a run of one day in Results (46.5) stood beside the check's 49.91, and nothing said why they differ. Playing "With breakdowns" now shows the last check beside the run and says to judge by the check. Playing "The model as it is", which is what Start does unless a scenario is chosen, still shows the run alone.
