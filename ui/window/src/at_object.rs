//! What is expected of an object or a class, beside its figures (ADR 0045): the rows its window's
//! Statistics section shows in the scenario chosen there, with the figures of that scenario's last
//! check read from the results store, once for each run and object. Plain Rust with no egui types,
//! so it is tested without a window.

use crate::expecting::{self, Fields, Said};
use crate::figures;
use crate::status::{LineEdit, Status, Tone};
use crate::stored;
use crabsim::figures::Figure;
use crabsim::ObjectKind;
use crabsim_model::expect::{Aggregate, Check};
use crabsim_model::{own_name, Model};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// What a window is about: an object by its name, or a class by its path.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum About {
    Object(String),
    Class(String),
}

impl About {
    pub fn name(&self) -> &str {
        match self {
            About::Object(name) | About::Class(name) => name,
        }
    }

    /// What an expectation set here can be for, as the line writes it and in words, its own first:
    /// from an object also every object of its class, or of one that is derived from.
    pub fn subjects(&self, model: &Model) -> Vec<(String, String)> {
        match self {
            About::Object(name) => {
                let every = self.classes(model).into_iter().map(|class| (format!("every {class}"), format!("every {}", own_name(&class))));
                std::iter::once((name.clone(), format!("{name} only"))).chain(every).collect()
            }
            About::Class(class) if model.is_mu_class(class) => vec![(class.clone(), own_name(class).to_string())],
            About::Class(class) => ["every", "mean"].map(|word| (format!("{word} {class}"), format!("{word} {}", own_name(class)))).into(),
        }
    }

    /// The classes whose expectations reach it, nearest first: its own and those that is derived
    /// from.
    fn classes(&self, model: &Model) -> Vec<String> {
        let class = match self {
            About::Object(name) => model.instances.iter().find(|instance| &instance.name == name).map(|instance| instance.class.as_str()),
            About::Class(class) => Some(class.as_str()),
        };
        let Some((class, (chain, built_in))) = class.and_then(|class| Some((class, model.chain(class)?))) else { return Vec::new() };
        let mut names: Vec<String> = chain.into_iter().map(|class| class.name.clone()).chain([class.to_string(), built_in.to_string()]).collect();
        let mut seen = std::collections::HashSet::new();
        names.retain(|name| seen.insert(name.clone()));
        names
    }
}

// ---------- The scenario ----------

/// Which scenario the windows show, chosen in them for each model and kept in `window.json`. It
/// never changes what runs: that is the scenario beside Init.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chosen {
    /// The scenario's name, by the model file's whole path.
    by_model: HashMap<String, String>,
}

/// Its key in `window.json`.
const KEY: &str = "expected_in";

/// The scenario a window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InWhich {
    /// The model has none, so nothing can be expected of it yet.
    None,
    /// The one being played on the canvas.
    Played(String),
    /// The model's only one.
    Only(String),
    Chosen(String),
    /// There are several and the user hasn't said which.
    Unsaid,
}

impl InWhich {
    pub fn name(&self) -> Option<&str> {
        match self {
            InWhich::Played(name) | InWhich::Only(name) | InWhich::Chosen(name) => Some(name),
            InWhich::None | InWhich::Unsaid => None,
        }
    }
}

impl Chosen {
    pub fn read(file: &Path) -> Chosen {
        let whole: Option<Value> = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok());
        let by_model = whole.and_then(|whole| Some(whole[KEY].as_object()?.iter().filter_map(|(model, name)| Some((model.clone(), name.as_str()?.to_string()))).collect()));
        Chosen { by_model: by_model.unwrap_or_default() }
    }

    /// Keeps them, leaving everything else in the file as it is.
    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        let mut whole: Value = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str(&text).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        whole[KEY] = json!(self.by_model);
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(file, serde_json::to_string_pretty(&whole).unwrap_or_default())
    }

    pub fn choose(&mut self, model: &str, scenario: &str) {
        self.by_model.insert(model.to_string(), scenario.to_string());
    }

    /// The scenario shown for `model`, which has `scenarios`, while the canvas plays `played`.
    pub fn shown(&self, model: &str, scenarios: &[&str], played: Option<&str>) -> InWhich {
        if let Some(played) = played {
            return InWhich::Played(played.to_string());
        }
        match scenarios {
            [] => InWhich::None,
            [only] => InWhich::Only(only.to_string()),
            // One removed or renamed since is asked for again.
            _ => self.by_model.get(model).filter(|name| scenarios.contains(&name.as_str())).map_or(InWhich::Unsaid, |name| InWhich::Chosen(name.clone())),
        }
    }
}

// ---------- The last check ----------

/// What a check found for an object, or for a class the mean of its objects.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Checked {
    figures: HashMap<Figure, stored::Figure>,
    /// How many objects those are of.
    pub objects: usize,
    /// By the id of a line about every object of a class: each object named with its own verdict
    /// and what was found for it. With many, only those that don't meet it are named.
    every: HashMap<String, HashMap<String, (String, Option<String>)>>,
    /// Each line as it read then, by its id.
    texts: HashMap<String, String>,
}

impl Checked {
    /// The question to `run_results` that `read` reads the answer of.
    pub fn question(run: &str, of: &About) -> Value {
        match of {
            About::Object(name) => json!({ "run": run, "objects": [name] }),
            About::Class(class) => json!({ "run": run, "classes": [class] }),
        }
    }

    pub fn read(answer: &Value) -> Checked {
        let objects: Vec<&Value> = answer["objects"].as_array().into_iter().flatten().collect();
        let mut figures = HashMap::new();
        for figure in Figure::ALL {
            let found: Vec<stored::Figure> = objects.iter().filter_map(|object| stored::Figure::of(&object["figures"][figure.name()])).collect();
            let figure_found = match found.as_slice() {
                [] => continue,
                [one] if objects.len() == 1 => *one,
                // Results leave out a count or share of zero, which counts in the mean, but not a
                // time that was never measured.
                several => stored::Figure { mean: several.iter().map(|one| one.mean).sum::<f64>() / if says_zero(figure) { objects.len() } else { several.len() } as f64, ci95: None },
            };
            figures.insert(figure, figure_found);
        }
        let text = |value: &Value| value.as_str().map(str::to_string);
        let subjects = |line: &Value| -> HashMap<String, (String, Option<String>)> {
            line["subjects"].as_array().into_iter().flatten().filter_map(|subject| Some((text(&subject["name"])?, (text(&subject["verdict"])?, text(&subject["mean"]).or_else(|| text(&subject["extreme"])))))).collect()
        };
        let every = answer["expectations"].as_array().into_iter().flatten().filter(|line| line["aggregate"] == "every").filter_map(|line| Some((text(&line["id"])?, subjects(line)))).collect();
        let texts = answer["expectations"].as_array().into_iter().flatten().filter_map(|line| Some((text(&line["id"])?, text(&line["text"])?))).collect();
        Checked { figures, objects: objects.len(), every, texts }
    }

    fn value(&self, figure: Figure) -> Option<String> {
        match self.figures.get(&figure) {
            Some(found) => Some(figures::value_text(figure, found.mean)),
            None => (says_zero(figure) && self.objects > 0).then(|| figures::value_text(figure, 0.0)),
        }
    }
}

/// Whether a figure that results leave out was zero, rather than one the object doesn't have or
/// couldn't measure.
fn says_zero(figure: Figure) -> bool {
    use Figure::*;
    matches!(figure, MusIn | MusOut | WorkingShare | BlockedShare | IdleShare | ThroughputPerHour)
}

/// The figures a window lists before anything is known of them: those every object of the kind
/// has, whatever its attributes.
fn has_always(figure: Figure) -> bool {
    use Figure::*;
    says_zero(figure) || matches!(figure, MeanLeadTime | MaxMus | MeanMus | FailedShare | Availability | MeanCrossingTime)
}

/// The figures of last checks, read from the results store away from the drawing thread, once for
/// each run and object, since a run that ended never changes.
#[derive(Debug, Default)]
pub struct Checks {
    read: HashMap<(String, About), Option<Result<Arc<Checked>, String>>>,
}

/// More than any number of open windows needs, so that looking at one object after another through
/// a long day doesn't keep them all.
const KEPT: usize = 500;

impl Checks {
    /// Whether `run`'s figures for `of` are still to be asked for. They count as asked for then.
    pub fn wants(&mut self, run: &str, of: &About) -> bool {
        let key = (run.to_string(), of.clone());
        if self.read.contains_key(&key) {
            return false;
        }
        if self.read.len() >= KEPT {
            self.read.retain(|_, read| read.is_none());
        }
        self.read.insert(key, None);
        true
    }

    pub fn came(&mut self, run: String, of: About, read: Result<Checked, String>) {
        self.read.insert((run, of), Some(read.map(Arc::new)));
    }

    /// None while they are on their way.
    pub fn get(&self, run: &str, of: &About) -> Option<&Result<Arc<Checked>, String>> {
        self.read.get(&(run.to_string(), of.clone()))?.as_ref()
    }

    pub fn forget(&mut self) {
        self.read.clear();
    }
}

// ---------- The rows ----------

/// An expectation that reaches the object or class, in the scenario shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub id: String,
    pub said: Said,
    pub text: String,
    /// The class another window changes it in, none for one that is its own.
    pub class: Option<String>,
    /// Whom it is for: "Hang door only", "every Line station".
    pub whom: String,
    pub verdict: (String, Tone),
    /// What the last check found, such as "83.5%" or "4 of 6 met".
    pub found: Option<String>,
}

/// The expectations that count in `scenario` and reach `of`: about it by name, and about every
/// object, or the mean, of its class or one that is derived from. The verdict on an object of a
/// class is its own where the check gives one.
pub fn lines(of: &About, scenario: &str, status: &Status, model: &Model, checked: Option<&Checked>) -> Vec<Line> {
    let classes = of.classes(model);
    let mut lines = Vec::new();
    for line in &status.expectations {
        let Some(inside) = line.inside(scenario) else { continue };
        let Ok(check) = Check::parse(&line.text) else { continue };
        let Some(named) = check.named() else { continue };
        let its_own = match (of, check.aggregate) {
            // An MU class's line names it, as an object's does.
            (About::Object(name), aggregate) => aggregate == Aggregate::One && name == named,
            (About::Class(class), _) => class == named,
        };
        // A needed line is about a class's Stations, written with its bare name.
        let of_class = (check.aggregate != Aggregate::One || check.is_needed()) && classes.iter().any(|class| class == named);
        if !its_own && !of_class {
            continue;
        }
        let mut inside = inside.clone();
        // What was found for another limit says nothing about the one that is there now.
        if checked.and_then(|checked| checked.texts.get(&line.id)).is_some_and(|text| *text != line.text) {
            (inside.verdict, inside.found) = (None, None);
        }
        if let (About::Object(name), Aggregate::Every) = (of, check.aggregate)
            && inside.verdict.is_some()
            && let Some(every) = checked.and_then(|checked| checked.every.get(&line.id))
        {
            // With many objects only those that don't meet it are named.
            let (verdict, found) = every.get(name).cloned().unwrap_or(("met".to_string(), None));
            (inside.verdict, inside.found) = (Some(verdict), found);
        }
        let whom = if its_own && matches!(of, About::Object(_)) { format!("{named} only") } else { expecting::shown(&expecting::subject_text(&check)) };
        lines.push(Line {
            id: line.id.clone(),
            said: Said::of(&line.text),
            text: line.text.clone(),
            class: (!its_own).then(|| named.to_string()),
            whom,
            verdict: inside.verdict_text(),
            found: inside.found,
        });
    }
    lines
}

/// What a row is of.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Figure(Figure),
    /// An attribute of one's own something is expected of (ADR 0044), by its name.
    Own(String),
    /// How often it was paused, which isn't a figure of the vocabulary.
    Pauses,
    /// A line no figure's row can show, such as a limit on each MU entering.
    Text(String),
}

/// A row of a window's Statistics section: a figure, its value and an expectation on it. One with
/// several expectations has a row for each.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub what: What,
    pub value: String,
    pub line: Option<Line>,
    /// It goes on from the row above it, about the same figure.
    pub goes_on: bool,
}

/// Where the values of the rows come from.
pub enum Values<'a> {
    /// The run on the canvas: what the window shows of it, and any other figure or attribute of the
    /// object's own.
    Live(Vec<(What, String)>, &'a dyn Fn(&What) -> Option<String>),
    /// The scenario's last check, none without one, which leaves them open.
    Check(Option<&'a Checked>),
    /// The same for a class: a row with an expectation has what was found for that, how many of the
    /// objects meet it or their mean, and one without the mean.
    ClassCheck(Option<&'a Checked>),
}

impl Values<'_> {
    fn checked(&self) -> Option<&Checked> {
        match self {
            Values::Live(..) => None,
            Values::Check(checked) | Values::ClassCheck(checked) => *checked,
        }
    }
}

/// The rows for something of `kind`, none for an MU class: its figures in the window's order, each
/// with the expectations on it, then the expectations on other figures and on attributes of one's
/// own, then those that are text.
pub fn rows(kind: Option<ObjectKind>, values: Values, lines: &[Line]) -> Vec<Row> {
    let unknown = || "\u{2013}".to_string();
    let base: Vec<(What, String)> = match &values {
        Values::Live(rows, _) => rows.clone(),
        Values::Check(checked) | Values::ClassCheck(checked) => {
            let value = |figure: Figure| match checked {
                Some(checked) => checked.value(figure),
                None => has_always(figure).then(unknown),
            };
            kind.map(figures::shown).unwrap_or_default().iter().filter_map(|&figure| Some((What::Figure(figure), value(figure)?))).collect()
        }
    };
    let about = |figure: Figure| lines.iter().filter(move |line| matches!(&line.said, Said::Columns { figure: of, .. } if *of == figure));
    let mut rows = Vec::new();
    let mut add = |what: What, value: String, lines: Vec<&Line>| {
        if lines.is_empty() {
            rows.push(Row { what, value, line: None, goes_on: false });
            return;
        }
        for (at, line) in lines.into_iter().enumerate() {
            let value = match (&values, &line.found) {
                (Values::ClassCheck(_), Some(found)) => found.clone(),
                _ if at > 0 => String::new(),
                _ => value.clone(),
            };
            rows.push(Row { what: what.clone(), value, line: Some(line.clone()), goes_on: at > 0 });
        }
    };
    let mut listed = Vec::new();
    for (what, value) in base {
        let on_it = match &what {
            What::Figure(figure) => {
                listed.push(*figure);
                about(*figure).collect()
            }
            _ => Vec::new(),
        };
        add(what, value, on_it);
    }
    for figure in Figure::ALL.into_iter().filter(|figure| !listed.contains(figure) && *figure != Figure::OwnAttribute) {
        let on_it: Vec<&Line> = about(figure).collect();
        let Some(first) = on_it.first() else { continue };
        let what = What::Figure(figure);
        let value = match &values {
            Values::Live(_, value) => value(&what),
            _ => values.checked().and_then(|checked| checked.value(figure)).or_else(|| first.found.clone()),
        };
        add(what, value.unwrap_or_else(unknown), on_it);
    }
    let mut own: Vec<(String, Vec<&Line>)> = Vec::new();
    for line in lines {
        let Said::Columns { own: Some(name), .. } = &line.said else { continue };
        match own.iter_mut().find(|(known, _)| known == name) {
            Some((_, on_it)) => on_it.push(line),
            None => own.push((name.clone(), vec![line])),
        }
    }
    for (name, on_it) in own {
        let what = What::Own(name);
        let value = match &values {
            Values::Live(_, value) => value(&what),
            _ => on_it[0].found.clone(),
        };
        add(what, value.unwrap_or_else(unknown), on_it);
    }
    for line in lines.iter().filter(|line| matches!(line.said, Said::Text(_))) {
        add(What::Text(line.text.clone()), String::new(), vec![line]);
    }
    rows
}

// ---------- Setting one ----------

/// An expectation being set or changed in a window.
#[derive(Debug, Clone)]
pub struct Setting {
    /// The agreed line it changes, none for a new one.
    pub id: Option<String>,
    /// The figure whose row it was begun at, under which its fields stay whatever is chosen in them.
    pub at: Option<Figure>,
    /// Whether it may be removed here: the user's own, not what was agreed in a request.
    pub removable: bool,
    pub edit: LineEdit,
    /// Why it couldn't be saved, and whether it can be anyway, past an agent's claim.
    pub refused: Option<(String, bool)>,
    /// Remove was pressed, which asks first.
    pub removing: bool,
    pub saving: Saving,
}

/// How far what was set or removed is on its way into the model and back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Saving {
    /// The user is still at it.
    Not,
    Asked,
    /// It is in the model, and the status read since doesn't have it yet, this many times.
    Saved(u8),
}

impl Setting {
    /// A new one on `figure`, or on one still to be chosen, counting in the scenario shown.
    pub fn new(of: &About, figure: Option<Figure>, scenario: &str, model: &Model) -> Setting {
        let mut edit = LineEdit::new(scenario);
        let mut fields = Fields::about(of.subjects(model).first().map(|(subject, _)| subject.clone()).unwrap_or_default());
        if let Some(figure) = figure {
            fields.choose_figure(figure, model);
        }
        edit.fields = Some(fields);
        Setting { id: None, at: figure, removable: false, edit, refused: None, removing: false, saving: Saving::Not }
    }

    /// Whether `status`, just read, has what was saved, so that its row takes the fields' place. The
    /// first one may have been on its way before, and the second has it, however it is written.
    pub fn arrived(&mut self, status: &Status) -> bool {
        let Saving::Saved(read) = &mut self.saving else { return false };
        *read += 1;
        let there = |line: &crate::status::ExpectationLine| line.text == self.edit.text.trim();
        *read > 1
            || match &self.id {
                Some(id) if self.removing => status.expectations.iter().all(|line| line.id != *id),
                Some(id) => status.expectations.iter().any(|line| line.id == *id && there(line)),
                None => status.expectations.iter().any(there),
            }
    }

    /// The agreed line `id` of `status`, as it is.
    pub fn of(id: &str, scenario: &str, status: &Status) -> Option<Setting> {
        let line = status.expectations.iter().find(|line| line.id == id)?;
        Some(Setting { id: Some(id.to_string()), at: None, removable: line.request.is_none(), edit: LineEdit::of(line, scenario), refused: None, removing: false, saving: Saving::Not })
    }
}
