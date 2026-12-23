shortest way: 39

# About 35.6 parts an hour, and the polisher works 40% of the time

Worked out with the command line on 2026-12-23 over 30 days: 35.6 an hour, polisher 40.0% working. With another spread of the repair time (Erlang with k 1 rather than 2) 35.4 and 40.0%, and with every repair 10 minutes long, which the window offers first, 35.6 to 35.9 and 40.0%.

**By hand:** the mill makes 40 an hour, 36 with 90% availability. After a repair it now and then has two housings in a row and waits for the polisher, which costs the rest. 12 housings an hour times 2 minutes is 24 minutes, so 40%.

## What counts as right

- **35 to 37 an hour,** and **39% to 41%.**

## Wrong answers, and what they come from

| Parts an hour | Polisher | What went wrong |
|---|---|---|
| 40 | 40% | the mill doesn't break down |
| 36 | 60% | nothing says which part goes where, so the mill sends every second part to the polisher |
| 27 | 90% | covers are polished as well |
| 33.7 | 40% | the mill has a second failure profile, see below |

**The second is the worst:** the parts an hour look right, and crabsim says nothing.

## The shortest way through the window

Counted by doing it, on 2026-12-23: open the model (1), Libraries (1), a Station dragged onto the canvas (1), its two connections dragged (2), the Mill's window made large (2), its two routing rules (7), its failure profile with 90% and 10 minutes (9), close it (1), the new Station's window with 2 minutes (8), Go to 30d behind the clock (5), the Results tab and down to the shares of time (2).

## Seen while doing it

What to compare the simulated user's hurdles with, on master of 2026-12-23. Don't tell them any of it.

- **A second failure profile nobody asked for.** Type the repair time and click Apply: leaving the field already applies it, the buttons move down, and the click lands on Add a profile. The mill then has "Failures 2" with 95% and one minute as well, saved at once, and makes 33.7 an hour.
- Add a failure profile without applying it, then apply the routing: the profile is gone without a word.
