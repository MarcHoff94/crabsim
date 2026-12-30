//! The headless CLI. Without a subcommand it runs a model file with a seed for a simulated length,
//! then prints each object's final statistics and how long the run took, saving nothing. An invalid
//! model file prints every problem in it and runs nothing.
//!
//! With a models folder it is people's front-end on the operation catalogue, the same one agents
//! use through the MCP server: `run` starts an experiment and waits for it, `runs` lists the runs
//! in the results store, `results` prints a run's results and `query` queries the store with SQL.
//! `edit` changes a model with a batch of changes, `attributes` shows an object's values and where
//! they come from, `adopt` accepts a file changed outside crabsim, and `editors` shows which agents
//! hold which model files and manages their claims: the person using the CLI is the user.
//! `describe` sums up a model, `graph` asks about its structure, and `export` writes it for graph
//! tools.

mod debug;
mod tables;

use clap::{Args, Parser, Subcommand};
use crabsim::time::{format_time_exact, parse_time};
use crabsim::{ModelDescription, ObjectKind, ObjectStatistics, RunState, SimTime};
use crabsim_catalogue::{Catalogue, OperationError, OutOfDate, Settings, Source};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[derive(Parser, Debug)]
#[command(
    name = "crabsim",
    about = "Runs a crabsim model file headless and prints its statistics, or, with a models folder or a crabsim file, runs experiments and reads their results",
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true,
    after_help = "Example: crabsim --model models/demo.json --length 30d\n\nAgents with a shell use every operation through `crabsim operations` and `crabsim call --agent <name>`. The process: agree expectations and the scenarios they are checked in with the user, build without breakdowns, check, add breakdowns, check again: see `crabsim call --help`."
)]
struct Opts {
    #[command(subcommand)]
    command: Option<Command>,
    /// Act as the user in an agent's shell, for a person typing there. Without it, the CLI run
    /// from an agent's shell (`CRABSIM_AGENT`, or Claude Code's `CLAUDECODE`) acts as that agent
    /// (ADR 0033).
    #[arg(long, global = true)]
    as_user: bool,
    #[command(flatten)]
    single: SingleRun,
}

/// One run, printed and not saved.
#[derive(Args, Debug)]
struct SingleRun {
    /// The model file to run, such as models/demo.json.
    #[arg(long, required = true)]
    model: Option<PathBuf>,
    /// Seed for the run's random numbers. The same seed gives the same results.
    #[arg(long, default_value_t = 0)]
    seed: u64,
    /// Simulated length, such as `300s`, `8h`, `365d`, `1:30`, `8:00:00`, `30d 12:00:00` or `300`
    /// for seconds. A day if left out, or with --scenario the scenario's own.
    #[arg(long, value_parser = length, conflicts_with = "scenario")]
    length: Option<SimTime>,
    /// Runs the model in one of its scenarios, by name: with its length, warm-up and changed
    /// values, judging the expectations that count in it by this one run. `crabsim check` runs a
    /// scenario's whole number of runs and keeps them.
    #[arg(long, conflicts_with = "deterministic")]
    scenario: Option<String>,
    /// Writes the lines the model's code logs to this file, each with its time, object and
    /// function. Without it, they go nowhere.
    #[arg(long)]
    code_log: Option<PathBuf>,
    /// Runs without randomness: no object fails (ADR 0030).
    #[arg(long)]
    deterministic: bool,
}

/// What a command works on.
#[derive(Args, Debug)]
#[group(required = true, multiple = false)]
struct Project {
    /// The models folder. It must not hold source code.
    #[arg(long)]
    models: Option<PathBuf>,
    /// Or the crabsim file, such as `Seat line.crabsim`, which holds models, results and history
    /// in one. `crabsim new` makes one.
    #[arg(long)]
    file: Option<PathBuf>,
}

impl Project {
    fn place(&self) -> Result<PathBuf, OperationError> {
        crabsim_catalogue::project_place(self.models.as_deref(), self.file.as_deref())
    }

    fn word(&self) -> &'static str {
        if self.file.is_some() { "this crabsim file" } else { "this models folder" }
    }
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq)]
enum OnOff {
    On,
    Off,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Makes a new crabsim file, which holds models, their history, code, libraries and results in
    /// one: empty, or of a folder with --from, which stays as it is. Commands work on it with --file.
    New {
        /// The file, such as `Seat line.crabsim`.
        file: PathBuf,
        /// The folder to make it of: a models folder, or the readable folder of a crabsim file.
        #[arg(long)]
        from: Option<PathBuf>,
        /// Only this model of the folder, by its path in it, with what it needs; again for more.
        /// Every one if left out.
        #[arg(long = "model", requires = "from")]
        models: Vec<String>,
    },
    /// Writes a copy of a whole crabsim file, with its results and undo history, under another name.
    Copy {
        #[command(flatten)]
        project: Project,
        /// The copy, such as `Seat line 2.crabsim`, where nothing is yet.
        to: PathBuf,
    },
    /// Writes a copy of a crabsim file for someone else, without the undo history and with the
    /// results of the latest check of each scenario, or of the runs named. They can read its code.
    Share {
        #[command(flatten)]
        project: Project,
        /// The copy, such as `For Anna.crabsim`, where nothing is yet.
        to: PathBuf,
        /// A run whose results go along instead, such as run-3; again for more. `crabsim size` lists
        /// them.
        #[arg(long = "run")]
        runs: Vec<String>,
        /// No results go along.
        #[arg(long, conflicts_with = "runs")]
        no_results: bool,
    },
    /// Says how large a crabsim file is, by part, and lists its runs with their sizes.
    Size {
        #[command(flatten)]
        project: Project,
    },
    /// Makes a crabsim file smaller: deletes the runs named and, if asked, the undo history, for
    /// good, then gives the room nothing uses any more back to the disk.
    MakeSmaller {
        #[command(flatten)]
        project: Project,
        /// A run to delete with its results, such as run-3; again for more.
        #[arg(long = "forget")]
        runs: Vec<String>,
        /// Deletes every old run: ended, without a label, and not the latest check of its scenario.
        #[arg(long)]
        old_runs: bool,
        /// Deletes the undo history: nothing done so far can be undone any more.
        #[arg(long)]
        history: bool,
    },
    /// Has each save of a crabsim file write its models, code, library sources and layouts to a
    /// folder as plain files, so Git shows what changed, or says which folder that is. crabsim never
    /// reads changes made there back, and writes over them.
    ReadableFolder {
        #[command(flatten)]
        project: Project,
        /// The folder, made if it isn't there. Without it, the one chosen is shown.
        folder: Option<PathBuf>,
        /// Stops writing one, and leaves what is there.
        #[arg(long, conflicts_with = "folder")]
        off: bool,
        /// Writes over files that are there already with other content.
        #[arg(long, requires = "folder")]
        replace: bool,
    },
    /// Says whether crabsim files are saved automatically and what waits in this one to be saved,
    /// or turns that on or off, for all of them. Off, changes and runs wait for you to save them
    /// while crabsim's window has the file open.
    Saving {
        #[command(flatten)]
        project: Project,
        automatic: Option<OnOff>,
    },
    /// Saves the changes and runs that wait in a crabsim file.
    Save {
        #[command(flatten)]
        project: Project,
    },
    /// Throws away every change and run since a crabsim file was last saved, for good. Says what
    /// would go, and does it with --yes.
    Discard {
        #[command(flatten)]
        project: Project,
        #[arg(long)]
        yes: bool,
    },
    /// Lists every operation of the catalogue, the same as agents get over MCP: its name, effect
    /// and what it does. Give an operation's name for all of it as JSON, with its input and
    /// output schemas, or --json for every one in full.
    Operations {
        /// One operation, such as add_instances.
        name: Option<String>,
        /// Every operation in full, as JSON.
        #[arg(long)]
        json: bool,
        /// Leave out the user's own operations, as for an agent.
        #[arg(long)]
        agent: Option<String>,
    },
    /// Runs one operation on a models folder or a crabsim file with a JSON input and prints its output as JSON,
    /// or the error as JSON, failing. With --agent the call is that agent's, with its claims,
    /// changes and refusals, as over MCP; without it, the user's. A run it starts runs to its
    /// end before the command returns, since a run lives in the process that started it.
    #[command(after_help = crabsim_catalogue::AGREE_AND_CHECK)]
    Call {
        #[command(flatten)]
        project: Project,
        /// The agent making the call, such as `claude-code`: the same name is the same agent
        /// from one command to the next.
        #[arg(long)]
        agent: Option<String>,
        /// The operation, such as get_status. `crabsim operations` lists them.
        operation: String,
        /// The input as a JSON object, such as '{"path": "line.json"}', or `-` to read it from
        /// stdin. `{}` if left out.
        input: Option<String>,
    },
    /// Says where a model stands: its scenarios, its requests with their drafts and what was said,
    /// each agreed expectation's verdict in each scenario and what to do next.
    Status {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
    },
    /// Answers a waiting request, as the user: `accept` it whole, its drafts then agreed and
    /// only yours to change; `ask-for-changes`, saying which in --comment, which its agent works
    /// into the same request; or `decline` it, saying why in --comment.
    Answer {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
        /// The request's id, such as r1.
        request: String,
        /// accept, ask-for-changes or decline.
        answer: AnswerArg,
        /// What you want changed, or why you decline: needed for both.
        #[arg(long)]
        comment: Option<String>,
    },
    /// Checks a model in its scenarios, every one or those named, and waits for them. Then prints
    /// where the model stands, failing unless every scenario checked is met.
    Check {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
        /// A scenario's name, such as "With breakdowns"; again for more. Every one if left out.
        #[arg(long = "scenario")]
        scenarios: Vec<String>,
    },
    /// Debugs a model's user code: runs it, stopping just before a hook is called, or at a line
    /// of a module's sources, shows the call, the objects around it and what the call will do,
    /// or the lines, call stack and variables, then takes commands, one letter and Enter each:
    /// c continue, s step, i step into, b breakpoints, o objects, t try, q quit, ? help.
    Debug {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`; or give --run.
        path: Option<String>,
        /// A stored run to reproduce, such as `run-3`, instead of the model file.
        #[arg(long)]
        run: Option<String>,
        /// With --run, which observation.
        #[arg(long)]
        observation: Option<u32>,
        #[arg(long)]
        seed: Option<u64>,
        #[arg(long)]
        deterministic: bool,
        /// Where the run ends: a day for a model file, its own end for a run.
        #[arg(long)]
        to: Option<String>,
        /// Where to stop, as `key=value,...` with function, object, hook, on_change (an
        /// observer's row by its attribute, `object=F03,on_change=failed`), call and after, or a
        /// bare function (with a dot) or instance, or a line of code as `lib.rs:12` or
        /// `module=routing,line=12`; again for more. Every call if left out.
        #[arg(long = "break")]
        breakpoints: Vec<String>,
    },
    /// Runs an experiment on a model file in a models folder, waits for it, prints its results
    /// and keeps them in the folder's results store.
    Run {
        #[command(flatten)]
        project: Project,
        /// The model file, as a path inside the models folder, such as `line.json`.
        #[arg(long)]
        model: String,
        /// The experiment's seed. Observation k gets its own seed from it.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Runs it in one of the model's scenarios, by name: with the scenario's length, warm-up,
        /// number of runs and changed values, judging the expectations that count in it. Without
        /// one, nothing is judged.
        #[arg(long, conflicts_with_all = ["length", "warm_up", "observations", "deterministic"])]
        scenario: Option<String>,
        /// Simulated length of each observation after the warm-up, such as `8h`, `8:00:00` or
        /// `30d`. A day if left out.
        #[arg(long)]
        length: Option<String>,
        /// Simulated time at the start of each observation that its statistics leave out.
        #[arg(long)]
        warm_up: Option<String>,
        /// How many observations, run in parallel, one per CPU core. 10 if left out, as for
        /// agents.
        #[arg(long)]
        observations: Option<u32>,
        /// A name for the run, such as `baseline`.
        #[arg(long)]
        label: Option<String>,
        /// Runs without randomness: no object fails. One observation unless
        /// --observations says otherwise.
        #[arg(long)]
        deterministic: bool,
    },
    /// Lists the vocabulary of figures, which expectations and the results store name, with
    /// their meanings, units and scopes.
    Figures {
        #[command(flatten)]
        project: Project,
        /// Only one built-in class's figures, such as Station, or `model`, `MU` or `layout`.
        #[arg(long)]
        of: Option<String>,
    },
    /// Gives the form of one kind of line or value crabsim reads, with examples: expectation,
    /// entering_mu, distribution_rules, process_time_rules, failures, work_plan, time,
    /// on_change, scenario, types, hall, layout_rule or table.
    Syntax {
        #[command(flatten)]
        project: Project,
        /// The kind, such as entering_mu.
        kind: String,
    },
    /// Lists the runs in a models folder's results store, newest first, by people and agents.
    Runs {
        #[command(flatten)]
        project: Project,
    },
    /// Prints a run's results: by default every Drain and the most blocked and failed objects.
    Results {
        #[command(flatten)]
        project: Project,
        /// The run's id, such as `run-3`.
        run: String,
        /// An instance to show instead of the summary. Give it more than once for more.
        #[arg(long = "object")]
        objects: Vec<String>,
        /// A class whose instances to show instead of the summary. Give it more than once for more.
        #[arg(long = "class")]
        classes: Vec<String>,
        /// Also every observation: its seed, events, wall time and any error.
        #[arg(long)]
        values: bool,
    },
    /// Queries the results store with one read-only SQL SELECT.
    Query {
        #[command(flatten)]
        project: Project,
        /// Such as "SELECT id, label, state FROM runs".
        sql: String,
    },
    /// Changes a model file with a line of commands, all or nothing, as run_commands does and the
    /// window's : line, such as "set Mill 1.process_time 0:45; connect Mill 1 > Out", saving it
    /// even with problems, which it counts (`crabsim validate` lists them).
    Edit {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
        /// The commands, separated by ;, or `-` to read them from stdin, one a line.
        commands: String,
        /// The hash of the file as you read it: refused if it changed since.
        #[arg(long)]
        expected_hash: Option<String>,
        /// Make this change even while an agent holds the file, which keeps its claim and reads
        /// the model again before its next change.
        #[arg(long)]
        take_over: bool,
    },
    /// Shows every attribute of an instance or class, its value and where it comes from.
    Attributes {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
        /// The instance's name, or the class's with --class.
        name: String,
        /// The name is a class's.
        #[arg(long)]
        class: bool,
    },
    /// Checks a model file: every problem, which stops it running, and every warning, what can
    /// run but is probably a mistake. Fails if it has problems.
    Validate {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
    },
    /// Allows crabsim to install the Rust that builds code modules (Rust 1.99.1, about 190 MB,
    /// from static.rust-lang.org, checked by SHA-256), then installs it, showing its progress:
    /// for one models folder or crabsim file, or for good without it or with --for-good.
    Allow {
        /// What to allow: `rust`.
        #[arg(value_parser = ["rust"])]
        what: String,
        /// Only for this models folder.
        #[arg(long)]
        models: Option<PathBuf>,
        /// Only for this crabsim file.
        #[arg(long, conflicts_with = "models")]
        file: Option<PathBuf>,
        /// For every models folder and crabsim file.
        #[arg(long)]
        for_good: bool,
    },
    /// Shows what a crabsim file brings that this computer hasn't seen: texts for agents, which no
    /// agent gets, and code that may use CSV files beside the file, which it may not, before you say
    /// yes with --allow. This computer remembers it, and asks again about what changes (ADR 0049).
    Unseen {
        /// The crabsim file.
        #[arg(long)]
        file: PathBuf,
        /// Says yes to the `texts` or the `code` shown, or to both, separated by a comma.
        #[arg(long, value_delimiter = ',', value_parser = ["texts", "code"])]
        allow: Vec<String>,
    },
    /// Lists the skills an agent on a models folder can have, or copies them where a harness
    /// started there looks for them (ADR 0035): crabsim's, replaced by your own of the same name in
    /// agent/skills/ in your crabsim folder, and those by the models folder's. A copy is marked as
    /// crabsim's, so a folder of your own of the same name stays.
    Skills {
        /// `list` or `install`.
        #[arg(value_parser = ["list", "install"])]
        action: String,
        #[command(flatten)]
        project: Project,
        /// The harness's skill folder to copy into, inside the models folder, such as
        /// `.claude/skills`; both `.claude/skills` and `.agents/skills` if left out.
        #[arg(long)]
        into: Option<PathBuf>,
    },
    /// Accepts a model file changed outside crabsim, such as by a text editor or git, as it is,
    /// so crabsim may change it again.
    Adopt {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
    },
    /// Lists a model file's change history, newest first: who changed what, and when.
    History {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
        /// The most changes to list, 50 if left out.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Undoes the latest change to a model file, which is then exactly as it was before it.
    Undo {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
        /// How many steps. A step is one change, or everything one command made.
        #[arg(long, default_value_t = 1)]
        steps: usize,
        /// Undo also an agent's change or a change adopted from outside crabsim, which is
        /// otherwise only listed.
        #[arg(long)]
        yes: bool,
        /// Undo even while an agent holds the file, which keeps its claim and reads the model
        /// again before its next change.
        #[arg(long)]
        take_over: bool,
    },
    /// Brings back the change to a model file that was last undone.
    Redo {
        #[command(flatten)]
        project: Project,
        /// The model file, such as `line.json`.
        path: String,
        /// How many steps.
        #[arg(long, default_value_t = 1)]
        steps: usize,
        /// Redo even while an agent holds the file.
        #[arg(long)]
        take_over: bool,
    },
    /// Compares two runs, such as a model and a variant: each figure's difference b minus a with
    /// its 95% interval, paired where the runs drew the same random numbers.
    Compare {
        #[command(flatten)]
        project: Project,
        /// The base run, such as `run-3`.
        a: String,
        /// The run compared with it.
        b: String,
        /// An instance to compare instead of the default. Give it more than once for more.
        #[arg(long = "object")]
        objects: Vec<String>,
        /// A class whose instances to compare instead of the default.
        #[arg(long = "class")]
        classes: Vec<String>,
    },
    /// Shows which agents hold which model files, with their goals, and manages their claims, as
    /// the user.
    Editors {
        #[command(subcommand)]
        action: EditorsAction,
    },
    /// Sums up a model: its classes, Sources and Drains, where the flow branches and merges, how
    /// each Source reaches the Drains, loops, dead ends and problems.
    Describe {
        #[command(flatten)]
        on: WhichModel,
    },
    /// Answers a question about a model's structure.
    Graph {
        #[command(subcommand)]
        kind: GraphKind,
    },
    /// Writes a model as a graph for other tools into the models folder's `exports` folder,
    /// replacing an earlier export of it in the same format.
    Export {
        #[command(flatten)]
        on: WhichModel,
        /// `cypher`, `neo4j-csv` or `graphml`.
        #[arg(long)]
        format: String,
    },
}

/// Which model `describe`, `graph` and `export` are about: a file, as for `run`, or the model a
/// run ran.
#[derive(Args, Debug)]
struct WhichModel {
    #[command(flatten)]
    project: Project,
    /// The model file, such as `line.json`. Or give --run.
    #[arg(long)]
    model: Option<String>,
    /// A run, such as `run-3`: the model it ran.
    #[arg(long)]
    run: Option<String>,
}

#[derive(Subcommand, Debug)]
enum GraphKind {
    /// An instance's predecessors and successors.
    Neighbours {
        #[command(flatten)]
        on: WhichModel,
        name: String,
    },
    /// Every instance that can reach this one, nearest first.
    Upstream {
        #[command(flatten)]
        on: WhichModel,
        name: String,
        /// At most this many connections away.
        #[arg(long)]
        steps: Option<usize>,
    },
    /// Every instance this one can reach, nearest first.
    Downstream {
        #[command(flatten)]
        on: WhichModel,
        name: String,
        /// At most this many connections away.
        #[arg(long)]
        steps: Option<usize>,
    },
    /// The routes from one instance to another, shortest first, and how many there are, or with
    /// --weight or --figure, by the total of what their objects weigh.
    Paths {
        #[command(flatten)]
        on: WhichModel,
        from: String,
        to: String,
        /// Weigh each object by an attribute, resolved through inheritance, times in seconds:
        /// process_time, interval, starting_mus or capacity.
        #[arg(long, conflicts_with = "figure")]
        weight: Option<String>,
        /// Weigh each object by a figure of the run given with --run, the mean over its
        /// observations, such as working_share.
        #[arg(long)]
        figure: Option<String>,
        /// The largest totals first, as for a critical path, rather than the smallest.
        #[arg(long)]
        largest: bool,
        /// Only the routes MUs of this class can take, as the rules decide. From a Source, its
        /// MU class when left out.
        #[arg(long)]
        mu_class: Option<String>,
    },
    /// The instances within some connections of one, either way, and the connections between them.
    SubgraphAround {
        #[command(flatten)]
        on: WhichModel,
        name: String,
        /// How many connections away, 2 if left out.
        #[arg(long)]
        steps: Option<usize>,
    },
    /// The instances that meet every criterion given.
    FindInstances {
        #[command(flatten)]
        on: WhichModel,
        /// Part of the name, ignoring case.
        #[arg(long)]
        name_contains: Option<String>,
        /// Of this class or one derived from it, such as `Station`.
        #[arg(long)]
        class: Option<String>,
        /// Part of the description, ignoring case.
        #[arg(long)]
        description_contains: Option<String>,
        /// A condition such as "process_time > 0:30", with =, <, >, <= or >=. Give it more than
        /// once for more.
        #[arg(long = "where")]
        conditions: Vec<String>,
        /// An attribute set on the instance itself rather than inherited.
        #[arg(long)]
        set_on_instance: Option<String>,
    },
    /// How a Source or Station picks the successor for its MU, with its successors in the order
    /// it ranks them.
    Distribution {
        #[command(flatten)]
        on: WhichModel,
        name: String,
    },
    /// The classes from the built-in classes down, or below one class.
    ClassTree {
        #[command(flatten)]
        on: WhichModel,
        /// Only this class and those derived from it.
        #[arg(long)]
        class: Option<String>,
        /// Also each class's own instances.
        #[arg(long)]
        instances: bool,
    },
}

#[derive(Subcommand, Debug)]
enum EditorsAction {
    /// Shows who holds a model file, or every file someone holds: each agent's claim with its
    /// goal and what it's doing, and the blocked agents.
    Show {
        #[command(flatten)]
        project: Project,
        path: Option<String>,
    },
    /// Ends an agent's claim on a model file at once.
    Revoke {
        #[command(flatten)]
        project: Project,
        path: String,
    },
    /// Blocks an agent session from changing models in the folder until unblocked.
    Block {
        #[command(flatten)]
        project: Project,
        agent: String,
    },
    /// Lets a blocked agent claim and change models again.
    Unblock {
        #[command(flatten)]
        project: Project,
        agent: String,
    },
}

fn length(typed: &str) -> Result<SimTime, String> {
    parse_time(typed).ok_or_else(|| "not a time: write it as 300s, 5min, 2h, 30d, 1:30, 8:00:00, 30d 12:00:00 or 300 for seconds".to_string())
}


/// The user's answer to a request, as `crabsim answer` takes it.
#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum AnswerArg {
    Accept,
    #[value(alias = "ask_for_changes")]
    AskForChanges,
    Decline,
}

impl AnswerArg {
    fn name(self) -> &'static str {
        match self {
            AnswerArg::Accept => "accept",
            AnswerArg::AskForChanges => "ask_for_changes",
            AnswerArg::Decline => "decline",
        }
    }
}

/// The agent whose shell the CLI runs in, which it acts as unless told `--as-user` (ADR 0033):
/// `CRABSIM_AGENT`, which crabsim's chat sets for the agent it starts, else a harness's own
/// variable, Claude Code's `CLAUDECODE=1` read as `claude-code`.
fn shell_agent(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(name) = var("CRABSIM_AGENT").map(|name| name.trim().to_string()).filter(|name| !name.is_empty()) {
        return Some(name);
    }
    var("CLAUDECODE").filter(|value| value.trim() == "1").map(|_| "claude-code".to_string())
}

/// The agent the CLI acts as for every command but `call --agent`, `None` for the user.
static SHELL_AGENT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

fn acting_agent() -> Option<String> {
    SHELL_AGENT.get().cloned().flatten()
}

fn main() -> ExitCode {
    let _ = env_logger::try_init();
    let opts = Opts::parse();
    let _ = SHELL_AGENT.set(if opts.as_user { None } else { shell_agent(|name| std::env::var(name).ok()) });
    // Said before anything runs, so a person or an agent with a shell sees it (issue 228).
    let out_of_date = OutOfDate::now();
    if let Some(warning) = out_of_date.as_ref().map(staleness) {
        eprintln!("{warning}");
    }
    let outcome = match opts.command {
        None => return single_run(&opts.single),
        Some(Command::New { file, from: None, .. }) => crabsim_catalogue::make_file(&file).map(|()| {
            println!("Made {}. Commands work on it with --file.", file.display());
            true
        }),
        Some(Command::New { file, from: Some(folder), models }) => {
            let chosen = (!models.is_empty()).then_some(models.as_slice());
            crabsim_catalogue::make_file_from_folder(&folder, chosen, &file, &crabsim_catalogue::default_home()).map(|made| {
                print!("{}", tables::made_from_folder(&made, &file));
                true
            })
        }
        Some(Command::Copy { project, to }) => catalogue(&project).and_then(|catalogue| {
            let copy = catalogue.call("save_copy", json!({ "to": from_here(&to) }))?;
            println!("Wrote {}, {}.", to.display(), tables::size(copy["bytes"].as_u64().unwrap_or(0)));
            Ok(true)
        }),
        Some(Command::Share { project, to, runs, no_results }) => catalogue(&project).and_then(|catalogue| {
            let mut input = json!({ "to": from_here(&to) });
            if no_results || !runs.is_empty() {
                input["runs"] = json!(runs);
            }
            let copy = catalogue.call("share_copy", input)?;
            print!("{}", tables::shared(&copy, &to));
            Ok(true)
        }),
        Some(Command::Size { project }) => catalogue(&project).and_then(|catalogue| {
            print!("{}", tables::sizes(&catalogue.call("get_size", json!({}))?));
            Ok(true)
        }),
        Some(Command::MakeSmaller { project, mut runs, old_runs, history }) => catalogue(&project).and_then(|catalogue| {
            if old_runs {
                let size = catalogue.call("get_size", json!({}))?;
                let old = size["runs"].as_array().into_iter().flatten().filter(|run| run["old"] == true);
                runs.extend(old.filter_map(|run| run["run"].as_str().map(str::to_string)));
            }
            let done = catalogue.call("make_smaller", json!({ "runs": runs, "history": history }))?;
            print!("{}", tables::made_smaller(&done, history));
            Ok(true)
        }),
        Some(Command::ReadableFolder { project, folder, off, replace }) => catalogue(&project).and_then(|catalogue| {
            let now = match folder {
                Some(folder) => catalogue.call("set_readable_folder", json!({ "folder": from_here(&folder), "replace": replace }))?,
                None if off => catalogue.call("set_readable_folder", json!({}))?,
                None => catalogue.call("get_readable_folder", json!({}))?,
            };
            print!("{}", tables::readable_folder(&now));
            Ok(now.get("problem").is_none())
        }),
        Some(Command::Saving { project, automatic }) => opened(&project, acting_agent()).and_then(|catalogue| saving(&catalogue, automatic)),
        Some(Command::Save { project }) => opened(&project, acting_agent()).and_then(|catalogue| {
            let saved = catalogue.call("save_project", json!({}))?;
            println!("{}", tables::unsaved(&saved["saved"]).map_or("Nothing waited to be saved.".to_string(), |what| format!("Saved {what}.")));
            Ok(true)
        }),
        Some(Command::Discard { project, yes }) => opened(&project, acting_agent()).and_then(|catalogue| discard(&catalogue, yes)),
        Some(Command::Operations { name, json, agent }) => return operations(name.as_deref(), json, agent.is_some()),
        Some(Command::Call { project, agent, operation, input }) => return call(&project, agent.or_else(acting_agent), &operation, input.as_deref(), out_of_date.as_ref()),
        Some(Command::Status { project, path }) => catalogue(&project).and_then(|catalogue| {
            let status = catalogue.call("get_status", json!({ "path": path, "full": true }))?;
            print!("{}", tables::status(&status));
            Ok(true)
        }),
        Some(Command::Answer { project, path, request, answer, comment }) => catalogue(&project).and_then(|catalogue| {
            let mut input = json!({ "path": path, "request": request, "answer": answer.name() });
            if let Some(comment) = comment {
                input["comment"] = json!(comment);
            }
            let answered = catalogue.call("answer_request", input)?;
            let said = match answer {
                AnswerArg::Accept => {
                    let agreed: Vec<&str> = answered["agreed"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    let taken: Vec<&str> = answered["taken_out"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    let scenarios: Vec<&str> = answered["scenarios"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    let mut said = format!("Accepted {request} in {path}");
                    if !agreed.is_empty() {
                        said += &format!(": {} agreed", agreed.join(", "));
                    }
                    if !taken.is_empty() {
                        said += &format!(", {} taken out", taken.join(", "));
                    }
                    if !scenarios.is_empty() {
                        said += &format!(", scenario{} {} set", if scenarios.len() == 1 { "" } else { "s" }, scenarios.join(", "));
                    }
                    let gone: Vec<&str> = answered["scenarios_taken_out"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    if !gone.is_empty() {
                        said += &format!(", scenario{} {} taken out", if gone.len() == 1 { "" } else { "s" }, gone.join(", "));
                    }
                    said
                }
                AnswerArg::AskForChanges => format!("Asked for changes to {request} in {path}: its agent works them in, and it waits for you again"),
                AnswerArg::Decline => format!("Declined {request} in {path}"),
            };
            println!("{said}");
            Ok(true)
        }),
        Some(Command::Check { project, path, scenarios }) => catalogue(&project).and_then(|catalogue| {
            let checked = catalogue.call("run_scenarios", json!({ "path": path, "names": scenarios }))?;
            let started = checked["started"].as_array().cloned().unwrap_or_default();
            let mut names = Vec::new();
            for run in checked["runs"].as_array().into_iter().flatten() {
                eprintln!("{} \"{}\" by {}", if started.contains(&run["scenario"]) { "Checking" } else { "Already checked" }, run["scenario"].as_str().unwrap_or_default(), run["run"].as_str().unwrap_or_default());
                names.push(run["scenario"].clone());
            }
            catalogue.wait_for_runs();
            let status = catalogue.call("get_status", json!({ "path": path, "full": true }))?;
            print!("{}", tables::status(&status));
            // Checked whole, the model must meet its layout rules too, which no scenario holds.
            let rules = || status["expectations"].as_array().into_iter().flatten().any(|line| line["layout_rule"].is_object() && line["verdict"] != "met");
            if scenarios.is_empty() && rules() {
                return Ok(false);
            }
            // One without an agreed line has no verdict, and nothing in it is unmet.
            let unmet = |scenario: &&Value| names.contains(&scenario["name"]) && scenario["verdict"].as_str().is_some_and(|verdict| verdict != "met");
            Ok(!status["scenarios"].as_array().into_iter().flatten().any(|scenario| unmet(&scenario)))
        }),
        Some(Command::Debug { project, path, run, observation, seed, deterministic, to, breakpoints }) => catalogue(&project).and_then(|catalogue| {
            let mut input = which(path, run);
            if let Some(observation) = observation {
                input["observation"] = json!(observation);
            }
            if let Some(seed) = seed {
                input["seed"] = json!(seed);
            }
            if deterministic {
                input["deterministic"] = json!(true);
            }
            if let Some(to) = to {
                input["to"] = json!(to);
            }
            if !breakpoints.is_empty() {
                input["breakpoints"] = json!(breakpoints.iter().map(|typed| debug::breakpoint(typed)).collect::<Result<Vec<_>, _>>()?);
            }
            debug::run(&catalogue, input, std::io::stdin().lock(), &mut std::io::stdout())
        }),
        Some(Command::Run { project, model, seed, scenario, length, warm_up, observations, label, deterministic }) => catalogue(&project).and_then(|catalogue| {
            let mut input = json!({ "model": model, "seed": seed });
            if let Some(scenario) = scenario {
                input["scenario"] = json!(scenario);
            } else {
                input["length"] = json!(length.unwrap_or_else(|| "1d".to_string()));
                input["deterministic"] = json!(deterministic);
            }
            if let Some(observations) = observations {
                input["observations"] = json!(observations);
            }
            if let Some(warm_up) = warm_up {
                input["warm_up"] = json!(warm_up);
            }
            if let Some(label) = label {
                input["label"] = json!(label);
            }
            run(&catalogue, input)
        }),
        Some(Command::Runs { project }) => catalogue(&project).and_then(|catalogue| runs(&catalogue)),
        Some(Command::Figures { project, of }) => catalogue(&project).and_then(|catalogue| {
            let figures = catalogue.call("list_figures", json!({ "of": of }))?;
            print!("{}", tables::figures(&figures));
            Ok(true)
        }),
        Some(Command::Syntax { project, kind }) => catalogue(&project).and_then(|catalogue| {
            let syntax = catalogue.call("syntax", json!({ "kind": kind }))?;
            print!("{}", tables::syntax(&syntax));
            Ok(true)
        }),
        Some(Command::Results { project, run, objects, classes, values }) => catalogue(&project).and_then(|catalogue| {
            let mut input = json!({ "run": run, "values": values, "min_max": true, "figures": "all" });
            if !objects.is_empty() {
                input["objects"] = json!(objects);
            }
            if !classes.is_empty() {
                input["classes"] = json!(classes);
            }
            let results = catalogue.call("run_results", input)?;
            print!("{}", tables::results(&results));
            Ok(true)
        }),
        Some(Command::Query { project, sql }) => catalogue(&project).and_then(|catalogue| {
            let result = catalogue.call("query_results", json!({ "sql": sql }))?;
            print!("{}", tables::query(&result));
            Ok(true)
        }),
        Some(Command::Edit { project, path, commands, expected_hash, take_over }) => catalogue(&project).and_then(|catalogue| {
            let commands = if commands == "-" {
                let mut text = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut text).map_err(|error| OperationError::invalid_input(format!("the commands can't be read from stdin: {error}")))?;
                without_byte_order_mark(&text).lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("; ")
            } else {
                commands
            };
            let mut input = json!({ "path": path, "commands": commands });
            if let Some(expected_hash) = expected_hash {
                input["expected_hash"] = json!(expected_hash);
            }
            catalogue.set_take_over(take_over);
            let ran = catalogue.call("run_commands", input).map_err(take_over_hint)?;
            print!("{}", tables::ran(&ran));
            Ok(true)
        }),
        Some(Command::Attributes { project, path, name, class }) => catalogue(&project).and_then(|catalogue| {
            let target = if class { json!({ "class": name }) } else { json!({ "instance": name }) };
            let got = catalogue.call("get_attributes", json!({ "path": path, "target": target, "all": true }))?;
            print!("{}", tables::attributes(&name, &got));
            Ok(true)
        }),
        Some(Command::Validate { project, path }) => catalogue(&project).and_then(|catalogue| {
            let validated = catalogue.call("validate_model", json!({ "path": path }))?;
            print!("{}", tables::validated(&validated));
            Ok(validated["valid"] == true)
        }),
        Some(Command::Allow { what: _, models, file, for_good }) => {
            let project = (models.is_some() || file.is_some()).then_some(Project { models, file });
            allow_rust(project.as_ref(), for_good)
        }
        Some(Command::Unseen { file, allow }) => catalogue(&Project { models: None, file: Some(file) }).and_then(|catalogue| unseen(&catalogue, &allow)),
        Some(Command::Skills { action, project, into }) => catalogue(&project).and_then(|catalogue| skills(&catalogue, &action, into.as_deref())),
        Some(Command::Adopt { project, path }) => catalogue(&project).and_then(|catalogue| {
            let adopted = catalogue.call("adopt_model", json!({ "path": path }))?;
            print!("{}", tables::adopted(&adopted));
            Ok(true)
        }),
        Some(Command::History { project, path, limit }) => catalogue(&project).and_then(|catalogue| {
            let mut input = json!({ "path": path });
            if let Some(limit) = limit {
                input["limit"] = json!(limit);
            }
            print!("{}", tables::history(&catalogue.call("get_history", input)?));
            Ok(true)
        }),
        Some(Command::Undo { project, path, steps, yes, take_over }) => catalogue(&project).and_then(|catalogue| {
            // An agent's change and a change from outside are only undone when asked for by name.
            if !yes {
                let history = catalogue.call("get_history", json!({ "path": path, "limit": 200 }))?;
                let asks = tables::undo_asks(&history, steps);
                if !asks.is_empty() {
                    return Err(OperationError::invalid_input(format!("this would undo what you didn't change yourself:\n{asks}Give --yes to undo it")));
                }
            }
            catalogue.set_take_over(take_over);
            let undone = catalogue.call("undo_model", json!({ "path": path, "steps": steps })).map_err(take_over_hint)?;
            print!("{}", tables::stepped(&undone, "undone", "Undone"));
            Ok(true)
        }),
        Some(Command::Redo { project, path, steps, take_over }) => catalogue(&project).and_then(|catalogue| {
            catalogue.set_take_over(take_over);
            let redone = catalogue.call("redo_model", json!({ "path": path, "steps": steps })).map_err(take_over_hint)?;
            print!("{}", tables::stepped(&redone, "redone", "Redone"));
            Ok(true)
        }),
        Some(Command::Compare { project, a, b, objects, classes }) => catalogue(&project).and_then(|catalogue| {
            let mut input = json!({ "a": a, "b": b });
            if !objects.is_empty() {
                input["objects"] = json!(objects);
            }
            if !classes.is_empty() {
                input["classes"] = json!(classes);
            }
            let compared = catalogue.call("compare_runs", input)?;
            print!("{}", tables::compared(&compared));
            Ok(true)
        }),
        Some(Command::Editors { action }) => editors(action),
        Some(Command::Describe { on }) => catalogue(&on.project).and_then(|catalogue| {
            let described = catalogue.call("describe_model", which(on.model, on.run))?;
            print!("{}", tables::described(&described));
            Ok(true)
        }),
        Some(Command::Graph { kind }) => graph(kind),
        Some(Command::Export { on, format }) => catalogue(&on.project).and_then(|catalogue| {
            let mut input = which(on.model, on.run);
            input["format"] = json!(format);
            let exported = catalogue.call("export_model", input)?;
            print!("{}", tables::exported(&exported));
            Ok(true)
        }),
    };
    match outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{}", as_user_hint(error.to_string()));
            ExitCode::FAILURE
        }
    }
}

/// A refusal of the user's own operation in an agent's shell, with how a person typing there acts
/// as the user.
fn as_user_hint(message: String) -> String {
    match acting_agent() {
        Some(agent) if message.contains("only for the user") => {
            format!("{message}\nThis is {agent}'s shell, so crabsim acts as that agent here. A person typing here gives --as-user")
        }
        _ => message,
    }
}

/// The user's view of the agents' claims, and their controls, each one operation. Taking and
/// releasing a file stay in the window: the CLI's own right lasts one command, through
/// `edit --take-over`.
fn editors(action: EditorsAction) -> Result<bool, OperationError> {
    match action {
        EditorsAction::Show { project, path } => {
            let input = path.as_ref().map_or_else(|| json!({}), |path| json!({ "path": path }));
            let catalogue = catalogue(&project)?;
            let editors = catalogue.call("get_editors", input)?;
            print!("{}", tables::editors(&editors));
        }
        EditorsAction::Revoke { project, path } => {
            let catalogue = catalogue(&project)?;
            let revoked = catalogue.call("revoke_claim", json!({ "path": path }))?;
            println!("{}'s claim on {path} ended", revoked["revoked"].as_str().unwrap_or("the agent"));
        }
        EditorsAction::Block { project, agent } => {
            let catalogue = catalogue(&project)?;
            catalogue.call("block_agent", json!({ "agent": agent }))?;
            println!("{agent} is blocked from changing models in this folder");
        }
        EditorsAction::Unblock { project, agent } => {
            let catalogue = catalogue(&project)?;
            catalogue.call("unblock_agent", json!({ "agent": agent }))?;
            println!("{agent} may claim and change models again");
        }
    }
    Ok(true)
}

/// `path` or `run` as an operation takes them. Neither or both is left for it to refuse.
fn which(path: Option<String>, run: Option<String>) -> Value {
    let mut input = json!({});
    if let Some(path) = path {
        input["path"] = json!(path);
    }
    if let Some(run) = run {
        input["run"] = json!(run);
    }
    input
}

/// A condition such as `process_time > 0:30`, as `find_instances` takes it.
fn condition(typed: &str) -> Result<Value, OperationError> {
    let found = (0..typed.len())
        .filter(|&at| typed.is_char_boundary(at))
        .find_map(|at| [">=", "<=", "=", "<", ">"].into_iter().find(|op| typed[at..].starts_with(op)).map(|op| (at, op)));
    let refused = || {
        OperationError::invalid_input(format!(
            "`{typed}` isn't a condition: write it as an attribute, =, <, >, <= or >=, and a value, such as \"process_time > 0:30\""
        ))
    };
    let (at, op) = found.ok_or_else(refused)?;
    let attribute = typed[..at].trim();
    let value = typed[at + op.len()..].trim();
    if attribute.is_empty() || value.is_empty() {
        return Err(refused());
    }
    let value = value.parse::<u64>().map_or_else(|_| json!(value), |number| json!(number));
    Ok(json!({ "attribute": attribute, "op": op, "value": value }))
}

/// A question about a model's structure, answered as tables.
fn graph(kind: GraphKind) -> Result<bool, OperationError> {
    let (on, query) = match kind {
        GraphKind::Neighbours { on, name } => (on, json!({ "kind": "neighbours", "name": name })),
        GraphKind::Upstream { on, name, steps } => (on, json!({ "kind": "upstream", "name": name, "steps": steps })),
        GraphKind::Downstream { on, name, steps } => (on, json!({ "kind": "downstream", "name": name, "steps": steps })),
        GraphKind::Paths { on, from, to, weight, figure, largest, mu_class } => {
            let weight = match (weight, figure) {
                (Some(attribute), _) => json!({ "attribute": attribute }),
                (None, Some(figure)) => json!({ "figure": figure }),
                (None, None) => Value::Null,
            };
            let order = if largest { json!("largest") } else { Value::Null };
            (on, json!({ "kind": "paths", "from": from, "to": to, "weight": weight, "order": order, "mu_class": mu_class }))
        }
        GraphKind::SubgraphAround { on, name, steps } => (on, json!({ "kind": "subgraph_around", "name": name, "steps": steps })),
        GraphKind::FindInstances { on, name_contains, class, description_contains, conditions, set_on_instance } => {
            let conditions = conditions.iter().map(|typed| condition(typed)).collect::<Result<Vec<_>, _>>()?;
            let query = json!({
                "kind": "find_instances",
                "name_contains": name_contains,
                "class": class,
                "description_contains": description_contains,
                "conditions": if conditions.is_empty() { Value::Null } else { json!(conditions) },
                "set_on_instance": set_on_instance,
            });
            (on, query)
        }
        GraphKind::Distribution { on, name } => (on, json!({ "kind": "distribution", "name": name })),
        GraphKind::ClassTree { on, class, instances } => (on, json!({ "kind": "class_tree", "class": class, "instances": instances })),
    };
    // Options not given are left out, as the operation's schema wants, rather than null.
    let query: serde_json::Map<String, Value> = query.as_object().expect("a query is an object").iter().filter(|(_, value)| !value.is_null()).map(|(key, value)| (key.clone(), value.clone())).collect();
    let catalogue = catalogue(&on.project)?;
    let mut input = which(on.model, on.run);
    input["query"] = Value::Object(query);
    let answer = catalogue.call("query_model", input)?;
    print!("{}", tables::answer(&answer));
    Ok(true)
}

/// Shows what a crabsim file brings that this computer hasn't seen, and says yes to what `allow` names
/// of exactly that.
fn unseen(catalogue: &Catalogue, allow: &[String]) -> Result<bool, OperationError> {
    let waiting = catalogue.call("list_unseen", json!({}))?;
    print!("{}", tables::unseen(&waiting));
    let allowed = |what: &str| allow.iter().any(|allowed| allowed == what);
    let mut input = json!({});
    if allowed("texts") {
        input["texts"] = waiting["texts"].as_array().into_iter().flatten().map(|text| text["hash"].clone()).collect();
    }
    if allowed("code") && waiting["code"].is_object() {
        input["code"] = waiting["code"]["hash"].clone();
    }
    if input["texts"].as_array().is_some_and(|texts| !texts.is_empty()) || input["code"].is_string() {
        let (texts, code) = (input["texts"].as_array().is_some_and(|texts| !texts.is_empty()), input["code"].is_string());
        catalogue.call("allow_unseen", input)?;
        if texts {
            println!("Allowed: agents started from now on get these texts.");
        }
        if code {
            println!("Allowed: runs from now on use the CSV files.");
        }
    }
    Ok(true)
}

/// Lists the skills an agent on the folder can have, or installs them into harnesses' folders.
fn skills(catalogue: &Catalogue, action: &str, into: Option<&std::path::Path>) -> Result<bool, OperationError> {
    let skills = catalogue.skills();
    if catalogue.texts_waiting() > 0 {
        eprintln!("The crabsim file brings texts for agents this computer hasn't seen, left out here: `crabsim unseen` shows them");
    }
    if action == "list" {
        for skill in &skills {
            let from = match skill.origin {
                crabsim_catalogue::SkillOrigin::Crabsim => "crabsim's".to_string(),
                _ => skill.folder.as_ref().map_or_else(String::new, |folder| folder.place().display().to_string()),
            };
            println!("{}  ({from})\n    {}", skill.name, skill.description);
        }
        return Ok(true);
    }
    let root = catalogue.folder().root();
    let folders: Vec<PathBuf> = match into {
        Some(into) if !into.components().all(|part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir)) => {
            return Err(OperationError::invalid_input(format!("{} is outside the models folder: name a folder inside it, such as .claude/skills", into.display())));
        }
        Some(into) => vec![root.join(into)],
        None => crabsim_catalogue::HARNESS_SKILL_FOLDERS.iter().map(|folder| root.join(folder)).collect(),
    };
    for folder in folders {
        let installed = crabsim_catalogue::install_skills(&skills, &folder).map_err(|error| OperationError::run_error(error.to_string()))?;
        println!("Copied {} into {}.", installed.copied.join(", "), installed.folder.display());
        if !installed.kept.is_empty() {
            println!("Left your own {} there as they are.", installed.kept.join(", "));
        }
        if !installed.removed.is_empty() {
            println!("Took away crabsim's earlier copies of {}.", installed.removed.join(", "));
        }
    }
    Ok(true)
}

/// Allows the Rust that builds code modules, for a models folder or for good, and installs it.
fn allow_rust(project: Option<&Project>, for_good: bool) -> Result<bool, OperationError> {
    use crabsim_catalogue::rust;
    let home = match project {
        Some(project) => {
            let catalogue = catalogue(project)?;
            catalogue.call("allow_rust", json!({ "for_good": for_good }))?;
            catalogue.home().to_path_buf()
        }
        None => {
            let home = crabsim_catalogue::default_home();
            rust::allow_for_good(&home).map_err(OperationError::run_error)?;
            home
        }
    };
    let whom = match project {
        Some(project) if !for_good => project.word(),
        _ => "every models folder and crabsim file",
    };
    println!("Allowed Rust {} for {whom}.", rust::RUST_VERSION);
    if let Some(toolchain) = rust::Toolchain::installed(&home) {
        toolchain.sync_guest().map_err(OperationError::run_error)?;
        println!("It is installed in {}.", rust::Toolchain::folder(&home).display());
        return Ok(true);
    }
    let pins = rust::host().and_then(rust::pins_for).ok_or_else(|| OperationError::run_error("Rust has no compiler crabsim installs for this computer".to_string()))?;
    println!("Installing it into {} (about {} MB) ...", rust::Toolchain::folder(&home).display(), rust::download_megabytes());
    let mut last = String::new();
    rust::install_into(&home, &pins, &rust::Https::default(), &mut |step| {
        if step != last {
            eprint!("\r{step:<70}");
            last = step;
        }
        true
    })
    .map_err(OperationError::run_error)?;
    eprintln!();
    println!("Installed. Agents can build code with build_code now.");
    Ok(true)
}

/// The catalogue on `project` as the user, or in an agent's shell as that agent (ADR 0033).
fn catalogue(project: &Project) -> Result<Catalogue, OperationError> {
    let catalogue = opened(project, acting_agent())?;
    if let Some(looking) = catalogue.looking() {
        eprintln!("{}", looking.notice());
    }
    if let Some(problem) = catalogue.take_readable_folder_problem() {
        eprintln!("{problem}");
    }
    if let Some(left) = catalogue.left_unsaved() {
        eprintln!("this crabsim file holds {} since {} that were never saved: `crabsim save` keeps them, `crabsim discard` goes back to the last save", left.count(), left.since);
    }
    Ok(catalogue)
}

/// `path` as the person typed it, from the folder their shell is in, whole.
fn from_here(path: &std::path::Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Says how crabsim files are saved and what waits, after turning saving automatically on or off.
fn saving(catalogue: &Catalogue, automatic: Option<OnOff>) -> Result<bool, OperationError> {
    if let Some(automatic) = automatic {
        let saved = catalogue.call("set_saving", json!({ "automatic": automatic == OnOff::On }))?;
        if let Some(what) = tables::unsaved(&saved["saved"]) {
            println!("Saved {what}.");
        }
    }
    let saving = catalogue.call("get_saving", json!({}))?;
    match saving["automatic"] == true {
        true => println!("Crabsim files are saved automatically."),
        false => println!("Crabsim files are saved when you say so, while crabsim's window has them open."),
    }
    if let Some(what) = tables::unsaved(&saving["unsaved"]) {
        println!("This one holds {what} that were never saved.");
    }
    Ok(true)
}

/// Goes back to the last save, or without `yes` says what would go.
fn discard(catalogue: &Catalogue, yes: bool) -> Result<bool, OperationError> {
    let Some(what) = tables::unsaved(&catalogue.call("get_saving", json!({}))?["unsaved"]) else {
        println!("Nothing is unsaved.");
        return Ok(true);
    };
    if !yes {
        println!("This would throw away {what}, for good: say so with --yes.");
        return Ok(false);
    }
    let discarded = catalogue.call("discard_unsaved", json!({}))?;
    println!("Threw away {}.", tables::unsaved(&discarded["discarded"]).unwrap_or(what));
    Ok(true)
}

/// The catalogue on `project` as the user, or as `agent`.
fn opened(project: &Project, agent: Option<String>) -> Result<Catalogue, OperationError> {
    let mut settings = Settings::new(project.place()?, if agent.is_some() { Source::CliAgent } else { Source::Cli });
    settings.agent = agent;
    Catalogue::open(settings)
}

/// The catalogue's operations: a line each, one in full as JSON, or every one in full.
fn operations(name: Option<&str>, all: bool, agent: bool) -> ExitCode {
    let listed: Vec<_> = Catalogue::all_operations().into_iter().filter(|operation| !(agent && operation.user_only)).collect();
    let full = |operation: &crabsim_catalogue::OperationInfo| serde_json::to_value(operation).expect("an operation serialises");
    match name {
        Some(name) => match listed.iter().find(|operation| operation.name == name) {
            Some(operation) => println!("{}", serde_json::to_string_pretty(&full(operation)).expect("JSON")),
            None => {
                let names: Vec<&str> = listed.iter().map(|operation| operation.name).collect();
                eprintln!("no operation is called `{name}`. There are: {}", names.join(", "));
                return ExitCode::FAILURE;
            }
        },
        None if all => println!("{}", serde_json::to_string_pretty(&listed.iter().map(full).collect::<Vec<_>>()).expect("JSON")),
        None => print!("{}", tables::operations(&listed)),
    }
    ExitCode::SUCCESS
}

/// JSON as read, without the byte order mark Windows PowerShell 5.1 puts before what it pipes to a
/// program and what `Set-Content -Encoding utf8` writes.
fn without_byte_order_mark(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// One operation as JSON in and out, for agents with a shell, as the user or, with `agent`, as
/// that agent. Waits for the runs it started, which would be cancelled when the process ends.
/// What to say when this crabsim was built from another commit than its source checkout is at now.
fn staleness(out_of_date: &OutOfDate) -> String {
    format!("{} Rebuild it with `cargo build --release -p crabsim-cli`.", out_of_date.warning("crabsim"))
}

/// Runs one operation and prints its output or error as JSON. As an agent, an out-of-date build
/// also says so in the JSON, as `out_of_date`, since an agent may not read stderr.
fn call(project: &Project, agent: Option<String>, operation: &str, input: Option<&str>, out_of_date: Option<&OutOfDate>) -> ExitCode {
    let as_agent = agent.is_some();
    let warned = |mut json: Value| {
        if as_agent
            && let (Some(out_of_date), Some(object)) = (out_of_date, json.as_object_mut())
        {
            object.insert("out_of_date".to_string(), json!(staleness(out_of_date)));
        }
        json
    };
    let fail = |mut error: OperationError| {
        error.message = as_user_hint(error.message);
        println!("{}", serde_json::to_string_pretty(&warned(error.to_json())).expect("JSON"));
        ExitCode::FAILURE
    };
    let text = match input {
        None => "{}".to_string(),
        Some("-") => {
            let mut text = String::new();
            if let Err(error) = std::io::Read::read_to_string(&mut std::io::stdin(), &mut text) {
                return fail(OperationError::invalid_input(format!("the input can't be read from stdin: {error}")));
            }
            text
        }
        Some(text) => text.to_string(),
    };
    let input: Value = match serde_json::from_str(without_byte_order_mark(&text)) {
        Ok(input) => input,
        Err(error) => return fail(OperationError::invalid_input(format!("the input isn't JSON: {error}. Give an object, such as '{{\"path\": \"line.json\"}}'"))),
    };
    let catalogue = match opened(project, agent) {
        Ok(catalogue) => catalogue,
        Err(error) => return fail(error),
    };
    let drawn = input["path"].as_str().unwrap_or_default().to_string();
    let gives_image = catalogue.operations().any(|known| known.name == operation && known.gives_image);
    let outcome = catalogue.call(operation, input).and_then(|output| if gives_image { with_image_file(&catalogue, output, &drawn) } else { Ok(output) });
    let code = match outcome {
        Ok(output) => {
            println!("{}", serde_json::to_string_pretty(&warned(output)).expect("JSON"));
            ExitCode::SUCCESS
        }
        Err(error) => fail(error),
    };
    if catalogue.runs_going() {
        eprintln!("waiting for the runs this call started to end: run_status and run_results read them afterwards");
        catalogue.wait_for_runs();
    }
    code
}

/// The output of an operation that gives an image, the image in a file and its path in its place:
/// `.crabsim/images/` in the models folder, one for each model, written over by the next.
fn with_image_file(catalogue: &Catalogue, mut output: Value, model: &str) -> Result<Value, OperationError> {
    let Some(image) = crabsim_catalogue::take_image(&mut output) else { return Ok(output) };
    let name = model.trim_end_matches(".json").replace(['/', '\\'], " - ");
    let file = catalogue.folder().crabsim_folder().join("images").join(format!("{name}.png"));
    let written = std::fs::create_dir_all(file.parent().expect("it is in a folder")).and_then(|()| std::fs::write(&file, crabsim_catalogue::image_bytes(&image)));
    written.map_err(|error| OperationError::run_error(format!("the image can't be written to `{}`: {error}", file.display())))?;
    output["file"] = json!(file.display().to_string());
    Ok(output)
}

/// Starts a run, shows its progress until it finishes, then prints its results. `Ok(false)` if
/// it failed.
fn run(catalogue: &Catalogue, input: Value) -> Result<bool, OperationError> {
    let started = catalogue.call("start_run", input)?;
    let id = started["run"].as_str().expect("start_run gives an id").to_string();
    eprintln!("{id} started");
    let mut shown = String::new();
    let status = loop {
        let status = catalogue.call("run_status", json!({ "run": id }))?;
        let state = status["state"].as_str().unwrap_or_default();
        if ["done", "failed", "cancelled"].contains(&state) {
            break status;
        }
        let running: Vec<String> = status["running"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|running| format!("{} at {}", running["observation"], running["reached"].as_str().unwrap_or_default()))
            .collect();
        let line = format!("{id}: {} of {} observations ended, running {}", status["ended"], status["observations"], running.join(", "));
        if line != shown {
            eprintln!("{line}");
            shown = line;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    let results = catalogue.call("run_results", json!({ "run": id, "min_max": true, "figures": "all" }))?;
    print!("{}", tables::results(&results));
    let performance = catalogue.call("get_performance", json!({ "run": id }))?;
    if let Some(functions) = performance["functions"].as_array() {
        print!("{}", tables::code_performance(functions, performance["code_share"].as_f64().unwrap_or(0.0)));
    }
    Ok(status["state"] == "done")
}

/// Lists the runs in the store, newest first.
fn runs(catalogue: &Catalogue) -> Result<bool, OperationError> {
    let sql = "SELECT id, coalesce(label, ''), model_path, observations, length_s, source, state, started FROM runs ORDER BY number DESC";
    let result = catalogue.call("query_results", json!({ "sql": sql }))?;
    let rows: Vec<Vec<String>> = result["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| {
            let cell = |index: usize| match &row[index] {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let length = row[4].as_f64().map_or(String::new(), |secs| format_time_exact(SimTime::from_secs_f64(secs)));
            vec![cell(0), cell(1), cell(2), cell(3), length, cell(5), cell(6), cell(7)]
        })
        .collect();
    if rows.is_empty() {
        println!("No runs yet.");
    } else {
        print!("{}", tables::table(&["Run", "Label", "Model", "Observations", "Length", "By", "State", "Started"], &rows));
    }
    Ok(true)
}

/// The CLI as it always was: one run, printed, nothing saved.
fn single_run(opts: &SingleRun) -> ExitCode {
    let Some(path) = &opts.model else { unreachable!("clap requires --model for a single run") };
    let log = match &opts.code_log {
        None => None,
        Some(log_path) => match std::fs::File::create(log_path) {
            Ok(file) => Some(std::sync::Arc::new(std::sync::Mutex::new(std::io::BufWriter::new(file)))),
            Err(error) => {
                eprintln!("the code's log {} can't be written: {error}", log_path.display());
                return ExitCode::FAILURE;
            }
        },
    };
    let ReadModel { file, description: model, settings, deterministic, expectations } = match read_model(path, opts, log.clone()) {
        Ok(model) => model,
        Err(problems) => {
            eprintln!("{} can't be run:", path.display());
            for problem in problems {
                eprintln!("{problem}");
            }
            return ExitCode::FAILURE;
        }
    };
    let (warm_up, length) = (settings.warm_up, settings.length);
    let mut run = if deterministic { model.build_deterministic(opts.seed) } else { model.build(opts.seed) };
    let how = match &opts.scenario {
        Some(scenario) => format!(", in the scenario \"{scenario}\""),
        None if deterministic => ", deterministic".to_string(),
        None => String::new(),
    };
    let after = if warm_up > SimTime::ZERO { format!(" after a warm-up of {}", format_time_exact(warm_up)) } else { String::new() };
    println!("crabsim: {}, seed {}{how}, for {}{after}", path.display(), opts.seed, format_time_exact(length));
    for (module, hash) in model_code(path) {
        println!("code: {module}, SHA-256 {hash}");
    }

    // It stops where a `last` stretch of an expectation begins, which changes nothing, and watches
    // the objects whose limits say which MUs they take.
    let watches = file.entry_watches(&expectations);
    if !watches.list.is_empty() {
        run.watch(watches.list.clone());
    }
    // A model that carries, or has a line about an MU class, counts its MU classes (ADR 0036).
    if !watches.mu_classes.is_empty() {
        run.count_mu_classes(watches.mu_class_kinds.clone());
    }
    let start = Instant::now();
    let mut snapshots = std::collections::BTreeMap::new();
    let outcome = run.init().and_then(|_| {
        if warm_up > SimTime::ZERO {
            run.advance_to(warm_up).map_err(|failure| failure.error)?;
            run.clear_statistics();
        }
        for time in crabsim_model::expect::snapshot_times(&expectations, warm_up, length) {
            run.advance_to(time).map_err(|failure| failure.error)?;
            snapshots.insert(time, run.state());
        }
        run.advance_to(warm_up + length).map_err(|failure| failure.error)
    });
    let wall = start.elapsed();

    // A run that fails still gives back what it did up to the error.
    let state = run.state();
    // What its code wrote goes into the files it named: this is one run, not an experiment (ADR 0047).
    let mut files = Vec::new();
    for written in run.take_written_files() {
        match crabsim_catalogue::write_code_file(&folder_of(path), &written) {
            Ok(()) => files.push(written.file.to_string()),
            Err(why) => eprintln!("{}: {why}", written.file),
        }
    }
    if let Some(log) = &log {
        use std::io::Write;
        if let Err(error) = log.lock().expect("the log isn't poisoned").flush() {
            eprintln!("the code's log can't be written: {error}");
        }
    }
    print!("{}", report(&model, &state));
    if !state.mu_classes.is_empty() {
        println!("\n{:<20} {:>8} {:>6} {:>6} {:>13}", "MU class", "MUs now", "Mean", "Most", "Empty share");
        for (class, counted) in watches.mu_classes.iter().zip(&state.mu_classes) {
            let empty = counted.empty_share.map_or_else(|| "-".to_string(), |share| format!("{:.1} %", share * 100.0));
            println!("{class:<20} {:>8} {:>6.1} {:>6} {:>13}", counted.mus, counted.mean_mus, counted.max_mus, empty);
        }
    }
    if outcome.is_ok() && !expectations.is_empty() {
        let mut observed = crabsim_model::expect::observe(&expectations, &state, &snapshots, warm_up, length, &watches);
        let broken = crabsim_model::expect::broken_limits(&expectations, &observed);
        let limits: Vec<&crabsim_model::expect::Bound> = broken.iter().map(|&at| &expectations[at]).collect();
        let found = crabsim_model::expect::first_violations(&model, opts.seed, deterministic, warm_up, length, &limits);
        for (&at, violation) in broken.iter().zip(found) {
            observed[at].violation = violation;
        }
        let results: Vec<Value> = expectations
            .iter()
            .zip(&observed)
            .map(|(bound, observed)| {
                let judgement = crabsim_model::expect::judge(bound, std::slice::from_ref(observed), deterministic, length);
                serde_json::to_value(crabsim_catalogue::expectation_results(&file, bound, &judgement)).expect("results serialise")
            })
            .collect();
        print!("\n{}\n", tables::expectations(&Value::Array(results)));
    } else if opts.scenario.is_none() && !file.expectations.is_empty() {
        let names: Vec<String> = file.scenarios.iter().map(|scenario| format!("\"{}\"", scenario.name)).collect();
        println!("\nIts expectations are judged in a scenario: give --scenario with one of {}", names.join(", "));
    }
    if !files.is_empty() {
        println!("\nIts code wrote {}", files.join(", "));
    }
    let events = run.events_processed();
    println!(
        "Ran {events} events in {:.3} s, {:.2}M events per second",
        wall.as_secs_f64(),
        events as f64 / wall.as_secs_f64().max(f64::MIN_POSITIVE) / 1e6
    );
    if let Some(code) = run.hooks().and_then(|hooks| hooks.as_any()).and_then(|any| any.downcast_ref::<crabsim_model::crabsim_code::Code>()) {
        let functions: Vec<Value> = code
            .performance()
            .iter()
            .map(|found| {
                let wall = found.figures.wall.as_secs_f64();
                json!({
                    "function": found.function,
                    "object": found.object.and_then(|id| model.name(id)),
                    "calls": found.figures.calls,
                    "fuel": found.figures.fuel,
                    "wall_time_s": wall,
                    "mean_call_us": wall / found.figures.calls.max(1) as f64 * 1e6,
                })
            })
            .collect();
        let code_wall: f64 = functions.iter().filter_map(|function| function["wall_time_s"].as_f64()).sum();
        print!("{}", tables::code_performance(&functions, code_wall / wall.as_secs_f64().max(f64::MIN_POSITIVE)));
    }
    match outcome {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("the run stopped at {}: {error}", format_time_exact(state.time));
            ExitCode::FAILURE
        }
    }
}

type CodeLog = std::sync::Arc<std::sync::Mutex<std::io::BufWriter<std::fs::File>>>;

/// The folder a model file is in, whose `code/` holds the modules its hooks name.
/// The model file's name in the folder beside it, which names its own code folder there.
fn file_name_of(path: &std::path::Path) -> Option<String> {
    path.file_name().map(|name| name.to_string_lossy().into_owned())
}

fn folder_of(path: &std::path::Path) -> PathBuf {
    path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(std::path::Path::new(".")).to_path_buf()
}

/// Where a headless run of the model file at `path` finds the libraries it uses (ADR 0040): its
/// drafts of them, then the `libraries/` beside it, then those installed in crabsim's home.
fn library_places(path: &std::path::Path) -> crabsim_model::LibraryPlaces {
    let folder = folder_of(path);
    let mut places = crabsim_model::LibraryPlaces::new(&folder).and_installed(crabsim_catalogue::installed_libraries(&crabsim_catalogue::default_home()));
    if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
        for (library, draft) in crabsim_catalogue::library_drafts(&folder, name) {
            places = places.and_draft(library, draft);
        }
    }
    places
}

/// A model file read for a single run, and how that runs: in a scenario of it, or as it is.
struct ReadModel {
    /// The model that runs, a scenario's changed values in it.
    file: crabsim_model::Model,
    description: ModelDescription,
    settings: crabsim_model::Settings,
    deterministic: bool,
    /// The lines the run judges: those counting in the scenario, none without one.
    expectations: Vec<crabsim_model::expect::Bound>,
}

/// The model in the file at `path`, with its code from the `code/` folder beside it, or every
/// problem with reading it.
fn read_model(path: &PathBuf, opts: &SingleRun, log: Option<CodeLog>) -> Result<ReadModel, Vec<String>> {
    let text = std::fs::read_to_string(path).map_err(|error| vec![format!("it can't be read: {error}")])?;
    let say = |problems: Vec<crabsim_model::Problem>| problems.iter().map(ToString::to_string).collect::<Vec<_>>();
    let model = crabsim_model::load_with_libraries(&text, &library_places(path)).map_err(say)?;
    let (model, settings, deterministic, expectations) = match &opts.scenario {
        None => (model, crabsim_model::Settings { length: opts.length.unwrap_or(SimTime::from_millis(86_400_000)), warm_up: SimTime::ZERO, observations: 1 }, opts.deterministic, Vec::new()),
        Some(name) => match model.in_scenario(name) {
            None => {
                let names: Vec<String> = model.scenarios.iter().map(|scenario| format!("\"{}\"", scenario.name)).collect();
                return Err(vec![format!("it has no scenario \"{name}\": {}", if names.is_empty() { "it has none".to_string() } else { format!("it has {}", names.join(", ")) })]);
            }
            Some(Err(problems)) => return Err(say(problems)),
            Some(Ok(inside)) => {
                let expectations = inside.bound_expectations();
                (inside.model, inside.settings, !inside.random, expectations)
            }
        },
    };
    let mut options = crabsim_model::crabsim_code::Options::default();
    if let Some(log) = log {
        options.log = Some(std::sync::Arc::new(move |line: &crabsim_model::crabsim_code::LogLine| {
            use std::io::Write;
            let _ = writeln!(log.lock().expect("the log isn't poisoned"), "{line}");
        }));
    }
    let mut description = model.to_description_in(folder_of(path), file_name_of(path).as_deref(), options).map_err(say)?;
    // Its code reads CSV files beside it, as it finds its modules there (ADR 0047).
    if model.has_code() {
        description.set_files(crabsim_catalogue::code_files(&folder_of(path)).map_err(|error| vec![format!("its folder can't be read: {error}")])?);
    }
    Ok(ReadModel { file: model, description, settings, deterministic, expectations })
}

/// The code modules the model at `path` names, with their hashes, for the record of what ran.
fn model_code(path: &std::path::Path) -> Vec<(String, String)> {
    let Some(model) = std::fs::read_to_string(path).ok().and_then(|text| crabsim_model::load_with_libraries(&text, &library_places(path)).ok()) else { return Vec::new() };
    let (library, _) = model.load_code(folder_of(path), file_name_of(path).as_deref());
    library.modules().iter().map(|module| (module.name().to_string(), module.hash().to_string())).collect()
}

/// Each object's statistics as a table, those of a model's tables left out, which have none (ADR
/// 0044), then what only Drains keep.
fn report(model: &ModelDescription, state: &RunState) -> String {
    let mut text = format!("\nStatistics from {} to {}\n", crabsim::time::format_time(state.statistics_since), format_time_exact(state.time));
    text += &format!(
        "{:>4}  {:<12} {:<13} {:>8} {:>8} {:>8} {:>8} {:>8} {:>9} {:>8} {:>8} {:>9} {:>13}\n",
        "ID", "Name", "Type", "MUs in", "MUs out", "Working", "Blocked", "Idle", "Receiving", "Failed", "Paused", "Failures", "Availability"
    );
    for object in state.objects.iter().filter(|object| object.kind != ObjectKind::Table) {
        let statistics = &object.statistics;
        let measured = statistics.measured_time();
        let share = |time: SimTime| match measured.as_millis() {
            0 => "-".to_string(),
            total => format!("{:.1} %", time.as_millis() as f64 * 100.0 / total as f64),
        };
        let availability = statistics.achieved_availability().map_or("-".to_string(), |a| format!("{:.1} %", a * 100.0));
        text += &format!(
            "{:>4}  {:<12} {:<13} {:>8} {:>8} {:>8} {:>8} {:>8} {:>9} {:>8} {:>8} {:>9} {:>13}\n",
            object.id,
            model.name(object.id).unwrap_or("-"),
            kind(object.kind),
            statistics.mus_in,
            statistics.mus_out,
            share(statistics.time_busy),
            share(statistics.time_blocked),
            share(statistics.time_idle),
            share(statistics.time_receiving),
            share(statistics.time_failed),
            share(statistics.time_paused),
            statistics.failures,
            availability
        );
    }
    text += "\n";
    // Only a Station with a load or unload time loads or unloads (ADR 0034).
    for object in state.objects.iter().filter(|object| object.statistics.time_loading + object.statistics.time_unloading > SimTime::ZERO) {
        let statistics = &object.statistics;
        let measured = statistics.measured_time().as_millis().max(1) as f64;
        let percent = |time: SimTime| time.as_millis() as f64 * 100.0 / measured;
        text += &format!(
            "{}: loading {:.1} %, unloading {:.1} % (part of its time handling MUs, besides working {:.1} %)\n",
            model.name(object.id).unwrap_or("Station"),
            percent(statistics.time_loading),
            percent(statistics.time_unloading),
            percent(statistics.time_busy)
        );
    }
    for object in state.objects.iter().filter(|object| object.statistics.drain.is_some()) {
        text += &drain_line(model.name(object.id).unwrap_or("Drain"), &object.statistics);
    }
    for object in state.objects.iter().filter(|object| object.belt.is_some() && object.cross.is_none()) {
        text += &conveyor_line(model.name(object.id).unwrap_or("Conveyor"), object);
    }
    for object in state.objects.iter().filter(|object| object.cross.is_some()) {
        text += &cross_line(model.name(object.id).unwrap_or("CrossConveyor"), object);
    }
    text
}

/// A cross conveyor's switching time, part of its working, the MUs out of each side and how
/// long MUs took to cross it.
fn cross_line(name: &str, object: &crabsim::ObjectState) -> String {
    let (statistics, cross) = (&object.statistics, object.cross.as_deref().expect("a cross conveyor's"));
    let measured = statistics.measured_time();
    let share = |time: SimTime| match measured.as_millis() {
        0 => "-".to_string(),
        total => format!("{:.1} %", time.as_millis() as f64 * 100.0 / total as f64),
    };
    let out: Vec<String> = crabsim::Side::ALL.iter().filter(|side| cross.mus_out[side.index()] > 0).map(|side| format!("{} {}", side.name(), cross.mus_out[side.index()])).collect();
    let out = if out.is_empty() { "none".to_string() } else { out.join(", ") };
    let crossing = object.belt.as_deref().and_then(|belt| belt.crossing_mean()).map_or("-".to_string(), format_time_exact);
    format!("{name}: working {}, of which switching {}; MUs out by side: {out}; crossing {crossing} on average
", share(statistics.time_busy), share(cross.time_switching))
}

/// A conveyor's busy time in its three parts, how full it was and how long MUs took to cross it.
fn conveyor_line(name: &str, object: &crabsim::ObjectState) -> String {
    let (statistics, belt) = (&object.statistics, object.belt.as_deref().expect("a conveyor's"));
    let measured = statistics.measured_time();
    let share = |time: SimTime| match measured.as_millis() {
        0 => "-".to_string(),
        total => format!("{:.1} %", time.as_millis() as f64 * 100.0 / total as f64),
    };
    let mean_mus = statistics.average_contents().map_or("-".to_string(), |mean| format!("{mean:.1}"));
    let taken = belt.mean_share_taken(measured).map_or("-".to_string(), |share| format!("{:.1} %", share * 100.0));
    let crossing = belt.crossing_mean().map_or("-".to_string(), format_time_exact);
    format!(
        "{name}: working full {}, not full {}, partly blocked {}; {mean_mus} MUs on average, at most {}; length taken {taken} on average, at most {:.1} %; crossing {crossing} on average, at most {}
",
        share(statistics.time_busy_full()),
        share(statistics.time_busy_not_full),
        share(statistics.time_busy_partly_blocked),
        statistics.max_contents,
        belt.max_share_taken() * 100.0,
        format_time_exact(belt.crossing_max)
    )
}

fn drain_line(name: &str, statistics: &ObjectStatistics) -> String {
    let per_hour = statistics.mus_per_hour().map_or("-".to_string(), |rate| format!("{rate:.1}"));
    let lead_time = statistics.lead_time_mean().map_or("-".to_string(), format_time_exact);
    format!("{name}: {} MUs, {per_hour} an hour, mean lead time {lead_time}\n", statistics.mus_in)
}

fn kind(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Source => "Source",
        ObjectKind::Station => "Station",
        ObjectKind::Buffer => "Buffer",
        ObjectKind::Drain => "Drain",
        ObjectKind::Conveyor => "Conveyor",
        ObjectKind::CrossConveyor => "CrossConveyor",
        ObjectKind::Table => "Table",
    }
}

/// A refusal because an agent holds the file, with how to change it anyway.
fn take_over_hint(mut error: OperationError) -> OperationError {
    if error.kind == crabsim_catalogue::ErrorKind::NotEditor {
        error.message += ". Or give --take-over to make this one change while the agent keeps its right";
    }
    error
}

#[cfg(test)]
mod shell_tests {
    use super::shell_agent;

    #[test]
    fn crabsims_own_variable_names_the_agent_before_a_harnesss() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| move |name: &str| pairs.iter().find(|(key, _)| *key == name).map(|(_, value)| value.to_string());
        assert_eq!(shell_agent(vars(&[("CRABSIM_AGENT", "copilot"), ("CLAUDECODE", "1")])), Some("copilot".to_string()));
        assert_eq!(shell_agent(vars(&[("CLAUDECODE", "1")])), Some("claude-code".to_string()));
        assert_eq!(shell_agent(vars(&[("CLAUDECODE", "0")])), None);
        assert_eq!(shell_agent(vars(&[("CRABSIM_AGENT", "  ")])), None, "an empty name is no agent");
        assert_eq!(shell_agent(vars(&[])), None, "a person's shell");
    }
}
