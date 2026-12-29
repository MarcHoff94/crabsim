//! Verdict badges on the canvas (spec issue 297, after its stack): a mark on each object a line
//! not met or undecided is about, and the lines about the model or a class's mean in a chip of
//! their own, from each scenario's latest check as What the model must do shows it, with no egui
//! types.
//!
//! `get_status` gives each line's verdict but not what it is about, so the subject of each line
//! comes from `run_results` for the run that judged it, read once per run and kept, since a run
//! that ended never changes ([`Judged`]).

use crate::layout_rules::Rules;
use crate::status::{ExpectationLine, InScenario};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

/// What a run's verdict on a line was about, from `run_results`' `expectations`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judged {
    pub id: String,
    /// An instance's or class's name, or `model`.
    pub subject: String,
    /// `one`, `every` or `mean`.
    pub aggregate: String,
    /// With `every`: each instance it names with its verdict, those that didn't meet it.
    pub subjects: Vec<(String, String)>,
}

/// Every line's subject in a run's results, by the line's id.
pub fn read_judged(catalogue: &crabsim_catalogue::Catalogue, run: &str) -> Result<HashMap<String, Judged>, String> {
    let answer = catalogue.call("run_results", serde_json::json!({ "run": run })).map_err(|error| error.to_string())?;
    Ok(judged_of(&answer))
}

/// The same from the answer.
pub fn judged_of(answer: &Value) -> HashMap<String, Judged> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    answer["expectations"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|line| {
            let subjects = line["subjects"].as_array().into_iter().flatten().map(|subject| (text(&subject["name"]), text(&subject["verdict"]))).collect();
            let judged = Judged { id: text(&line["id"]), subject: text(&line["subject"]), aggregate: text(&line["aggregate"]), subjects };
            (judged.id.clone(), judged)
        })
        .collect()
}

/// How a badge's line stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Standing {
    /// Not met, or it couldn't be judged.
    NotMet,
    Undecided,
}

/// A line on a badge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadgeLine {
    pub id: String,
    pub text: String,
    /// The scenario it stands so in, none for a layout rule, which counts in none.
    pub scenario: Option<String>,
    pub standing: Standing,
    /// The verdict is of the model as it was before a change, so the badge is dimmed.
    pub stale: bool,
}

/// The lines on one badge, not met first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Badge {
    pub lines: Vec<BadgeLine>,
}

impl Badge {
    /// Its colour: not met if any line is, undecided otherwise.
    pub fn standing(&self) -> Standing {
        self.lines.iter().map(|line| line.standing).min().unwrap_or(Standing::Undecided)
    }

    /// Dimmed when every line's verdict is from before a change.
    pub fn stale(&self) -> bool {
        self.lines.iter().all(|line| line.stale)
    }

    /// Its hover: each line, with its verdict, one a row.
    pub fn hover(&self) -> String {
        self.lines
            .iter()
            .map(|line| {
                let verdict = match line.standing {
                    Standing::NotMet => "not met",
                    Standing::Undecided => "undecided",
                };
                let stale = if line.stale { ", before a change" } else { "" };
                let within = line.scenario.as_ref().map(|scenario| format!(" in \"{scenario}\"")).unwrap_or_default();
                format!("{} {verdict}{within}{stale}: {}", line.id, line.text)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// How many lines are on it, one that stands so in several scenarios counted once.
    pub fn count(&self) -> usize {
        self.lines.iter().map(|line| line.id.as_str()).collect::<std::collections::BTreeSet<_>>().len()
    }

    /// The line a click opens: the first, not met first.
    pub fn first(&self) -> Option<&BadgeLine> {
        self.lines.first()
    }

    fn push(&mut self, line: BadgeLine) {
        if !self.lines.iter().any(|known| known.id == line.id && known.scenario == line.scenario) {
            self.lines.push(line);
            self.lines.sort_by(|a, b| a.standing.cmp(&b.standing).then_with(|| a.id.cmp(&b.id)).then_with(|| a.scenario.cmp(&b.scenario)));
        }
    }
}

/// Where the badges go: on objects by name, and the chip's for the model and classes' means.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Badges {
    pub on: BTreeMap<String, Badge>,
    pub chip: Badge,
}

impl Badges {
    pub fn is_empty(&self) -> bool {
        self.on.is_empty() && self.chip.lines.is_empty()
    }
}

/// The lines that get a badge: not met, error or undecided in a scenario's latest check.
fn standing_of(inside: &InScenario) -> Option<Standing> {
    match inside.verdict.as_deref()? {
        "not_met" | "error" => Some(Standing::NotMet),
        "undecided" => Some(Standing::Undecided),
        _ => None,
    }
}

/// The runs whose results say what the badged lines are about, each once.
pub fn runs_wanted(lines: &[ExpectationLine]) -> Vec<String> {
    let mut runs: Vec<String> = Vec::new();
    for inside in lines.iter().flat_map(|line| &line.scenarios).filter(|inside| standing_of(inside).is_some()) {
        if let Some(run) = &inside.run
            && !runs.contains(run)
        {
            runs.push(run.clone());
        }
    }
    runs
}

/// The most objects a layout rule not met marks one by one.
pub const MOST_MARKED: usize = 20;

/// The badges for `lines`, each in every scenario it counts in, its subject from the judging run's results in `judged` (by run,
/// then by line id), and for the layout rules not met, each on the objects `rules` says have to do
/// with it. A line about one instance badges it; an `every` line each instance that
/// didn't meet it, with that instance's own verdict; a line about the model, a class's mean, or
/// whose subject isn't known goes on the chip. `objects` are the open model's instance names: a
/// subject no longer in the model goes on the chip too.
pub fn badges(lines: &[ExpectationLine], judged: &HashMap<String, HashMap<String, Judged>>, rules: &Rules, objects: &HashSet<&str>) -> Badges {
    let mut badges = Badges::default();
    for (line, judged) in rules.not_met() {
        let badge_line = BadgeLine { id: line.id.clone(), text: line.text.clone(), scenario: None, standing: Standing::NotMet, stale: false };
        let mut placed = false;
        // Marking half the canvas points at nothing, so a rule about more is in the chip, and what
        // it says in What the model must do selects them all.
        let marked = if judged.objects.len() > MOST_MARKED { &[] } else { &judged.objects[..] };
        for name in marked.iter().filter(|name| objects.contains(name.as_str())) {
            badges.on.entry(name.clone()).or_default().push(badge_line.clone());
            placed = true;
        }
        if !placed {
            badges.chip.push(badge_line);
        }
    }
    for (line, inside) in lines.iter().flat_map(|line| line.scenarios.iter().map(move |inside| (line, inside))) {
        let Some(standing) = standing_of(inside) else { continue };
        let badge_line = |standing| BadgeLine { id: line.id.clone(), text: line.text.clone(), scenario: Some(inside.scenario.clone()), standing, stale: !inside.current };
        let subject = inside.run.as_ref().and_then(|run| judged.get(run)).and_then(|lines| lines.get(&line.id));
        let mut placed = false;
        match subject {
            Some(subject) if subject.aggregate == "one" && objects.contains(subject.subject.as_str()) => {
                badges.on.entry(subject.subject.clone()).or_default().push(badge_line(standing));
                placed = true;
            }
            Some(subject) if subject.aggregate == "every" => {
                for (name, verdict) in &subject.subjects {
                    let own = match verdict.as_str() {
                        "not_met" | "error" => Standing::NotMet,
                        "undecided" => Standing::Undecided,
                        _ => continue,
                    };
                    if objects.contains(name.as_str()) {
                        badges.on.entry(name.clone()).or_default().push(badge_line(own));
                        placed = true;
                    }
                }
            }
            _ => {}
        }
        if !placed {
            badges.chip.push(badge_line(standing));
        }
    }
    badges
}

/// The verdict badges' state: whether they show, and each judging run's subjects as read.
#[derive(Debug, Clone, Default)]
pub struct VerdictBadges {
    /// They show: on by default, kept in `window.json`.
    pub hidden: bool,
    /// Each run's lines' subjects, by run id: read once, as a run that ended never changes. A run
    /// that couldn't be read is kept empty, its lines going on the chip.
    pub judged: HashMap<String, HashMap<String, Judged>>,
}

impl VerdictBadges {
    pub fn on(&self) -> bool {
        !self.hidden
    }

    /// The runs of `lines` not read yet.
    pub fn unread(&self, lines: &[ExpectationLine]) -> Vec<String> {
        runs_wanted(lines).into_iter().filter(|run| !self.judged.contains_key(run)).collect()
    }

    /// Whether they show, from `window.json`, on unless it says `"verdicts": false`.
    pub fn read(file: &std::path::Path) -> VerdictBadges {
        let shown = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok()).and_then(|whole| whole["verdicts"].as_bool()).unwrap_or(true);
        VerdictBadges { hidden: !shown, ..VerdictBadges::default() }
    }

    /// Keeps whether they show in `window.json`, leaving everything else in it as it is.
    pub fn write(&self, file: &std::path::Path) -> std::io::Result<()> {
        let mut whole: Value = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_else(|| serde_json::json!({}));
        if !whole.is_object() {
            whole = serde_json::json!({});
        }
        whole["verdicts"] = Value::Bool(self.on());
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(file, serde_json::to_string_pretty(&whole).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn line(id: &str, text: &str, verdict: Option<&str>, current: bool, run: Option<&str>) -> ExpectationLine {
        let inside = InScenario { scenario: "Normal day".into(), verdict: verdict.map(str::to_owned), current, run: run.map(str::to_owned), ..InScenario::default() };
        ExpectationLine { id: id.into(), text: text.into(), scenarios: vec![inside], ..ExpectationLine::default() }
    }

    fn judged() -> HashMap<String, HashMap<String, Judged>> {
        let answer = json!({ "expectations": [
            { "id": "e1", "subject": "Out", "aggregate": "one", "verdict": "not_met" },
            { "id": "e2", "subject": "Station", "aggregate": "every", "verdict": "not_met",
              "subjects": [ { "name": "Saw", "verdict": "not_met" }, { "name": "Press", "verdict": "undecided" }, { "name": "Mill", "verdict": "met" } ] },
            { "id": "e3", "subject": "model", "aggregate": "one", "verdict": "undecided" },
            { "id": "e4", "subject": "Station", "aggregate": "mean", "verdict": "not_met" },
            { "id": "e5", "subject": "Press", "aggregate": "one", "verdict": "undecided" }
        ] });
        HashMap::from([("run-9".to_string(), judged_of(&answer))])
    }

    fn objects() -> HashSet<&'static str> {
        HashSet::from(["In", "Saw", "Press", "Mill", "Out"])
    }

    #[test]
    fn a_line_badges_what_it_is_about_and_the_rest_goes_on_the_chip() {
        let lines = vec![
            line("e1", "Out.throughput_per_hour since start >= 350/h", Some("not_met"), true, Some("run-9")),
            line("e2", "every Station.blocked_share since start <= 20%", Some("not_met"), true, Some("run-9")),
            line("e3", "model.mus_in since start >= 1", Some("undecided"), true, Some("run-9")),
            line("e4", "mean Station.working_share since start <= 80%", Some("error"), true, Some("run-9")),
            line("e5", "Press.working_share since start <= 90%", Some("undecided"), false, Some("run-9")),
            line("e6", "Out.mus_in since start >= 1", Some("met"), true, Some("run-9")),
            line("e7", "Mill.idle_share now <= 50%", None, true, None),
        ];
        let badges = badges(&lines, &judged(), &Rules::default(), &objects());
        assert_eq!(badges.on.keys().collect::<Vec<_>>(), ["Out", "Press", "Saw"], "met, unchecked and met instances get none");
        assert_eq!(badges.on["Saw"].standing(), Standing::NotMet);
        let press = &badges.on["Press"];
        assert_eq!(press.lines.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["e2", "e5"]);
        assert_eq!(press.standing(), Standing::Undecided, "Press itself is undecided on e2");
        assert!(!press.stale(), "one of its verdicts is of the model as it is");
        assert_eq!(badges.chip.lines.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["e4", "e3"], "the mean's and the model's, not met first");
        assert_eq!(badges.chip.first().map(|line| line.id.as_str()), Some("e4"));
        assert!(badges.on["Out"].hover().starts_with("e1 not met in \"Normal day\": Out.throughput"));
    }

    #[test]
    fn a_verdict_from_before_a_change_dims_its_badge_and_an_unknown_subject_goes_on_the_chip() {
        let lines = vec![
            line("e5", "Press.working_share since start <= 90%", Some("undecided"), false, Some("run-9")),
            line("e8", "Gone.mus_in since start >= 1", Some("not_met"), true, Some("run-12")),
        ];
        let badges = badges(&lines, &judged(), &Rules::default(), &objects());
        assert!(badges.on["Press"].stale());
        assert!(badges.on["Press"].hover().contains("before a change"));
        assert_eq!(badges.chip.lines.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["e8"], "run-12 wasn't read");
    }

    #[test]
    fn only_the_runs_that_judged_badged_lines_are_read_each_once() {
        let lines = vec![
            line("e1", "a", Some("not_met"), true, Some("run-9")),
            line("e2", "b", Some("undecided"), true, Some("run-9")),
            line("e3", "c", Some("met"), true, Some("run-10")),
            line("e4", "d", Some("error"), true, Some("run-11")),
        ];
        assert_eq!(runs_wanted(&lines), ["run-9", "run-11"]);
        let state = VerdictBadges { judged: judged(), ..VerdictBadges::default() };
        assert_eq!(state.unread(&lines), ["run-11"]);
    }

    #[test]
    fn a_line_not_met_in_two_scenarios_says_both_on_one_badge() {
        let mut one = line("e1", "Out.throughput_per_hour since start >= 350/h", Some("not_met"), true, Some("run-9"));
        one.scenarios.push(InScenario { scenario: "A bad month".into(), verdict: Some("undecided".into()), current: true, run: Some("run-9".into()), ..InScenario::default() });
        let badges = badges(&[one], &judged(), &Rules::default(), &objects());
        assert_eq!(badges.on["Out"].hover(), "e1 not met in \"Normal day\": Out.throughput_per_hour since start >= 350/h\ne1 undecided in \"A bad month\": Out.throughput_per_hour since start >= 350/h");
        assert_eq!(badges.on["Out"].count(), 1);
        assert_eq!(badges.on["Out"].first().and_then(|line| line.scenario.as_deref()), Some("Normal day"));
    }

    #[test]
    fn whether_they_show_is_kept_in_window_json() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-badges-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let file = folder.join("window.json");
        assert!(VerdictBadges::read(&file).on(), "on by default");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&file, r#"{"theme": "dark"}"#).unwrap();
        VerdictBadges { hidden: true, ..VerdictBadges::default() }.write(&file).unwrap();
        assert!(!VerdictBadges::read(&file).on());
        let whole: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(whole["theme"], "dark", "the rest stays");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A layout rule not met marks the objects that have to do with it, and one about the whole
    /// model, or about more objects than marks help with, goes on the chip.
    #[test]
    fn layout_rules_not_met_mark_their_objects() {
        let stations: Vec<String> = (0..60).map(|at| format!(r#"{{"name":"S{at}","class":"Station","position":{{"x":{},"y":0}}}}"#, if at < 2 { 0 } else { at * 10 })).collect();
        let judged = |instances: &str| {
            let text = format!(
                r#"{{"format_version":5,"instances":[{instances}],"expectations":[{{"id":"apart","text":"model.overlaps = 0"}},{{"id":"small","text":"model.floor_space_m2 <= 1"}},{{"id":"straight","text":"model.curves = 0"}}]}}"#
            );
            let model = crabsim_model::load(&text).unwrap();
            let mut rules = Rules::default();
            rules.follow(Some("a hash"), &model, None, true);
            let answer = rules.question().unwrap().judge(&model, None);
            rules.came(answer);
            let names: HashSet<&str> = model.instances.iter().map(|instance| instance.name.as_str()).collect();
            badges(&[], &HashMap::new(), &rules, &names)
        };
        let some = judged(&stations.join(","));
        assert_eq!(some.on.keys().map(String::as_str).collect::<Vec<_>>(), ["S0", "S1"]);
        assert!(some.on["S0"].hover().contains("apart not met: model.overlaps = 0"), "{}", some.on["S0"].hover());
        assert_eq!(some.chip.lines.iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["small"]);
        let heap: Vec<String> = (0..60).map(|at| format!(r#"{{"name":"S{at}","class":"Station","position":{{"x":0,"y":0}}}}"#)).collect();
        let many = judged(&heap.join(","));
        assert!(many.on.is_empty() && many.chip.count() == 2);
    }
}
