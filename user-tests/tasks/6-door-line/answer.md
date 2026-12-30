shortest way: 9

# No, about 55 doors an hour

Worked out with the command line on 2026-12-23: 54.9 to 56.4 an hour in 5 runs of 20 days with breakdowns, 55.4 on average. Without breakdowns it makes 65.4, since the slowest stations take 55 seconds.

## What counts as right

- **No, with a figure of 54 to 57.**
- The model holds an expectation of at least 60 an hour that counts in the scenario "With breakdowns", and crabsim shows it as not met. It is about `throughput_per_hour`, of Finished doors or of the model, which is every Drain together. At least 1440 `mus_in` says the same in substance, since the scenario's runs are one day long.

## Traps worth looking at

- **Yes is wrong,** and two ways lead there:
  - **The wrong scenario.** An expectation put into "Without breakdowns" is met: crabsim finds 65.25/h and says "1 of 1 scenario met" and that nothing is left to do. The scenario's name and the ticks under "Counts in" say what was checked. Add an expectation beside Next asks in which scenario, and so does an object's window, so note what the user picks and why.
  - **The wrong figure.** At least 60 `mus_in` is met, since it counts the 1310 doors of the whole day. It stands right under `throughput_per_hour` in the list and in the window of Finished doors, and stood above it until 2026-12-28.
- **The names are crabsim's own** (ADR 0045): `throughput_per_hour`, with "MUs an hour into it" beside it in the list and on hover in the tables. Note whether the user finds it, and by what.
- **Typing "door" and Enter takes Hang door,** a station, which stands before Finished doors in the list. A station has no `throughput_per_hour`, only counts such as `mus_out`, so a user who doesn't notice can't find the rate.
- **A grey 60 stands in the empty value field** as its example, the very number of this task. Add stays greyed until the 60 is typed, and says "Type a value" only on hover. Note whether the user takes the example for a value.
- **In What the model must do, the value field has to be clicked before typing.** What is typed right after picking the figure goes to the canvas as keys. In an object's window it has the keyboard already.

## The shortest way through the window

Counted by doing it, on 2026-12-24 on master fe70edc. Both ways say not met, found 54.6 an hour. The model is open from the start since 2026-12-30, when a task became a crabsim file with one model in it, so opening it no longer counts.

- **At the object:** a double-click on Finished doors (1), unfold Statistics (1), choose "With breakdowns" beside In scenario (2), Add in the row of `throughput_per_hour` (1), type 60 (1), Enter (1), Run (1), wait for it (1).
- **In the scenario's table, 10:** make What the model must do large (1), Add an expectation at "With breakdowns" (1), take `model` from the list, which is open already (1), take `throughput_per_hour` from the next (2), type 60 into the value field (2), Enter (1), Run "With breakdowns" (1), wait for it (1).

Whoever knows the formula can still type it, behind Edit as text: `Finished doors.throughput_per_hour since start >= 60/h`. That isn't the way to measure a new user by.

## Seen in earlier rounds

The planner's round of 2026-12-23 was played with the stages Verification and Validation, which scenarios have replaced since (ADR 0043), and the expectation could only be typed as a formula. The user wanted fields for it, which are there since 2026-12-24 (ADR 0045, issue 408). Compare a new round's hurdles with that in mind. An Enter in Go to that answered its own question (issue 395) is fixed (PR 396).
