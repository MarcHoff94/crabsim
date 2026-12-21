# Modelling-language specialist's memory

## Direction

Marcus's. Agents propose changes in a PR or reply, and never edit this section themselves.

- Models are readable text that a person and an agent both write. Names are chosen for what agents understand, over industry words: an Indexing table has "places", not "stations" (round on #256).
- A Station must not become a super-object for users and agents: new behaviour gets an object type of its own (carriers round, 2026-12-10).
- crabsim is material flow, not geometry: a carrier's capacity is a number of MUs, and its layout only arranges the drawing (carriers round, 2026-12-11).
- Checks belong in expectations that the user agrees on, rather than in more warnings (carriers round, 2026-12-11). Wrong modelling, such as a gridlock, is noted, not prevented.

## Decisions

- Agents model to expectations the user agrees on, proposing them as requests (ADR 0030 as amended).
- Model files are their own crate, and the engine never reads a file (ADR 0009). Connections are a list of their own (ADR 0014). A model refines a built-in class under its name (ADR 0015).

## Lessons

- Every example in `syntax` is read by crabsim's own readers in a test, so the examples can't drift from the grammar.
- A decision record's readout is worded in the same form as the line that read it (`mu.load.<class> = 3`, a figure in its unit), so an agent matches what it reads to what it wrote. A value whose type the engine doesn't keep (an MU attribute's bool, time or text, as f64) is worded by its declared type once the model file gives it (review of spec issue 235 PR 2, 2026-12-14).
- A user-named field read after a prefix (`mu.<attribute>`, later `entering_mu.<attribute>`) must not take a name that prefix already reads (`load`, `class`, `step`, `orientation`, `lead_time_s`): refuse them all when the names first enter the file, not when the second reader arrives. A text value is checked against the texts that attribute can hold, since a misspelt one silently never matches (review of spec issue 235 PR 3, 2026-12-14).
- A new kind of subject for an expectation line (an MU class, spec issue 235 PR 3b) must also go through `Check::renamed`, whose class/instance split keys on `every`/`mean` and so misses a class written bare, and through `expectation_problems` for every figure it can't have a value for (`empty_share` of a class with no carrier), so a rename or a misfit is caught at once, not as a verdict error after a run. A rename test that writes a line about the renamed thing also finds the other places the file names it as a value (an Assembly's `main`/`parts`/`unload` `class` was missed in PR 3): ask for one with every new reference to a class (review of spec issue 235 PR 3b, 2026-12-14).
- A user-named slot that takes any word (`entering_mu.<attribute>`) swallows every misread that used to get a pointed message (`clas`, `lead_time`, `mus always`): when the name isn't declared, say what the slot reads and suggest over the built-in reads and the declared names together. A class name after a dot (`load.<class>`) must read to the comparison, as rules' `mu.load.<class>` does, since class names may hold spaces and a rename would otherwise write a line the reader refuses: try a spaced name through the CLI (review of spec issue 235 PR 3c, 2026-12-14). The names a slot refuses as it reads (there, every figure name: `state`, `count`, `mus`) and the names refused when an attribute is declared (`RESERVED`) must be one list, or a declared attribute can't be read and is refused with a message that names attributes as allowed (second look at PR 3c).
- Code outside `model/` that asks what a line's subject is (the agreeing guard's `same_check`, `renewed`, readers by `object`) must allow for every kind: a line with one subject is about an instance only where the model has one by that name, otherwise about an MU class; `every`, `mean` and "needed" lines are about a class of objects; and a rename reaches the names a line lists too (`entering_mu.class = Part`), not only its subject. Compare lines with `Check::renamed`, never by assuming the subject's kind: issue 319 locked a file for good when `Part.mus now = 5` was taken for a line on an instance (2026-12-15).
- A new attribute that calls code must reach every hand-written place that lists attributes or kinds: the format table, `syntax`, the catalogue's and window's tests that list an object's attributes in order (buffer, conveyor, edit_model, ui building and attributes), and the debugger's call output. A `when` entry reuses the rules' readers (`comparison`, `attribute_value`), so it inherits their checks, such as a text the model never gives being refused (observers, ADR 0038, 2026-12-15).
- Before a doc says a new reserved character "joins" others, check what today's reader refuses in each kind of name: class and instance names refuse only an empty name and spaces at the ends, and `:` is the catalogue's rule for module and folder names. When one name can mean two things, such as kept library versions, reserve the character that tells them apart together with the first, or existing files break twice (review of ADR 0040, 2026-12-21).
