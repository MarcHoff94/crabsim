//! A model with problems, as the window keeps and draws it (ADR 0041, spec issue 353, PR E3).
//!
//! A model file may have problems between two changes, an agent's or the user's. The window draws
//! what can be read of it (`crabsim_model::Model::sketch`), marks each object and connection a
//! problem is about, and won't run it until they are fixed. This holds what is wrong with it: its
//! problems, each with what in the model it is about, the instances whose class can't be worked
//! out, and its connections, also those a run can't have. Plain Rust with no egui types.

use crabsim_model::{Model, NoKind, Placeholder, Problem, SketchedConnection};

/// One thing Validate found: a problem, which stops the model running, or a warning, which can
/// run but is probably a mistake.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Issue {
    pub warning: bool,
    /// Where it is in the file, such as `/instances/3/attributes/process_time`.
    pub pointer: String,
    /// The instance or class it's about.
    pub name: Option<String>,
    pub message: String,
    /// The instance it's about, by id in the open model, when it's about one: for a connection
    /// that can't be drawn, the end that is there.
    pub instance: Option<u32>,
    /// The class it's about, when it's about one.
    pub class: Option<String>,
    /// The connection it's about, from and to by id, when it's about one the window draws.
    pub connection: Option<(u32, u32)>,
    /// The agreed line it's about, by id.
    pub line: Option<String>,
    /// The request it's about, by id.
    pub request: Option<String>,
    /// The scenario it's about, by name.
    pub scenario: Option<String>,
}

impl Issue {
    /// What was found at `pointer` in `model`, and what in it that is about.
    pub fn new(warning: bool, pointer: &str, name: Option<&str>, message: &str, model: &Model) -> Issue {
        let mut parts = pointer.split('/').skip(1);
        let (list, index) = (parts.next(), parts.next().and_then(|index| index.parse::<usize>().ok()));
        let mut issue = Issue { warning, pointer: pointer.to_string(), name: name.map(shown), message: shown(message), ..Issue::default() };
        let Some(index) = index else { return issue };
        match list {
            Some("instances") if index < model.instances.len() => issue.instance = Some(index as u32),
            Some("classes") => issue.class = model.classes.get(index).map(|class| class.name.clone()),
            Some("connections") => {
                if let Some(connection) = model.connections.get(index) {
                    let end = |name: &str| model.instances.iter().position(|instance| !name.is_empty() && instance.name == name).map(|index| index as u32);
                    match (end(&connection.from), end(&connection.to)) {
                        (Some(from), Some(to)) if from != to => issue.connection = Some((from, to)),
                        // One to itself, or to nothing, has no line of its own to mark.
                        (from, to) => issue.instance = from.or(to),
                    }
                }
            }
            Some("expectations") => issue.line = name.map(str::to_string),
            Some("scenarios") => issue.scenario = model.scenarios.get(index).map(|scenario| scenario.name.clone()),
            Some("requests") => issue.request = name.map(str::to_string),
            _ => {}
        }
        issue
    }

    /// The attribute it's about, as a model file names it, when it's about an instance's or a
    /// class's value.
    pub fn attribute(&self) -> Option<String> {
        let mut parts = self.pointer.split('/').skip(1);
        let list = parts.next()?;
        parts.next()?;
        (matches!(list, "instances" | "classes") && parts.next()? == "attributes").then(|| parts.next())?.map(|name| name.replace("~1", "/").replace("~0", "~"))
    }

    /// Whether it keeps a scenario, the model's or a request's, from running rather than the model.
    pub fn of_a_scenario(&self) -> bool {
        self.scenario.is_some() || (self.request.is_some() && self.pointer.contains("/scenarios/"))
    }

    /// What it says, with the name of what it's about before it.
    pub fn words(&self) -> String {
        match &self.name {
            Some(name) => format!("{name}: {}", self.message),
            None => self.message.clone(),
        }
    }
}

/// The window's font has no arrow, so a connection's name reads "In to Mill" there.
fn shown(text: &str) -> String {
    text.replace(" \u{2192} ", " to ")
}

/// What is wrong with a model file, and what the window draws of it besides its objects.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flaws {
    /// Every problem, in file order.
    pub issues: Vec<Issue>,
    /// The instances whose class can't be worked out, drawn as placeholders.
    pub placeholders: Vec<Placeholder>,
    /// Every connection whose two ends exist, also one a run can't have, such as out of a Drain.
    pub connections: Vec<SketchedConnection>,
    /// The file isn't JSON, so nothing of the model can be read or drawn.
    pub not_json: bool,
    /// The library versions a run of it builds first, in words, for a model that is wrong only in
    /// its code: they weren't built yet, or too long ago for what it calls of them. Whether that
    /// mends it shows once they are built.
    pub builds: Vec<String>,
}

impl Flaws {
    pub fn new(problems: &[Problem], model: &Model, placeholders: Vec<Placeholder>, connections: Vec<SketchedConnection>) -> Flaws {
        let issues = problems.iter().map(|problem| Issue::new(false, &problem.pointer, problem.name.as_deref(), &problem.message, model)).collect();
        Flaws { issues, placeholders, connections, not_json: false, builds: Vec::new() }
    }

    /// The problems about the instance `id` itself, not about its connections.
    pub fn of_instance(&self, id: u32) -> Vec<&Issue> {
        self.issues.iter().filter(|issue| issue.connection.is_none() && issue.instance == Some(id)).collect()
    }

    /// The problems about the model's class `name`.
    pub fn of_class(&self, name: &str) -> Vec<&Issue> {
        self.issues.iter().filter(|issue| issue.class.as_deref() == Some(name)).collect()
    }

    /// The problems about the connection between two instances.
    pub fn of_connection(&self, from: u32, to: u32) -> Vec<&Issue> {
        self.issues.iter().filter(|issue| issue.connection == Some((from, to))).collect()
    }

    /// Why nothing runs while the model has them, such as "Fix the model's 3 problems to run it".
    pub fn fix_first(&self) -> String {
        fix_first(self.issues.len(), "run")
    }
}

/// What to do before the model can be run, or checked: `what` says which.
pub fn fix_first(problems: usize, what: &str) -> String {
    match problems {
        1 => format!("Fix the model's problem to {what} it"),
        several => format!("Fix the model's {several} problems to {what} it"),
    }
}

/// Why an object is drawn as a placeholder, in a sentence.
pub fn why_placeholder(why: &NoKind) -> String {
    match why {
        NoKind::NoClass => "It names no class".to_string(),
        NoKind::Missing(class) => format!("There is no class {class}"),
        NoKind::Circle(class) => format!("Its class {class} derives from itself"),
        NoKind::MuClass(class) => format!("{class} is an MU class, which is never placed"),
    }
}

/// What stands in a placeholder on the canvas: the name of the class it lacks.
pub fn placeholder_label(why: &NoKind) -> &str {
    match why {
        NoKind::NoClass => "no class",
        NoKind::Missing(class) | NoKind::Circle(class) | NoKind::MuClass(class) => class,
    }
}
