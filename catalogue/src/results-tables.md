# The results store's tables

`query_results` runs one read-only SQL query (SQLite) on the results store, which holds every run's settings and results, by agents and people alike: at most 1,000 rows and 5 seconds. These are its tables, each a `## ` section, then the statistics and the functions. Shares are 0 to 1 and times in seconds.

Example: `SELECT object, AVG(value) FROM statistics WHERE run = 'run-3' AND statistic = 'blocked_share' GROUP BY object HAVING AVG(value) > 0.3`

## runs

One row per run.

- `number`: the run's number, from 1
- `id` TEXT: `'run-'` and its number, such as `'run-3'`, which the other tables' `run` hold
- `model_path`
- `model_text`: the canonical model file the run used
- `model_hash`: SHA-256 of `model_text`, so equal hashes mean the same model
- `seed` TEXT
- `length_s`, `warm_up_s`, `observations`
- `label`
- `source`: `'mcp'` or `'cli'`
- `crabsim_version`
- `started` and `finished`: UTC ISO 8601
- `state`: `queued`, `running`, `done`, `failed`, `cancelled` or `interrupted`
- `process`: the lock id of the crabsim process that ran it
- `crabsim_build`: the git commit crabsim was built from
- `agent`: such as `'agent-3 (claude-code)'` or `'the user'`
- `deterministic`: 1 for a run without randomness, no object failing
- `scenario`: the scenario it ran (ADR 0043), by its name then; NULL for an experiment without one
- `scenario_text`: that scenario as the model file wrote it, as JSON, its changed values included, which `model_text` holds applied already
- `base_hash`: for a run of a scenario, the hash of the model it was made from, as `model_hash` is for the others
- `stage`: `'verification'` or `'validation'` for a check from before scenarios, NULL for every other run
- `check_number`: the number of the check it is, its own `number`; NULL for an experiment. A check of a stage had one run for each of the stage's settings, all with the first one's number
- `checked_change`: the number of the newest change in the model file's history it checked
- `expectations`: a JSON list of the ids of the expectations it judged, `[]` for an experiment without a scenario, NULL for all, in a run from before scenarios
- `experiment`: for a run of an experiment with variants (start_run's `variants`), the id of its base run, the base's own included; NULL otherwise
- `variant`: for a variant, its commands as JSON, `{"commands": "..."}`, and for one started before variants took commands only its `changes` too; its `label` is the variant's
- `quick`: 1 for a quick run (start_run's `quick`), of a model not validated since its last change; never a scenario's check

## observations

One row per observation of a run, written once all its figures are: figures of an observation without a row here are still being stored.

- `run`, `number` from 1
- `seed` TEXT: the observation's own seed
- `events`, `wall_time_s`
- `error`, `error_time_s`: simulated seconds

## statistics

One row per figure of an observation that ran to its end.

- `run`, `observation`
- `object`: the instance's name, or for an MU class's figures the class's
- `class`: the instance's class, or for an MU class's figures the class's name too
- `built_in_class`: `Source`, `Station`, `Buffer`, `Drain`, `Conveyor` or `CrossConveyor`, or `MU` for an MU class's figures
- `statistic`: its name, see "Statistics" below
- `value` REAL

## expectation_values

One row per expectation and subject of an observation that ran to its end, the model's expectations as `model_text` holds them.

- `run`, `observation`
- `expectation`: its id
- `object`: the instance, NULL for the model or a class's mean
- `value` REAL: in the figure's own unit, a share 0 to 1, times in seconds, a state 1 when in it and 0 otherwise, NULL where it had none

## violations

The first moment each limit with `always` was broken in an observation.

- `run`, `observation`, `expectation`
- `time_s`: simulated seconds since Init
- `object`
- `mu`: the MU's id
- `value`
- `class` and `step`: for a limit on which MUs an object takes, the MU's class and its current step as it entered, `'none'` without one, NULL otherwise

## findings

crabsim's own notes on an observation, never verdicts (ADR 0030): a gridlock, objects stuck for good in a cycle at its end, each blocked by the next, all full and none interrupted.

- `run`, `observation`
- `kind`: `'gridlock'`
- `objects`: the objects in the cycle as a JSON list of names, each waiting for the next and the last for the first
- `mus`: the MUs they held as a JSON list of ids, as get_decisions takes them
- `began_s`: simulated seconds since Init when it began, the last time an MU moved into or out of them or one finished its work

## histograms

How long each Buffer or Conveyor held each number of MUs, one row per bar with any time.

- `run`, `observation`, `object`
- `from_mus`, `to_mus`: NULL for a last bar that takes everything from `from_mus`
- `time_s`

The bars are 1 MU wide or, with more MUs, a wider power of 2, unless the model sets `histogram_bar_width`.

## failure_profiles

One row per failure profile that can fail, of an observation that ran to its end. The object's own `failed_share` and `failures` count every profile together.

- `run`, `observation`, `object`
- `profile`: the failure profile's name
- `failures`: how many began
- `failed_s`: how long it failed, in seconds
- `time_basis`: `simulation`, `working` or `processing`, what counts down to its failures
- `availability`: achieved on its own time basis, 0 to 1, NULL when nothing counted

## code_modules

The code modules a run's hooks ran (ADR 0029), one row each.

- `run`, `module`: its name in `code/`, or a library's name for its module
- `hash`: SHA-256 of its `.wasm`, so equal hashes mean the same code

## run_libraries

The library versions a run's model used (ADR 0040), one row each, those it named and those they build on.

- `run`, `library`: the library's name
- `version`: the version it used
- `needed_by`: the library that builds on it, NULL for one the model names itself
- `draft_file`: for a run on the model's draft of the library, the draft's `library.json` as it ran, else NULL
- `draft_hash`: for a run on a draft, a hash of the draft's files as they ran, else NULL: its results are a draft's

## performance

How fast each observation ran, apart from its results: one row with `part` `'engine'`, and one with `part` `'code'` for each hook function at each object it ran at. get_performance sums it up.

- `run`, `observation`, `part`
- `function`: `<module>.<function>`, NULL for the engine
- `object`: the instance whose hook it is, NULL for the engine and the model's own hooks and timers
- `events`, `simulated_s`: the engine's events and the simulated seconds reached, warm-up included
- `calls`, `fuel`: the code's calls and the WebAssembly instructions they ran, the same on every machine, 0 for code run natively
- `wall_time_s`: the code's calls with the actions they made, and for the engine the observation's wall time less its code's

## log_lines

The lines the model's code logged, for a run started with `code_log`: the first 10,000 of each observation, then one line from `crabsim` saying how many more there were.

- `run`, `observation`
- `time_s`: simulated seconds since Init
- `object`: the instance whose hook logged it, NULL for the model's own hooks and timers
- `function`: `<module>.<function>`
- `module_hash`: SHA-256 of the module, as `code_modules` has it
- `message`

## files_read

The CSV files a run's code read with `read_csv` (ADR 0047), one row each: every observation of a run reads the same.

- `run`, `file`: its path from the crabsim file's folder
- `hash`: SHA-256 of what it held, NULL where there was no such file, it couldn't be read, or crabsim kept no content of it
- `size`: in bytes
- `modified_ns`: when it had last been changed, in nanoseconds since 1970. NULL beside a `hash` where the run read what the crabsim file had kept of it, not the file beside it
- `error`: why it couldn't be read, else NULL

## file_contents

What files that code read held, once for each content, for as long as a run that read it is kept.

- `hash`: as `files_read` has it
- `content`: its bytes; `CAST(content AS TEXT)` reads them as text

## files_written

The CSV files each observation's code wrote with `write_csv`, one row each, with the last writing's.

- `run`, `observation`, `file`: as the code names it
- `path`: where it was written, the file itself or one of the observation's own in crabsim's folder for the project, from the crabsim file's folder or absolute
- `size`: in bytes
- `time_s`: simulated seconds since Init when it was last written
- `error`: why it couldn't be written, else NULL

## Statistics

The names in `statistics.statistic`:

- `mus_in`, `mus_out`
- `working_share`, `blocked_share`, `idle_share`, `receiving_share` (a place reserved for an MU a conveyor or a Station unloading is handing over), `failed_share`, `paused_share`: each 0 to 1 of the time measured after the warm-up
- for a Station with a load or unload time, `loading_share` and `unloading_share`, 0 to 1 of the time measured
- for a Station with a capacity above 1 or a Conveyor, `working_full_share`, `working_not_full_share` and `working_partly_blocked_share`: the three parts of `working_share`. For a Conveyor: moving MUs with its start taken so that no MU could enter, moving with room at its start, and moving while the MU at its end waits for a successor
- `failures`, `availability` (0 to 1)
- for Drains, `throughput_per_hour` and `mean_lead_time_s`
- for Buffers and Conveyors, `mean_mus`, `min_mus` (the fewest held for any time), `max_mus` and `median_mus` (weighted by time, the fewest MUs of the histogram bar holding it)
- for Buffers with a limit, `full_share`
- for Conveyors, `mean_length_taken_share` and `max_length_taken_share` (the whole lengths of the MUs on it, over its length, from 0 to 1) and `mean_crossing_time_s` and `max_crossing_time_s` (from an MU's booking point crossing its start to crossing its end, the longest including the MU on it longest)
- for Stations that worked on MUs with a work plan or a detour, `mus_on_plan` (worked on for their plan's step or their detour) and `mus_off_plan` (on their way somewhere else, which shows routing mistakes)
- for IndexingTables, `mean_cycle_time_s` (from one indexing's end to the next's) and `mean_dwell_time_s` (the part of it standing before the indexing)
- for MU classes, in a model that carries or with an expectation about one: `mus` (at the end), `mean_mus` and `max_mus`, a class's MUs in the run, carried ones and its derived classes' included, and for a class of carriers `empty_share` (0 to 1 of the time, its carriers carrying nothing)
- for CrossConveyors, `switching_share` (an MU standing at its centre to turn, or the release time after one, part of `working_share`) and `mus_out_front`, `mus_out_back`, `mus_out_left` and `mus_out_right` (MUs out of each side that had any)

## Functions

Besides SQLite's own functions, such as `avg`, `min`, `max` and `count`, there are `sqrt`, `power`, `ln`, `exp` and `log10`, for example to work out a standard deviation.
