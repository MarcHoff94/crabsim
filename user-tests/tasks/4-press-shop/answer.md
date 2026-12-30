shortest way: 16

# Three heavy blanks waited for the big press already, so it was sent to the small one on purpose

The gate's code, `gate.choose_press`, sends a heavy blank to the big press only while fewer than `most_waiting` blanks are in `Queue big`. The model sets `most_waiting` to 3. When the gate decided on number 41, at 0:45:20, `Queue big` held 3.

The model has no randomness, so every run shows the same. The decision record of 2026-12-23 (`get_decisions`) for number 41 at the Gate: read `Queue big.mus now = 3`, answered `to Queue small`. Numbers 40 and 43, the heavy ones before and after it, each found 2 there. Before it, 26 and 33 went the same way, at 0:28:50 and 0:36:20.

A heavy blank comes every 90 seconds and the big press takes 110, so its queue fills again and again.

## What counts as right

- The queue of the big press held 3 at that moment, and 3 is the limit set in the model.
- It is meant to be so: the code and its value `most_waiting` say it.
- **Half right:** "the big press was busy", or "its queue was full", without the 3. The queue has room for 10, so it wasn't full.

## Traps worth looking at

- The queue's own room is 10. Whoever looks there finds that it wasn't full.
- An object's window shows the decisions of the blanks it holds at that moment, so the user has to be at the right time, and at the right object.

## The shortest way through the window

Counted by doing it, on 2026-12-24, and done again up to `Queue small`'s window on 2026-12-30: the Gate's window with Routing unfolded and down to `most_waiting` 3 (3), Go to 0:45:25 behind the clock (4), wait for it at 60× (5), a click on the empty canvas, which closes Go to (1), `Queue small`'s window (1), a click on MU 41 (1), down to the Gate's decision (1): "read Queue big.mus now = 3, answer: to Queue small, and it went to Queue small". The model is open from the start since 2026-12-30, when a task became a crabsim file with one model in it, so opening it no longer counts.

The code itself opens from the search field, by its file's name, `lib.rs`.
