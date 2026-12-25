//! Observers in a model file (ADR 0038, amended by issue 327): `on_change` on an object or an MU
//! class is a table from each attribute it observes to the function it calls, `{"failed":
//! {"function": …, "with": {…}}, "mus": …}`, read and written here, checked against what it is on
//! and built as the engine's rows.
//!
//! An object's attributes are read-only ones, `state` as a whole, each state it can be in as a
//! yes/no (`failed`, `blocked`, …, a stop by hand reading as failed) and `mus`, the MUs it holds,
//! and those a run can change, a Station's `process_time` and the attributes of the user's own its
//! classes declare (ADR 0044). An MU class's are the attributes it declares. Rows add up along the classes: an instance or a derived class gets every row above it
//! and adds its own, its row on an attribute replacing the one above and `"off"` switching it off.

use crate::{AttributeTable, CodeCall, Model, Problem, State, Type};
use crabsim::hooks::Observed;

/// An observer: its rows as one class or instance writes them, in the file's order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChangeHook {
    pub rows: Vec<ObserverRow>,
}

/// One row: the attribute observed, and the function called at each change of it, or `off`.
#[derive(Debug, Clone, PartialEq)]
pub struct ObserverRow {
    pub attribute: String,
    pub call: RowCall,
}

/// What a row does.
#[derive(Debug, Clone, PartialEq)]
pub enum RowCall {
    /// Calls the function at every change, with the old and new value.
    Code(CodeCall),
    /// Switches off the row a class above has on this attribute.
    Off,
}

impl ChangeHook {
    /// The row on `attribute`, if there is one.
    pub fn row(&self, attribute: &str) -> Option<&ObserverRow> {
        self.rows.iter().find(|row| row.attribute == attribute)
    }

    /// Sets the row on `attribute`, in its place if there is one, else last.
    pub fn set(&mut self, attribute: &str, call: RowCall) {
        match self.rows.iter_mut().find(|row| row.attribute == attribute) {
            Some(row) => row.call = call,
            None => self.rows.push(ObserverRow { attribute: attribute.to_string(), call }),
        }
    }

    /// Takes the row on `attribute` away, saying whether there was one.
    pub fn remove(&mut self, attribute: &str) -> bool {
        let before = self.rows.len();
        self.rows.retain(|row| row.attribute != attribute);
        self.rows.len() < before
    }
}

/// The read-only attributes every object has besides its states: what it holds.
pub const MUS: &str = "mus";
/// An object's state as a whole.
pub const STATE: &str = "state";

/// Whether `name` is a read-only attribute of objects: `state`, a state's name, or `mus`. A file
/// never sets one: a run changes it, and an observer can observe it.
pub fn is_read_only(name: &str) -> bool {
    name == STATE || name == MUS || State::from_name(name).is_some()
}

/// Why setting a read-only attribute is refused, `None` for one that isn't.
pub fn read_only_problem(name: &str) -> Option<String> {
    let what = match name {
        STATE => "an object's state".to_string(),
        MUS => "the MUs an object holds".to_string(),
        _ if State::from_name(name).is_some() => format!("whether an object is {name}"),
        _ => return None,
    };
    Some(format!("`{name}` is read-only: {what} changes as the run goes, so a file never sets it. To act on its changes, observe it with a row of `on_change`, such as \"on_change\": {{\"{name}\": {{\"function\": \"<module>.<function>\", \"with\": {{}}}}}}"))
}

/// What an observer is on: an object of a built-in class, or each MU of an MU class, with the
/// attributes its classes declare and their types.
pub(crate) enum Observes {
    Object { built_in: &'static str, own: Vec<(String, Type)> },
    Mus { attributes: Vec<(String, Type)> },
}

impl Observes {
    /// What an observer on a resolved class or instance is on.
    pub(crate) fn of(resolved: &crate::Resolved) -> Observes {
        let own = resolved.own.iter().map(|own| (own.name.clone(), own.kind.clone())).collect();
        if resolved.built_in == crate::BUILT_IN_MU_CLASS { Observes::Mus { attributes: own } } else { Observes::Object { built_in: resolved.built_in, own } }
    }
}

/// An attribute a row observes, as it fits what the row is on.
#[derive(Debug, Clone, PartialEq)]
pub enum Observable {
    /// `state`, the object's state as a whole.
    State,
    /// A state as yes/no.
    Is(State),
    /// `mus`, how many MUs the object holds.
    Mus,
    /// A Station's `process_time`.
    ProcessTime,
    /// An attribute of the user's own, an object's or an MU's, of its declared type.
    Own { name: String, kind: Type },
}

impl Observable {
    /// The type of `Change<T>` a function observing it takes.
    pub fn change_type(&self) -> Type {
        match self {
            Observable::State => Type::state(),
            Observable::Is(_) => Type::Bool,
            Observable::Mus => Type::Int,
            Observable::ProcessTime => Type::Time,
            // An enum's word is given as text: code knows none of a model's enums.
            Observable::Own { kind: Type::Enum(_), .. } => Type::String,
            // Code knows none of its classes either: an object is any object there.
            Observable::Own { kind: Type::Object(_), .. } => Type::Object(None),
            Observable::Own { kind, .. } => kind.clone(),
        }
    }

    /// The attribute as the engine observes it.
    fn observed(&self, table: &AttributeTable) -> Observed {
        match self {
            Observable::State => Observed::State,
            Observable::Is(state) => Observed::Is(crate::rules::state_name(*state).expect("every state has a name")),
            Observable::Mus => Observed::Mus,
            Observable::ProcessTime => Observed::ProcessTime,
            Observable::Own { name, .. } => Observed::Attribute(table.id(name).expect("a declared attribute has an id")),
        }
    }
}

/// `Change<T>` as a function declares it, such as `Change<Bool>`.
pub fn change_type_written(change: &Type) -> String {
    format!("Change<{change}>")
}

/// The attributes an object of `built_in` can be observed on, in the order the format table gives
/// them: `state`, each state it can be in, `mus`, then those a run can change.
pub fn object_attributes(built_in: &str) -> Vec<String> {
    let states = State::of(built_in).iter().filter(|state| **state != State::Stopped).map(|state| state.name().to_string());
    std::iter::once(STATE.to_string())
        .chain(states)
        .chain(std::iter::once(MUS.to_string()))
        .chain(crate::Attribute::ProcessTime.applies_to(built_in).then(|| crate::Attribute::ProcessTime.name().to_string()))
        .collect()
}

/// The attribute `name` on what a row is on, or why it can't be observed there.
pub(crate) fn observable(observes: &Observes, name: &str) -> Result<Observable, String> {
    match observes {
        Observes::Object { built_in, own } => {
            let article = crate::article(built_in);
            match name {
                STATE => return Ok(Observable::State),
                MUS => return Ok(Observable::Mus),
                "process_time" if crate::Attribute::ProcessTime.applies_to(built_in) => return Ok(Observable::ProcessTime),
                "stopped" | "forced_failure" => return Err("a stop by hand reads as failed: observe `failed`, which turns at a failure, its repair and a stop by hand alike".into()),
                _ => {}
            }
            if let Some(state) = State::from_name(name) {
                return if State::of(built_in).contains(&state) {
                    Ok(Observable::Is(state))
                } else {
                    let never = format!("{article} {built_in} is never {}", state.never());
                    let instead = if state == State::Busy && State::of(built_in).contains(&State::Holding) { ": a Buffer with MUs in it is holding" } else { "" };
                    Err(format!("{never}{instead}, so it has no `{name}` to observe"))
                };
            }
            if let Some(attribute) = crate::Attribute::ALL.into_iter().find(|attribute| attribute.name() == name && attribute.applies_to(built_in)) {
                return Err(format!("`{}` can't change during a run yet, so it can't be observed: {article} {built_in} observes {}", attribute.name(), object_attributes(built_in).join(", ")));
            }
            if let Some((_, kind)) = own.iter().find(|(declared, _)| declared == name) {
                if matches!(kind, Type::Table | Type::List(_)) {
                    return Err(format!("`{name}` is {}, whose cells change, and no observer is called for one yet", crate::types::with_article(kind)));
                }
                return Ok(Observable::Own { name: name.to_string(), kind: kind.clone() });
            }
            let mut known = object_attributes(built_in);
            known.extend(own.iter().map(|(name, _)| name.clone()));
            Err(format!("{article} {built_in} has no attribute `{name}` to observe: it observes {}{}", known.join(", "), crate::suggest::did_you_mean(name, known.iter().map(String::as_str))))
        }
        Observes::Mus { attributes } => match attributes.iter().find(|(declared, _)| declared == name) {
            Some((_, kind)) => Ok(Observable::Own { name: name.to_string(), kind: kind.clone() }),
            None => {
                let declared = if attributes.is_empty() { "it declares none".to_string() } else { format!("it has {}", attributes.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ")) };
                let state = if is_read_only(name) { format!(": `{name}` is an object's, and an MU class observes its MUs' attributes") } else { String::new() };
                Err(format!("the MU class has no attribute `{name}`{state}: its rows observe the attributes it declares, and {declared}{}", crate::suggest::did_you_mean(name, attributes.iter().map(|(name, _)| name.as_str()))))
            }
        },
    }
}

/// How a row applies to an instance or class, against the classes above it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applies {
    /// Its own row, on an attribute no class above observes.
    Own,
    /// A class's row, the class named, which it gets as it is.
    Inherited(String),
    /// Its own row in place of the named class's on the same attribute.
    Replaces(String),
    /// Its own `off`, switching the named class's row off.
    Off(String),
}

/// One row as it applies to an instance or class: the window's and the catalogue's view of an
/// observer, every row with where it comes from.
#[derive(Debug, Clone, PartialEq)]
pub struct AppliedRow {
    pub attribute: String,
    /// The function it calls; none for a row switched off.
    pub call: Option<CodeCall>,
    pub applies: Applies,
}

/// The rows a chain of classes, nearest first, and then `own` give, each with where it comes from,
/// in the order they are first written from the farthest class down.
fn applied(chain: &[&crate::Class], own: Option<&ChangeHook>) -> Vec<AppliedRow> {
    // The rows from above, each with the class whose row applies.
    let mut above: Vec<(String, CodeCall, String)> = Vec::new();
    for class in chain.iter().rev() {
        for row in class.attributes.on_change.iter().flat_map(|hook| &hook.rows) {
            let at = above.iter().position(|(attribute, ..)| *attribute == row.attribute);
            match (&row.call, at) {
                (RowCall::Code(call), Some(at)) => above[at] = (row.attribute.clone(), call.clone(), class.name.clone()),
                (RowCall::Code(call), None) => above.push((row.attribute.clone(), call.clone(), class.name.clone())),
                (RowCall::Off, Some(at)) => {
                    above.remove(at);
                }
                (RowCall::Off, None) => {}
            }
        }
    }
    let mut rows: Vec<AppliedRow> = above.into_iter().map(|(attribute, call, class)| AppliedRow { attribute, call: Some(call), applies: Applies::Inherited(class) }).collect();
    for row in own.iter().flat_map(|hook| &hook.rows) {
        let at = rows.iter().position(|applied| applied.attribute == row.attribute);
        let class = at.and_then(|at| match &rows[at].applies {
            Applies::Inherited(class) => Some(class.clone()),
            _ => None,
        });
        let applied = match (&row.call, class) {
            (RowCall::Code(call), Some(class)) => AppliedRow { attribute: row.attribute.clone(), call: Some(call.clone()), applies: Applies::Replaces(class) },
            (RowCall::Code(call), None) => AppliedRow { attribute: row.attribute.clone(), call: Some(call.clone()), applies: Applies::Own },
            (RowCall::Off, Some(class)) => AppliedRow { attribute: row.attribute.clone(), call: None, applies: Applies::Off(class) },
            // Switching off what nothing above observes is a problem (`observer_problems`).
            (RowCall::Off, None) => continue,
        };
        match at {
            Some(at) => rows[at] = applied,
            None => rows.push(applied),
        }
    }
    rows
}

/// The rows that call, from what applies.
pub(crate) fn calling(rows: Vec<AppliedRow>) -> Option<ChangeHook> {
    let rows: Vec<ObserverRow> = rows.into_iter().filter_map(|row| Some(ObserverRow { attribute: row.attribute, call: RowCall::Code(row.call?) })).collect();
    (!rows.is_empty()).then_some(ChangeHook { rows })
}

/// The rows an instance or class with `own` attributes, made from the classes of `chain`, observes
/// with: those that call, as `Model::resolve` gives them.
pub(crate) fn resolved_rows(chain: &[&crate::Class], own: Option<&crate::Attributes>) -> Option<ChangeHook> {
    calling(applied(chain, own.and_then(|own| own.on_change.as_ref())))
}

impl Model {
    /// Every row that applies to the instance at `index`: its classes' rows and its own, each with
    /// where it comes from and whether it is its own, replaces a class's or switches one off.
    /// Empty if its chain of classes is broken.
    pub fn observer_rows(&self, index: usize) -> Vec<AppliedRow> {
        let Some(instance) = self.instances.get(index) else { return Vec::new() };
        let Some((chain, _)) = self.chain(&instance.class) else { return Vec::new() };
        applied(&chain, instance.attributes.on_change.as_ref())
    }

    /// Every row that applies to the class `name`, as `observer_rows` gives them for an instance,
    /// the class's own rows against the classes above it.
    pub fn class_observer_rows(&self, name: &str) -> Vec<AppliedRow> {
        let Some((chain, _)) = self.chain(name) else { return Vec::new() };
        let Some((own, above)) = chain.split_first().filter(|(first, _)| first.name == name) else { return applied(&chain, None) };
        applied(above, own.attributes.on_change.as_ref())
    }

    /// The attributes a row can observe on an instance of `class` or on MU class `class`, in the
    /// format table's order, with the type of `Change<T>` each takes. Empty for a class that
    /// doesn't resolve.
    pub fn observable_attributes(&self, class: &str) -> Vec<(String, Type)> {
        let Some(resolved) = self.resolve_class(class) else { return Vec::new() };
        let observes = Observes::of(&resolved);
        let names: Vec<String> = match &observes {
            Observes::Object { built_in, own } => object_attributes(built_in).into_iter().chain(own.iter().map(|(name, _)| name.clone())).collect(),
            Observes::Mus { attributes } => attributes.iter().map(|(name, _)| name.clone()).collect(),
        };
        names.into_iter().filter_map(|name| observable(&observes, &name).ok().map(|found| (name, found.change_type()))).collect()
    }

    /// Why a row on `attribute` doesn't fit an instance of `class` or MU class `class`, none when
    /// it does: what `load` would say of it, for a form that checks a row as it is chosen. A class
    /// that doesn't resolve has nothing to fit.
    pub fn observer_row_problem(&self, class: &str, attribute: &str) -> Option<String> {
        let resolved = self.resolve_class(class)?;
        observable(&Observes::of(&resolved), attribute).err()
    }

    /// The attribute `attribute` as the engine observes it on an instance of `class` or on MU
    /// class `class`, for a breakpoint at one row's calls; none when it can't be observed there.
    pub fn observed(&self, class: &str, attribute: &str) -> Option<Observed> {
        let resolved = self.resolve_class(class)?;
        observable(&Observes::of(&resolved), attribute).ok().map(|found| found.observed(&self.attribute_table()))
    }

    /// What an instance or class at `owner` (`/instances/<i>` or `/classes/<i>`) observes, its
    /// rows as written, the rows of the classes above it, and its name.
    fn observers_written(&self) -> Vec<(String, &str, Observes, &ChangeHook, Vec<AppliedRow>)> {
        let mut written = Vec::new();
        for (index, class) in self.classes.iter().enumerate() {
            let Some(own) = &class.attributes.on_change else { continue };
            let Some(resolved) = self.resolve_class(&class.name) else { continue };
            let above = match self.chain(&class.name) {
                Some((chain, _)) if chain.first().is_some_and(|first| first.name == class.name) => applied(&chain[1..], None),
                _ => Vec::new(),
            };
            written.push((format!("/classes/{index}"), class.name.as_str(), Observes::of(&resolved), own, above));
        }
        for (index, instance) in self.instances.iter().enumerate() {
            let Some(own) = &instance.attributes.on_change else { continue };
            let (Some((chain, _)), Some(resolved)) = (self.chain(&instance.class), self.resolve(index)) else { continue };
            written.push((format!("/instances/{index}"), instance.name.as_str(), Observes::of(&resolved), own, applied(&chain, None)));
        }
        written
    }

    /// Every observer's row that doesn't fit what it is on, each where it is written: an
    /// attribute it doesn't have or that can't change during a run, an `off` with no class row
    /// above to switch off.
    pub(crate) fn observer_problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        for (owner, name, observes, own, above) in self.observers_written() {
            if own.rows.is_empty() {
                problems.push(Problem {
                    pointer: format!("{owner}/attributes/on_change"),
                    name: Some(name.to_string()),
                    message: "`on_change` has no rows: give each attribute it observes a row, such as {\"failed\": {\"function\": \"<module>.<function>\", \"with\": {}}}, or leave it out".into(),
                });
            }
            for row in &own.rows {
                let pointer = format!("{owner}/attributes/on_change/{}", crate::escape(&row.attribute));
                let problem = match observable(&observes, &row.attribute) {
                    Err(message) => Some(message),
                    Ok(_) if row.call == RowCall::Off && !above.iter().any(|applied| applied.attribute == row.attribute) => {
                        let above = if owner.starts_with("/instances") { "its classes" } else { "the classes above it" };
                        Some(format!("none of {above} observes `{}`, so `off` has no row to switch off: leave it out", row.attribute))
                    }
                    Ok(_) => None,
                };
                if let Some(message) = problem {
                    problems.push(Problem { pointer, name: Some(name.to_string()), message });
                }
            }
        }
        problems
    }

    /// Every row of `hook`, written at `owner` (`/instances/<i>` or `/classes/<i>`) on what
    /// `observes` says, that calls code: its pointer (the row, which is the call), the call, and
    /// the type of `Change<T>` its attribute gives, if the attribute fits.
    pub(crate) fn observer_calls<'h>(owner: &str, hook: &'h ChangeHook, observes: &Observes) -> Vec<(String, &'h CodeCall, Option<Type>)> {
        hook.rows
            .iter()
            .filter_map(|row| match &row.call {
                RowCall::Code(call) => Some((format!("{owner}/attributes/on_change/{}", crate::escape(&row.attribute)), call, observable(observes, &row.attribute).ok().map(|found| found.change_type()))),
                RowCall::Off => None,
            })
            .collect()
    }

    /// An observer as the engine runs it, its rows checked (`observer_problems`), each bound to
    /// its function by `bind`.
    pub(crate) fn engine_observer(&self, rows: &ChangeHook, observes: &Observes, bind: &mut dyn FnMut(&CodeCall) -> u32) -> crabsim::Observer {
        let table = self.attribute_table();
        crabsim::Observer::new(rows.rows.iter().filter_map(|row| {
            let RowCall::Code(call) = &row.call else { return None };
            let attribute = observable(observes, &row.attribute).expect("checked: every row fits").observed(&table);
            Some(crabsim::Row { attribute, function: bind(call) })
        }))
    }
}

/// The attributes an observer in the first form (`code` with `when`) watched, as a table names
/// them, for the message refusing it: a state compared with `=` or listed with `in` becomes
/// those states, anything else the value it names first. Without `when`, `state` and `mus`.
pub(crate) fn first_form_attributes(when: Option<&serde_json::Value>) -> Vec<String> {
    let Some(entries) = when.and_then(serde_json::Value::as_array) else { return vec![STATE.to_string(), MUS.to_string()] };
    let mut names: Vec<String> = Vec::new();
    for entry in entries.iter().filter_map(serde_json::Value::as_str) {
        let entry = entry.trim();
        let found: Vec<String> = match entry.strip_prefix(STATE).map(str::trim_start) {
            Some(rest) if !rest.starts_with("!=") && !rest.starts_with("not ") && (rest.starts_with('=') || rest.starts_with("in ")) => {
                let listed = rest.strip_prefix('=').or_else(|| rest.strip_prefix("in ")).unwrap_or_default();
                listed.split(',').map(str::trim).filter(|name| crate::rules::is_name(name)).map(str::to_string).collect()
            }
            _ => entry.split(|c: char| !(c.is_alphanumeric() || c == '_')).next().filter(|name| !name.is_empty()).map(str::to_string).into_iter().collect(),
        };
        for name in found {
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    if names.is_empty() {
        names.push("failed".to_string());
    }
    names
}
