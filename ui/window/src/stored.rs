//! A stored run's results as the Runs tab shows them (spec issue 297, after its stack; issue 292's
//! first ask), from `run_results`' answers, with no egui types: its settings, verdicts, failed
//! observations and gridlocks, the likely bottleneck with its neighbours, and a table per kind of
//! object with every figure over the run's observations.

use crabsim::SimTime;
use crabsim::figures::Figure as Fig;
use crabsim::time::format_time_exact;
use serde_json::{json, Value};

/// One figure of one object, over a run's observations: its mean and 95% interval, or for a run of
/// one observation its value alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Figure {
    pub mean: f64,
    pub ci95: Option<[f64; 2]>,
}

impl Figure {
    /// From a figure as `run_results` gives it: a number, or `{mean, ci95}`.
    pub(crate) fn of(value: &Value) -> Option<Figure> {
        if let Some(number) = value.as_f64() {
            return Some(Figure { mean: number, ci95: None });
        }
        let mean = value["mean"].as_f64()?;
        let ci95 = value["ci95"].as_array().filter(|pair| pair.len() == 2).and_then(|pair| Some([pair[0].as_f64()?, pair[1].as_f64()?]));
        Some(Figure { mean, ci95 })
    }

    /// Half the interval's width, if it has one.
    pub fn half_width(&self) -> Option<f64> {
        self.ci95.map(|[low, high]| (high - low) / 2.0)
    }

    /// In words, in `unit`: such as "62.5 ± 1.2 %", "41.7 an hour" or "0:03:12".
    pub fn text(&self, unit: Unit) -> String {
        match unit {
            Unit::Share => match self.half_width() {
                Some(half) => format!("{:.1} ± {:.1} %", self.mean * 100.0, half * 100.0),
                None => format!("{:.1} %", self.mean * 100.0),
            },
            Unit::Seconds => {
                let time = |seconds: f64| format_time_exact(SimTime::from_secs_f64(seconds.max(0.0)));
                match self.half_width() {
                    Some(half) => format!("{} ± {}", time(self.mean), time(half)),
                    None => time(self.mean),
                }
            }
            Unit::PerHour => match self.half_width() {
                Some(half) => format!("{:.1} ± {:.1} an hour", self.mean, half),
                None => format!("{:.1} an hour", self.mean),
            },
            Unit::Count => match self.half_width() {
                Some(half) => format!("{} ± {}", count(self.mean), count(half)),
                None => count(self.mean),
            },
        }
    }
}

/// A count or a mean of counts: whole when it is whole, to one decimal otherwise.
fn count(value: f64) -> String {
    if (value - value.round()).abs() < 1e-9 { format!("{}", value.round() as i64) } else { format!("{value:.1}") }
}

/// How a figure is worded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// From 0 to 1, shown as a percentage.
    Share,
    Seconds,
    PerHour,
    Count,
}

/// A column of a kind's table: the figure it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column(pub Fig);

impl Column {
    /// Its figure's name, as the store has it.
    pub fn figure(self) -> &'static str {
        self.0.name()
    }

    pub fn unit(self) -> Unit {
        match self.0.unit() {
            crabsim::figures::Unit::Share => Unit::Share,
            crabsim::figures::Unit::PerHour => Unit::PerHour,
            crabsim::figures::Unit::Time => Unit::Seconds,
            _ => Unit::Count,
        }
    }
}

/// Every column a kind's table may have, in order; a table shows those any of its rows has.
const COLUMNS: [Fig; 35] = [
    Fig::ThroughputPerHour,
    Fig::MeanLeadTime,
    Fig::WorkingShare,
    Fig::WorkingFullShare,
    Fig::SwitchingShare,
    Fig::BlockedShare,
    Fig::IdleShare,
    Fig::FailedShare,
    Fig::PausedShare,
    Fig::ReceivingShare,
    Fig::LoadingShare,
    Fig::UnloadingShare,
    Fig::Availability,
    Fig::FullShare,
    Fig::WorkingNotFullShare,
    Fig::WorkingPartlyBlockedShare,
    Fig::MeanMus,
    Fig::MedianMus,
    Fig::MinMus,
    Fig::MaxMus,
    Fig::MeanLengthTakenShare,
    Fig::MaxLengthTakenShare,
    Fig::MeanCrossingTime,
    Fig::MaxCrossingTime,
    Fig::MeanCycleTime,
    Fig::MeanDwellTime,
    Fig::MusOutFront,
    Fig::MusOutBack,
    Fig::MusOutLeft,
    Fig::MusOutRight,
    Fig::MusOnPlan,
    Fig::MusOffPlan,
    Fig::Failures,
    Fig::MusIn,
    Fig::MusOut,
];

/// The kinds of object, in the order their tables show, with each one's heading.
const KINDS: [(&str, &str); 9] = [
    ("Drain", "Drains"),
    ("Station", "Stations"),
    ("AssemblyStation", "Assembly stations"),
    ("DisassemblyStation", "Disassembly stations"),
    ("IndexingTable", "Indexing tables"),
    ("Buffer", "Buffers"),
    ("Conveyor", "Conveyors"),
    ("CrossConveyor", "Cross conveyors"),
    ("Source", "Sources"),
];

/// The built-in classes `run_results` is asked for to read every object of a run.
pub const EVERY_OBJECT: [&str; 9] = ["Source", "Station", "Buffer", "Drain", "Conveyor", "CrossConveyor", "IndexingTable", "AssemblyStation", "DisassemblyStation"];

/// The objects of one kind, with the columns any of them has.
#[derive(Debug, Clone, PartialEq)]
pub struct KindTable {
    pub heading: &'static str,
    pub columns: Vec<Column>,
    /// Each object's name and its figure in each column, in model order.
    pub rows: Vec<(String, Vec<Option<Figure>>)>,
}

/// An expectation's verdict in a run.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub id: String,
    pub text: String,
    /// met, not_met, undecided or error.
    pub verdict: String,
    /// What was found, in the line's unit: its mean with its interval, or with `every` how many met.
    pub found: Option<String>,
    /// Why it couldn't be judged, or what to do next.
    pub note: Option<String>,
}

impl Verdict {
    /// Not met and error first, then undecided, then met.
    pub fn rank(&self) -> u8 {
        match self.verdict.as_str() {
            "not_met" | "error" => 0,
            "undecided" => 1,
            _ => 2,
        }
    }
}

/// The likely bottleneck with its neighbours as evidence.
#[derive(Debug, Clone, PartialEq)]
pub struct Bottleneck {
    pub instance: String,
    pub full_or_interrupted: f64,
    pub upstream: Vec<(String, f64)>,
    pub downstream: Vec<(String, f64)>,
    /// The objects next in line by the same share, most first: how close they are says how sure
    /// the likely bottleneck is.
    pub next: Vec<(String, f64)>,
}

/// An observation that ended with a run error.
#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub observation: u64,
    pub error: String,
    pub at: Option<String>,
}

/// A CSV file a run's code read (ADR 0047).
#[derive(Debug, Clone, PartialEq)]
pub struct FileRead {
    pub file: String,
    /// Why it couldn't be, or that it wasn't there.
    pub why_not: Option<String>,
    /// It holds something else by now, so that running the model again would read that.
    pub changed_since: bool,
    /// It was read as the crabsim file had kept it, not from beside that.
    pub kept: bool,
}

/// A CSV file a run's code wrote.
#[derive(Debug, Clone, PartialEq)]
pub struct FileWritten {
    pub file: String,
    /// How many observations wrote one of their own into the run's folder.
    pub observations: u64,
    /// The first observation wrote the file itself.
    pub itself: bool,
    /// The first writes that failed, by observation, and why.
    pub failed: Vec<(u64, String)>,
}

impl FileWritten {
    /// Where it went, in words, such as "one for each of 20 observations".
    pub fn words(&self) -> String {
        let itself = self.itself.then_some("the file itself");
        let own = match self.observations {
            0 => None,
            1 => Some("one, of an observation".to_string()),
            many => Some(format!("one for each of {many} observations")),
        };
        match (itself, own) {
            (Some(itself), Some(own)) => format!("{itself}, and {own}"),
            (itself, own) => itself.map(str::to_string).or(own).unwrap_or_default(),
        }
    }
}

/// What a run's code read and wrote.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Files {
    pub read: Vec<FileRead>,
    pub written: Vec<FileWritten>,
    /// Where those of its observations are.
    pub folder: Option<String>,
    /// How many more it read or wrote than are named.
    pub more: u64,
}

impl Files {
    fn from_answer(results: &Value) -> Files {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let list = |name: &str| results[name].as_array().cloned().unwrap_or_default();
        let read = list("files_read").iter().map(|read| FileRead { file: text(&read["file"]), why_not: read["why_not"].as_str().map(str::to_string), changed_since: read["changed_since"] == true, kept: read["kept"] == true }).collect();
        let failed = |written: &Value| written["failed"].as_array().into_iter().flatten().map(|failed| (failed["observation"].as_u64().unwrap_or_default(), text(&failed["why"]))).collect();
        let written = list("files_written")
            .iter()
            .map(|written| FileWritten { file: text(&written["file"]), observations: written["observations"].as_u64().unwrap_or_default(), itself: written["itself"] == true, failed: failed(written) })
            .collect();
        Files { read, written, folder: results["files_folder"].as_str().map(str::to_string), more: results["more_files"].as_u64().unwrap_or_default() }
    }

    pub fn is_empty(&self) -> bool {
        self.read.is_empty() && self.written.is_empty()
    }
}

/// A stored run's results, as the Runs tab shows them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StoredRun {
    pub id: String,
    pub label: Option<String>,
    pub model: String,
    pub model_hash: String,
    /// queued, running, done, failed or cancelled.
    pub state: String,
    pub seed: String,
    pub length: String,
    pub warm_up: String,
    pub observations: u64,
    /// How many of its observations have ended, failed ones too.
    pub ended: u64,
    pub deterministic: bool,
    /// A quick run, of a model not validated since its last change (spec issue 353, PR E5).
    pub quick: bool,
    /// The libraries it ran as the model's drafts had them, named one after the other.
    pub drafts: String,
    /// Who started it: an agent, or the user.
    pub agent: String,
    pub started: String,
    pub finished: Option<String>,
    pub failed: Vec<Failed>,
    /// Not met first, then undecided, then met, each in the model's order.
    pub verdicts: Vec<Verdict>,
    /// crabsim's own notes, never verdicts: a gridlock or a timer firing often, in a sentence.
    pub findings: Vec<crate::status::FindingLine>,
    pub bottleneck: Option<Bottleneck>,
    pub files: Files,
    pub tables: Vec<KindTable>,
}

impl StoredRun {
    /// Reads the run with `run_results` by default, for its verdicts and likely bottleneck, and for
    /// every built-in class, for every object's figures, and with `find_bottleneck` for what comes
    /// close to the bottleneck.
    pub fn read(catalogue: &crabsim_catalogue::Catalogue, run: &str, ended: u64) -> Result<StoredRun, String> {
        let ask = |operation: &str, input: Value| catalogue.call(operation, input).map_err(|error| error.to_string());
        let deciding = ask("run_results", json!({ "run": run }))?;
        let every = ask("run_results", json!({ "run": run, "classes": EVERY_OBJECT }))?;
        let ranked = ask("find_bottleneck", json!({ "run": run }))?;
        Ok(StoredRun::from_answers(&deciding, &every, &ranked, ended))
    }

    /// From `run_results`' answer by default (the verdicts and the likely bottleneck) and its
    /// answer for [`EVERY_OBJECT`] (every object's figures), and `find_bottleneck`'s, for the objects
    /// next in line. `ended` is how many observations ended, as the list counted them.
    pub fn from_answers(deciding: &Value, every: &Value, ranked: &Value, ended: u64) -> StoredRun {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let optional = |value: &Value| value.as_str().map(str::to_owned);
        let mut verdicts: Vec<Verdict> = deciding["expectations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|line| {
                let found = match (optional(&line["mean"]), line["ci95"].as_array().filter(|pair| pair.len() == 2), optional(&line["met"]), optional(&line["extreme"])) {
                    (_, _, Some(met), _) => Some(format!("{met} met")),
                    (Some(mean), Some(pair), _, _) => Some(format!("{mean}, 95% interval {} to {}", text(&pair[0]), text(&pair[1]))),
                    (Some(mean), None, _, _) => Some(mean),
                    (None, _, _, Some(extreme)) => Some(extreme),
                    _ => None,
                };
                Verdict { id: text(&line["id"]), text: text(&line["text"]), verdict: text(&line["verdict"]), found, note: optional(&line["why"]).or_else(|| optional(&line["advice"])) }
            })
            .collect();
        verdicts.sort_by_key(Verdict::rank);
        let findings = deciding["findings"].as_array().into_iter().flatten().map(crate::status::FindingLine::from_json).collect();
        let likely = &deciding["bottleneck"];
        let bottleneck = likely.is_object().then(|| Bottleneck {
            instance: text(&likely["instance"]),
            full_or_interrupted: likely["full_or_interrupted_share"].as_f64().unwrap_or_default(),
            upstream: likely["upstream"].as_array().into_iter().flatten().map(|up| (text(&up["instance"]), up["blocked_share"].as_f64().unwrap_or_default())).collect(),
            downstream: likely["downstream"].as_array().into_iter().flatten().map(|down| (text(&down["instance"]), down["idle_share"].as_f64().unwrap_or_default())).collect(),
            next: ranked["ranking"].as_array().into_iter().flatten().skip(1).map(|next| (text(&next["instance"]), next["full_or_interrupted_share"].as_f64().unwrap_or_default())).collect(),
        });
        let failed = deciding["failed_observations"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|observation| Failed { observation: observation["observation"].as_u64().unwrap_or_default(), error: text(&observation["error"]), at: optional(&observation["error_time"]) })
            .collect();
        StoredRun {
            id: text(&deciding["run"]),
            label: optional(&deciding["label"]),
            model: text(&deciding["model"]),
            model_hash: text(&deciding["model_hash"]),
            state: text(&deciding["state"]),
            seed: text(&deciding["seed"]),
            length: text(&deciding["length"]),
            warm_up: text(&deciding["warm_up"]),
            observations: deciding["observations"].as_u64().unwrap_or_default(),
            ended,
            deterministic: deciding["deterministic"] == true,
            quick: deciding["quick"] == true,
            drafts: deciding["drafts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
            agent: text(&deciding["agent"]),
            started: text(&deciding["started"]),
            finished: optional(&deciding["finished"]),
            failed,
            verdicts,
            findings,
            bottleneck,
            files: Files::from_answer(deciding),
            tables: tables(every),
        }
    }

    /// Whether it may still change: queued or running.
    pub fn going(&self) -> bool {
        self.state == "queued" || self.state == "running"
    }

    /// Its settings in a line, such as "Seed 7, 30d after a 2:00:00 warm-up, 5 observations,
    /// started by the user 2026-12-15 13:11 UTC".
    pub fn settings_words(&self) -> String {
        let warm_up = if self.warm_up.is_empty() || self.warm_up.chars().all(|c| c == '0' || c == ':' || c == '.') { String::new() } else { format!(" after a {} warm-up", self.warm_up) };
        let deterministic = if self.deterministic { ", without randomness" } else { "" };
        let observations = format!("{} observation{}", self.observations, if self.observations == 1 { "" } else { "s" });
        let who = if self.agent == "unknown" || self.agent.is_empty() { String::new() } else { format!(" by {}", self.agent) };
        format!("Seed {}, {}{warm_up}{deterministic}, {observations}, started{who} {}", self.seed, self.length, crate::status::when(&self.started))
    }

    /// How far it got while it's still going, such as "4 of 10 observations ended so far".
    pub fn progress_words(&self) -> Option<String> {
        self.going().then(|| format!("{} of {} observation{} ended so far: the figures are of those", self.ended, self.observations, if self.observations == 1 { "" } else { "s" }))
    }

    /// The table of one kind, if the run has objects of it: by its heading, such as "Stations".
    pub fn table(&self, heading: &str) -> Option<&KindTable> {
        self.tables.iter().find(|table| table.heading == heading)
    }
}

/// A table per kind of object, from `run_results`' answer for [`EVERY_OBJECT`].
fn tables(every: &Value) -> Vec<KindTable> {
    let objects: Vec<&Value> = every["objects"].as_array().into_iter().flatten().collect();
    let mut tables = Vec::new();
    for (kind, heading) in KINDS {
        let of_kind: Vec<&&Value> = objects.iter().filter(|object| object["built_in_class"].as_str() == Some(kind)).collect();
        if of_kind.is_empty() {
            continue;
        }
        let columns: Vec<Column> = COLUMNS
            .iter()
            .map(|&figure| Column(figure))
            .filter(|column| of_kind.iter().any(|object| !object["figures"][column.figure()].is_null()))
            // A Drain's table shows what decides; its shares are always idle.
            .filter(|column| kind != "Drain" || matches!(column.0, Fig::ThroughputPerHour | Fig::MeanLeadTime | Fig::MusIn))
            .collect();
        let rows = of_kind
            .iter()
            .map(|object| {
                let name = object["name"].as_str().unwrap_or_default().to_string();
                let figures = columns.iter().map(|column| Figure::of(&object["figures"][column.figure()])).collect();
                (name, figures)
            })
            .collect();
        tables.push(KindTable { heading, columns, rows });
    }
    tables
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deciding() -> Value {
        json!({
            "run": "run-12", "label": "two more mills", "state": "done", "model": "line.json", "model_hash": "abc",
            "seed": "7", "length": "30d", "warm_up": "02:00:00", "observations": 5, "deterministic": false,
            "agent": "agent-3 (claude-code)", "started": "2026-12-15T13:11:04Z", "finished": "2026-12-15T13:12:00Z",
            "failed_observations": [{"observation": 4, "seed": "x", "events": 1, "wall_time_s": 0.1, "error": "an MU had nowhere to go", "error_time": "1:00:00"}],
            "objects": [],
            "bottleneck": {"instance": "Mill", "full_or_interrupted_share": 0.93, "working_share": 0.9, "working_full_share": 0.9, "failed_share": 0.03, "paused_share": 0.0,
                "upstream": [{"instance": "Saw", "blocked_share": 0.4}], "downstream": [{"instance": "Wash", "idle_share": 0.6}]},
            "expectations": [
                {"id": "e1", "text": "Out.throughput >= 40/h", "verdict": "met", "mean": "41.2/h"},
                {"id": "e2", "text": "every Station.blocked_share <= 20%", "verdict": "not_met", "met": "2 of 3"},
                {"id": "e3", "text": "Mill.working_share <= 90%", "verdict": "undecided", "mean": "90.1%", "ci95": ["89.0%", "91.2%"], "advice": "run 12 more observations"}
            ],
            "findings": [{"kind": "gridlock", "objects": ["A", "B"], "says": "A and B wait for each other for good."}]
        })
    }

    fn ranked() -> Value {
        json!({"run": "run-12", "rule": "", "likely": null, "ranking": [{"instance": "Mill", "full_or_interrupted_share": 0.93}, {"instance": "Saw", "full_or_interrupted_share": 0.921}]})
    }

    fn every() -> Value {
        json!({"objects": [
            {"name": "Src", "class": "Source", "built_in_class": "Source", "figures": {"mus_out": {"mean": 100.0, "ci95": [98.0, 102.0]}}},
            {"name": "Mill", "class": "Station", "built_in_class": "Station", "figures": {"working_share": {"mean": 0.9, "ci95": [0.88, 0.92]}, "idle_share": {"mean": 0.1, "ci95": [0.08, 0.12]}}},
            {"name": "Saw", "class": "Station", "built_in_class": "Station", "figures": {"working_share": {"mean": 0.5, "ci95": [0.45, 0.55]}, "blocked_share": {"mean": 0.4, "ci95": [0.38, 0.42]}}},
            {"name": "Out", "class": "Drain", "built_in_class": "Drain", "figures": {"throughput_per_hour": {"mean": 41.2, "ci95": [40.0, 42.4]}, "idle_share": {"mean": 1.0, "ci95": null}}}
        ]})
    }

    #[test]
    fn a_run_reads_its_settings_verdicts_and_bottleneck() {
        let run = StoredRun::from_answers(&deciding(), &every(), &ranked(), 5);
        assert_eq!(run.id, "run-12");
        assert_eq!(run.settings_words(), "Seed 7, 30d after a 02:00:00 warm-up, 5 observations, started by agent-3 (claude-code) 2026-12-15 13:11 UTC");
        assert_eq!(run.verdicts.iter().map(|verdict| verdict.id.as_str()).collect::<Vec<_>>(), ["e2", "e3", "e1"], "not met first, then undecided, then met");
        assert_eq!(run.verdicts[0].found.as_deref(), Some("2 of 3 met"));
        assert_eq!(run.verdicts[1].found.as_deref(), Some("90.1%, 95% interval 89.0% to 91.2%"));
        assert_eq!(run.verdicts[1].note.as_deref(), Some("run 12 more observations"));
        let bottleneck = run.bottleneck.as_ref().expect("a bottleneck");
        assert_eq!((bottleneck.instance.as_str(), bottleneck.upstream.len(), bottleneck.downstream.len()), ("Mill", 1, 1));
        assert_eq!(bottleneck.next, vec![("Saw".to_string(), 0.921)], "those after it, not itself");
        assert_eq!(run.failed, vec![Failed { observation: 4, error: "an MU had nowhere to go".to_string(), at: Some("1:00:00".to_string()) }]);
        assert_eq!(run.findings.len(), 1);
        let finding = &run.findings[0];
        assert_eq!((finding.label(), finding.says.as_str(), finding.objects.clone()), ("Gridlock:", "A and B wait for each other for good.", vec!["A".to_string(), "B".to_string()]));
        assert_eq!(run.progress_words(), None, "a done run says nothing of progress");
    }

    #[test]
    fn each_kind_has_a_table_with_the_columns_its_objects_have() {
        let run = StoredRun::from_answers(&deciding(), &every(), &ranked(), 5);
        let headings: Vec<&str> = run.tables.iter().map(|table| table.heading).collect();
        assert_eq!(headings, ["Drains", "Stations", "Sources"], "in the order of kinds, not of the model");
        let stations = run.table("Stations").expect("stations");
        assert_eq!(stations.columns.iter().map(|column| column.figure()).collect::<Vec<_>>(), ["working_share", "blocked_share", "idle_share"]);
        assert_eq!(stations.rows[0].0, "Mill");
        assert_eq!(stations.rows[0].1[1], None, "Mill was never blocked");
        let drains = run.table("Drains").expect("drains");
        assert_eq!(drains.columns.iter().map(|column| column.figure()).collect::<Vec<_>>(), ["throughput_per_hour"], "a Drain's idle share says nothing");
        assert_eq!(drains.rows[0].1[0].expect("a throughput").text(Unit::PerHour), "41.2 ± 1.2 an hour");
    }

    #[test]
    fn figures_are_worded_in_their_unit() {
        let share = Figure { mean: 0.625, ci95: Some([0.613, 0.637]) };
        assert_eq!(share.text(Unit::Share), "62.5 ± 1.2 %");
        assert_eq!(Figure { mean: 0.5, ci95: None }.text(Unit::Share), "50.0 %");
        assert_eq!(Figure { mean: 192.0, ci95: None }.text(Unit::Seconds), "00:03:12");
        assert_eq!(Figure { mean: 12.0, ci95: None }.text(Unit::Count), "12");
        assert_eq!(Figure { mean: 12.25, ci95: Some([11.0, 13.5]) }.text(Unit::Count), "12.2 ± 1.2");
        assert_eq!(Figure::of(&json!(3.5)), Some(Figure { mean: 3.5, ci95: None }), "a run of one observation gives its value alone");
    }

    #[test]
    fn a_run_going_says_how_far_it_got() {
        let mut answer = deciding();
        answer["state"] = json!("running");
        let run = StoredRun::from_answers(&answer, &every(), &ranked(), 2);
        assert!(run.going());
        assert_eq!(run.progress_words().as_deref(), Some("2 of 5 observations ended so far: the figures are of those"));
    }
}
