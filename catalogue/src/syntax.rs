//! The form of each kind of line or value crabsim reads, with examples (spec issue 172's PR 3,
//! ADR 0030): what an agent needs to write one, short, rather than the whole model file format.
//! Every example is one crabsim's own readers accept as written (`catalogue/tests/syntax.rs`).

use crate::error::OperationError;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<Syntax>()]
}

// A kind of line or value crabsim reads. Its meanings are plain comments, since doc comments
// make schemars write each kind as a schema of its own, in the tool list every agent carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SyntaxKind {
    // An expectation, such as `every Press.working_share since start >= 60%`.
    Expectation,
    // A limit on each MU entering an object, such as `Weld 1.entering_mu.class = Frame`.
    EnteringMu,
    // An object's distribution as when/then rules.
    DistributionRules,
    // A Station's process time by MU, as when/then lines.
    ProcessTimeRules,
    // An object's failure profiles.
    Failures,
    // An MU class's work plan.
    WorkPlan,
    // A length of time, in a model file's values and in lines.
    Time,
    // An observer's `when`.
    OnChange,
    // A scenario, with its rows of changed values.
    Scenario,
    // The types values have, an MU attribute's and enums among them.
    Types,
    // A layout's hall: walls, pillars, areas kept clear.
    Hall,
    // An expectation about the model itself, such as `model.curves = 0`.
    LayoutRule,
    // A Table's or List's attributes, and the lookup that reads a cell.
    Table,
}

impl SyntaxKind {
    pub fn name(self) -> &'static str {
        match self {
            SyntaxKind::Expectation => "expectation",
            SyntaxKind::EnteringMu => "entering_mu",
            SyntaxKind::DistributionRules => "distribution_rules",
            SyntaxKind::ProcessTimeRules => "process_time_rules",
            SyntaxKind::Failures => "failures",
            SyntaxKind::WorkPlan => "work_plan",
            SyntaxKind::Time => "time",
            SyntaxKind::OnChange => "on_change",
            SyntaxKind::Scenario => "scenario",
            SyntaxKind::Types => "types",
            SyntaxKind::Hall => "hall",
            SyntaxKind::LayoutRule => "layout_rule",
            SyntaxKind::Table => "table",
        }
    }

    /// The kind whose form the value at `pointer` in a model file is written in, if any: what a
    /// refusal names, so an agent asks for that form.
    pub(crate) fn at(pointer: &str) -> Option<SyntaxKind> {
        let line = pointer.ends_with("/text") && (pointer.starts_with("/expectations/") || pointer.contains("/drafts/"));
        let scenario = pointer.starts_with("/scenarios/") || pointer.starts_with("/requests/") && pointer.contains("/scenarios/");
        Some(if line {
            SyntaxKind::Expectation
        } else if pointer.starts_with("/hall") {
            SyntaxKind::Hall
        } else if scenario {
            SyntaxKind::Scenario
        } else if ["/attributes/rows", "/attributes/columns", "/attributes/row_index", "/attributes/value_type", "/attributes/orders", "/process_time/table"].iter().any(|part| pointer.contains(part)) {
            SyntaxKind::Table
        } else if pointer.contains("/distribution/rules") {
            SyntaxKind::DistributionRules
        } else if pointer.contains("/process_time/rules") {
            SyntaxKind::ProcessTimeRules
        } else if pointer.contains("/on_change") {
            // Before the others: a row's key is an attribute's name, which may hold their words.
            SyntaxKind::OnChange
        } else if pointer.contains("/attributes/failures") {
            SyntaxKind::Failures
        } else if pointer.ends_with("/attributes/work_plan") || pointer.contains("/work_plan/") || pointer.ends_with("/mu_values/work_plan") {
            SyntaxKind::WorkPlan
        } else if ["/interval", "/process_time", "/load_time", "/unload_time", "/index_time", "/dwelling_time", "/switch_time", "/release_time", "/turn_time"].iter().any(|end| pointer.ends_with(end)) {
            SyntaxKind::Time
        } else if pointer.starts_with("/enums") || pointer.contains("/own_attributes") || pointer.contains("/mu_attributes") || pointer.contains("/mu_values") {
            SyntaxKind::Types
        } else if let Some((_, name)) = pointer.rsplit_once("/attributes/")
            && !name.contains('/')
            && crabsim_model::Attribute::ALL.iter().all(|attribute| attribute.name() != name)
        {
            // A value of an attribute of the user's own, or of one no class declares.
            SyntaxKind::Types
        } else {
            return None;
        })
    }
}

/// What a refusal of a model with these problems adds, naming the kinds the operation `syntax`
/// gives the form of: empty if none of them is about a line or value it covers.
pub(crate) fn hint(pointers: &[&str]) -> String {
    let mut kinds: Vec<SyntaxKind> = Vec::new();
    for kind in pointers.iter().filter_map(|pointer| SyntaxKind::at(pointer)) {
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if kinds.is_empty() {
        return String::new();
    }
    let named: Vec<String> = kinds.iter().map(|kind| format!("`{}`", kind.name())).collect();
    format!("; the operation syntax gives the form with examples, with `kind` {}", named.join(" or "))
}

pub struct Syntax;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SyntaxInput {
    /// `on_change` is an observer's `when`, `types` the types attributes' values have, enums among
    /// them, `hall` a layout's walls, pillars and areas kept clear, `layout_rule` an expectation
    /// about the model itself, such as no curves, `table` a table or list and reading its cells.
    pub kind: SyntaxKind,
}

/// A line or value as it is written, and what it means.
#[derive(Serialize, JsonSchema)]
pub struct Example {
    /// Exactly as written: a line as its `text`, or a value as JSON.
    pub text: String,
    pub means: String,
}

#[derive(Serialize, JsonSchema)]
pub struct SyntaxOutput {
    pub kind: SyntaxKind,
    /// What it is and where it is written.
    pub what: String,
    /// Its form, `<…>` for what is filled in and `[…]` for what may be left out.
    pub form: String,
    pub examples: Vec<Example>,
    /// The rules of the form, a sentence each.
    pub notes: Vec<String>,
}

fn example(text: &str, means: &str) -> Example {
    Example { text: text.to_string(), means: means.to_string() }
}

fn notes(notes: &[&str]) -> Vec<String> {
    notes.iter().map(|note| note.to_string()).collect()
}

/// The form of `kind`, with its examples.
pub fn syntax_of(kind: SyntaxKind) -> SyntaxOutput {
    let (what, form, examples, notes) = match kind {
        SyntaxKind::Expectation => (
            "An expectation: one line crabsim judges in each scenario it counts in, the `text` of a model file's `expectations` or of a request's `drafts` (add_request), with its `id`, the `scenarios` it counts in by name, at least one, `assumptions` and `source`.",
            "[every|mean] <instance, class, model or MU class>.<figure> <scope> <comparison> <value> [± <tolerance>]",
            vec![
                example("every Press.working_share since start >= 60%", "each instance of the class Press is busy at least 60% of the time since statistics began, after the warm-up"),
                example("mean Press.working_share last 8h >= 75%", "the Presses' mean busy share over the run's last 8 hours is at least 75%"),
                example("model.throughput_per_hour since start >= 400/h", "every Drain together takes in at least 400 MUs an hour"),
                example("Buffer X.mus always <= 20", "the instance Buffer X never holds more than 20 MUs"),
                example("Press B.state now = busy", "Press B is busy at the run's end"),
                example("every Press.tool_wear now <= 80%", "each Press ends the run with its `tool_wear`, a Share its class declares as an attribute of the user's own, at 80% at most"),
                example("Pallet.empty_share since start <= 30%", "the MU class Pallet's carriers carry nothing at most 30% of the time; an MU class also has mus, mean_mus and max_mus, its MUs in the run"),
                example("model.mean_lead_time_s last 8h <= 2h", "MUs reaching a Drain in the last 8 hours took 2 hours on average at most"),
                example("Drain.throughput_per_hour since start = 4100/d ± 3%", "a reference figure from the real line: met once the 95% interval lies within 3% of 4100 a day"),
                example("Weld.count = needed for 60/h, 30% Frame ± 2%", "the Stations of class Weld pass 60 MUs an hour, 30% of them Frames, and there are exactly as many as that needs; not met either when the mix entering them drifts more than 2 points from the line's"),
            ],
            notes(&[
                "The subject is an instance by its name, a class with `every` (each of its instances meets it) or `mean` (their mean), `model`, its Drains together, which has throughput_per_hour, mean_lead_time_s and lead_time_s, or an MU class, its MUs in the run, carried ones included: mus now or always, mean_mus, max_mus and empty_share since start. A name may hold spaces and dots.",
                "The figure is one list_figures gives, one the subject's built-in class has: a Drain has no working_full_share. Or it is an attribute of the user's own that the subject's class declares (kind `types`), read `now` alone and compared by its type: a Bool, a String, an enum's word or an Object with = or != only.",
                "The scope is `since start` (since statistics began, after the warm-up), `now` (at the run's end), `last <time>` (the stretch before the end, such as `last 1h`) or `always`, an upper limit at every moment, `<=` or `<`, as on `mus`; `mean` takes no `always`.",
                "The comparison is >=, <=, >, <, = or !=; a state takes only = or !=.",
                "The value has its unit: a share as a percentage (`60%`), a rate (`4000/h`, `70/min`, `96000/d`), a time (`300s`, `30min`, `2h`, `1:30`, or a bare number of seconds, saved as `300s`; kind `time`), MUs and counts plainly (`20`), a state by its name (busy, holding, blocked, idle, receiving, loading, unloading, failed, stopped or paused). A bare number for a share or a rate is refused.",
                "A tolerance follows an `=` value after `±` (or `+-`, `+/-`), for a reference figure measured on the real line, with its `source`: in the figure's unit, or a percentage of the value for a figure not in shares.",
                "A line about each MU entering an object, its class, step, orientation or lead time, has a form of its own: kind `entering_mu`. So has one about the model itself, which needs no run and counts in no scenario, such as `model.curves = 0`: kind `layout_rule`.",
                "A needed line, `<class>.count = needed for <rate>[, <share> <MU class>]... [± <points>%]`, sizes a class of Stations: needed is the rate times the mix's mean process time (the class's time lines on class, a work plan step's own time first) divided by capacity, rounded up, failures not counted; the share left over is the other MU classes reaching them. A run counts the classes entering them, and the line isn't met when a share drifts from the line's by more than the tolerance, 5 points by default. query_model's `mix` works out the mix the model sends there without a run.",
                "A line that doesn't read is refused saying at which character, and saved in its canonical form once it reads.",
            ]),
        ),
        SyntaxKind::Scenario => (
            "A scenario (ADR 0043): the conditions a model is checked under, named by the expectations that count in it. An entry of a model file's `scenarios`, proposed in a request's `scenarios` (add_request, add_draft), or added and changed by the user (add_scenario, set_scenario). Its changed values hold in the scenario alone: the model stays as it is.",
            "{\"name\": \"<name>\"[, \"length\": \"<time>\"][, \"warm_up\": \"<time>\"][, \"observations\": <1 to 10000>][, \"runs_by_itself\": <true or false>][, \"changes\": [{\"all\": true, or \"objects\": [<names>] and \"classes\": [<names>][, \"except\": {\"objects\": [<names>], \"classes\": [<names>]}], \"attribute\": \"<attribute>\"[, \"profile\": \"<failure profile>\"], \"value\": <value>}, …]]}",
            vec![
                example("{\"name\": \"Without breakdowns\", \"length\": \"30d\", \"warm_up\": \"1d\", \"changes\": [{\"all\": true, \"attribute\": \"breakdowns\", \"value\": \"off\"}]}", "30 days after a day of warm-up with nothing breaking down, so one run says it all"),
                example("{\"name\": \"With breakdowns\", \"length\": \"30d\", \"observations\": 20}", "the model as it is, in 20 runs"),
                example("{\"name\": \"A bad month\", \"length\": \"30d\", \"changes\": [{\"classes\": [\"Press\"], \"except\": {\"objects\": [\"Press B\"]}, \"attribute\": \"availability\", \"value\": \"94%\"}]}", "every object of the class Press but Press B is available 94% of the time"),
                example("{\"name\": \"Faster belts\", \"changes\": [{\"classes\": [\"Conveyor\"], \"attribute\": \"speed\", \"value\": \"+10%\"}, {\"objects\": [\"Press B\"], \"attribute\": \"process_time\", \"value\": \"45s\"}]}", "every conveyor runs 10% faster than its own speed, and Press B takes 45 s"),
                example("{\"name\": \"December\", \"length\": \"31d\", \"changes\": [{\"objects\": [\"In\"], \"attribute\": \"orders\", \"value\": \"Orders December\"}]}", "the Source In works off the order list Orders December instead of what it makes in the model"),
                example("{\"name\": \"Worn tools\", \"changes\": [{\"classes\": [\"Press\"], \"attribute\": \"tool_wear\", \"value\": \"60%\"}, {\"objects\": [\"In\"], \"attribute\": \"mu_class\", \"value\": \"Door\"}]}", "every Press begins with 60% in tool_wear, an attribute of the user's own, and the Source In makes Doors"),
            ],
            notes(&[
                "Left out, `length` is a day, `warm_up` none, `observations` 10, or 1 where nothing is random, and `runs_by_itself` true only where nothing is random: it then runs when the model is opened or released and before an experiment. Code that draws random numbers isn't seen: give its scenarios their `observations`.",
                "A row's objects are `all`, or names in `objects` and `classes`: a class reaches every object of it, also one with a value of its own. `except` leaves objects or classes out again. A row that reaches no object is a problem.",
                "`attribute` is a time (interval, process_time, load_time, unload_time, index_time, dwelling_time, switch_time, release_time, turn_time), speed, gap, capacity, starting_mus, limit, accumulating, stop_freezes_dwelling, a Source's `mu_class`, `orders` or `detour`, whose value names another object, an attribute of the user's own by its name, or about breakdowns: `breakdowns`, whose value is only `\"off\"`, `availability` or `repair_time`, of every failure profile or the one `profile` names. Connections, positions, code and distributions don't change in a scenario: that is a variant (start_run's `variants`).",
                "`value` is fixed, or for a time, a speed or a gap relative to each object's own, with its sign: `\"+10%\"`, `\"-10%\"`. So is one of the user's own of type Time, Float, Length, Speed or Angle.",
                "One of the user's own can change unless it is a table or a list, for the objects whose class declares it. A name no class declares is a problem of the scenario, which then can't run. MU classes' attributes don't change: give the Source another `mu_class`.",
                "`orders` gives a Source another order list, in place of the one it has or of its `mu_class` and `limit`, and `mu_class` another MU class, in place of its orders: its `limit` counts again. The list is an instance of the model like any other: single rows of a table don't change in a scenario, so give it one of its own.",
                "Rows apply in order: where two change the same value of the same object, the lower one holds.",
                "In a request a scenario is new, changes the one its `replaces` names, keeping what you leave out, or is a removal, `{\"removes\": \"<name>\"}` alone. Drafts of the same request may count in it. A scenario can't go while an expectation counts in it alone.",
            ]),
        ),
        SyntaxKind::EnteringMu => (
            "A limit on each MU entering an object: which MU classes or steps it takes, how they lie, what they carry, their attributes' values, or each MU's lead time into a Drain. An expectation written in a form of its own, in a model file's `expectations` or a request's `drafts`.",
            "[every] <instance or class>.entering_mu.<class|step|orientation|lead_time_s|load[.<MU class>]|<attribute>> <comparison> <value>, with no scope word",
            vec![
                example("Weld 1.entering_mu.class = Frame", "every MU entering Weld 1 is a Frame, or of an MU class derived from Frame"),
                example("Mill.entering_mu.class != Frame", "no MU entering Mill is a Frame"),
                example("Press.entering_mu.class in Frame, Door", "every MU entering Press is a Frame or a Door"),
                example("every Welding.entering_mu.class not in Tote, Crate", "no MU entering any instance of Welding is a Tote or a Crate"),
                example("Weld 1.entering_mu.step = Welding", "every MU entering Weld 1 is on a step naming Welding: its detour while it has one, otherwise its work plan's current step"),
                example("Weld 1.entering_mu.orientation = lengthwise", "every MU enters Weld 1 lying lengthwise, so none comes off a conveyor it lies across"),
                example("Shipping.entering_mu.lead_time_s <= 1h", "every MU reaches the Drain Shipping within an hour of leaving its Source"),
                example("model.entering_mu.lead_time_s < 2h", "every MU reaches whichever Drain it goes to in under 2 hours"),
                example("Unload.entering_mu.load.Part = 2", "every MU entering Unload carries exactly 2 Parts"),
                example("Return.entering_mu.load = 0", "every MU entering Return carries nothing"),
                example("Assembly.entering_mu.order >= 1", "every MU entering Assembly whose class has the attribute `order` has it at 1 or more"),
            ],
            notes(&[
                "`=` and `!=` take one name, `in` and `not in` several, separated by commas.",
                "`class` lists MU classes, each standing for those derived from it. `step` lists classes of objects or instances: a class stands for itself, the classes derived from it and their instances, an instance for itself alone. An MU without a step, with no plan or past its last step, breaks a `step` line, `in` or `not in`.",
                "`orientation` is `lengthwise` or `crosswise`, with `=` or `!=`: an MU lies crosswise after a cross conveyor sends it out sideways, until a side that `turns` or another cross conveyor turns it again, and an object without geometry passes MUs on lengthwise.",
                "`lead_time_s` is a Drain's, or the model's for every Drain: each MU's time from leaving its Source, compared with <=, <, >= or >, a time with its unit.",
                "`load` is how many MUs the MU carries as it enters, those on it and not what they carry in turn, `load.<MU class>` those of a class, compared with >=, <=, >, <, = or != and a whole number (topic `carriers`).",
                "`<attribute>` is an MU attribute's value, compared by its type: an Int, Float or Time with >=, <=, >, <, = or !=, a Bool (`true`, `false`), a String (one a default or Source gives) or an enum's word with = or !=. An MU whose class lacks the attribute isn't judged.",
                "It is a check, never a constraint: routing decides where MUs go. Its value is the number of MUs that broke it, not met when any did, and the first is named with its time, MU, class and step.",
                "`every` takes a class, each of its instances meeting it; `mean`, a scope word and a tolerance aren't taken. A Source takes no MU, so it is no subject.",
                "The older forms `Mill.class always in Frame`, `Mill.step always not in Deburr` and `Drain.lead_time_s always <= 1h` are still read, and saved in this form.",
            ]),
        ),
        SyntaxKind::DistributionRules => (
            "An object's distribution as when/then rules: which successor gets the MU it passes on. The `distribution` attribute of a Source, Station, Buffer, Conveyor or cross conveyor, inherited as a whole.",
            "{\"rules\": [\"when <conditions> then <action>\", …, \"otherwise <action>\"], \"default\": <round_robin, weighted or by_destination>}",
            vec![
                example("when class = Frame then to Weld 1", "a Frame waits for Weld 1 alone"),
                example("when class = Frame, Door then smallest working_share last 30min of Line A, Line B among those free", "a Frame or a Door goes to whichever of Line A and Line B was busy least over the last half hour and can take it now"),
                example("when Buffer.mus now >= 10 and step = Welding then round robin among Weld 1, Weld 2", "while Buffer holds 10 MUs or more, an MU on its welding step goes to Weld 1 and Weld 2 in turn"),
                example("when time of day >= 22:00 or time of day < 06:00 then to Night shift", "at night, every MU goes to Night shift"),
                example("when Mill.state now = failed then to Rework", "while Mill is failed, every MU goes to Rework"),
                example("when destination = Shipping then smallest mus now and wait", "an MU going to Shipping waits for the successor holding fewest MUs"),
                example("when mu.colour = blue and mu.order > 100 then to Paint shop", "a blue MU whose order is above 100, by its own attributes, goes to Paint shop"),
                example("when mu.load.Wheel < 4 then to Fit wheels", "a carrier with fewer than 4 Wheels on it goes back to Fit wheels"),
                example("when this.tool_wear >= 80% or Press B.spare = this then to Press B", "once the object deciding is worn to 80%, or Press B names it as its spare, MUs go to Press B: `tool_wear` and `spare` are attributes of the user's own"),
                example("otherwise default", "every other MU goes by the `default` strategy"),
            ],
            notes(&[
                "The lines are read in order as the object passes an MU on, and the first that holds decides; `otherwise` always holds. When none holds, `default` decides.",
                "Conditions join with `and`, which binds first, and `or`: `class = <MU classes>` or `!=`; `destination = <instance or class>` or `!=`, the MU's next one; `step = <classes or instances>` or `!=`, its current step; `orientation = lengthwise` or `crosswise`, or `!=`, how it lies, crosswise only off a cross conveyor that sent it out sideways; `time of day <comparison> <hh:mm>`; `<instance>.state now = <state>` or `!=`; and `<instance>.<figure> <now|since start|last <time>> <comparison> <value or another instance's figure>`, a figure the statistics keep as the run goes; `mu.<attribute> <comparison> <value>`, the MU's own value of an attribute its class declares, a Bool, a String or an enum's word with `=` or `!=` only, a Time with its unit; and `mu.load <comparison> <count>`, how many MUs it carries, or `mu.load.<MU class>`; and `this.<attribute>` or `<instance>.<attribute> <comparison> <value>`, an object's own value of an attribute its class declares, `this` being the object deciding, compared as an MU's is, an Object with a name or `this`. An attribute may be compared with another of its type too: `mu.weight > this.limit`. A list means any of them; `mu.` always means the MU.",
                "Actions: `to <successor>`, waited for alone; `smallest` or `largest <figure> <scope> [of <successors>] [among those free|and wait]`, the best free one, or only the best, waited for; `round robin [among <successors>]`; `weighted among <successors>`, by the object's own ranking, so `default` must be weighted; and `default`.",
                "`default` is `round_robin` when left out, `{\"weighted\": {…}}` or `{\"by_destination\": {…}}`, never code or rules.",
                "A rule reads no figure of the object deciding, and `always` is for expectations: a rule reads a figure now, since start or over the last stretch.",
                "Problems point at the line, `/attributes/distribution/rules/<n>`; renaming an instance or class renames it in the lines.",
            ]),
        ),
        SyntaxKind::ProcessTimeRules => (
            "A Station's process time by MU: its `process_time` as when/then lines, each giving a time, inherited as a whole.",
            "{\"rules\": [\"when <conditions> then <time or default>\", …, \"otherwise <time or default>\"], \"default\": \"<the Station's own time>\"}",
            vec![
                example("when class = Frame then 30s", "a Frame is worked on for 30 seconds"),
                example("when step = Deburr, Grind then 2min", "an MU on a step naming Deburr or Grind, for 2 minutes"),
                example("when class = Door and time of day >= 22:00 then 45s", "a Door at night, for 45 seconds"),
                example("when Oven.state now = failed then 90s", "every MU while Oven is failed, for 90 seconds"),
                example("when this.tool_wear >= 80% then 40s", "every MU once the Station's `tool_wear`, an attribute of the user's own, has reached 80%, for 40 seconds"),
                example("otherwise default", "every other MU, for the Station's own time"),
            ],
            notes(&[
                "The lines are read in order as an MU enters the Station; the first that holds gives its time (`30s`, `2min`, `1:30`, or a bare number of seconds, saved as `30s`; kind `time`), or `default`.",
                "`default` is required: the Station's own time, as any time in a model file (`\"20s\"`, `\"1:30\"`), saved as the window shows time. It is what an intervention changes and what applies when no line holds.",
                "Conditions are a distribution rule's (kind `distribution_rules`) but for `destination`: `class`, `step`, `orientation`, `time of day`, another object's `state now` and figures, read as the MU is handed over, `this.<attribute>` and `<instance>.<attribute>`, and `mu.<attribute>` and `mu.load`.",
                "Where lines don't say enough, code gives the time instead, never both: `{\"code\": {\"function\": \"times.by_wear\", \"with\": {\"slow\": \"9s\"}}, \"default\": \"4s\"}`, a function that gives a `Time` (get_code's `gives`), asked once as each MU enters. `default` is required here too, and a work plan step's own time still wins.",
                "A work plan step's own time wins for an MU on plan at the Station; the lines decide for MUs off plan, without a plan, or on a step without a time. Starting MUs take the Station's own time.",
                "Problems point at the line, `/attributes/process_time/rules/<n>`.",
                "In the command language (run_commands, the window's `:` line) the lines go between `|`, with `default <time>` for the Station's own time, kept as it is when left out: `set Mill.process_time when class = Frame then 30s | otherwise default | default 20s`.",
                "get_decisions says, MU by MU, which line gave its time and what the line read.",
            ]),
        ),
        SyntaxKind::Failures => (
            "An object's failures: its `failures` attribute, a list of named failure profiles, independent of each other, each failing and being repaired on its own. Any object can have them.",
            "[{\"name\": \"<unique in the object>\", \"availability\": \"<share>%\", \"repair_time\": <distribution>, [\"time_between_failures\": \"exponential\"|\"constant\"|{\"erlang\": {\"k\": <n>}}], [\"time_basis\": \"simulation|working|processing\"], [\"stream\": <n>]}, …], or \"time_between_failures\": <distribution> in place of \"availability\"",
            vec![
                example(r#"[{ "name": "Tool wear", "availability": "90%", "repair_time": { "erlang": { "mean": "1:00", "k": 2 } } }]"#, "up 90% of the time, each repair an Erlang time with a mean of a minute"),
                example(r#"[{ "name": "Jam", "time_basis": "processing", "availability": "98%", "repair_time": { "constant": "0:20" } }]"#, "fails only by the time it is busy, up 98% of that, each repair 20 seconds"),
                example(r#"[{ "name": "Power", "availability": "99.5%", "repair_time": { "uniform": { "min": "5:00", "max": "20:00" } } }, { "name": "Tooling", "stream": 1, "availability": "97%", "repair_time": { "normal": { "mean": "2:00", "std": "0:30" } } }]"#, "two profiles, overlapping failures making one"),
                example(r#"[{ "name": "Service", "availability": "97%", "repair_time": { "constant": "10:00" }, "time_between_failures": "constant" }]"#, "up 97% of the time, each repair 10 minutes, and the next failure always the same time after it"),
                example(r#"[{ "name": "Breakdown", "repair_time": { "exponential": { "mean": "10:00" } }, "time_between_failures": { "exponential": { "mean": "8h" } } }]"#, "8 hours between failures and 10 minutes a repair on average, as a machine log gives them, and the availability following from them"),
                example("[]", "never fails, though its class does"),
            ],
            notes(&[
                "Availability is up time over up and failed time, a percentage above 0% and below 100%. The time between failures is then exponential, its mean worked out from the availability and the mean repair time, unless `time_between_failures` gives another shape with the same mean: `\"constant\"`, always that mean, or `{\"erlang\": {\"k\": n}}`.",
                "Or leave out `availability` and give `time_between_failures` whole, a distribution as `repair_time` takes, with its mean: the availability follows from it, its mean over its mean plus the mean repair time. Not both.",
                "`repair_time` is `{\"constant\": t}`, `{\"exponential\": {\"mean\": t}}`, `{\"uniform\": {\"min\": t, \"max\": t}}`, `{\"normal\": {\"mean\": t, \"std\": t}}` or `{\"erlang\": {\"mean\": t, \"k\": n}}`, each a time (kind `time`), such as `\"90s\"` or `\"1:30\"`, its mean above 0.",
                "`time_basis` is what counts down to the next failure: `simulation`, all time, the default; `working`, all but paused time; or `processing`, only time busy, which only a Station or Source has.",
                "`stream`, unique in the object, gives the profile its own random numbers, so adding or removing another changes nothing for it; without one, its place in the list.",
                "The list is inherited as a whole, and at most 255 profiles. A scenario can turn them off, or change their availability or repair time (kind `scenario`).",
                "Set it with set_instance_values or set_class_values, `attribute` failures and the list as its `value`.",
            ]),
        ),
        SyntaxKind::WorkPlan => (
            "The steps an MU class's MUs follow: its `work_plan` attribute, or in a Source's `mu_values` for its MUs alone, inherited as a whole.",
            "[{\"at\": \"<instance or class>\", [\"process_time\": \"<time>\"]}, …]",
            vec![
                example(r#"[{ "at": "Saw", "process_time": "0:40" }, { "at": "Mill", "process_time": "1:30" }, { "at": "Shipping" }]"#, "to Saw for 40 seconds, to Mill for 90 seconds, then to Shipping"),
                example(r#"[{ "at": "Welding" }, { "at": "Inspection", "process_time": "20" }, { "at": "Drain" }]"#, "to any instance of the class Welding for its own time, to Inspection for 20 seconds, then to any Drain"),
            ],
            notes(&[
                "Each `at` is a destination: an instance's name, or a class's, standing for every instance of it or of a class derived from it, a built-in class such as `Station` or `Drain` included, never an MU class.",
                "`process_time` is the step's own time, a time (kind `time`), such as `\"40s\"` or `\"0:40\"`, only on a step that can be a Station; without it, the Station's own time.",
                "An MU's next destination is its detour if it has one, otherwise its plan's current step. Reaching it moves the MU on to its next step; at a Station its step doesn't name, it is worked on for the Station's own time, keeps its step and counts as off plan.",
                "Plans route nothing by themselves: an object routing `by_destination`, a cross conveyor's exits or rules send MUs where their steps go.",
                "Starting MUs have no plan. Renaming an instance or class renames it in every plan.",
            ]),
        ),
        SyntaxKind::Time => (
            "A length of time, read the same wherever one is entered: a model file's values and run settings (`interval`, `process_time`, `dwelling_time`, `switch_time`, `release_time`, repair times, plan steps, `length` and `warm_up`), a line (an expectation, a rule or a process-time line), an operation's `length` and `warm_up`, the CLI's `--length` and the window's fields.",
            "<n>s, <n>min, <n>h or <n>d, a fraction allowed; <n>, a bare number of seconds; or [<days>d ][[<hours>:]<minutes>:]<seconds>[.<fraction>], as the window shows time",
            vec![
                example("300s", "five minutes, as 300 seconds"),
                example("300", "five minutes too: a bare number is seconds"),
                example("5min", "five minutes"),
                example("1.5h", "an hour and a half"),
                example("1d", "a day"),
                example("5:00", "five minutes, as minutes and seconds"),
                example("8:00:00", "eight hours, as hours, minutes and seconds"),
                example("2d 06:00:00", "two days and six hours"),
                example("0:00:12.5", "twelve and a half seconds"),
            ],
            notes(&[
                "Each place keeps a time in its own form: a model file saves it as the window shows time, so `\"300s\"` is saved as `\"00:05:00\"` and `\"1.5h\"` as `\"01:30:00\"`; a line keeps the unit it was written with, a bare number gaining `s` (`300` is saved as `300s`) and a clock form written as the window shows time.",
                "The units are `s`, `min`, `h` and `d`, one to a time: `1h 30min` is refused, write `90min` or `1:30:00`. `m` is no unit.",
                "Minutes and seconds after the first field of a clock form are below 60: `1:75` is refused, write `135s` or `2:15`. Times are exact to the millisecond.",
                "`last <time>` in a line takes one word: write `54h` rather than `2d 06:00:00`.",
            ]),
        ),
        SyntaxKind::Types => (
            "The types of values (ADR 0044): every attribute has one, the same in every model, which get_attributes gives with its value, and an attribute of the user's own the one its class declares. A value of another type is refused by every change and never saved; one of the right type that doesn't fit yet, an object that isn't there or a number out of range, is saved, and a problem.",
            "\"<attribute>\": <a value of its type>; an attribute of one's own, on a class: \"own_attributes\": {\"<name>\": {\"type\": \"<Int, Float, Bool, String, Time, Length, Speed, Share, Angle, Object, Object<class> or an enum>\"[, \"default\": <value>]}}",
            vec![
                example(r#"{"process_time": "90s"}"#, "a Time, as text (kind `time`)"),
                example(r#"{"length": "600 mm"}"#, "a Length: a number in metres, or text with its unit, m, cm, mm or km"),
                example(r#"{"speed": "30 m/min"}"#, "a Speed: a number in metres a second, or text with its unit, m/s, cm/s, mm/s, m/min or km/h"),
                example(r#"{"booking_point": "50%"}"#, "a Share, always as a percentage"),
                example(r#"{"max_incline": "15°"}"#, "an Angle: a number in degrees, or text with °"),
                example(r#"{"capacity": 4}"#, "an Int, a whole number; a Float takes 1.5 too"),
                example(r#"{"accumulating": true}"#, "a Bool, true or false"),
                example(r#"{"direction": "backward"}"#, "one of crabsim's own enums, Direction: one of its words, which get_attributes lists"),
                example(r#"{"detour": "Press B"}"#, "an Object, by its name, or a class standing for any of its objects"),
                example(r#"{"mu_class": "Frame"}"#, "a Class<MU>: an MU class, by its name"),
                example(r#"{"own_attributes": {"tool_wear": {"type": "Share", "default": "5%"}, "spare": {"type": "Object<Station>"}}}"#, "on a class of objects: a Share each of them starts a run with at 5%, and a Station, none until one is given"),
                example(r#"{"own_attributes": {"order": {"type": "Int", "default": 1}, "colour": {"type": "Colour"}}}"#, "on an MU class: an Int, and an enum of the user's own, whose default is its first word"),
                example(r#"{"mu_values": {"colour": "blue", "order": 7}}"#, "on a Source: values of the types its MU class declares"),
            ],
            notes(&[
                "An enum is a fixed list of words, defined once for the model in the file's `enums`, `{\"Colour\": [\"red\", \"blue\"]}`, with set_enums, and then a type by its name. Prefer one to a String wherever the words are known: a word it doesn't have is refused, and a line comparing with one is a problem. A library's is named with the library in front, `robots/Colour`.",
                "set_enums gives an enum all its words anew; rename_enum renames it, or one word of it with every value and line using it, but not in code, which reads a word as text and has to be changed too. A word a value still has can't go, and an enum that is an attribute's type can't be removed.",
                "A class derived from the one declaring an attribute, or an instance, gives its own value by the attribute's name, as for any attribute: set_instance_values with `attribute` tool_wear and `value` \"15%\", `null` taking it back, or `set Press 1.tool_wear 15%` in a command. An Object's value is an instance's name, `\"\"` for none. `own_attributes` on a class is written as a whole, and adds to what its parents declare; get_attributes gives all an object has in `own`.",
                "Lines read one as `this.<attribute>`, `<instance>.<attribute>` or `mu.<attribute>`, expectations as `<subject>.<attribute> now`, an observer at every change, and code reads and sets it. Reset puts it back.",
                "To give an attribute of one's own another type, set the values of the old type in the same call: only what a whole call leaves is judged. run_commands does it in one line for classes and instances both.",
                "The type says what comes out, however it is given. get_attributes' `given_by` names what else than a fixed value an attribute takes: `lines` (kinds `process_time_rules`, `distribution_rules`), a code module's `function`, which has to give that type back (get_code's `gives`; an `Answer` for a distribution), or a `strategy` of crabsim's own.",
                "A list is `List<…>` and a group of fields `{field: type, …}`. `Int or unlimited` takes the word `\"unlimited\"` too.",
                "A scenario's changed value has its attribute's type, or for a Time, a Float, a Length, a Speed or an Angle a relative one, `\"+10%\"`.",
                "A function's parameters have the types get_code gives them, checked with the code by validate_model rather than refused, since building the module again may change them.",
            ]),
        ),
        SyntaxKind::OnChange => (
            "An observer: `on_change` on an object or an MU class, a table from each attribute it observes to the function called at every change of it, with the old and new value. Rows add up along the classes.",
            "{\"<attribute>\": {\"function\": \"<module>.<function>\", \"with\": {…}}, …}, or \"<attribute>\": \"off\" to switch off a class's row",
            vec![
                example(r#"{"failed": {"function": "lines.down_or_up", "with": {"group": "F03"}}}"#, "at each failure of the object and its repair, a stop by hand reading as failed: the function takes a `Change<Bool>`"),
                example(r#"{"failed": {"function": "lines.down_or_up"}, "blocked": {"function": "lines.down_or_up"}}"#, "two rows, one function: it is called as the object starts or stops being failed, and as it starts or stops being blocked"),
                example(r#"{"mus": {"function": "lines.count"}}"#, "as the number of MUs the object holds changes: a `Change<Int>`"),
                example(r#"{"state": {"function": "lines.log_state"}}"#, "at every change of the object's state, a `Change<State>`: about two calls per MU on a busy Station"),
                example(r#"{"process_time": {"function": "lines.retime"}}"#, "as a Station's process time is set by an intervention or code: a `Change<Time>`"),
                example(r#"{"blocked": "off"}"#, "on an instance whose class observes `blocked`: switches that row off for this instance alone"),
                example(r#"{"quality": {"function": "lines.sort"}}"#, "on an MU class: as an MU's `quality`, an attribute it declares, changes: a `Change<String>`"),
            ],
            notes(&[
                "An object observes `state`, each state its kind can be in as yes or no (`failed`, `blocked`, `busy`, `idle`, `paused`, `receiving`, `loading`, `unloading`, `waiting_for_parts`; a Buffer's `holding`), `mus`, a Station's `process_time` and each attribute of the user's own its class declares; an MU class each attribute it declares (topic `carriers`). Other attributes can't change during a run yet, so they can't be observed. An object or MU class observes each attribute once.",
                "The function declares one parameter for the change, of the attribute's type (`change: Change<Bool>`, `Change<Int>`, `Change<Time>`, `Change<State>`, or the type of an attribute of the user's own, an enum's being `String`), read as `change.old` and `change.new`; its other parameters go in `with`, as for any hook. A function may be on many rows of attributes of its type. Its module must be built with this crabsim's crabsim-guest.",
                "Prefer a yes/no state to `state`: `failed` calls at failures and repairs only. There are no conditions: compare the new value in the function. `state`, the states and `mus` are read-only: observe them, never set them.",
                "An instance gets every row of its classes and adds its own; its row on an attribute replaces the class's, and `\"off\"` switches it off. Calls come after the event, object by object in the order they changed; a value that changes and changes back within one event calls nothing, and nothing calls at Init.",
                "Change one row with set_instance_values or set_class_values, `attribute` `on_change.failed` and `value` the row or \"off\", and take it back with `value` null on `on_change.failed` (on `on_change`, every row of its own); on the : line, `set F03.on_change.failed lines.down_or_up {\"group\": \"F03\"}` and `restore F03.on_change.failed`. get_attributes gives every row that applies, with the class it comes from.",
            ]),
        ),
        SyntaxKind::Hall => (
            "A layout's hall, what crabsim checks the objects of the models standing in it against: set_layout's `hall`, and `hall` in a file `layouts/<name>.json`. Every part is optional.",
            "{\"outline\": [[x, y], …][, \"wall_height\": <length>][, \"pillars\": [{\"size\": [x, y], \"at\": [x, y], or \"every\": [x, y], \"from\": [x, y] and \"to\": [x, y][, \"height\": <length>]}, …]][, \"keep_clear\": [{\"name\": \"<name>\", \"area\": [[x, y], …][, \"up_to\": <length>]}, …]][, \"clearance\": <length>]}",
            vec![
                example(r#"{"outline": [[0, 0], [72, 0], [72, 48], [0, 48]], "wall_height": 8}"#, "a hall 72 m long and 48 m wide inside its walls"),
                example(r#"{"pillars": [{"size": [0.6, 0.6], "every": [12, 12], "from": [12, 12], "to": [60, 36]}]}"#, "a grid of 5 by 3 pillars, 60 cm thick, 12 m from middle to middle"),
                example(r#"{"pillars": [{"size": ["800 mm", "400 mm"], "at": [66, 6], "height": 5}]}"#, "one pillar, 80 cm along x and 40 cm along y, 5 m high"),
                example(r#"{"keep_clear": [{"name": "Aisle", "area": [[0, 22], [72, 22], [72, 26], [0, 26]], "up_to": 4}], "clearance": 0.5}"#, "an aisle conveyors may cross at 4 m or higher, and half a metre kept from every wall and pillar"),
            ],
            notes(&[
                "Lengths are in metres, or text with a unit (`\"600 mm\"`), from the layout's own zero, which a model's `layout` places in the model (use_layout). Points and sizes are `[x, y]`.",
                "In set_layout a part given replaces that whole part, one left out stays, and `[]` or 0 removes it: to add a pillar, give all of them.",
                "A pillar's `size` is required. Specifications often give the grid and not the size: ask the user, or write in the layout's `description` what you assume. A round pillar is the square around it. Without a `height` it reaches the roof.",
                "`outline` and `area` list their corners in order, going round once, either way, at most 1,000. A hall has at most 10,000 pillars. No two areas share a name.",
                "`clearance` counts for walls and pillars, not for areas or between objects.",
                "An object that doesn't fit is a warning of validate_model, never a problem. draw_model shows the hall with the model in it.",
            ]),
        ),
        SyntaxKind::LayoutRule => (
            "A layout rule (ADR 0046): an expectation about the model itself, not a run, such as what the user says about curves, floor space or a pallet's size. It stands among a model file's `expectations` and is proposed as a request's draft (add_request) like any line, but names no `scenarios`. crabsim judges it at each change, without a run.",
            "model.<figure> <comparison> <value>, or <MU class>.<length or width> <comparison> <value>",
            vec![
                example("model.curves = 0", "no conveyor bends: only straight ones and cross conveyors"),
                example("model.overlaps = 0", "no object takes another's floor, nor crosses over or under it"),
                example("model.collisions = 0", "no two objects run into each other, but one may pass under another"),
                example("model.out_of_place = 0", "everything stands inside the hall of the model's layout, clear of its pillars and the areas to keep clear"),
                example("model.floor_space_m2 <= 2000", "the rectangle around all objects takes at most 2,000 square metres"),
                example("model.floor_length_m <= 60 m", "and is at most 60 m long, along x"),
                example("model.cross_conveyors <= 4", "there are at most four cross conveyors"),
                example("Pallet.length = 1.8 m", "every MU of the class Pallet, or of one derived from it, is 1.8 m long, whatever its class or Source says"),
            ],
            notes(&[
                "`list_figures` with `of` `layout` says what each figure counts. floor_space_m2 is in square metres, written plainly; floor_length_m, floor_width_m, length and width take a unit (`1.8 m`, `1800 mm`); the others are whole numbers.",
                "The comparison is >=, <=, >, <, = or !=. There is no scope word, no `every` or `mean` and no tolerance.",
                "get_status gives each with its verdict in `layout_rule`, and a change's answer names the agreed ones the model doesn't meet.",
                "Once agreed, an agent's change is refused if it adds a curve against a rule on curves, or gives an MU a size against one on its size. The others are only judged, since moving objects one by one can break them for a moment.",
                "While a model has an agreed layout rule, only the user changes the layout it stands in, once that has a hall, or where the model stands in it.",
            ]),
        ),
        SyntaxKind::Table => (
            "A table or a list (ADR 0044): an instance of `Table` or `List`, or of a class derived from one, placed like any object but connected to nothing, whose rows lines and code read. A lookup reads one of its cells.",
            "a Table's attributes: \"columns\": [{\"name\", \"object\" or \"class\": \"<heading>\", \"type\": \"<type>\"}, …][, \"row_index\": \"<heading or none>\"], \"rows\": [[<cell>, …], …]; a List's: \"value_type\": \"<type>\", \"rows\": [<value>, …]; a lookup: <table>[<column>, <row>], or <list>[#<place>]",
            vec![
                example(r#"{"columns": [{"name": "Part", "type": "Class<MU>"}, {"object": "Mill", "type": "Time"}, {"object": "Saw", "type": "Time"}], "rows": [["Frame", "45s", "50s"], ["Door", "30s", null]]}"#, "a Table of times by MU class and Station: a Door's at Saw is empty"),
                example(r#"{"process_time": {"table": "Cycle times[this, mu.class]", "default": "20s"}}"#, "on a Station, or once on its class: the time in the table Cycle times, in the column headed by the Station and the row of the MU's class"),
                example(r#"{"value_type": "Time", "rows": ["30s", "45s"]}"#, "a List: `Pauses[#2]` reads its second value"),
                example(r#"{"columns": [{"name": "Part", "type": "Class<MU>"}, {"name": "Steps", "type": "Table", "columns": [{"name": "What", "type": "String"}, {"name": "Takes", "type": "Time"}], "row_index": "none"}], "rows": [["Frame", [["clean", "10s"], ["dry", "20s"]]]]}"#, "a table in each cell of Steps: `Plans[Steps, Frame][Takes, #1]` reads 10s"),
                example(r#"{"rows": [["Frame", 20, null], ["Door", 5, "08:00:00"]]}"#, "an `Order list`, whose columns are Product, Count and Start: 20 frames, then 5 doors, not before 8 hours into the run"),
                example(r#"{"interval": "1min", "orders": "Orders"}"#, "on a Source: it works the order list Orders off, an MU a minute"),
            ],
            notes(&[
                "Work on rows with get_rows, set_cells, add_rows, remove_rows and sort_rows, or `set Cycle times[Mill, Frame] 45s` in a command: they take the table as `Cycle times`, one in an attribute of your own as `<object>.<attribute>`, and one in a cell as `Plans[Steps, Frame]`. ",
                "get_rows gives with `where` the rows a condition holds for: `Status = open and Due < 8:00:00 or Due is empty`. A column by its heading or `#2`, then =, !=, <, <=, >, >=, `contains` or `is empty`, and a value of the column's type, in quotes where it holds `and` or `or`. `and` binds before `or`, and there are no brackets. A list's names no column: `> 30s and <= 2min`. Write `8:00:00` or `8h` for eight hours: `8:00` is eight minutes.",
                "sort_rows puts the rows in another order for good, by one column or several, `[\"Due descending\", \"#2\"]`: rows alike keep their order and empty cells come last.",
                "The rows are always in the model. add_rows with `file` and `replace` reads a CSV file into them and write_rows writes one, beside the crabsim file, only when called. `csv_file` notes which file was read: tell the user before reading one again, as it replaces what was changed here since.",
                "Code can read and write CSV files too, during a run (model_file_format's topic `code`). `csv_writes` says where one goes that it writes from this table: `per_run`, the default, the file itself from a run in the window or by the CLI alone, and one for each observation from an experiment; `always` the file itself from an experiment's first observation too; `never` none.",
                "`row_index` heads the column whose entries find a row, each once: the first when left out, or `none`. A column or row is named by its heading or entry, or by its place with `#`, `#2` the second: `1001` is an entry.",
                "A lookup names the column first, then the row, each by its text, `this` (the object whose line it is), `mu.class` (or the nearest class above it that is there), `mu.<attribute>`, `this.<attribute>`, `<instance>.<attribute>` or `#<place>`. It stands in when/then lines too: `when class = Frame then Cycle times[this, mu.class]`, `when Cycle times[Mill, mu.class] > 40s then to Mill`.",
                "A cell not of its column's type (kind `types`) is refused. A cell the model alone shows missing or empty is a problem; one only a run shows ends that run, and validate_model warns.",
                "`columns` and `rows` are each inherited as a whole, so changing a cell of inherited rows gives the instance its own copy of all of them. Setting `columns` keeps the cells under their headings, a renamed heading in its place, and leaves new columns empty.",
                "A renaming reaches headings, cells and lookups, but not a CSV file written before.",
                "An order list is a class of tables, `Order list`. A Source's `orders` names one, in place of its `mu_class` and `limit`: its rows are worked off in order, each once the one before is done and its Start has come. Then the Source stops, or begins again with `repeat_orders`: true. An order added during a run goes on with it. `Start` is a time since the beginning of the run, so on a repeat it is past and holds nothing back.",
                "To give an order list a column of its own, set all its `columns`, Product and Count among them. One headed like an attribute of the MU classes gives each MU of the order that value.",
            ]),
        ),
    };
    SyntaxOutput { kind, what: what.to_string(), form: form.to_string(), examples, notes }
}

impl Operation for Syntax {
    const NAME: &'static str = "syntax";
    const DESCRIPTION: &'static str = "Gives the form of one kind of line or value crabsim reads, with examples, what each means and its rules. Read it before writing one, or when crabsim refuses one and names its kind, rather than searching model_file_format. list_figures gives the figures a line can read.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = SyntaxInput;
    type Output = SyntaxOutput;

    fn run(_: &Catalogue, input: SyntaxInput) -> Result<SyntaxOutput, OperationError> {
        Ok(syntax_of(input.kind))
    }
}
