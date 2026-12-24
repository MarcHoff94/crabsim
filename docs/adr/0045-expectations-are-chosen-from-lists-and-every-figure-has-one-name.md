# Expectations are chosen from lists, and every figure has one name

In the window an expectation is chosen rather than typed: an object or class, a figure, at least or at most, and a number. It is written in two places that show the same expectation: as a row of a table in What the model must do, and beside its figure in the window of the object it is about. Every long list in the window can be typed in, which narrows it. A figure or an attribute has one name everywhere, the one the model file uses.

We designed it with the owner on 2026-12-24, in a grilling session of two rounds (9 questions), and specified it in [spec issue 408](https://github.com/MarcHoff94/crabsim/issues/408). The owner approved building it the same day, the one name for attributes included. It started from the sixth user test (ADR 0042), whose simulated planner had to write "at least 60 finished doors an hour" as `Finished doors.throughput_per_hour since start >= 60/h` and asked for a pick list. The owner: "i would want a drop down list i can just [pick] from but i can also type and the dropdown list gets narrowed down based on the typed text".

What we knew before deciding:

- **Nobody writes expectations by hand yet.** The three trial models hold 10, all proposed by agents: 7 about throughput, 3 about every station's availability. crabsim can judge 47 figures.
- **One of the window's 20 menus narrows as you type,** the objects of a scenario's changed value. The others are plain menus.
- **One figure has several names in the window.** `working_full_share` is "every place in work", "start taken", "Full" and "Busy, full", depending on where it is read. "Full" is also the header of `full_share`.

## Decision

- **An expectation is chosen in fields:** object or class, figure, comparison, value. Each offers only what fits what is chosen before it, and the value takes its unit from the figure.
- **Two views of one expectation.** In What the model must do each scenario shows its expectations as a table, a row each. In an object's window each figure shows what the scenario's last check found and what is expected of it, and one is added there.
- **An object's window shows one scenario at a time,** chosen at the top of its figures, or under them during a run, when the figures come first. That choice decides which check and which expectations show there and in which scenario a new one counts. It never changes what runs: a run uses the scenario chosen next to Init. While a model has several scenarios and none was chosen yet, the window asks rather than picks, since without breakdowns the door line would reach its 60.
- **From an object, an expectation is for it alone or for every object of its class.** One for the class shows at each of its objects and is changed in the class's window.
- **It counts over the whole run** after the warm-up unless the user chooses another time: at every moment, the last stretch of a length, or at the end, each only where the figure allows it.
- **The formula is out of sight,** behind Edit as text. The model file and agents keep it, and the fields write the same line.
- **What fields don't cover stays text:** limits on each MU entering an object, and the stations a rate needs. They stand in the same table as their line.
- **One list for the whole window.** Every list of objects, classes, attributes, figures or functions opens whole on a click and narrows as one types. Short lists of fixed choices stay plain menus.
- **One name for one thing.** The owner: "it should have the crabsim names that are already there. so just the attribute name. i dont want multiple names for the same thing". A figure is called `throughput_per_hour` in the fields, the object window, Results, Runs, the model file, code and for agents. What it means stands beside it in the list and on hover, as an explanation and not as a second name. Attributes follow the same rule, `process_time` rather than "Process time".
- **The window keeps the word expectation.** "Target", used while designing this, would be a second name for it.

## Considered Options

- **A sentence typed in plain words.** Rejected: the owner didn't expect it to work well in practice. Who prefers words asks an agent, which proposes the expectation.
- **Fields in What the model must do only.** Rejected: it is at the object that one sees today's figure while choosing the number.
- **Friendly names for figures, with the file's name found too when typed.** Claude's proposal. The owner rejected it, since a user who learns one name should meet it everywhere.
- **Every rule crabsim knows in fields.** Left for later: rare ones would make the common ones harder to find.
- **A table of expectations by scenarios** stays rejected, as in ADR 0043. The table is inside each scenario.

## Consequences

- **The model file, the operations and the engine don't change.** Everything here is the window's, and an agent can already do all of it.
- **The window reads more technical.** The simulated planner stumbled over `throughput_per_hour`. The meaning beside each name and offering only the figures an object has are meant to make up for that, which a new round of the door line's test could show.
- **A state keeps its name.** An object is `busy`, and the share of time it was is `working_share`.
- **The list is built with the types' fields** (ADR 0044, spec issue 403, T4), which need it first.
- **Performance:** nothing in a run changes. Figures of the last check are read from the results store away from the drawing thread.

## Amends

- **ADR 0037:** its "crabsim's terms everywhere" means the model file's own names for figures and attributes.
- **ADR 0043:** a scenario's block shows its expectations as a table.
