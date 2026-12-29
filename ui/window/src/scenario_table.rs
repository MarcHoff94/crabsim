//! A scenario's changed values as one table (ADR 0044, spec issue 403, T17): a line for each object
//! or class, a column for each attribute changed, objects and exceptions under their class. What the
//! scenario changes is told apart from what holds anyway. The file keeps its rows (ADR 0043): what is
//! read from them is worked out away from the drawing thread ([`Worked`]), and a cell typed in is a
//! [`Change`] that writes them again. Plain Rust with no egui types, so it is tested without a window.

use crate::pick::{Entries, Entry};
use crate::scenarios::{own_values, typed_value, with_own_values, Facts, What, ALL_OBJECTS};
use crabsim_model::scenario::{ChangedValue, Changeable, Except, NewValue, Scenario};
use crabsim_model::{Attribute, Attributes, Model, Problem, Type, ValueType};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

// ---------- Whom a line is for ----------

/// Whom a line of the table is for. An object may have its class's name, as `Drain` does in the demo.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Named {
    All,
    Class(String),
    Object(String),
}

impl Named {
    pub fn text(&self) -> &str {
        match self {
            Named::All => ALL_OBJECTS,
            Named::Class(name) | Named::Object(name) => name,
        }
    }

    fn listed(objects: &[String], classes: &[String]) -> Vec<Named> {
        classes.iter().cloned().map(Named::Class).chain(objects.iter().cloned().map(Named::Object)).collect()
    }
}

/// Which class each object is of, and which classes each class is of.
#[derive(Debug, Clone, Default)]
pub struct Nesting {
    class_of: HashMap<String, String>,
    /// Each class with those it derives from, itself first and its built-in class last.
    chains: HashMap<String, Vec<String>>,
}

impl Nesting {
    pub fn of(model: &Model) -> Nesting {
        let class_of = model.instances.iter().rev().map(|instance| (instance.name.clone(), instance.class.clone())).collect();
        let names = model.classes.iter().map(|class| class.name.as_str()).chain(crabsim_model::BUILT_IN_OBJECT_CLASSES);
        let chain = |name: &str| {
            let mut chain = vec![name.to_string()];
            if let Some((classes, built_in)) = model.chain(name) {
                for name in classes.iter().map(|class| class.name.as_str()).chain([built_in]) {
                    if !chain.iter().any(|known| known == name) {
                        chain.push(name.to_string());
                    }
                }
            }
            chain
        };
        Nesting { class_of, chains: names.map(|name| (name.to_string(), chain(name))).collect() }
    }

    /// The classes it is in, the narrowest first: of a class, itself too.
    pub fn classes(&self, named: &Named) -> &[String] {
        let class = match named {
            Named::All => None,
            Named::Class(class) => Some(class),
            Named::Object(object) => self.class_of.get(object),
        };
        class.and_then(|class| self.chains.get(class)).map(Vec::as_slice).unwrap_or_default()
    }

    /// Whether everything `inner` stands for is in `outer`, itself too.
    pub fn is_within(&self, inner: &Named, outer: &Named) -> bool {
        match outer {
            Named::All => true,
            Named::Class(class) => inner == outer || self.classes(inner).contains(class),
            Named::Object(_) => inner == outer,
        }
    }

    fn is_narrower(&self, inner: &Named, outer: &Named) -> bool {
        inner != outer && self.is_within(inner, outer)
    }

    /// How narrow it is: of two that hold one another, the narrower has more.
    fn depth(&self, named: &Named) -> usize {
        match named {
            Named::All => 0,
            Named::Class(_) => self.classes(named).len(),
            Named::Object(_) => usize::MAX,
        }
    }
}

// ---------- The rows of the file ----------

/// What a row says about one of its names, and what it leaves out of it.
type Part = (Named, Vec<Named>);

fn what_of(row: &ChangedValue) -> What {
    What { attribute: row.attribute.clone(), profile: row.profile.clone() }
}

/// A row by its names, without those that one of its classes holds already.
fn parts(row: &ChangedValue, nesting: &Nesting) -> Vec<Part> {
    let names = if row.all { vec![Named::All] } else { Named::listed(&row.objects, &row.classes) };
    let except = Named::listed(&row.except.objects, &row.except.classes);
    let classes: Vec<&Named> = names.iter().filter(|name| matches!(name, Named::Class(_))).collect();
    let mut seen = HashSet::new();
    let apart = names.iter().filter(|&name| seen.insert(name) && !classes.iter().any(|class| nesting.is_narrower(name, class)) && !except.iter().any(|out| nesting.is_within(name, out)));
    apart.map(|name| (name.clone(), except.iter().filter(|out| nesting.is_within(out, name)).cloned().collect())).collect()
}

/// The row again for these names, or `None` for none.
fn row_of(like: &ChangedValue, parts: Vec<Part>) -> Option<ChangedValue> {
    if parts.is_empty() {
        return None;
    }
    let mut row = ChangedValue { all: false, objects: Vec::new(), classes: Vec::new(), except: Except::default(), ..like.clone() };
    for (named, except) in parts {
        match named {
            Named::All => row.all = true,
            Named::Class(class) => row.classes.push(class),
            Named::Object(object) => row.objects.push(object),
        }
        for out in except {
            let (list, name) = match out {
                Named::Class(class) => (&mut row.except.classes, class),
                Named::Object(object) => (&mut row.except.objects, object),
                Named::All => continue,
            };
            if !list.contains(&name) {
                list.push(name);
            }
        }
    }
    Some(row)
}

/// Whether `out` is left out of every row on `what` that would reach it, and there is one.
fn is_left_out(rows: &[(What, Vec<Part>)], nesting: &Nesting, out: &Named, what: &What) -> bool {
    let mut over = rows.iter().filter(|(of, _)| of == what).flat_map(|(_, parts)| parts).filter(|(named, _)| nesting.is_narrower(out, named)).peekable();
    over.peek().is_some() && over.all(|(_, except)| except.iter().any(|known| nesting.is_within(out, known)))
}

/// Whether two attributes' values depend on one another, so that their rows keep their order.
fn related(one: &Changeable, other: &Changeable) -> bool {
    let making = |attribute: &Changeable| matches!(attribute, Changeable::Of(Attribute::MuClass | Attribute::Limit | Attribute::Orders));
    one == other || one.about_breakdowns() && other.about_breakdowns() || making(one) && making(other)
}

/// What a cell is changed to.
#[derive(Debug, Clone, PartialEq)]
pub enum To {
    Value(NewValue),
    /// What it has in the model: an exception to what a wider line changes.
    Model,
    /// Nothing of its own: what the line above it changes holds, or what the model has.
    Nothing,
}

/// A change to a scenario's table.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// The cells of a column in these lines.
    Set { lines: Vec<Named>, what: What, to: To },
    /// Everything a line says.
    TakeLine(Named),
    TakeColumn(What),
}

impl Change {
    /// The rows with the change made, for rows that stand classes first.
    pub fn made(&self, rows: &[ChangedValue], nesting: &Nesting) -> Vec<ChangedValue> {
        match self {
            Change::Set { lines, what, to } => {
                let lines: HashSet<&Named> = lines.iter().collect();
                let before: Vec<(What, Vec<Part>)> = rows.iter().filter(|row| what_of(row) == *what).map(|row| (what.clone(), parts(row, nesting))).collect();
                let (mut rows, own) = without(rows, nesting, &lines, Some(what), *to == To::Nothing);
                match to {
                    To::Nothing => rows,
                    To::Model => {
                        except(&mut rows, nesting, &lines, what);
                        rows
                    }
                    To::Value(value) => {
                        // Classes from the widest, each with a row of its own, then all objects in one.
                        let mut classes: Vec<&Named> = lines.iter().copied().filter(|named| !matches!(named, Named::Object(_))).collect();
                        classes.sort_by_key(|named| (nesting.depth(named), *named));
                        // What is as in the model stays so, also under a class that is now changed.
                        let mut out: Vec<&Named> = before.iter().flat_map(|(_, parts)| parts).flat_map(|(_, except)| except).filter(|out| is_left_out(&before, nesting, out, what)).collect();
                        out.sort();
                        out.dedup();
                        let leaves_out = |named: &Named| {
                            let mut except = own.except.get(named).cloned().unwrap_or_default();
                            except.extend(out.iter().filter(|out| nesting.is_narrower(out, named) && !except.contains(out)).map(|&out| out.clone()).collect::<Vec<_>>());
                            except
                        };
                        let mut groups: Vec<Vec<Part>> = classes.into_iter().map(|named| vec![(named.clone(), leaves_out(named))]).collect();
                        let mut objects: Vec<&Named> = lines.iter().copied().filter(|named| matches!(named, Named::Object(_))).collect();
                        objects.sort();
                        if !objects.is_empty() {
                            groups.push(objects.into_iter().map(|named| (named.clone(), Vec::new())).collect());
                        }
                        for group in groups {
                            put(&mut rows, nesting, group, what, value, own.at);
                        }
                        rows
                    }
                }
            }
            Change::TakeLine(named) => without(rows, nesting, &HashSet::from([named]), None, true).0,
            Change::TakeColumn(what) => rows.iter().filter(|row| what_of(row) != *what).cloned().collect(),
        }
    }

    /// The rows of `scenario` once it is made, or why it can't be: a problem the scenario didn't
    /// have before.
    pub fn on(&self, model: &Model, scenario: &str) -> Result<Vec<ChangedValue>, String> {
        let known = model.scenario(scenario).ok_or_else(|| format!("There is no scenario \"{scenario}\" any more"))?;
        let rows = model.classes_first(&known.changes).unwrap_or_else(|| known.changes.clone());
        let made = self.made(&rows, &Nesting::of(model));
        if made == rows {
            return Ok(known.changes.clone());
        }
        let problems = |changes: &[ChangedValue]| {
            let mut trial = model.clone();
            trial.expectations.clear();
            trial.requests.clear();
            trial.scenarios = vec![Scenario { changes: changes.to_vec(), ..known.clone() }];
            trial.in_scenario(scenario).and_then(Result::err).unwrap_or_default().into_iter().map(|problem| problem.message).collect::<Vec<_>>()
        };
        let mut now = problems(&made);
        if !now.is_empty() {
            let before = problems(&known.changes);
            now.retain(|problem| !before.contains(problem));
        }
        match now.first() {
            // The model says it of the class's row, which the user didn't touch.
            Some(problem) if problem.starts_with(REACHES_NONE) => Err("Then a class's value would hold for none of its objects, since each is as in the model. Take the class's value out instead".to_string()),
            Some(problem) => Err(crate::status::capitalised(problem)),
            None => Ok(made),
        }
    }
}

/// How the model says that a row changes nothing.
const REACHES_NONE: &str = "it reaches no object";

/// What was taken out of rows: where the first of it stood, and what each class left out.
struct Taken {
    at: Option<usize>,
    except: HashMap<Named, Vec<Named>>,
}

/// The rows with nothing said for `lines`, about `what` or about anything, their exceptions to wider
/// ones too when `excepted`.
fn without(rows: &[ChangedValue], nesting: &Nesting, lines: &HashSet<&Named>, what: Option<&What>, excepted: bool) -> (Vec<ChangedValue>, Taken) {
    let mut taken = Taken { at: None, except: HashMap::new() };
    let mut left = Vec::new();
    for row in rows {
        if what.is_some_and(|what| what_of(row) != *what) {
            left.push(row.clone());
            continue;
        }
        let mut parts = parts(row, nesting);
        let is_out = |out: &Named| excepted && lines.contains(out);
        if !parts.iter().any(|(named, except)| lines.contains(named) || except.iter().any(is_out)) {
            left.push(row.clone());
            continue;
        }
        parts.retain(|(named, except)| {
            if lines.contains(named) {
                taken.at.get_or_insert(left.len());
                // Of several rows, what each of them left out stays out.
                match taken.except.get_mut(named) {
                    Some(known) => known.retain(|out| except.contains(out)),
                    None => drop(taken.except.insert(named.clone(), except.clone())),
                }
            }
            !lines.contains(named)
        });
        if excepted {
            parts.iter_mut().for_each(|(_, except)| except.retain(|out| !lines.contains(out)));
        }
        left.extend(row_of(row, parts));
    }
    (left, taken)
}

/// Leaves `lines` out of every row on `what` for something wider.
fn except(rows: &mut [ChangedValue], nesting: &Nesting, lines: &HashSet<&Named>, what: &What) {
    let mut lines: Vec<&Named> = lines.iter().copied().collect();
    lines.sort();
    for row in rows.iter_mut().filter(|row| what_of(row) == *what) {
        let mut parts = parts(row, nesting);
        let mut changed = false;
        for (named, except) in &mut parts {
            for &line in &lines {
                // Also one inside another left out, which it stays apart from.
                if nesting.is_narrower(line, named) && !except.contains(line) {
                    except.push(line.clone());
                    changed = true;
                }
            }
        }
        if changed && let Some(now) = row_of(row, parts) {
            *row = now;
        }
    }
}

/// Puts a row giving `group` this value after every related one for something wider and before every
/// one for something narrower, near `at` where it can: a narrower line's value counts over a wider
/// one's, whichever was typed first.
fn put(rows: &mut Vec<ChangedValue>, nesting: &Nesting, group: Vec<Part>, what: &What, value: &NewValue, at: Option<usize>) {
    let is_related = |row: &ChangedValue| related(&row.attribute, &what.attribute);
    let wider = |row: &ChangedValue| is_related(row) && parts(row, nesting).iter().any(|(named, _)| group.iter().any(|(own, _)| nesting.is_narrower(own, named)));
    let narrower = |named: &Named| group.iter().any(|(own, _)| nesting.is_narrower(named, own));
    let after = rows.iter().rposition(wider).map_or(0, |last| last + 1);
    // What is narrower and stands before those goes behind the new row. Classes first, it doesn't
    // mind where among wider ones it stands.
    let mut behind = Vec::new();
    let mut before = Vec::new();
    for row in rows.drain(..after) {
        let (inside, outside): (Vec<Part>, Vec<Part>) = if is_related(&row) { parts(&row, nesting).into_iter().partition(|(named, _)| narrower(named)) } else { (Vec::new(), Vec::new()) };
        if inside.is_empty() {
            before.push(row);
        } else {
            behind.extend(row_of(&row, inside));
            before.extend(row_of(&row, outside));
        }
    }
    let least = before.len();
    before.append(rows);
    *rows = before;
    let most = if behind.is_empty() { rows.iter().skip(least).position(|row| is_related(row) && parts(row, nesting).iter().any(|(named, _)| narrower(named))).map_or(rows.len(), |first| least + first) } else { least };
    let place = at.unwrap_or(usize::MAX).clamp(least, most);
    let like = ChangedValue { all: false, objects: Vec::new(), classes: Vec::new(), except: Except::default(), attribute: what.attribute.clone(), profile: what.profile.clone(), value: value.clone() };
    let Some(row) = row_of(&like, group) else { return };
    // One beside a row that says the same of others joins it.
    let fits = |other: &ChangedValue| {
        let alike = !other.all && !row.all && other.except.is_empty() && row.except.is_empty() && what_of(other) == *what && other.value == row.value;
        alike && parts(other, nesting).iter().all(|(named, _)| parts(&row, nesting).iter().all(|(own, _)| !nesting.is_within(named, own) && !nesting.is_within(own, named)))
    };
    let beside = place.checked_sub(1).filter(|&before| fits(&rows[before])).or(Some(place).filter(|&next| next < rows.len() && behind.is_empty() && fits(&rows[next])));
    match beside {
        Some(other) => {
            rows[other].objects.extend(row.objects);
            rows[other].classes.extend(row.classes);
            rows.splice(place..place, behind);
        }
        None => drop(rows.splice(place..place, std::iter::once(row).chain(behind)).collect::<Vec<_>>()),
    }
}

// ---------- What the rows say ----------

/// Something the model says about a scenario's rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The lines it is about, and what of them.
    pub lines: Vec<Named>,
    pub what: What,
    pub words: String,
    /// It keeps the scenario from running, rather than being a likely mistake.
    pub problem: bool,
}

/// What of `found` is about a row of the scenario at `index`, by the lines it is about.
fn said(model: &Model, index: usize, nesting: &Nesting, found: &[Problem], problem: bool) -> Vec<Said> {
    let of_rows = format!("/scenarios/{index}/changes/");
    let about = |found: &Problem| {
        let mut at = found.pointer.strip_prefix(&of_rows)?.split('/');
        let row = model.scenarios[index].changes.get(at.next()?.parse::<usize>().ok()?)?;
        // One about a name of the row is about that name's line alone.
        let mut list = at.next();
        let (mut objects, mut classes) = (&row.objects, &row.classes);
        if list == Some("except") {
            list = at.next();
            (objects, classes) = (&row.except.objects, &row.except.classes);
        }
        let place = at.next().and_then(|place| place.parse::<usize>().ok());
        let one = match list {
            Some("objects") => place.and_then(|place| objects.get(place)).cloned().map(Named::Object),
            Some("classes") => place.and_then(|place| classes.get(place)).cloned().map(Named::Class),
            _ => None,
        };
        let lines = one.map_or_else(|| parts(row, nesting).into_iter().map(|(named, _)| named).collect(), |one| vec![one]);
        Some(Said { lines, what: what_of(row), words: crate::status::capitalised(&found.message), problem })
    };
    found.iter().filter_map(about).collect()
}

/// The likely mistakes in each scenario's rows, by the scenario's name. Apart from the rest, since
/// the model looks for all of its warnings at once, which on a very large one takes longest.
pub fn likely_mistakes(model: &Model) -> Vec<(String, Vec<Said>)> {
    if model.scenarios.iter().all(|scenario| scenario.changes.is_empty()) {
        return Vec::new();
    }
    let bare = crate::scenarios::without_expectations(model);
    let warnings = if bare.check().is_empty() { bare.warnings() } else { Vec::new() };
    let nesting = Nesting::of(&bare);
    bare.scenarios.iter().enumerate().map(|(index, scenario)| (scenario.name.clone(), said(&bare, index, &nesting, &warnings, false))).collect()
}

/// What a scenario's rows say of each name, worked out once for each version of the model.
#[derive(Debug, Clone, Default)]
pub struct Worked {
    /// The attributes changed, in the order of the columns.
    whats: Vec<What>,
    /// What is changed of each name, a name's several values in the order they apply.
    own: HashMap<Named, Vec<(What, NewValue)>>,
    /// Which names are left out of what, of every row that would reach them.
    out: HashMap<Named, Vec<What>>,
    /// The values in the scenario of each object it changes, by its place: none known while the
    /// scenario can't run.
    inside: Option<HashMap<usize, Attributes>>,
    /// What each class with a line has in the scenario and in the model, worked out ahead since a
    /// class can have thousands of objects.
    classes: HashMap<(Named, What), (String, String)>,
    pub said: Vec<Said>,
    /// The rows can't be written classes first, so a class's row may change what a line under it
    /// says.
    pub out_of_order: bool,
}

impl Worked {
    /// Of a scenario that changes nothing.
    fn nothing() -> Worked {
        Worked { inside: Some(HashMap::new()), ..Worked::default() }
    }

    /// What the scenario at `index` changes in `model`.
    pub fn new(model: &Model, index: usize, facts: &Facts) -> Worked {
        let scenario = &model.scenarios[index];
        let nesting = &facts.nesting;
        let run = model.in_scenario(&scenario.name);
        let problems = run.as_ref().and_then(|run| run.as_ref().err()).map(Vec::as_slice).unwrap_or_default();
        let said = said(model, index, nesting, problems, true);
        let ordered = model.classes_first(&scenario.changes);
        let out_of_order = ordered.is_none() && matches!(run, Some(Ok(_)));
        let rows = ordered.unwrap_or_else(|| scenario.changes.clone());
        let mut worked = Worked { said, out_of_order, ..Worked::default() };
        let split: Vec<(What, Vec<Part>)> = rows.iter().map(|row| (what_of(row), parts(row, nesting))).collect();
        for (row, (what, parts)) in rows.iter().zip(&split) {
            if !worked.whats.contains(what) {
                worked.whats.push(what.clone());
            }
            for (named, _) in parts {
                worked.own.entry(named.clone()).or_default().push((what.clone(), row.value.clone()));
            }
        }
        worked.whats.sort_by(|one, other| one.order().cmp(&other.order()));
        for (what, parts) in &split {
            for out in parts.iter().flat_map(|(_, except)| except) {
                let left_out = is_left_out(&split, nesting, out, what);
                let whats = worked.out.entry(out.clone()).or_default();
                if left_out && !whats.contains(what) {
                    whats.push(what.clone());
                }
            }
        }
        if let Some(Ok(run)) = run {
            let changed: BTreeSet<usize> = run.changed.iter().flatten().copied().collect();
            worked.inside = Some(changed.into_iter().filter_map(|place| Some((place, with_own_values(run.model.resolve(place)?)))).collect());
            let lines: BTreeSet<Named> = worked.own.keys().chain(worked.out.keys()).filter(|named| !matches!(named, Named::Object(_))).cloned().collect();
            let above = worked.own.keys().chain(worked.out.keys()).filter_map(|named| nesting.classes(named).first()).cloned().map(Named::Class);
            for named in lines.into_iter().chain(above.collect::<BTreeSet<_>>()) {
                for what in worked.whats.clone() {
                    let words = (worked.class_words(facts, &named, &what), worked.in_model(facts, &named, &what));
                    worked.classes.insert((named.clone(), what), words);
                }
            }
        }
        worked
    }

    /// The values changed of `what` for this name alone, in the order they apply.
    fn own<'w>(&'w self, named: &Named, what: &'w What) -> impl Iterator<Item = &'w NewValue> {
        self.own.get(named).into_iter().flatten().filter(move |(own, _)| own == what).map(|(_, value)| value)
    }

    fn is_out(&self, named: &Named, what: &What) -> bool {
        self.out.get(named).is_some_and(|whats| whats.contains(what))
    }

    /// The nearest wider name that `what` is changed for.
    fn above(&self, nesting: &Nesting, named: &Named, what: &What) -> Option<Named> {
        let changes = |wider: &Named| self.own(wider, what).next().is_some();
        let classes = nesting.classes(named).iter().cloned().map(Named::Class).filter(|class| class != named);
        classes.chain((*named != Named::All).then_some(Named::All)).find(changes)
    }

    /// Whether the object at `place` has what `what` changes, in the model or once another row gives a
    /// Source an MU class in place of its orders, which said how many it makes.
    fn has(&self, facts: &Facts, place: usize, what: &What) -> bool {
        let off_orders = |attributes: &Attributes| attributes.orders.is_none();
        facts.has(place, what) || what.attribute == Changeable::Of(Attribute::Limit) && facts.values[place].as_ref().is_some_and(|(built_in, _)| what.attribute.applies_to(built_in)) && self.inside.as_ref().and_then(|inside| inside.get(&place)).is_some_and(off_orders)
    }

    /// What these objects have in the model, in words.
    fn in_model(&self, facts: &Facts, named: &Named, what: &What) -> String {
        same(facts.reached(named).into_iter().filter(|&place| self.has(facts, place, what)).filter_map(|place| Some(words(what, &facts.values[place].as_ref()?.1))))
    }

    /// What the object at `place` has in the scenario, in words: `None` when it isn't known.
    fn object_words(&self, facts: &Facts, place: usize, what: &What) -> Option<String> {
        let inside = self.inside.as_ref()?;
        let attributes = inside.get(&place).or(facts.values[place].as_ref().map(|(_, attributes)| attributes))?;
        Some(words(what, attributes))
    }

    /// What the objects of a class have in the scenario, but for those with a line that says
    /// something else.
    fn class_words(&self, facts: &Facts, named: &Named, what: &What) -> String {
        let says = |inner: &Named| self.own(inner, what).next().is_some() || self.is_out(inner, what);
        let own_line = |place: usize| {
            let object = Named::Object(facts.objects[place].clone());
            says(&object) || facts.nesting.classes(&object).iter().cloned().map(Named::Class).take_while(|class| class != named).any(|class| says(&class))
        };
        let of = facts.reached(named).into_iter().filter(|&place| self.has(facts, place, what) && !own_line(place));
        same(of.filter_map(|place| self.object_words(facts, place, what)))
    }
}

fn as_in_the_model(in_model: &str) -> String {
    if in_model.is_empty() { "as in the model".to_string() } else { format!("{in_model}, as in the model") }
}

/// What a line's cell shows, by the scenario's rows.
fn shows(worked: &Worked, facts: &Facts, named: &Named, what: &What) -> Shows {
    let own: Vec<String> = worked.own(named, what).map(typed_value).collect();
    let changed = own.join(", then ");
    let said = worked.said.iter().filter(|said| said.what == *what && said.lines.contains(named)).max_by_key(|said| said.problem).map(|said| (said.words.clone(), said.problem));
    let reached = facts.reached(named);
    if !reached.iter().any(|&place| worked.has(facts, place, what)) {
        let shut = Some(format!("{} has no {} to change", named.text(), what.label()));
        return Shows { changed, shut, said, ..Shows::default() };
    }
    let ahead = worked.classes.get(&(named.clone(), what.clone()));
    let (has, in_model) = match (named, ahead) {
        (Named::Object(_), _) => (reached.first().and_then(|&place| worked.object_words(facts, place, what)).unwrap_or_default(), worked.in_model(facts, named, what)),
        (_, Some((has, in_model))) => (has.clone(), in_model.clone()),
        _ => (worked.class_words(facts, named, what), worked.in_model(facts, named, what)),
    };
    let holds = match () {
        _ if own.is_empty() && worked.is_out(named, what) => as_in_the_model(&in_model),
        _ if own.is_empty() => has,
        _ if has == changed || has == EACH_ITS_OWN => String::new(),
        _ => has,
    };
    // A scenario can give a Source an order list, which then says how many it makes.
    let by_orders = matches!(named, Named::Object(_)) && what.attribute == Changeable::Of(Attribute::Limit) && reached.first().and_then(|place| worked.inside.as_ref()?.get(place)).is_some_and(|attributes| attributes.orders.is_some());
    let shut = by_orders.then(|| format!("The order list {} works off says how many MUs it makes", named.text()));
    Shows { changed, holds, shut, said, in_model, saving: false }
}

const EACH_ITS_OWN: &str = "each its own";

/// The words they all have, or that they differ. Empty for none.
fn same(mut of: impl Iterator<Item = String>) -> String {
    let Some(first) = of.next() else { return String::new() };
    if of.all(|words| words == first) { first } else { EACH_ITS_OWN.to_string() }
}

/// What an object with these attributes has of `what`, in words.
fn words(what: &What, attributes: &Attributes) -> String {
    let meant = attributes.failures.iter().flatten().filter(|failures| what.profile.as_ref().is_none_or(|profile| failures.name == *profile));
    if what.attribute.about_breakdowns() && meant.count() == 0 {
        return if what.attribute == Changeable::Breakdowns { "off" } else { "no breakdowns" }.to_string();
    }
    if what.attribute == Changeable::Breakdowns {
        return "on".to_string();
    }
    if what.attribute == Changeable::Of(Attribute::ProcessTime) && attributes.process_time_code.is_some() {
        return "by code".to_string();
    }
    let mut values: Vec<String> = own_values(what, attributes).into_iter().map(|value| value.unwrap_or_else(|| "by its lines".to_string())).collect();
    values.dedup();
    values.join(" and ")
}

// ---------- The table ----------

/// A line of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineOf {
    Named(Named),
    /// The objects of a class that have no line, since all the class says holds for them.
    Others { of: Named, count: usize },
    /// Under all of a class's objects, the way back to those that differ.
    Fewer(Named),
}

impl Line {
    pub fn named(&self) -> Option<&Named> {
        match &self.of {
            LineOf::Named(named) => Some(named),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub of: LineOf,
    /// How far in it stands.
    pub depth: usize,
    /// How many objects a class has.
    pub count: Option<usize>,
    /// Whether what is under it shows, for a class.
    pub open: Option<bool>,
    /// Whether some of what is in a class has lines of its own.
    pub differ: bool,
    /// The model has no such object or class.
    pub missing: bool,
    /// It says something, or was added by hand: it can be taken out. Others only hold lines.
    pub own: bool,
}

/// What a cell of the table shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shows {
    /// What the scenario changes for this line, such as `94%` or `45s, then -10%`.
    pub changed: String,
    /// What holds: beside a change that is relative, what comes of it, and otherwise what the line has
    /// anyway.
    pub holds: String,
    /// None of its objects has the attribute, or why it can't change.
    pub shut: Option<String>,
    /// Something the model says about it, and whether that keeps the scenario from running.
    pub said: Option<(String, bool)>,
    /// What it has in the model.
    pub in_model: String,
    /// It waits to be saved.
    pub saving: bool,
}

/// A cell, by whom its line is for and what its column is: of the names' column, `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    pub line: Named,
    pub what: Option<What>,
}

/// A cell typed in, with every other line chosen.
#[derive(Debug, Clone, Default)]
pub struct Typing {
    pub text: String,
    /// What it offers besides what can be typed.
    pub offered: Entries,
    /// Whether only what it offers can be taken.
    pub picked: bool,
    /// Why what was typed can't be taken.
    pub wrong: Option<String>,
    /// Whether anything was typed.
    pub touched: bool,
    /// Whether its field has the keyboard, or waits a frame for the key that began it to pass.
    pub has_keyboard: bool,
    pub waits: bool,
}

/// A change on its way to the file.
#[derive(Debug, Clone, PartialEq)]
struct Pending {
    change: Change,
    /// The lines it is for, found at once also where they are thousands.
    lines: HashSet<Named>,
    /// It is saved, and shows until the table is worked out from the new file.
    saved: bool,
}

/// Which way the keys go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Up,
    Down,
    Left,
    Right,
    Top,
    Bottom,
}

/// A scenario's table as the window keeps it.
#[derive(Debug, Clone, Default)]
pub struct Table {
    /// The user opened it for a scenario that changes nothing yet.
    pub open: bool,
    /// Lines and columns added by hand, which stay while nothing is in them.
    lines: Vec<Named>,
    whats: Vec<What>,
    /// The classes whose lines are hidden, and those that show every object.
    folded: HashSet<Named>,
    all: HashSet<Named>,
    /// The cell the keyboard is at, and the lines typed for together.
    pub at: Option<At>,
    chosen: Vec<Named>,
    /// The line a choice of several began at.
    from: Option<Named>,
    pub typing: Option<Typing>,
    pending: Vec<Pending>,
    /// Why the last change wasn't made, with whom and what it was for.
    pub refused: Option<String>,
    /// The table is to take the keyboard, or its field for another column, its cell to come into view,
    /// and the cell of a column just added to be typed in, each once.
    pub wants_keyboard: bool,
    pub wants_column: bool,
    pub follows: bool,
    pub begins: Option<What>,
    shown: Option<Shown>,
}

/// The table's lines and columns as last worked out, with the cells drawn so far.
#[derive(Debug, Clone, Default)]
struct Shown {
    of: Option<String>,
    warned: bool,
    columns: Vec<What>,
    lines: Vec<Line>,
    /// Each name's line.
    places: HashMap<Named, usize>,
    cells: HashMap<(usize, usize), Arc<Shows>>,
}

/// What an entry of a cell's list stands for, before what it shows.
const AS_MODEL: &str = "\u{1}model";
const AS_ABOVE: &str = "\u{1}above";

impl Table {
    /// Whether there is anything in it to show.
    pub fn is_shown(&self, scenario: &Scenario) -> bool {
        self.open || !scenario.changes.is_empty()
    }

    /// Works its lines out again if the model or what is folded in it changed. `false` while it isn't
    /// known yet what the scenario changes.
    pub fn follow(&mut self, scenario: &Scenario, facts: &Facts) -> bool {
        let known = facts.table(&scenario.name);
        if known.is_none() && !scenario.changes.is_empty() {
            return self.shown.is_some();
        }
        if !facts.outdated {
            let before = self.pending.len();
            self.pending.retain(|pending| !pending.saved);
            if self.pending.len() != before {
                self.shown = None;
            }
        }
        if self.shown.as_ref().is_some_and(|shown| (shown.of.as_deref(), shown.warned) == (facts.version(), facts.warned)) {
            return true;
        }
        self.lines.retain(|named| facts.knows(named));
        let empty = Worked::nothing();
        let worked = known.unwrap_or(&empty);
        let mut columns: Vec<What> = worked.whats.iter().chain(&self.whats).cloned().collect();
        columns.sort_by(|one, other| one.order().cmp(&other.order()));
        columns.dedup();
        let lines = self.lines_of(worked, facts);
        let places = lines.iter().enumerate().filter_map(|(place, line)| Some((line.named()?.clone(), place))).collect();
        self.shown = Some(Shown { of: facts.version().map(str::to_string), warned: facts.warned, columns, places, lines, cells: HashMap::new() });
        // What is typed or chosen in a line that is gone goes with it.
        if self.at.as_ref().is_some_and(|at| self.place(&at.line).is_none() || at.what.as_ref().is_some_and(|what| !self.columns().contains(what))) {
            self.at = None;
            self.typing = None;
        }
        let there: HashSet<&Named> = self.lines().iter().filter_map(Line::named).collect();
        let chosen = self.chosen.iter().filter(|named| there.contains(named)).cloned().collect();
        self.chosen = chosen;
        true
    }

    fn lines_of(&self, worked: &Worked, facts: &Facts) -> Vec<Line> {
        let nesting = &facts.nesting;
        let own: HashSet<&Named> = worked.own.keys().chain(worked.out.keys()).chain(&self.lines).collect();
        let mut names: HashSet<Named> = own.iter().map(|named| (*named).clone()).collect();
        // The narrowest that holds it, of those there are.
        let holder = |named: &Named, names: &HashSet<Named>| nesting.classes(named).iter().cloned().map(Named::Class).chain([Named::All]).find(|wider| wider != named && names.contains(wider));
        // An object always stands under a class, its own where none that holds it has a line.
        for named in own.iter().filter(|named| matches!(named, Named::Object(_)) && holder(named, &names).is_none()).copied().collect::<Vec<_>>() {
            if let Some(class) = nesting.classes(named).first() {
                names.insert(Named::Class(class.clone()));
            }
        }
        let class_order: HashMap<&str, usize> = facts.classes_in_order();
        // Classes before objects, each kind as the model has them, and what it hasn't last.
        let order = |named: &Named| match named {
            Named::All => (0, 0, String::new()),
            Named::Class(class) => (1, class_order.get(class.as_str()).copied().unwrap_or(usize::MAX), class.clone()),
            Named::Object(object) => (2, facts.places.get(object).copied().unwrap_or(usize::MAX), object.clone()),
        };
        let mut under: HashMap<Option<Named>, Vec<Named>> = HashMap::new();
        for named in &names {
            under.entry(holder(named, &names)).or_default().push(named.clone());
        }
        let mut lines = Vec::new();
        // What is still to be listed, the next last.
        let sorted = |mut of: Vec<Named>| {
            of.sort_by_cached_key(order);
            of.reverse();
            of
        };
        let mut left: Vec<(LineOf, usize)> = sorted(under.remove(&None).unwrap_or_default()).into_iter().map(|named| (LineOf::Named(named), 0)).collect();
        while let Some((of, depth)) = left.pop() {
            let LineOf::Named(named) = &of else {
                lines.push(Line { of, depth, count: None, open: None, differ: false, missing: false, own: false });
                continue;
            };
            let holds = !matches!(named, Named::Object(_));
            let inside = under.remove(&Some(named.clone())).unwrap_or_default();
            let every = self.all.contains(named);
            let differ = !inside.is_empty();
            let reached = if holds { facts.reached(named) } else { Vec::new() };
            let open = (holds && !reached.is_empty()).then(|| every || differ && !self.folded.contains(named));
            if open == Some(true) {
                // Objects with a line of their own, here or under a class in between.
                let classes: HashSet<&Named> = inside.iter().filter(|inner| matches!(inner, Named::Class(_))).collect();
                let has_line = |place: &usize| {
                    let object = Named::Object(facts.objects[*place].clone());
                    names.contains(&object) || !classes.is_empty() && nesting.classes(&object).iter().any(|class| classes.contains(&Named::Class(class.clone())))
                };
                let others: Vec<usize> = reached.iter().copied().filter(|place| !has_line(place)).collect();
                if every {
                    if !others.is_empty() && differ {
                        left.push((LineOf::Fewer(named.clone()), depth + 1));
                    }
                    let others = others.into_iter().map(|place| Named::Object(facts.objects[place].clone()));
                    left.extend(sorted(inside.into_iter().chain(others).collect()).into_iter().map(|named| (LineOf::Named(named), depth + 1)));
                } else {
                    if !others.is_empty() {
                        left.push((LineOf::Others { of: named.clone(), count: others.len() }, depth + 1));
                    }
                    left.extend(sorted(inside).into_iter().map(|named| (LineOf::Named(named), depth + 1)));
                }
            }
            let (own, missing) = (own.contains(named), !facts.knows(named));
            lines.push(Line { depth, count: holds.then_some(reached.len()), open, differ, missing, own, of });
        }
        lines
    }

    pub fn lines(&self) -> &[Line] {
        self.shown.as_ref().map(|shown| shown.lines.as_slice()).unwrap_or_default()
    }

    pub fn columns(&self) -> &[What] {
        self.shown.as_ref().map(|shown| shown.columns.as_slice()).unwrap_or_default()
    }

    /// Its line's place.
    pub fn place(&self, named: &Named) -> Option<usize> {
        self.shown.as_ref()?.places.get(named).copied()
    }

    /// What the cell in this line and column shows.
    pub fn cell(&mut self, scenario: &str, facts: &Facts, line: usize, column: usize) -> Arc<Shows> {
        let Some(shown) = &mut self.shown else { return Arc::default() };
        if let Some(known) = shown.cells.get(&(line, column)) {
            return known.clone();
        }
        let (Some(named), Some(what)) = (shown.lines.get(line).and_then(Line::named), shown.columns.get(column)) else { return Arc::default() };
        let empty = Worked::nothing();
        let worked = facts.table(scenario);
        let mut shows = shows(worked.unwrap_or(&empty), facts, named, what);
        for pending in &self.pending {
            let (to, is_it) = match &pending.change {
                Change::Set { what: of, to, .. } => (to, of == what && pending.lines.contains(named)),
                Change::TakeLine(of) => (&To::Nothing, of == named),
                Change::TakeColumn(of) => (&To::Nothing, of == what),
            };
            if is_it && (shows.shut.is_none() || !shows.changed.is_empty()) {
                shows = Shows { saving: true, said: None, changed: String::new(), holds: String::new(), ..shows };
                match to {
                    To::Value(value) => shows.changed = typed_value(value),
                    To::Model => shows.holds = as_in_the_model(&shows.in_model),
                    // What a share of comes out as is known once the model is read again.
                    To::Nothing => {
                        let above = worked.and_then(|worked| Some((worked, worked.above(&facts.nesting, named, what)?)));
                        shows.holds = match above {
                            None => shows.in_model.clone(),
                            Some((worked, above)) => match worked.own(&above, what).collect::<Vec<_>>()[..] {
                                [NewValue::Relative(_)] => String::new(),
                                [value] => typed_value(value),
                                _ => String::new(),
                            },
                        };
                    }
                }
            }
        }
        let shows = Arc::new(shows);
        shown.cells.insert((line, column), shows.clone());
        shows
    }

    // ---------- Lines and columns ----------

    /// Adds lines, and chooses them, so that what is typed next is for all of them.
    pub fn add_lines(&mut self, named: impl IntoIterator<Item = Named>) {
        let added: Vec<Named> = named.into_iter().collect();
        let Some(first) = added.first().cloned() else { return };
        self.open = true;
        self.keep_lines(&added);
        self.at = Some(At { line: first, what: self.at.take().and_then(|at| at.what) });
        self.chosen = added;
        self.typing = None;
        self.shown = None;
    }

    fn keep_lines(&mut self, named: &[Named]) {
        let known: HashSet<Named> = self.lines.iter().cloned().collect();
        self.lines.extend(named.iter().filter(|named| !known.contains(named)).cloned());
    }

    /// Adds a column. The next cell typed in is the one in it of the line the keyboard is at.
    pub fn add_column(&mut self, what: What) {
        self.open = true;
        if !self.whats.contains(&what) {
            self.whats.push(what.clone());
        }
        if let Some(at) = &mut self.at {
            at.what = Some(what);
        }
        self.typing = None;
        self.shown = None;
    }

    /// Shows or hides what is under a class: those that differ, or where none does, every object.
    pub fn fold(&mut self, named: &Named) {
        let Some(line) = self.place(named).map(|place| &self.lines()[place]) else { return };
        if line.open == Some(true) {
            self.all.remove(named);
            self.folded.insert(named.clone());
        } else {
            let differ = line.differ;
            self.folded.remove(named);
            if !differ {
                self.all.insert(named.clone());
            }
        }
        self.shown = None;
    }

    /// Shows every object of a class, or only those that differ.
    pub fn show_all(&mut self, named: &Named, every: bool) {
        if every {
            self.all.insert(named.clone());
        } else {
            self.all.remove(named);
        }
        self.folded.remove(named);
        self.shown = None;
    }

    // ---------- Choosing cells ----------

    /// The lines typed for together: the one the keyboard is at, and with several chosen all of them.
    pub fn is_chosen(&self, named: &Named) -> bool {
        self.chosen.contains(named)
    }

    pub fn chosen(&self) -> &[Named] {
        &self.chosen
    }

    /// Goes to a cell. `with` keeps the lines chosen so far and takes this one in or out, `to` takes
    /// every line from the first one chosen to this.
    pub fn go_to(&mut self, line: Named, what: Option<What>, with: bool, to: bool) {
        let from = self.from.clone().or_else(|| self.at.as_ref().map(|at| at.line.clone()));
        let ends = from.filter(|_| to).and_then(|from| Some((self.place(&from)?, self.place(&line)?)));
        if let Some((from, to)) = ends {
            self.chosen = self.lines()[from.min(to)..=from.max(to)].iter().filter_map(Line::named).cloned().collect();
        } else if with {
            match self.chosen.iter().position(|chosen| *chosen == line) {
                Some(place) if self.chosen.len() > 1 => {
                    // The keyboard stays at a line that is chosen.
                    self.chosen.remove(place);
                    self.from = self.chosen.last().cloned();
                    self.at = self.from.clone().map(|line| At { line, what });
                    self.typing = None;
                    return;
                }
                Some(_) => {}
                None => self.chosen.push(line.clone()),
            }
            self.from = Some(line.clone());
        } else {
            self.chosen = vec![line.clone()];
            self.from = Some(line.clone());
        }
        self.at = Some(At { line, what });
        self.typing = None;
    }

    /// Goes from the names' column to the first attribute the line has, every line chosen staying so.
    pub fn go_to_a_value(&mut self, facts: &Facts) {
        let Some(At { line, what: None }) = &self.at else { return };
        let its = facts.whats(std::slice::from_ref(line));
        let first = self.columns().iter().find(|what| its.contains(what)).or(self.columns().first()).cloned();
        if let Some(at) = &mut self.at {
            at.what = first;
        }
    }

    /// Moves the keyboard's cell, `to` taking in the lines it passes.
    pub fn go(&mut self, go: Go, to: bool) {
        let named: Vec<usize> = (0..self.lines().len()).filter(|&line| self.lines()[line].named().is_some()).collect();
        let Some(last) = named.len().checked_sub(1) else { return };
        let columns = self.columns().len();
        // The names' column is the first.
        let (line, column) = match &self.at {
            Some(at) => {
                let line = self.place(&at.line).and_then(|place| named.iter().position(|named| *named == place)).unwrap_or(0);
                (line, at.what.as_ref().and_then(|what| self.columns().iter().position(|known| known == what)).map_or(0, |column| column + 1))
            }
            None => (0, usize::from(columns > 0)),
        };
        let (line, column) = match go {
            _ if self.at.is_none() => (line, column),
            Go::Up => (line.saturating_sub(1), column),
            Go::Down => ((line + 1).min(last), column),
            Go::Left => (line, column.saturating_sub(1)),
            Go::Right => (line, (column + 1).min(columns)),
            Go::Top => (0, column),
            Go::Bottom => (last, column),
        };
        let what = column.checked_sub(1).map(|column| self.columns()[column].clone());
        let Some(line) = self.lines()[named[line]].named().cloned() else { return };
        self.go_to(line, what, false, to);
    }

    // ---------- Changing them ----------

    fn read_cell(&mut self, scenario: &str, facts: &Facts, line: &Named, what: &What) -> Option<Arc<Shows>> {
        let column = self.columns().iter().position(|known| known == what)?;
        let line = self.place(line)?;
        Some(self.cell(scenario, facts, line, column))
    }

    /// Opens the keyboard's cell to type in, for every line chosen that has the attribute. `typed`
    /// when a letter began it, which the field then takes.
    pub fn begin(&mut self, scenario: &str, facts: &Facts, typed: bool) {
        self.refused = None;
        let Some(At { line, what: Some(what) }) = self.at.clone() else { return };
        let Some(mut shows) = self.read_cell(scenario, facts, &line, &what) else { return };
        if shows.shut.is_some() {
            // Of several, the first that has it.
            let other = self.chosen.clone().into_iter().find_map(|line| Some((self.read_cell(scenario, facts, &line, &what).filter(|shows| shows.shut.is_none())?, line)));
            match other {
                Some((other, line)) => {
                    shows = other;
                    self.at = Some(At { line, what: Some(what.clone()) });
                }
                None => {
                    self.refused = shows.shut.clone();
                    return;
                }
            }
        }
        let Some(At { line, .. }) = self.at.clone() else { return };
        if self.chosen.is_empty() {
            self.chosen = vec![line.clone()];
        }
        let nothing = Worked::nothing();
        let worked = facts.table(scenario).unwrap_or(&nothing);
        let mut offered = Vec::new();
        let above: Vec<Option<Named>> = self.chosen.iter().map(|line| worked.above(&facts.nesting, line, &what)).collect();
        let own = self.chosen.iter().any(|line| worked.own(line, &what).next().is_some());
        let out = self.chosen.iter().any(|line| worked.is_out(line, &what));
        if above.iter().any(Option::is_some) && (own || out) {
            let wider = above.iter().flatten().next().filter(|first| above.iter().all(|above| above.as_ref() == Some(first)));
            let says = wider.map(|wider| worked.own(wider, &what).map(typed_value).collect::<Vec<_>>().join(", then ")).unwrap_or_default();
            offered.push(Entry::shown(AS_ABOVE, wider.map_or("as their classes".to_string(), |wider| format!("as {}", wider.text())), says));
        }
        if own || above.iter().any(Option::is_some) {
            offered.push(Entry::shown(AS_MODEL, "as in the model", if self.chosen.len() == 1 { shows.in_model.as_str() } else { "each what it has" }));
        }
        let kind = facts.value_type(&what);
        let picked = match kind.as_ref().map(ValueType::single) {
            Some(None) => {
                offered.push(Entry::new("off", "never breaks down"));
                true
            }
            Some(Some(Type::Bool)) => {
                offered.extend([Entry::new("yes", ""), Entry::new("no", "")]);
                true
            }
            Some(Some(Type::Object(_) | Type::Class(_) | Type::Enum(_))) => {
                offered.extend(facts.offers(&what).iter().cloned());
                true
            }
            _ => false,
        };
        if what.attribute == Changeable::Of(Attribute::Capacity) {
            offered.push(Entry::new("unlimited", ""));
        }
        // What it holds now, to change a part of it. A list is narrowed by what is typed instead.
        let text = if typed || picked || shows.changed.contains(", then ") { String::new() } else { shows.changed.clone() };
        self.typing = Some(Typing { text, offered: Arc::new(offered), picked, waits: !typed, ..Typing::default() });
    }

    /// Opens the cell of the column just added, once its place in the table is known: of the lines
    /// chosen, or where none of them has the attribute, of the first line that does.
    pub fn begin_added(&mut self, scenario: &str, facts: &Facts) {
        let Some(what) = self.begins.take() else { return };
        let all: Vec<Named> = self.lines().iter().filter_map(Line::named).cloned().collect();
        let chosen: Vec<Named> = self.chosen.to_vec();
        let has = |line: &Named| self.read_cell(scenario, facts, line, &what).is_some_and(|shows| shows.shut.is_none());
        let line = chosen.into_iter().chain(all).find(has);
        match (line, &mut self.at) {
            (Some(line), Some(at)) if self.chosen.contains(&line) => *at = At { line, what: Some(what) },
            (Some(line), _) => self.go_to(line, Some(what), false, false),
            (None, _) => return,
        }
        self.begin(scenario, facts, false);
        self.follows = true;
    }

    /// Takes what is typed, or an entry of the cell's list, for every line chosen: the change to
    /// save. `None` where it changes nothing, or can't be taken, which the field then says.
    pub fn enter(&mut self, scenario: &str, facts: &Facts, entry: Option<&Entry>) -> Option<Change> {
        let At { what: Some(what), .. } = self.at.clone()? else { return None };
        let typing = self.typing.as_mut()?;
        let typed = entry.map_or(typing.text.trim(), |entry| entry.value.as_str());
        let to = match typed {
            AS_MODEL => To::Model,
            AS_ABOVE | "" => To::Nothing,
            _ if typing.picked && entry.is_none() => {
                let names: Vec<&str> = typing.offered.iter().take(4).map(|entry| entry.name.as_str()).collect();
                let more = if typing.offered.len() > names.len() { " and more" } else { "" };
                typing.wrong = Some(format!("Choose one from the list: {}{more}", names.join(", ")));
                return None;
            }
            typed => match facts.read(&what, typed) {
                Ok(value) => To::Value(value),
                Err(why) => {
                    typing.wrong = Some(crate::status::capitalised(&why));
                    return None;
                }
            },
        };
        self.typing = None;
        self.set(scenario, facts, &what, to)
    }

    /// Takes away what the lines chosen say in the keyboard's column, or in the names' column all
    /// that they say.
    pub fn clear(&mut self, scenario: &str, facts: &Facts) -> Option<Change> {
        let at = self.at.clone()?;
        match at.what {
            Some(what) => self.set(scenario, facts, &what, To::Nothing),
            None => self.take_line(scenario, facts, &at.line),
        }
    }

    fn set(&mut self, scenario: &str, facts: &Facts, what: &What, to: To) -> Option<Change> {
        let nothing = Worked::nothing();
        let worked = facts.table(scenario).unwrap_or(&nothing);
        let waits = !self.pending.is_empty();
        let mut lines = Vec::new();
        for line in self.chosen.clone() {
            let Some(shows) = self.read_cell(scenario, facts, &line, what) else { continue };
            let own: Vec<&NewValue> = worked.own(&line, what).collect();
            let out = worked.is_out(&line, what);
            let changes = match &to {
                To::Value(value) => own.as_slice() != [value],
                To::Model => !out || !own.is_empty(),
                To::Nothing => out || !own.is_empty(),
            };
            // What the file says may be about to change, so what it says already may be new again.
            if (shows.shut.is_none() || !own.is_empty()) && (changes || waits) {
                lines.push(line);
            }
        }
        if lines.is_empty() {
            return None;
        }
        // An emptied line and its column stay until they are taken out, so that nothing moves away
        // from under the pointer.
        if to == To::Nothing {
            self.keep_lines(&lines);
            if !self.whats.contains(what) {
                self.whats.push(what.clone());
            }
        }
        Some(self.begun(Change::Set { lines, what: what.clone(), to }))
    }

    fn begun(&mut self, change: Change) -> Change {
        self.refused = None;
        let lines = match &change {
            Change::Set { lines, .. } => lines.iter().cloned().collect(),
            _ => HashSet::new(),
        };
        self.pending.push(Pending { change: change.clone(), lines, saved: false });
        if let Some(shown) = &mut self.shown {
            shown.cells.clear();
        }
        change
    }

    /// Takes a line out, with all it says: the change to save, if it says anything.
    pub fn take_line(&mut self, scenario: &str, facts: &Facts, named: &Named) -> Option<Change> {
        self.lines.retain(|line| line != named);
        let says = facts.table(scenario).is_some_and(|worked| worked.own.contains_key(named) || worked.out.contains_key(named));
        self.shown = None;
        (says || !self.pending.is_empty()).then(|| self.begun(Change::TakeLine(named.clone())))
    }

    /// Takes a column out, with all that is changed in it.
    pub fn take_column(&mut self, scenario: &str, facts: &Facts, what: &What) -> Option<Change> {
        self.whats.retain(|known| known != what);
        let says = facts.table(scenario).is_some_and(|worked| worked.whats.contains(what));
        self.shown = None;
        (says || !self.pending.is_empty()).then(|| self.begun(Change::TakeColumn(what.clone())))
    }

    /// A change isn't made after all, or only once the user confirms it.
    pub fn dropped(&mut self, change: &Change) {
        self.pending.retain(|pending| pending.saved || pending.change != *change);
        if let Some(shown) = &mut self.shown {
            shown.cells.clear();
        }
    }

    /// A change came back: it shows as saved until the table is read from the new file, or goes, with
    /// why it was refused.
    pub fn came(&mut self, change: &Change, refused: Option<String>) {
        let place = self.pending.iter().position(|pending| !pending.saved && pending.change == *change);
        match (refused, place) {
            (None, Some(place)) => self.pending[place].saved = true,
            (Some(why), place) => {
                if let Some(place) = place {
                    self.pending.remove(place);
                }
                self.refused = Some(match change {
                    Change::Set { lines, what, .. } => format!("{}, {}: {why}", lines_words(lines), what.label()),
                    Change::TakeLine(_) | Change::TakeColumn(_) => why,
                });
            }
            (None, None) => {}
        }
        if let Some(shown) = &mut self.shown {
            shown.cells.clear();
        }
    }

    /// What stands under the table: what the model says about its rows, problems first, and whether
    /// their order shows.
    pub fn said<'f>(&self, scenario: &str, facts: &'f Facts) -> (Vec<&'f Said>, bool) {
        let Some(worked) = facts.table(scenario) else { return (Vec::new(), false) };
        let mut said: Vec<&Said> = worked.said.iter().collect();
        said.sort_by_key(|said| !said.problem);
        (said, worked.out_of_order)
    }

    /// What the table can have a column for, by its lines: first what those chosen have.
    pub fn columns_to_add(&self, facts: &Facts) -> Entries {
        let every: Vec<Named> = self.lines().iter().filter(|line| line.depth == 0).filter_map(Line::named).cloned().collect();
        let first = if self.chosen.is_empty() { Vec::new() } else { facts.whats(&self.chosen) };
        let there = self.columns();
        let (first, others): (Vec<What>, Vec<What>) = facts.whats(&every).into_iter().filter(|what| !there.contains(what)).partition(|what| first.contains(what));
        Arc::new(first.iter().chain(&others).map(|what| Entry::new(what.label(), "")).collect())
    }

    /// Takes one of those by its label.
    pub fn column_called(&self, facts: &Facts, label: &str) -> Option<What> {
        let every: Vec<Named> = self.lines().iter().filter(|line| line.depth == 0).filter_map(Line::named).cloned().collect();
        facts.whats(&every).into_iter().find(|what| what.label() == label)
    }
}

/// The names of what is changed, for a sentence.
pub fn lines_words(lines: &[Named]) -> String {
    let shown = lines.iter().take(3).map(Named::text).collect::<Vec<_>>().join(", ");
    match lines.len().checked_sub(3) {
        Some(more) if more > 0 => format!("{shown} and {more} more"),
        _ => shown,
    }
}
