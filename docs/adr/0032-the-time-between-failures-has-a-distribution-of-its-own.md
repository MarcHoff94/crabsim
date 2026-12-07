# The time between failures has a distribution of its own, exponential by default

A failure profile used to draw the time from a repair to its next failure from the repair time's own kind of distribution, its mean worked out from the availability: Erlang k=2 repairs gave Erlang k=2 times between failures, and a constant repair time gave a constant time between failures. In the owner's stator trial (2026-12-02) an agent gave 53 stations 97% availability and a constant 600 s repair: every station failed for the first time at exactly 19,400 s and then together every 20,000 s, all 8 observations of the experiment gave the same throughput whatever their seeds, and the agent took the result for an optimistic one rather than a wrong one. The owner decided on 2026-12-07, in a design round of two rounds, that the time between failures gets a distribution of its own.

## Decision

- **Exponential by default.** A profile that gives `availability` and no `time_between_failures` draws exponential times between failures, their mean worked out from the availability and the mean repair time as before.
- **A shape,** `"time_between_failures": "exponential"`, `"constant"` or `{"erlang": {"k": n}}`, keeps the availability as the input and sets how the time is spread around that mean. Uniform and normal aren't shapes, since their spread is absolute and means nothing without a mean of their own.
- **Or the whole distribution,** any one a repair time can be, with its mean, in place of `availability`, which then follows from it: its mean over its mean plus the mean repair time, as a machine log's MTBF and MTTR give it. A profile gives one or the other; both, or neither, is a problem.
- **`{"exponential": {"mean": t}}`** is a distribution wherever one is read, repair times included, drawing exactly what an Erlang of one phase with that mean draws.
- **No warning** for objects whose constant times between failures make them fail together: the owner judged it noise, since a constant interval is what someone choosing `"constant"` wants, such as service every 8 hours.

## Consequences

- **Every model with failures gives other results,** the demo included: its Erlang k=2 repairs no longer bring Erlang k=2 times between failures. Results change between versions on purpose; the same seed still gives the same result, and the random-number streams are the same ones.
- **The format version stays 3:** the new field is optional, so every file reads as before and saves as before unless it uses it.
- **The engine:** `FailureProfile` holds `TimeBetweenFailures` (`Exponential`, `Constant`, `Erlang { k }` or `Given(Distribution)`) and draws from it; `Distribution::EXPONENTIAL` is new. Nothing on the per-event path changes: a failure still draws one number when it is scheduled.
- **Everywhere a profile is written or shown takes it:** the model file's reader, writer, checks and schema (`Failures::time_between_failures`, `availability` now optional, `Failures::availability_share`, `RepairTime` renamed `TimeDistribution`), the command language (`add failure … between erlang 3`, `add failure … every 8h repair 2:00`), `syntax failures`, the format document, export and the window's Failures field, with a menu for it beside the repair time's.
