//! What the user agreed, kept from agents (ADR 0030, amended on 2026-11-28 after two agent
//! trials): an agent proposes only through requests, writing its own requests and revising them
//! while they wait, but never answers one, changes an answered one or another agent's, nor adds,
//! changes or removes an agreed expectation, nor a scenario one is checked in (ADR 0043). The user answers a request
//! with `answer_request`: accept it whole, ask for changes or decline it. Every operation that
//! changes a model file asks here before it writes, comparing the file before and after, so no way
//! round it, such as writing the whole file, adopting one written outside or deleting it, lets an
//! agent move the goalposts.

use crate::error::{ErrorKind, OperationError};
use crate::checks::Purpose;
use crate::step::Opening;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim_model::agree::USER;
use crabsim_model::expect::{Check, CheckSubject};
use crabsim_model::{Answer, Attribute, Changeable, ChangedValue, Draft, Expectation, LayoutRule, Model, NewValue, OwnValue, Request, RequestState, Said, Scenario, ScenarioDraft, Type, ValueType};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<AnswerRequest>()]
}

/// Refuses an agent a change from `before` to `after`, each a model file's text, `None` for no
/// file, that touches what the user agreed or answered, or another agent's request. The user may
/// change anything.
pub(crate) fn guard(catalogue: &Catalogue, path: &str, before: Option<&str>, after: Option<&str>) -> Result<(), OperationError> {
    if catalogue.source().is_user() {
        return Ok(());
    }
    if before.or(after).is_some_and(crate::layouts::is_layout_text) {
        return crate::layout_rules::guard_layout(catalogue, path, before, after);
    }
    let read = |text: Option<&str>| text.map(|text| crabsim_model::load_what_can_be_read(text).0).unwrap_or_default();
    let (new_file, deleted) = (before.is_none(), after.is_none());
    let (mut before, mut after) = (read(before), read(after));
    // A new model has the two scenarios it starts with, whoever writes it.
    if new_file && !after.scenarios.is_empty() {
        before.scenarios = Scenario::starting();
    }
    // And the two go with a file as they came: no one agreed them.
    if deleted {
        let starting = Scenario::starting();
        after.scenarios = before.scenarios.iter().filter(|scenario| starting.contains(scenario)).cloned().collect();
    }
    let touched = touches(&before, &after, &catalogue.client_name());
    if touched.is_empty() {
        return Ok(());
    }
    let renewed = renewed(&before, &after);
    let cause = match renewed.as_slice() {
        [] => String::new(),
        names => format!(
            ". {} {} removed and added again, so {} a new instance, with a stream of its own, and the agreed lines naming {} changed: move it with move_instances, or change it in place, rather than removing it",
            names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", "),
            if names.len() == 1 { "was" } else { "were" },
            if names.len() == 1 { "it is" } else { "each is" },
            if names.len() == 1 { "it" } else { "them" },
        ),
    };
    let instead = match proposal(&before, &after) {
        Some(change) => format!(". Propose what is new as a request instead, the user agreeing them by answering it: add_request {change}"),
        None => String::new(),
    };
    Err(OperationError::new(
        ErrorKind::Agreed,
        format!(
            "this would change what the user agreed or answered in `{path}`: it {}{cause}. Only the user does that. Propose a change to an agreed line or a scenario as a request (add_request) with your reason, whose drafts or `scenarios` replace or remove it, and ask the user to answer it{instead}",
            touched.join(", ")
        ),
    ))
}

/// What an agent is told after changing or running a model nothing is agreed about yet, and no
/// request of which waits for the user (spec issue 251): agents that skipped `get_status` never
/// learnt crabsim's process. `None` for the user, and once anything is agreed or waits.
pub(crate) fn next_step(catalogue: &Catalogue, model: &Model) -> Option<String> {
    if catalogue.source().is_user() || !model.expectations.is_empty() || model.requests.iter().any(|request| request.state == RequestState::Waiting) {
        return None;
    }
    Some(NOTHING_AGREED.to_string())
}

/// `next_step`'s words.
pub(crate) const NOTHING_AGREED: &str = "Nothing is agreed about what this model must do yet: call get_status, which gives crabsim's process, and propose what it must do as a request (add_request, its drafts the lines) for the user to answer before you build on it.";

/// The add_request input, but for its `path`, that would propose the expectations and scenarios a change
/// from `before` to `after` adds to the agreed ones, as an agent writing them into a file is shown
/// it.
fn proposal(before: &Model, after: &Model) -> Option<String> {
    let added: Vec<&Expectation> = after.expectations.iter().filter(|now| !before.expectations.iter().any(|was| was.id == now.id)).collect();
    let file: Value = serde_json::from_str(&after.save()).expect("a saved model is JSON");
    let scenarios: Vec<Value> = after
        .scenarios
        .iter()
        .enumerate()
        .filter(|(_, now)| before.scenario(&now.name) != Some(now))
        .map(|(place, now)| {
            let mut scenario = file["scenarios"][place].clone();
            if before.scenario(&now.name).is_some() {
                scenario["replaces"] = serde_json::json!(now.name);
            }
            scenario
        })
        .collect();
    if added.is_empty() && scenarios.is_empty() {
        return None;
    }
    let drafts: Vec<serde_json::Value> = added
        .iter()
        .map(|line| {
            let mut draft = serde_json::json!({ "text": line.text });
            if !line.is_layout_rule() {
                draft["scenarios"] = serde_json::json!(line.scenarios);
            }
            if let Some(assumptions) = &line.assumptions {
                draft["assumptions"] = serde_json::json!(assumptions);
            }
            if let Some(source) = &line.source {
                draft["source"] = serde_json::json!(source);
            }
            draft
        })
        .collect();
    let mut request = serde_json::json!({ "reason": "<why the model must do this>" });
    for (field, items) in [("scenarios", scenarios), ("drafts", drafts)] {
        if !items.is_empty() {
            request[field] = Value::Array(items);
        }
    }
    Some(request.to_string())
}

/// The instances an agreed expectation names that are in both `before` and `after` under the same
/// name but with another stream: removed and added again, which makes a new instance (ADR 0012),
/// so the lines naming them no longer check the same thing (spec issue 251).
fn renewed(before: &Model, after: &Model) -> Vec<String> {
    let stream = |model: &Model, name: &str| model.instances.iter().find(|instance| instance.name == name).map(|instance| instance.stream);
    let mut names: Vec<String> = Vec::new();
    for expectation in &before.expectations {
        let Ok(check) = Check::parse(&expectation.text) else { continue };
        let CheckSubject::Named(name) = &check.subject else { continue };
        if let (Some(was), Some(now)) = (stream(before, name), stream(after, name))
            && was != now
            && !names.contains(name)
        {
            names.push(name.clone());
        }
    }
    names
}

/// What a change from `before` to `after`, made by the agent `me`, does to what the user agreed or
/// answered, or to another agent's request, each as a phrase.
pub(crate) fn touches(before: &Model, after: &Model, me: &str) -> Vec<String> {
    let mut touched = Vec::new();
    // A change only to requests leaves every agreed line as it was, so it never counts as changing
    // one, whatever comparing them below would say: an agent can always ask (issue 319).
    let lines_kept = same_but_for_requests(before, after);
    // A scenario is changed when it runs otherwise, whatever its objects and classes are called:
    // the rows a rename changed are the same rows.
    let named = NamedAlike::of(before, after);
    for was in before.scenarios.iter().filter(|_| !lines_kept) {
        match after.scenario(&was.name) {
            None => touched.push(format!("removes the scenario `{}`", was.name)),
            Some(now) if !named.same(was, now) => touched.push(format!("changes the scenario `{}`", was.name)),
            Some(_) => {}
        }
    }
    for now in after.scenarios.iter().filter(|now| before.scenario(&now.name).is_none()) {
        touched.push(format!("adds the scenario `{}`", now.name));
    }
    for was in before.expectations.iter().filter(|_| !lines_kept) {
        let id = &was.id;
        let Some(at) = after.expectations.iter().position(|expectation| &expectation.id == id) else {
            touched.push(format!("removes the agreed expectation `{id}`"));
            continue;
        };
        let now = &after.expectations[at];
        if (&was.scenarios, &was.assumptions, &was.source, &was.request) != (&now.scenarios, &now.assumptions, &now.source, &now.request) || !same_check(before, was, after, now) {
            touched.push(format!("changes the agreed expectation `{id}`"));
        }
    }
    for now in &after.expectations {
        if !before.expectations.iter().any(|was| was.id == now.id) {
            touched.push(format!("adds `{}` to the agreed expectations", now.id));
        }
    }
    for was in &before.requests {
        let id = &was.id;
        let Some(now) = after.request(id) else {
            if !(was.revisable_by(me) && was.thread.is_empty()) {
                touched.push(format!("removes the request `{id}`, which {}", if was.state == RequestState::Waiting { "isn't yours to withdraw" } else { "the user answered" }));
            }
            continue;
        };
        if now.state != was.state {
            touched.push(format!("{} the request `{id}`", match now.state {
                RequestState::Accepted => "accepts",
                RequestState::Declined => "declines",
                RequestState::Waiting => "takes back the user's answer to",
            }));
        }
        if now.agent != was.agent {
            touched.push(format!("changes who wrote the request `{id}`"));
        }
        // Notes of the agent's own come and go with its changes; what anyone else said stays.
        let others = |request: &Request| -> Vec<Said> { request.thread.iter().filter(|said| said.by != me || said.answer.is_some()).cloned().collect() };
        if others(was) != others(now) {
            touched.push(format!("changes what the user said in the thread of `{id}`"));
        }
        let content = |request: &Request| (request.words.clone(), request.reason.clone(), request.restatement.clone(), request.publish.clone(), request.use_library.clone(), request.grant.clone(), request.import_library.clone(), request.discard_library_draft.clone());
        if content(was) != content(now) || !same_drafts(before, was, after, now) || !named.same_proposals(&was.scenarios, &now.scenarios) {
            if was.state != RequestState::Waiting {
                touched.push(format!("changes the request `{id}`, which the user answered"));
            } else if !was.revisable_by(me) {
                touched.push(format!("changes the request `{id}` of {}", was.agent.as_deref().unwrap_or("another agent")));
            }
        }
    }
    for now in after.requests.iter().filter(|now| before.request(&now.id).is_none()) {
        if now.state != RequestState::Waiting {
            touched.push(format!("adds the request `{}` as {}", now.id, now.state.name()));
        }
        if now.agent.as_deref().is_some_and(|agent| agent != me) {
            touched.push(format!("adds the request `{}` as {}'s", now.id, now.agent.as_deref().unwrap_or_default()));
        }
        if now.thread.iter().any(|said| said.by != me || said.answer.is_some()) {
            touched.push(format!("writes what the user said into the thread of `{}`", now.id));
        }
    }
    // Which libraries a model uses, and at which versions, changes only by the user's accepting a
    // request (ADR 0040), since an upgrade rewrites the model; so does which versions it keeps
    // beside them or uses in place of those a library pins, the user's choice where they meet.
    if before.libraries != after.libraries {
        touched.push("changes the libraries the model uses, which only the user's accepting a request with `use_library` does".to_string());
    } else if before.version_choices != after.version_choices {
        touched.push("changes which library versions the model keeps or uses where two meet, which is the user's choice".to_string());
    }
    touched
}

/// Whether `before` and `after` are the same model but for their requests.
fn same_but_for_requests(before: &Model, after: &Model) -> bool {
    let Model { schema, description, layout, enums, classes, folders, instances, connections, hooks, libraries, expectations, requests: _, scenarios, linked: _, version_choices, meetings: _, texts_replaced } = before;
    (schema, description, layout) == (&after.schema, &after.description, &after.layout)
        && (enums, classes, folders, instances, connections, hooks, libraries, version_choices, expectations, scenarios, texts_replaced)
            == (&after.enums, &after.classes, &after.folders, &after.instances, &after.connections, &after.hooks, &after.libraries, &after.version_choices, &after.expectations, &after.scenarios, &after.texts_replaced)
}

/// Whether two requests' drafts are the same but for names a rename changed in their lines.
fn same_drafts(before: &Model, was: &Request, after: &Model, now: &Request) -> bool {
    was.drafts.len() == now.drafts.len()
        && was.drafts.iter().zip(&now.drafts).all(|(old, new)| {
            // A request keeps the names it was written with, which a rename may have taken away.
            old == new
                || old.replaces == new.replaces
                && match (&old.line, &new.line) {
                    (None, None) => true,
                    (Some(old), Some(new)) => (&old.id, &old.scenarios, &old.assumptions, &old.source) == (&new.id, &new.scenarios, &new.assumptions, &new.source) && same_check(before, old, after, new),
                    _ => false,
                }
        })
}

/// The names of a model before and after a change, to tell a scenario's rows that a rename changed
/// from rows that say something else: an instance is the same when it keeps its stream (ADR 0012),
/// and a class when its name is the same, or it was renamed, as `same_check` has it.
struct NamedAlike {
    before: Identities,
    after: Identities,
}

/// What each name in a model stands for, whatever it is called: an instance's and a class's, marked
/// apart, since a detour in a scenario may name either.
struct Identities {
    objects: std::collections::HashMap<String, String>,
    classes: std::collections::HashMap<String, String>,
    /// The attributes of the user's own whose values name an object.
    of_objects: std::collections::HashSet<String>,
}

impl NamedAlike {
    fn of(before: &Model, after: &Model) -> NamedAlike {
        // A model whose scenarios change nothing needs no names.
        let any = |model: &Model| model.scenarios.iter().chain(model.requests.iter().flat_map(|request| &request.scenarios).filter_map(|draft| draft.scenario.as_ref())).any(|scenario| !scenario.changes.is_empty());
        let identities = |model: &Model, other: &Model| {
            if !any(model) {
                return Identities { objects: Default::default(), classes: Default::default(), of_objects: Default::default() };
            }
            Identities {
                objects: model.instances.iter().filter_map(|instance| Some((instance.name.clone(), format!("\0object {}", instance.stream?)))).collect(),
                classes: model.classes.iter().filter(|class| other.class(&class.name).is_none()).enumerate().map(|(place, class)| (class.name.clone(), format!("\0class {place}"))).collect(),
                of_objects: model.own_changeable().into_iter().filter(|own| matches!(model.changed_type(own).as_ref().and_then(ValueType::single), Some(Type::Object(_)))).map(|own| own.name().to_string()).collect(),
            }
        };
        NamedAlike { before: identities(before, after), after: identities(after, before) }
    }

    fn same(&self, was: &Scenario, now: &Scenario) -> bool {
        was == now || self.before.scenario(was) == self.after.scenario(now)
    }

    fn same_proposals(&self, was: &[ScenarioDraft], now: &[ScenarioDraft]) -> bool {
        was.len() == now.len()
            && was.iter().zip(now).all(|(was, now)| {
                was.replaces == now.replaces
                    && match (&was.scenario, &now.scenario) {
                        (None, None) => true,
                        (Some(was), Some(now)) => self.same(was, now),
                        _ => false,
                    }
            })
    }
}

impl Identities {
    fn scenario(&self, scenario: &Scenario) -> Scenario {
        let renamed = |names: &[String], known: &std::collections::HashMap<String, String>| names.iter().map(|name| known.get(name).unwrap_or(name).clone()).collect::<Vec<_>>();
        let row = |row: &ChangedValue| {
            let mut row = row.clone();
            row.objects = renamed(&row.objects, &self.objects);
            row.classes = renamed(&row.classes, &self.classes);
            row.except.objects = renamed(&row.except.objects, &self.objects);
            row.except.classes = renamed(&row.except.classes, &self.classes);
            // The object a row gives another, such as a Source its orders. A detour may name a class.
            let or_class = row.attribute == Changeable::Of(Attribute::Detour);
            if let NewValue::Object(name) = &mut row.value
                && let Some(known) = self.objects.get(name.as_str()).or_else(|| self.classes.get(name.as_str()).filter(|_| or_class))
            {
                *name = known.clone();
            }
            // The MU class it gives a Source, and the object one of the user's own names.
            if let NewValue::Class(name) = &mut row.value
                && let Some(known) = self.classes.get(name.as_str())
            {
                *name = known.clone();
            }
            if let NewValue::Own(OwnValue::Text(name)) = &mut row.value
                && self.of_objects.contains(row.attribute.name())
                && let Some(known) = self.objects.get(name.as_str())
            {
                *name = known.clone();
            }
            // What is written, so that giving the attribute another type leaves the row as it was,
            // at most a problem of the scenario. Where the new type writes the value another way, as
            // a number that becomes a time, the row did change, and only the user does that.
            if let Changeable::Own(_) = row.attribute {
                row.value = NewValue::Own(OwnValue::Text(row.value.to_json().to_string()));
            }
            row
        };
        Scenario { changes: scenario.changes.iter().map(row).collect(), ..scenario.clone() }
    }
}

/// Whether two expectations check the same thing of the same subjects: the same line but for the
/// names a rename changed, an instance being the same when it keeps its stream (ADR 0012), and a
/// class of objects or an MU class when its name is the same, or it was renamed: its old name gone
/// and a new one in its place in the list. Every name the line reads, its subject and the classes and instances it lists, counts,
/// whatever kind of subject the line has (issue 319: a line on an MU class was once taken for one
/// on an instance it doesn't have).
fn same_check(before: &Model, was: &Expectation, after: &Model, now: &Expectation) -> bool {
    if let (Some(Ok(old)), Some(Ok(new))) = (LayoutRule::parse(&was.text), LayoutRule::parse(&now.text)) {
        // As below, a rule on an MU class that wasn't there may have it added back.
        let mended = old.mu_class.as_deref().is_some_and(|class| before.class(class).is_none() && after.class(class).is_some());
        return if mended { old == new } else { rule_by_identity(old, before, after) == rule_by_identity(new, after, before) };
    }
    let (Ok(old), Ok(new)) = (Check::parse(&was.text), Check::parse(&now.text)) else {
        return was.text == now.text;
    };
    // A name the line held that named nothing before, its subject removed by the user, may name
    // something again: adding it back mends the line rather than changing it (spec issue 353).
    let names = |name: &str| old.renamed(name, "\0", false).is_some() || old.renamed(name, "\0", true).is_some() || old.renamed_mu_class(name, "\0").is_some() || (before.compares_object(&old) && old.renamed_value(name, "\0").is_some());
    let mended: Vec<String> = after
        .instances
        .iter()
        .map(|instance| instance.name.clone())
        .chain(after.classes.iter().map(|class| class.name.clone()))
        .filter(|name| before.instances.iter().all(|instance| &instance.name != name) && before.class(name).is_none() && names(name))
        .collect();
    by_identity(old.clone(), before, after, "before", &[]) == by_identity(new, after, before, "after", &mended)
}

/// `check` with every instance of `model` it names written as its stream, and every class of
/// `model` that `other` hasn't as its place among those, so lines before and after a change compare the
/// same exactly when they check the same things. `side` keeps an instance without a stream from
/// ever being the same as one. Names in `mended` stay as they are written.
fn by_identity(mut check: Check, model: &Model, other: &Model, side: &str, mended: &[String]) -> Check {
    let mut names_object = model.compares_object(&check);
    for instance in model.instances.iter().filter(|instance| !mended.contains(&instance.name)) {
        let identity = match instance.stream {
            Some(stream) => format!("\0instance {stream}"),
            None => format!("\0instance {side} {}", instance.name),
        };
        if let Some(renamed) = check.renamed(&instance.name, &identity, false) {
            check = renamed;
        }
        // The object an attribute of the user's own is compared with (ADR 0044).
        if names_object && let Some(renamed) = check.renamed_value(&instance.name, &identity) {
            check = renamed;
            names_object = false;
        }
    }
    // A rename keeps a class's place in the list, so the nth class gone pairs with the nth one new.
    for (place, class) in model.classes.iter().filter(|class| other.class(&class.name).is_none() && !mended.contains(&class.name)).enumerate() {
        let identity = format!("\0class renamed {place}");
        if let Some(renamed) = check.renamed(&class.name, &identity, true) {
            check = renamed;
        }
        // A line on an MU class names it as a single subject, which no instance of `model` took.
        if let Some(renamed) = check.renamed_mu_class(&class.name, &identity) {
            check = renamed;
        }
    }
    check
}

/// As `by_identity`, for a layout rule, whose only name is an MU class's.
fn rule_by_identity(rule: LayoutRule, model: &Model, other: &Model) -> LayoutRule {
    let gone = model.classes.iter().filter(|class| other.class(&class.name).is_none()).enumerate();
    gone.filter_map(|(place, class)| rule.renamed(&class.name, &format!("\0class renamed {place}"))).next().unwrap_or(rule)
}

// ---------- Notes in a request's thread ----------

/// Notes in each waiting request's thread what `by`, the user or an agent, changed in it from
/// `before` to `after`, at the time `at`: always the user's changes, so the agent learns of them,
/// and an agent's once the user has said something, so the user sees what was revised. Drafting
/// before anyone answered isn't noted.
pub(crate) fn note_changes(before: &Model, after: &mut Model, by: &str, at: &str) {
    for request in after.requests.iter_mut().filter(|request| request.state == RequestState::Waiting) {
        let Some(was) = before.request(&request.id).filter(|was| was.state == RequestState::Waiting) else { continue };
        let changes = changes(was, request);
        if changes.is_empty() || (by != USER && request.thread.is_empty()) {
            continue;
        }
        request.thread.push(Said { at: at.to_string(), by: by.to_string(), answer: None, comment: Some(changes.join("; ")) });
    }
}

/// What changed in a request, each as a phrase, such as "changed `rate` from `… >= 150/h` to
/// `… >= 160/h`".
fn changes(was: &Request, now: &Request) -> Vec<String> {
    let mut changes = Vec::new();
    for (what, old, new) in [("the words are", &was.words, &now.words), ("the reason is", &was.reason, &now.reason), ("the restatement is", &was.restatement, &now.restatement)] {
        match (old, new) {
            (old, Some(new)) if old.as_ref() != Some(new) => changes.push(format!("{what} now \"{new}\"")),
            (Some(_), None) => changes.push(format!("{what} gone")),
            _ => {}
        }
    }
    changes.extend(scenario_changes(was, now));
    let key = |draft: &Draft| draft.id().map_or_else(|| format!("the removal of `{}`", draft.replaces.as_deref().unwrap_or_default()), |id| format!("`{id}`"));
    for draft in &now.drafts {
        let name = key(draft);
        match (was.drafts.iter().find(|old| key(old) == name), &draft.line) {
            (None, Some(line)) => changes.push(match &draft.replaces {
                Some(out) => format!("added {name}: `{}`, replacing `{out}`", line.text),
                None => format!("added {name}: `{}`", line.text),
            }),
            (None, None) => changes.push(format!("added {name}")),
            (Some(old), Some(line)) => {
                let Some(old_line) = &old.line else { continue };
                if old_line.text != line.text {
                    changes.push(format!("changed {name} from `{}` to `{}`", old_line.text, line.text));
                }
                let fields: Vec<&str> = [
                    ("scenarios", old_line.scenarios != line.scenarios),
                    ("assumptions", old_line.assumptions != line.assumptions),
                    ("source", old_line.source != line.source),
                    ("what it replaces", old.replaces != draft.replaces),
                ]
                .into_iter()
                .filter(|(_, changed)| *changed)
                .map(|(field, _)| field)
                .collect();
                if !fields.is_empty() {
                    changes.push(format!("changed {name}'s {}", fields.join(", ")));
                }
            }
            (Some(_), None) => {}
        }
    }
    for draft in &was.drafts {
        let name = key(draft);
        if !now.drafts.iter().any(|new| key(new) == name) {
            changes.push(format!("took out {name}"));
        }
    }
    changes
}

/// What changed in the scenarios a request proposes, each as a phrase.
fn scenario_changes(was: &Request, now: &Request) -> Vec<String> {
    let mut changes = Vec::new();
    let key = |draft: &ScenarioDraft| match (&draft.scenario, &draft.replaces) {
        (Some(scenario), _) => format!("the scenario `{}`", scenario.name),
        (None, removes) => format!("the removal of the scenario `{}`", removes.as_deref().unwrap_or_default()),
    };
    for draft in &now.scenarios {
        let name = key(draft);
        let Some(old) = was.scenarios.iter().find(|old| key(old) == name) else {
            changes.push(match (&draft.scenario, &draft.replaces) {
                (Some(scenario), Some(out)) if scenario.name != *out => format!("added {name}, replacing `{out}`"),
                _ => format!("added {name}"),
            });
            continue;
        };
        let (Some(old_scenario), Some(scenario)) = (&old.scenario, &draft.scenario) else { continue };
        let time = |time: Option<crabsim::SimTime>| time.map_or_else(|| "the default".to_string(), crabsim::time::format_time_exact);
        let count = |count: Option<u32>| count.map_or_else(|| "the default".to_string(), |count| count.to_string());
        for (field, old, new) in [
            ("length", time(old_scenario.run.length), time(scenario.run.length)),
            ("warm-up", time(old_scenario.run.warm_up), time(scenario.run.warm_up)),
            ("number of runs", count(old_scenario.run.observations), count(scenario.run.observations)),
        ] {
            if old != new {
                changes.push(format!("changed {name}'s {field} from {old} to {new}"));
            }
        }
        let fields: Vec<&str> = [("changed values", old_scenario.changes != scenario.changes), ("running by itself", old_scenario.runs_by_itself != scenario.runs_by_itself), ("what it replaces", old.replaces != draft.replaces)]
            .into_iter()
            .filter(|(_, changed)| *changed)
            .map(|(field, _)| field)
            .collect();
        if !fields.is_empty() {
            changes.push(format!("changed {name}'s {}", fields.join(", ")));
        }
    }
    for draft in &was.scenarios {
        let name = key(draft);
        if !now.scenarios.iter().any(|new| key(new) == name) {
            changes.push(format!("took out {name}"));
        }
    }
    changes
}

// --- answer_request ---

pub struct AnswerRequest;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerRequestInput {
    /// Such as `line.json`.
    pub path: String,
    /// The waiting request, such as `r1`.
    pub request: String,
    /// `accept` it whole, `ask_for_changes`, or `decline` it.
    pub answer: Answer,
    /// What you want changed, to ask for changes; why, to decline; anything you want to say, to
    /// accept. Kept in the request's thread with its time.
    pub comment: Option<String>,
    /// To accept a request with `use_library` with other choices than it proposes where versions
    /// of a library meet: all of them, as use_library's `versions`.
    pub versions: Option<std::collections::BTreeMap<String, crabsim_model::MeetingChoice>>,
    /// To accept a request with `import_library` with other choices than it proposes for its
    /// clashes: all of them, as import_library's `clashes`.
    pub clashes: Option<Vec<crabsim_model::ClashChoice>>,
    /// To accept a request publishing the model's draft of a library as a new library of your own
    /// instead, under this name, such as when the library is locked: the model uses it in that one's place.
    pub publish_as: Option<String>,
    /// The hash of the file as you read it: the answer is refused as a conflict if the file
    /// changed since.
    pub expected_hash: Option<String>,
}

/// Puts the user's own `versions`, `clashes` and `publish_as` in the waiting request in place of those it
/// proposes, before it is accepted (ADR 0040), so the file records what was accepted. What the user
/// chose otherwise is said in the request's thread, as a change to a draft is, so its agent hears
/// of it with the answer.
fn choose(model: &mut Model, input: &AnswerRequestInput, at: &str) -> Result<(), OperationError> {
    if input.versions.is_none() && input.clashes.is_none() && input.publish_as.is_none() {
        return Ok(());
    }
    if input.answer != Answer::Accept {
        return Err(OperationError::invalid_input("`versions`, `clashes` and `publish_as` go with `accept`: they are the choices you accept the request with"));
    }
    let Some(request) = model.requests.iter_mut().find(|request| request.id == input.request && request.state == RequestState::Waiting) else { return Ok(()) };
    let mut said = Vec::new();
    if let Some(versions) = &input.versions {
        let Some(using) = &mut request.use_library else {
            return Err(OperationError::invalid_input(format!("`{}` doesn't ask to use a library, so `versions` has nothing to choose", input.request)));
        };
        let word = |choice: &crabsim_model::MeetingChoice| match choice {
            crabsim_model::MeetingChoice::KeepAll => format!("`{}`", crabsim_model::KEEP_ALL),
            crabsim_model::MeetingChoice::Use(version) => format!("version {version}"),
        };
        for (library, choice) in versions {
            said.extend(chosen(&word(choice), &format!("where versions of `{library}` meet"), using.versions.get(library).map(word)));
        }
        using.versions = versions.clone();
    }
    if let Some(clashes) = &input.clashes {
        let Some(import) = &mut request.import_library else {
            return Err(OperationError::invalid_input(format!("`{}` doesn't ask to import libraries, so `clashes` has nothing to choose", input.request)));
        };
        for (place, clash) in clashes.iter().enumerate() {
            let same = |other: &&crabsim_model::ClashChoice| (&other.library, other.version) == (&clash.library, clash.version);
            // The model file takes one choice for each, so two are refused before anything installs.
            if clashes[..place].iter().any(|other| same(&other)) {
                return Err(OperationError::invalid_input(format!("`clashes` has two choices for `{}` version {}: give one", clash.library, clash.version)));
            }
            let proposed = import.clashes.iter().find(same).map(|other| format!("`{}`", other.choice.name()));
            said.extend(chosen(&format!("`{}`", clash.choice.name()), &format!("for `{}` version {}", clash.library, clash.version), proposed));
        }
        import.clashes = clashes.clone();
    }
    if let Some(name) = &input.publish_as {
        let Some(publish) = request.publish.as_mut().filter(|publish| publish.module.is_none()) else {
            return Err(OperationError::invalid_input(format!("`{}` doesn't ask to publish a draft, so `publish_as` has nothing to name", input.request)));
        };
        if !crabsim_model::is_library_name(name) {
            return Err(OperationError::invalid_input(format!("`{name}` isn't a library's name: lowercase letters, digits and `_`, starting with a letter")));
        }
        let from = publish.from.clone().unwrap_or_else(|| publish.library.clone());
        if *name == from {
            return Err(OperationError::invalid_input(format!("`{name}` is the library the draft is of: a library of your own needs another name")));
        }
        if publish.library != *name {
            said.push(format!("published the draft of `{from}` as `{name}`, a library of its own"));
        }
        *publish = crabsim_model::Publish { module: None, from: Some(from), library: name.clone(), version: 1 };
    }
    if !said.is_empty() {
        request.thread.push(Said { at: at.to_string(), by: USER.to_string(), answer: None, comment: Some(said.join("; ")) });
    }
    Ok(())
}

/// What the user chose, if it isn't what was `proposed`.
fn chosen(choice: &str, what: &str, proposed: Option<String>) -> Option<String> {
    match proposed {
        Some(proposed) if proposed == choice => None,
        Some(proposed) => Some(format!("chose {choice} {what}, not {proposed}")),
        None => Some(format!("chose {choice} {what}")),
    }
}

#[derive(Serialize, JsonSchema)]
pub struct AnswerRequestOutput {
    pub path: String,
    /// SHA-256 of the file as saved.
    pub file_hash: String,
    pub request: String,
    /// waiting, after asking for changes; accepted; or declined.
    pub state: RequestState,
    /// The lines accepting it made agreed, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agreed: Vec<String>,
    /// The agreed lines accepting it replaced or removed, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taken_out: Vec<String>,
    /// The model's scenarios accepting it added or changed, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<String>,
    /// The scenarios accepting it removed or renamed, by the name they had.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenarios_taken_out: Vec<String>,
    /// The library version accepting it published, for a request to publish one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<crate::libraries::Published>,
    /// The library version accepting it made the model use, for a request with `use_library`:
    /// the model was rewritten, so an agent holding it reads it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_used: Option<crabsim_model::UseLibrary>,
    /// The library accepting it granted the agent to edit, for a request with `grant`, while it
    /// holds the model's claim, and where the model's draft of it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted: Option<Granted>,
    /// What accepting it imported into crabsim, for a request with `import_library`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<crate::crablib::ImportOutput>,
    /// The library whose draft accepting it threw away, for a request with
    /// `discard_library_draft`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_discarded: Option<String>,
    /// Why undo can't take this back, if the change history couldn't be written: it is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cant_be_undone: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct Granted {
    pub library: String,
    /// The model's draft of it, relative to the models folder, which the model uses in place of
    /// the version it started from until it is published or removed.
    pub draft: String,
}

impl Operation for AnswerRequest {
    const NAME: &'static str = "answer_request";
    const DESCRIPTION: &'static str = "For the user: answers a waiting request (ADR 0030). `accept` takes it whole: its scenarios become the model's (ADR 0043) and its drafts agreed expectations with the same ids, replacing or removing those they name, even past a warning that a line can't be met. `ask_for_changes` keeps `comment` in the request's thread, and the agent that wrote it revises the same request, which waits again. `decline` needs a reason in `comment`: the request stays, declined, as the record, so no agent proposes it again without knowing. An answer goes through an agent's claim, which the agent keeps, and isn't a change to the model: a check of a scenario it leaves as it is stays current, and the agent's next change isn't refused for it. Accepting a request with `use_library` copies that library version into the models folder and makes the model use it, upgrading by the moves its versions recorded: that is a change, which the agent reads again; so is accepting one publishing the model's draft of a library, which moves the model to the new version. Accepting one with `grant` lets the agent holding the model's claim edit that library in the model's draft of it while it holds the claim. Accepting one with `import_library` installs its libraries into crabsim, as import_library does with its `clashes`. Accepting one with `discard_library_draft` throws the model's draft of that library away, as discard_library_draft does, a change too. `versions` and `clashes` accept either with your own choices, and `publish_as` publishes the draft as a new library of your own, which the request's thread tells its agent.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    const AUDIENCE: crate::Audience = crate::Audience::User;
    type Input = AnswerRequestInput;
    type Output = AnswerRequestOutput;

    fn run(catalogue: &Catalogue, input: AnswerRequestInput) -> Result<AnswerRequestOutput, OperationError> {
        if !catalogue.source().is_user() {
            return Err(OperationError::invalid_input(format!("`{}` is only for the user, through the UI or the CLI: ask your user to answer the request", Self::NAME)));
        }
        // The agent holding the file waits for the answer, so it needn't be taken from it.
        let mut opened = crate::step::open(catalogue, &input.path, Purpose::Answer, Opening { expected_hash: input.expected_hash.as_deref(), past_claims: true })?;
        // A file with problems is answered too (spec issue 353): the answer changes its requests
        // and expectations, which must read, and the rest stays as it is.
        let start = crate::edit::start_of(catalogue, &input.path, opened.text()?, "answer_request")?;
        if let Some(problem) = start.problems.iter().find(|problem| ["/requests", "/expectations", "/scenarios"].iter().any(|part| problem.pointer.starts_with(part))) {
            let mut error = OperationError::invalid_model(&format!("`{}`", input.path), &start.problems);
            error.message = format!("{}, among them in its requests, expectations or scenarios ({}), so its requests can't be answered: fix it first", error.message, problem.pointer);
            return Err(error);
        }
        let with_problems = !start.problems.is_empty();
        let mut model = start.read.clone();
        choose(&mut model, &input, &crate::editing::iso(opened.editing.now()))?;
        let scenarios_before: Vec<Scenario> = model.scenarios.clone();
        let agreed_before: Vec<String> = model.expectations.iter().map(|expectation| expectation.id.clone()).collect();
        // Accepting a request to publish publishes before the file is saved, so a version that can't
        // be published leaves the request waiting.
        let publish = model.request(&input.request).filter(|request| request.state == RequestState::Waiting).and_then(|request| request.publish.clone());
        let use_library = model.request(&input.request).filter(|request| request.state == RequestState::Waiting).and_then(|request| request.use_library.clone());
        let grant = model.request(&input.request).filter(|request| request.state == RequestState::Waiting).and_then(|request| Some((request.grant.clone()?, request.agent.clone()?)));
        let import = model.request(&input.request).filter(|request| request.state == RequestState::Waiting).and_then(|request| request.import_library.clone());
        let discard = model.request(&input.request).filter(|request| request.state == RequestState::Waiting && input.answer == Answer::Accept).and_then(|request| request.discard_library_draft.clone());
        model.answer(&input.request, input.answer, input.comment.as_deref(), &crate::editing::iso(opened.editing.now())).map_err(OperationError::invalid_input)?;
        // Using a library, or publishing the model's draft of one, rewrites the model, which
        // needs it valid: the request stays waiting.
        let rewrites = input.answer == Answer::Accept && (use_library.is_some() || publish.as_ref().is_some_and(|publish| publish.module.is_none()));
        if with_problems && rewrites {
            let mut error = OperationError::invalid_model(&format!("`{}`", input.path), &start.problems);
            error.message = format!("{}, and accepting this request rewrites the model, which needs it valid: fix it first. The request stays waiting", error.message);
            return Err(error);
        }
        let library_used = match (&use_library, input.answer) {
            (Some(using), Answer::Accept) => {
                crate::libraries::start_using(catalogue, &input.path, &mut model, using, crate::libraries::STAYS_WAITING)?;
                Some(using.clone())
            }
            _ => None,
        };
        // A grant goes with the claim of the agent that asked, so it is refused while that agent
        // doesn't hold the model (ADR 0040).
        // Made again after one that went, the draft goes again when the answer is undone.
        let mut draft_made: Option<(String, String)> = None;
        let granted = match (&grant, input.answer) {
            (Some((grant, agent)), Answer::Accept) => {
                let key = crate::editing::key_of(catalogue, &input.path)?;
                if !opened.editing.grant(&key, agent, &grant.library) {
                    return Err(OperationError::invalid_input(format!(
                        "no agent of `{agent}` holds `{}`'s claim now, and a grant lasts only while it does: decline the request, and the agent asks again once it holds the model",
                        input.path
                    )));
                }
                let (draft, made) = crate::libraries::make_draft(catalogue, &mut opened.editing, &mut opened.files, &input.path, &grant.library)?;
                if made && crate::library_drafts::follows_one_gone(catalogue, &draft) {
                    draft_made = crate::library_drafts::kept_texts(catalogue, &draft)?.into_iter().next();
                }
                Some(Granted { library: grant.library.clone(), draft })
            }
            _ => None,
        };
        let published = match (&publish, input.answer) {
            (Some(publish), Answer::Accept) => Some(crate::libraries::publish(catalogue, &input.path, &mut model, publish)?),
            _ => None,
        };
        // Both can rename classes in the lines other waiting requests propose, which their agents
        // hear of.
        if rewrites {
            note_changes(&start.read, &mut model, USER, &crate::editing::iso(opened.editing.now()));
        }
        // Importing installs into crabsim's home and leaves the model as it is (spec issue 339, PR A3).
        let imported = match (&import, input.answer) {
            (Some(import), Answer::Accept) => Some(crate::crablib::accept_import(catalogue, import)?),
            _ => None,
        };
        let edited = if with_problems {
            // Only the requests, expectations and scenarios change, written into the file as it is.
            let saved: Value = serde_json::from_str(&model.save()).expect("a saved model is JSON");
            let mut json = start.json();
            for part in ["requests", "expectations", "scenarios"] {
                match saved.get(part) {
                    Some(value) => json[part] = value.clone(),
                    None => {
                        json.as_object_mut().map(|fields| fields.remove(part));
                    }
                }
            }
            crabsim_model::fixed_form(json)
        } else {
            model.save()
        };
        // Throwing a draft away starts from the answered file, with problems or without: a draft that
        // can't be read is one of them.
        let edited = match &discard {
            Some(discard) => crate::library_drafts::text_without_draft(catalogue, &input.path, &edited, &discard.library, Self::NAME, &crate::editing::iso(opened.editing.now())).map_err(|mut error| {
                error.message.push_str(crate::libraries::STAYS_WAITING);
                error
            })?,
            None => edited,
        };
        let file_hash = crate::edit::hash(&edited);
        let comment = input.comment.as_deref().map(str::trim).filter(|comment| !comment.is_empty());
        let wording = match (input.answer, comment) {
            (Answer::Accept, _) => format!("accept the request {}", input.request),
            (Answer::AskForChanges, comment) => format!("ask for changes to {}: {}", input.request, comment.unwrap_or_default()),
            (Answer::Decline, comment) => format!("decline the request {}: {}", input.request, comment.unwrap_or_default()),
        };
        let wording = crate::edit::shortened(&wording, 1);
        // The draft thrown away, or published, goes with the same step.
        let from_draft = published.as_ref().filter(|published| published.from_draft).map(|published| published.was.as_ref().unwrap_or(&published.library).clone());
        // Using a library, publishing the model's draft of one, which moves the model to the new
        // version, or throwing one away rewrites the model, so it is a change the agent reads
        // (ADR 0040).
        if discard.is_some() || library_used.is_some() || from_draft.is_some() {
            opened.rewritten();
        }
        let what = (crate::history::Kind::Answer, wording);
        let saved = match discard.as_ref().map(|discard| discard.library.clone()).or(from_draft) {
            Some(library) => crate::library_drafts::save_without_draft(catalogue, &mut opened, &input.path, &library, &edited, what),
            None => {
                let (kind, wording) = &what;
                let others: Vec<(String, crate::history::Change<'_>)> = draft_made
                    .iter()
                    .map(|(key, made)| (key.clone(), crate::history::Change { before: crate::history::Before::Text(""), after: made, kind: *kind, wording: wording.clone() }))
                    .collect();
                opened.save(&edited, what.clone(), &others)
            }
        };
        let cant_be_undone = saved.inspect_err(|_| {
            if let Some(published) = &published {
                crate::libraries::take_back(catalogue, published);
            }
        })?;
        let agreed_now: Vec<String> = model.expectations.iter().map(|expectation| expectation.id.clone()).collect();
        let request = model.request(&input.request).expect("answered");
        Ok(AnswerRequestOutput {
            path: input.path,
            file_hash,
            request: input.request.clone(),
            state: request.state,
            agreed: request.lines().map(|line| line.id.clone()).filter(|id| request.state == RequestState::Accepted && agreed_now.contains(id)).collect(),
            taken_out: agreed_before.into_iter().filter(|id| !agreed_now.contains(id)).collect(),
            scenarios: model.scenarios.iter().filter(|now| !scenarios_before.contains(now)).map(|now| now.name.clone()).collect(),
            scenarios_taken_out: scenarios_before.iter().filter(|was| model.scenario(&was.name).is_none()).map(|was| was.name.clone()).collect(),
            published,
            library_used,
            granted,
            imported,
            draft_discarded: discard.map(|discard| discard.library),
            cant_be_undone,
        })
    }
}
