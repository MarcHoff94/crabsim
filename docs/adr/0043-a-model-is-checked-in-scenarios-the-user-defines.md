# A model is checked in scenarios the user defines

A model's expectations are checked in **scenarios** the user defines, instead of in fixed stages. A scenario says under which conditions the model runs: how long, after what warm-up, how many times, and which values differ from the model's, such as breakdowns off or every Station 10% faster. Each expectation names the scenarios it counts in and gets a verdict in each. What were the verification and validation stages become two ordinary scenarios, "Without breakdowns" and "With breakdowns". The words draft, verified and validated go, and the window says "2 of 3 scenarios met".

We decided it with the owner on 2026-12-23, in a grilling session of three rounds (17 questions), and specified it in [spec issue 386](https://github.com/MarcHoff94/crabsim/issues/386). It started from the owner's idea after the first round of user tests (ADR 0042): "giving the user here more freedom. he can define a set of runs and then select what expectations must be met for each run and under what conditions."

What we knew before deciding:

- **The lines already described scenarios, unseen.** In all three trial models with expectations, the battery, stator and seat lines, agents gave every line a length of its own, and the lines of each model always fell into the same two groups.
- **"Validation" was never a validation.** In those models it held targets, such as `>= 48/h`, never a figure from a real line, so "validated" would have claimed what nobody had checked.
- **The first simulated planner** couldn't tell which check had breakdowns, didn't find the results behind a check, and saw 46.5 seats an hour in Results beside the check's 49.91 with nothing explaining the difference.

## Decision

- **A scenario** has a name, a length, a warm-up, a number of runs, and rows of **changed values**. The settings belong to the scenario alone: an expectation no longer has a length, warm-up or number of runs of its own.
- **A changed value** says which objects, which attribute and which value. It holds only in the scenario, and the model stays as it is.
  - **Objects** are named one by one, by class, or both, with exceptions: `Production station except M05`. A class reaches every object of it, also those with a value of their own. In the seat line 20 of 28 stations have their own process time, so changing the class's value wouldn't reach them. The word `every` isn't written, though expectations keep it, where it stands against `mean`.
  - **Values** are fixed, such as `94%`, or relative, such as `-10%`, which each object applies to its own value.
  - **Breakdowns off** is a row like any other, for all objects or some.
  - When two rows change the same value of the same object, the lower one holds.
  - Only values change. Adding or removing objects, connections or paths makes another design, which is a variant's or a candidate's work (ADR 0039).
- **An expectation counts in one or more scenarios,** written once, with a verdict for each.
- **No stages.** crabsim says how many scenarios are met, and for each its verdict and whether it was checked since the model last changed. An expectation from the real line still shows its source and tolerance.
- **A scenario runs by itself or not,** by a switch: when the window opens the model, when an agent releases it and before an experiment, as verification did. On by default for a scenario where nothing is random, which needs one run, and off for the others.
- **Agents propose scenarios, as they propose expectations.** Adding, changing or removing one goes through a request the user answers, since an agent that could turn breakdowns off, or add runs until a result happens to pass, would choose its own goal. It runs the agreed ones whenever it wants.
- **An undecided verdict** says about how many runs would decide it, with a button for the user that sets the scenario to that number and runs it. An agent proposes the change.
- **An experiment may use one scenario:** its settings and values hold for every variant, and that scenario's expectations judge them. Without one, an experiment gives figures and no verdicts, because "59.9 an hour" only means something without breakdowns.
- **A scenario plays on the canvas,** chosen next to Init, the model as it is being the default. Results says what is being looked at, "With breakdowns, one run, 1 day so far", and shows the scenario's last check beside it.
- **In the window,** What the model must do shows a block for each scenario: its verdict, its conditions, a way to open its results, Run, its changed values and its expectations. A row's objects are typed with suggestions or taken from the canvas's selection.
- **Existing models are converted.** Verification becomes "Without breakdowns" and validation "With breakdowns", a stage whose lines had several settings becoming one scenario for each. What was agreed stays agreed, and each scenario needs one new run. A new model starts with the same two scenarios, empty.

## Considered Options

- **Keeping verified and validated, with each scenario belonging to a stage.** Rejected: the words promised a comparison with the real line that wasn't made, and with free scenarios the order of stages means little.
- **The third fixed stage, "goal",** settled on 2026-12-17 and never built (ADR 0030, ADR 0039). Replaced: it was one more example of a scenario.
- **Only breakdowns, length, warm-up and number of runs as conditions.** Simpler, but "a bad month" or "10% more orders" couldn't be said.
- **Setting a class's value as `set` does in the model.** Rejected: it misses every object with a value of its own, without saying so.
- **Switching the whole window into a scenario,** where every value changed belongs to it. Rejected: it is easy to forget the mode and change the model instead.
- **A table of expectations by scenarios.** Too wide with more than a few scenarios.
- **Letting an agent raise the number of runs without asking,** since more runs seem to make a verdict only surer. Rejected: running until it passes is a way to pass by luck.
- **Waiting for tables and lists in crabsim** to configure the rows with, which the owner wants and which gets a design round of its own next. Only the look of the rows depends on it, not what a row means, so scenarios are built with simple rows first.

## Consequences

- **The model file becomes format version 4:** a top-level `scenarios`, each expectation naming its `scenarios`, and `stages`, `stage` and an expectation's own settings gone. Version 3 is read and converted, and saved as version 4 on its next change.
- **A row names classes and objects apart in the file,** since an instance may have its class's name, as `Source` and `Drain` do in the demo.
- **A run never knows of scenarios.** crabsim builds the scenario's model, the model with its values changed, and runs that. The engine doesn't change, nothing is added per event, and the results store keeps the model that ran, so whatever reads a stored run works as before.
- **The warning about a target at the validation stage (issue 229) goes** with the stage.
- **Studies (ADR 0039, spec issue 329)** hold scenarios where they planned stage settings, shared by all candidates. Scenarios are built first, for single models.
- **Performance:** a scenario that runs by itself costs what verification costs today. One with breakdowns costs its runs each time it is switched to do so, which is why that is off by default.

## Amended on 2026-12-23, in the design round on types (ADR 0044)

The changed values get the look of a table: a row for each object or class, a column for each attribute, and exceptions unfolding under their class. A row may also give an object another table, such as a Source its December orders. What a row means stays as this ADR says.

## Amended on 2026-12-25 (ADR 0047)

A check is current only while the CSV files its code read are as they were, too. A changed file marks it outdated and never starts a check by itself.

## Amended on 2026-12-28: MU classes and the user's own attributes

Marcus decided that a scenario may also give a Source another MU class and change the attributes the user declared on a class. A Source works off orders or makes MUs of one class, so of `orders` and `mu_class` the later row takes the other's place. Chosen while building: a table's and a list's rows don't change in a scenario, as single cells of a table don't, and neither do MU classes' own values, which the MU class given to the Source brings along. The name of an attribute no class declares is a problem of the scenario, not of the file.
