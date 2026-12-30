shortest way: 42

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
| 33.7 | 40% | the mill has a second failure profile, 95% and one minute, which is what Add a profile offers |

**The second is the worst:** the parts an hour look right, and crabsim says nothing.

## The shortest way through the window

Counted by doing it, on 2026-12-24: Libraries (1), a Station dragged onto the canvas (1), its two connections dragged (2), the Mill's window made large (2), its failure profile with 90% and 10 minutes (9), its routing by part, Cover to Packing and Housing to the new Station, each picked from a list (11), close it (1), the new Station's window with 2 minutes (8), Go to 30d behind the clock (5), the Results tab and down to the shares of time (2). It shows a `throughput_per_hour` of 35.6 ± 0.4 and a `working_share` of 40.0%. The model is open from the start since 2026-12-30, when a task became a crabsim file with one model in it, so opening it no longer counts.

## Seen in earlier rounds

Fixed since, so a user who meets one of these again has found something new:

- Apply went away when a field was left, and a click aimed at it could save a second failure profile (issue 389, PR 393). Done again on master 93dd961: Apply stays, greyed out, and one profile is saved.
- A failure profile not yet applied was lost when the routing was applied (issue 390, PR 393).
- Why a rule was refused stood out of sight below Apply (issue 394, PR 396).
- Which part goes where had to be typed as a rule, where the user of 2026-12-23 gave up. Rules under `distribution` offers a list of parts and one of objects now (PR 414). Typing the two rules instead, under Edit as text, is still possible.
