# Every value has a type, and tables are objects

Every value in crabsim has a **type** from one shared list: built-in attributes, the user's own attributes, parameters of code, a scenario's changed values and the columns of tables. The types are the same in the window, for agents and in user code. A value of the wrong type is refused at once. **Tables** and **lists** are types too, and objects the user places on the canvas and opens.

We decided it with the owner on 2026-12-23, in a grilling session of four rounds (20 questions), with two corrections of the owner's on 2026-12-24, and specified it in [spec issue 403](https://github.com/MarcHoff94/crabsim/issues/403). It started as a round on tables and lists, to configure things such as a scenario's changed values (ADR 0043). After its first questions the owner widened it: "Every attribute would have a defined type and it can only be that. [...] internally in rust we have that anyway and i think having a type system for the user and agents would be helpful aswell".

What we knew before deciding:

- **crabsim had three lists of types,** for MU attributes, for the parameters of code and for observers. The 48 built-in attributes had none by name: `get_attributes` gave a value and where it comes from, not what it has to be.
- **A value of the wrong type was saved:** an agent's `process_time: true` made the model invalid until someone validated it.
- **A function didn't say what it gives back,** so one that gives nothing could be a distribution, and the object silently used its default.
- **In the third user test** routing one kind of part took about 25 actions, because the rule had to be typed. The simulated user asked for "a table or a dropdown".

## Decision

- **The types:**
  - data: `Int`, `Float`, `Bool`, `String`, `Enum`
  - measures: `Time`, `Length`, `Speed`, `Share`, `Angle`
  - pointers into the model: `Object`, `Class`, `Function`, the first two narrowed to a class where only that fits
  - collections: `List`, `Table`
- **An enum** is a fixed list of words. crabsim has its own, such as an object's state or a Station's start, and users define theirs.
- **Measures are types of their own,** so a speed can't stand where a length belongs, and a share is written `97%` everywhere.
- **The type says what comes out, not how it is given.** A process time is always a `Time`, given as a fixed value, as when/then lines, by a function or by a table. Each attribute says which of these it allows, and a function may give a value wherever lines may.
- **A wrong type is refused and nothing is saved,** since no later step makes `true` a time. A value of the right type that doesn't fit yet, such as an object that doesn't exist, is saved and reported as a problem, so agents can still build a model in steps (ADR 0041).
- **A function is named by module and function,** `sorting.by_part`, as before. The root is the model, as for class paths: a module of the model's own code, or a library's. A function's type says what it takes and gives back, and only those that fit are offered and accepted.
- **Objects have attributes of the user's own,** as MUs do, declared on a class with a type and a starting value. Lines, code and tables read them, and code changes them during a run.
- **The window shows each type** as a small label, with a field that fits it. Agents get the type with the value.
- **A table is an object.** `Table` and `List` are built-in classes. The user drags one onto the canvas, where it has an icon, and a double-click opens it. It inherits from its class, columns and rows separately and each as a whole. An attribute of the user's own may also hold a table.
- **A cell is read by column, then row:** `Cycle times[this, mu.class]`. Columns and rows have an index, so a cell is found without searching. The owner calls this performance critical: it should be as fast as it can be made.
- **A cell may hold a list or a table,** to any depth. A column has one type, so the tables in it all have the same columns.
- **Code may change a table during a run.** Reset takes that back while the table's `reset_to_default` is true, its default. Set to false, every change is permanent: it is saved to the model and stays until the user puts the table back.
- **A change by hand** is a change to the model and stays: it cuts inheritance. The user can put a table back to its class's rows at any time, by hand or by code, when their use case needs it.
- **Data gets in** by typing, by pasting from Excel or by an operation. It is always kept in the model file. A CSV file is read into a table, or written from one, only when the user, an agent or code asks for it, never by itself. The table notes the file's name, so that the next time takes one click. (Changed on 2026-12-25: a long table was to stay in a CSV file read whenever the model was loaded. The owner wants both to be triggered by hand.)
- **A Source may work off an order list,** a table of which product, how many and from when.
- **A scenario's changed values look like a table,** a row for each object or class and a column for each attribute, with exceptions unfolding under their class. What a row means stays as ADR 0043 says. A scenario may give an object another table.

## Considered Options

- **Tables only as the look of crabsim's own settings.** What the round started from. But times by product and order lists are data the model reads, and both uses need the same rows and columns.
- **A table as a named thing beside the classes,** proposed first. The owner chose an object on the canvas, which is found, opened, derived and inherited as everything else is, and is how Plant Simulation does it.
- **`Text`, `Choice` and `State` as names.** The owner prefers `String`. A choice is what programmers call an enum, and a state is one of crabsim's own.
- **One `Float` for every measure, its unit only shown.** Fewer types, but nothing stops a speed given as a length, and a share stays `0.97` in one place and `97%` in another.
- **Saving a wrong type and reporting it,** as ADR 0041 did for everything. Rejected for wrong types alone.
- **A function named by its file's path.** Rejected: moving the function to another file would break every model naming it, and names are unique in a module.
- **Row, then column,** as most programming languages have it. Excel and Plant Simulation put the column first, and the owner chose that.
- **Reset always taking back what code wrote,** proposed so that the same seed gives the same result. The owner wants the choice per table, "because sometimes a user might want that". Taking it back is the default.
- **Changes that stay only for the next run in the window,** Claude's first reading of that choice. The owner: "if the user sets reset_to_default = false every change made is permanent. We must give the user the fliexibility to reset when he needs it according to his use case."
- **Inheriting single cells.** Rejected: nobody would see where a value comes from.

## Consequences

- **A run may change the model it ran,** which the user switches on per table. The same model and seed still give the same result, but after such a run the model is another one: its scenarios need checking again, and the next run begins with other data.
- **Runs outside the window write nothing back.** Headless runs, experiments and scenarios begin with the tables the model has, the permanent changes included. Their observations run side by side, so none of them could be the one that counts.
- **More functions for tables and lists,** such as finding a value in the cells, were left for a design round of their own once the first version was built: ADR 0047.
- **Not everything on the canvas handles MUs any more.** A table has no connections, no MUs and no statistics, so what walks over all objects has to leave it out.
- **The model file becomes format version 5.** Older ones are read and converted.
- **The code interface gains an addition:** a function declares what it gives back. Modules built before still run.
- **The engine holds the one definition of the types,** since every crate builds on it and it depends on none (ADR 0009).
- **Performance:** types are checked as a model is loaded or changed, at no cost during a run. A table looked up by the MU's class is worked out as the run is built. A function giving a process time costs one call per MU at the objects that use it. A table that code fills grows with the simulated length, up to a limit the user can raise.
- **Setup times and a shift calendar** can be designed as readers of tables, each in a round of its own.

## Amends

- **ADR 0029:** a function may give a value, not only act or choose a successor, and declares what it gives back.
- **ADR 0036:** the user's own attributes, so far on MUs only, are on objects too, with all types that are a single value.
- **ADR 0041:** a wrong type is refused rather than saved as a problem.
- **ADR 0043:** the look of changed values, and a row that gives an object another table.
