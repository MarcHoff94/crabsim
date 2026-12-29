//! The command language (spec issue 102): the change core's changes in people's words, such as
//! `add Mill as Drill; connect Split > Drill`, and a few commands for the window, such as
//! `goto 2d`. One parser, so the window's `:` line and agents (`run_commands`) read commands
//! exactly alike. Names are matched like the window's search: exactly, or by a part only one name
//! has.

use crate::edit::Change;
use crate::error::OperationError;
use crate::model_files::read_file;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim::time::parse_time;
use crabsim::SimTime;
use crabsim_model::{Attribute, Model, Type, BUILT_IN_CLASSES};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<RunCommands>()]
}

/// Every command's first words, for completing them.
pub const VERBS: [&str; 21] = [
    "add", "connect", "disconnect", "rename", "remove", "set", "restore", "move", "attach", "derive", "class rename", "class duplicate",
    "class remove", "make class", "add failure", "remove failure", "rename failure", "goto", "speed", "seed", "open",
];

/// What a line asks for: changes to the model, or one thing for the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    Changes(Vec<Planned>),
    Window(WindowCommand),
    /// A macro run alone that holds commands for the window too: lines to carry out in order,
    /// each model changes or one window command.
    Sequence(Vec<String>),
    /// Saving, removing or keeping a macro.
    Macro(MacroCommand),
}

/// A command about macros.
#[derive(Debug, Clone, PartialEq)]
pub enum MacroCommand {
    /// `macro name = command; command`.
    Save { name: String, commands: Vec<String> },
    /// `macro remove name`.
    Remove { name: String },
    /// `macro keep name`: the user keeps an agent's macro.
    Keep { name: String },
}

/// One command of a line and the changes it makes.
#[derive(Debug, Clone, PartialEq)]
pub struct Planned {
    /// The command as typed.
    pub command: String,
    pub changes: Vec<Value>,
    /// The instance it places, for `add`.
    pub placed: Option<String>,
    /// Whether it removes an instance or a class, which the window asks about first.
    pub removes: bool,
    /// What it did beyond what it says, for the person who typed it, such as an instance getting
    /// its own copy of its class's failure profiles.
    pub notes: Vec<String>,
}

/// A command for the window rather than the model.
#[derive(Debug, Clone, PartialEq)]
pub enum WindowCommand {
    GoTo(SimTime),
    Speed(f64),
    Seed(u64),
    Open(String),
    Validate,
}

/// What a line is read with: the instance selected, if any, and where `add` places with nothing
/// selected, such as the middle of the view.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub selected: Option<String>,
    pub at: Option<(f64, f64)>,
    /// The macros `@name` can run, by name with their commands.
    pub macros: Vec<(String, Vec<String>)>,
}

/// The model as the line has changed it so far: its instances, with class, position and length,
/// and its classes.
struct Names {
    instances: Vec<Placed>,
    classes: Vec<String>,
    /// Each instance's failure profiles as the line has set them so far, as a model file writes
    /// them.
    failures: std::collections::HashMap<String, Vec<Value>>,
    /// For each class the line has made or renamed, the class of the model whose attributes it has.
    made_of: std::collections::HashMap<String, String>,
    /// Attributes of the user's own the line has declared so far, with their types.
    declared: Vec<(String, Type)>,
}

#[derive(Clone)]
struct Placed {
    name: String,
    class: String,
    x: f64,
    y: f64,
    length: f64,
}

impl Names {
    fn of(model: &Model) -> Names {
        let instances = model
            .instances
            .iter()
            .enumerate()
            .map(|(index, instance)| {
                let position = instance.position.unwrap_or(crabsim::Position { x: 0.0, y: 0.0, z: 0.0 });
                let length = model.resolve(index).and_then(|resolved| resolved.attributes.dimensions).map_or(1.0, |size| size.length);
                Placed { name: instance.name.clone(), class: instance.class.clone(), x: position.x, y: position.y, length }
            })
            .collect();
        let mut classes: Vec<String> = BUILT_IN_CLASSES.iter().map(|name| name.to_string()).collect();
        classes.extend(model.classes.iter().filter(|class| !class.refines_built_in()).map(|class| class.name.clone()));
        Names { instances, classes, failures: Default::default(), made_of: Default::default(), declared: Vec::new() }
    }

    fn instance(&self, wanted: &str) -> Result<String, String> {
        let names: Vec<&str> = self.instances.iter().map(|placed| placed.name.as_str()).collect();
        find(&names, wanted, "instance")
    }

    fn class(&self, wanted: &str) -> Result<String, String> {
        let names: Vec<&str> = self.classes.iter().map(String::as_str).collect();
        find(&names, wanted, "class")
    }

    fn placed(&self, name: &str) -> Option<&Placed> {
        self.instances.iter().find(|placed| placed.name == name)
    }

    /// The class of the model that `class`, which the line may have made or renamed, takes its
    /// attributes from.
    fn in_model<'n>(&'n self, class: &'n str) -> &'n str {
        self.made_of.get(class).map_or(class, String::as_str)
    }

    /// Notes that the line made `class` of `of`, or renamed `of` to it.
    fn make_class(&mut self, class: &str, of: &str) {
        let of = self.in_model(of).to_string();
        self.made_of.insert(class.to_string(), of);
    }

    /// The attributes of the user's own `target` has, with their types (ADR 0044): those its
    /// classes declare, and those the line has declared, whichever class it did on.
    fn own_attributes(&self, target: &Value, model: &Model) -> Vec<(String, Type)> {
        let class = match target["instance"].as_str() {
            Some(name) => self.placed(name).map(|placed| placed.class.as_str()),
            None => target["class"].as_str(),
        };
        let resolved = class.and_then(|class| model.resolve_class(self.in_model(class)));
        let mut own: Vec<(String, Type)> = resolved.into_iter().flat_map(|resolved| resolved.own).map(|own| (own.name, own.kind)).collect();
        for (name, kind) in &self.declared {
            match own.iter_mut().find(|(known, _)| known == name) {
                Some(known) => known.1 = kind.clone(),
                None => own.push((name.clone(), kind.clone())),
            }
        }
        own
    }
}

/// The name `wanted` means: one exactly so, then one so ignoring case, then the only one holding
/// it. Several holding it, or none, is refused, naming them.
pub fn find(names: &[&str], wanted: &str, what: &str) -> Result<String, String> {
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return Err(format!("which {what}?"));
    }
    if let Some(name) = names.iter().find(|name| **name == wanted) {
        return Ok(name.to_string());
    }
    let lower = wanted.to_lowercase();
    if let Some(name) = names.iter().find(|name| name.to_lowercase() == lower) {
        return Ok(name.to_string());
    }
    let holding: Vec<&&str> = names.iter().filter(|name| name.to_lowercase().contains(&lower)).collect();
    match holding.as_slice() {
        [only] => Ok(only.to_string()),
        [] => Err(format!("no {what} is called anything like `{wanted}`")),
        several => {
            let shown: Vec<String> = several.iter().take(5).map(|name| format!("`{name}`")).collect();
            let more = if several.len() > 5 { format!(" and {} more", several.len() - 5) } else { String::new() };
            Err(format!("`{wanted}` could be {}{more}: give more of its name", shown.join(", ")))
        }
    }
}

/// An attribute a command names: one of crabsim's, or one of the user's own with its type.
#[derive(Debug, Clone, PartialEq)]
pub enum Named {
    BuiltIn(Attribute),
    Own(String, Type),
}

impl Named {
    fn name(&self) -> &str {
        match self {
            Named::BuiltIn(attribute) => attribute.name(),
            Named::Own(name, _) => name,
        }
    }
}

/// The attribute `wanted` names, of crabsim's own or of `own`, the user's: exactly, or by a part
/// only one attribute's name holds, ignoring case, spaces and underscores, such as `proc` for
/// `process_time`. Where several hold it but only one begins with it, that one: `dwell` is
/// `dwelling_time`, not `stop_freezes_dwelling`.
pub fn attribute(wanted: &str, own: &[(String, Type)]) -> Result<Named, String> {
    let plain = |text: &str| text.to_lowercase().replace([' ', '_'], "");
    let typed = wanted.trim().to_lowercase().replace(' ', "_");
    let known: Vec<Named> = Attribute::ALL.into_iter().map(Named::BuiltIn).chain(own.iter().map(|(name, kind)| Named::Own(name.clone(), kind.clone()))).collect();
    if let Some(exact) = known.iter().find(|attribute| attribute.name() == wanted.trim()) {
        return Ok(exact.clone());
    }
    let wanted = plain(wanted);
    if let Some(exact) = known.iter().find(|attribute| plain(attribute.name()) == wanted) {
        return Ok(exact.clone());
    }
    let holding: Vec<&Named> = known.iter().filter(|attribute| !wanted.is_empty() && plain(attribute.name()).contains(&wanted)).collect();
    let beginning: Vec<&Named> = holding.iter().copied().filter(|attribute| plain(attribute.name()).starts_with(&wanted)).collect();
    if let ([_, _, ..], [only]) = (holding.as_slice(), beginning.as_slice()) {
        return Ok((*only).clone());
    }
    // Several begin with it, but only one has it as a whole word: `exit` is `exit_strategy`, not
    // `exits`.
    let whole_word: Vec<&Named> = beginning
        .iter()
        .copied()
        .filter(|attribute| attribute.name().to_lowercase().strip_prefix(typed.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('_')))
        .collect();
    if let ([_, _, ..], [only]) = (beginning.as_slice(), whole_word.as_slice()) {
        return Ok((*only).clone());
    }
    let listed = |attributes: &mut dyn Iterator<Item = &Named>| attributes.map(Named::name).collect::<Vec<_>>().join(", ");
    match holding.as_slice() {
        [only] => Ok((*only).clone()),
        [] => Err(format!("no attribute is called anything like `{wanted}`: there are {}", listed(&mut known.iter()))),
        several => Err(format!("`{wanted}` could be {}", listed(&mut several.iter().copied()))),
    }
}

/// A value of an attribute of the user's own of type `kind` as a model file writes it, from what
/// was typed: an object by its name, matched as names are, or `""` for none, an enum's word in any
/// case, a text as it is or in quotes, a time, a share or a length with its unit, a number, or
/// true or false. What fits no such form stays as typed, and is refused as of the wrong type.
fn own_value(kind: &Type, typed: &str, names: &Names, model: &Model) -> Result<Value, String> {
    let typed = typed.trim();
    let json = serde_json::from_str::<Value>(typed).ok();
    let text = json.as_ref().and_then(Value::as_str).unwrap_or(typed);
    Ok(match kind {
        Type::Object(_) if text.is_empty() => json!(""),
        Type::Object(_) => json!(names.instance(text)?),
        Type::Class(_) if !text.is_empty() => json!(names.class(text)?),
        Type::Enum(name) => {
            let words = model.enum_words(name).unwrap_or_default();
            json!(words.iter().find(|word| *word == text).or_else(|| words.iter().find(|word| word.eq_ignore_ascii_case(text))).map_or(text, String::as_str))
        }
        Type::String | Type::Time => json!(text),
        _ => json.unwrap_or_else(|| json!(typed)),
    })
}

/// A value as a model file writes it, from what was typed: a time as text, a path in its short
/// form, such as `4, arc 1.5 90`, a work plan in its, `Saw 0:40, Mill, Shipping`, a detour as a
/// name, matched as names are, `by_destination` for a distribution by destination taking turns,
/// or any of these as JSON, anything else that reads as JSON as that, and the rest as text. A path
/// or work plan that reads as neither says what's wrong with its short form.
fn value(attribute: Attribute, typed: &str, names: &Names) -> Result<Value, String> {
    let typed = typed.trim();
    if matches!(attribute, Attribute::Interval | Attribute::ProcessTime | Attribute::DwellingTime | Attribute::SwitchTime | Attribute::ReleaseTime) {
        return Ok(json!(typed));
    }
    if attribute == Attribute::WorkPlan {
        return match serde_json::from_str::<Value>(typed) {
            Ok(json) if json.is_array() => Ok(json),
            _ => work_plan(typed, names),
        };
    }
    if attribute == Attribute::Detour {
        return place(typed.trim_matches('"'), names).map(|name| json!(name));
    }
    if attribute == Attribute::Distribution && matches!(typed.to_lowercase().replace(' ', "_").as_str(), "by_destination") {
        return Ok(json!({ "by_destination": { "then": "round_robin" } }));
    }
    if attribute == Attribute::Path {
        return match serde_json::from_str::<Value>(typed) {
            Ok(json) if json.is_array() => Ok(json),
            _ => crabsim_model::path::read_short_form(typed).map(|path| crabsim_model::path::to_json(&path)),
        };
    }
    Ok(serde_json::from_str(typed).unwrap_or_else(|_| json!(typed)))
}

/// A Station's process time as typed after `set …process_time` (ADR 0030): a time; a table's cell
/// (ADR 0044), `Cycle times[this, mu.class]`; its lines between `|`, each `when … then <time or default>` or `otherwise …`, with `default <time>` for
/// the Station's own time, which stays what the target has now when left out; or JSON. Each line is
/// read here, so one that doesn't read is named by its place; the model's own check reads the rest
/// against the model.
fn process_time(typed: &str, target: &Value, model: &Model) -> Result<Value, String> {
    let typed = typed.trim();
    if let Ok(json) = serde_json::from_str::<Value>(typed)
        && json.is_object()
    {
        return Ok(json);
    }
    let pieces: Vec<&str> = typed.split('|').map(str::trim).collect();
    let is_line = |piece: &str| piece.starts_with("when ") || piece.starts_with("otherwise");
    let table = pieces.first().filter(|piece| !is_line(piece) && crabsim_model::Lookup::parse(piece).is_some());
    if table.is_none() && !pieces.iter().any(|piece| is_line(piece) || piece.starts_with("default")) {
        return Ok(json!(typed));
    }
    if let Some(table) = table {
        crabsim_model::Lookup::parse(table).expect("just parsed").map_err(|why| format!("`{table}`: {why}"))?;
    }
    let (mut lines, mut default) = (Vec::new(), None);
    for piece in pieces.iter().skip(usize::from(table.is_some())) {
        if let Some(time) = piece.strip_prefix("default").filter(|rest| rest.is_empty() || rest.starts_with(' ')) {
            let time = time.trim();
            if time.is_empty() {
                return Err("give `default` the Station's own time, such as default 20s".to_string());
            }
            if default.is_some() {
                return Err("a process time has one `default`, the Station's own time".to_string());
            }
            parse_time(time).ok_or_else(|| format!("`default {time}`: `{time}` isn't a time, such as 20s, 1:30 or 2min"))?;
            default = Some(time.to_string());
        } else if table.is_some() {
            return Err(format!("`{piece}`: only `default <time>` follows a table's cell: to read one under a condition, write lines, such as when class = Frame then Cycle times[this, mu.class]"));
        } else {
            crabsim_model::rules::TimeLine::parse(piece).map_err(|why| format!("line {} (`{piece}`): {why}", lines.len() + 1))?;
            lines.push(piece.to_string());
        }
    }
    if lines.is_empty() && table.is_none() {
        return Err("write a line before `default`, such as when class = Frame then 30s | default 20s".to_string());
    }
    let default = match default {
        Some(default) => default,
        None => {
            let resolved = match (target["instance"].as_str(), target["class"].as_str()) {
                (Some(name), _) => model.instances.iter().position(|instance| instance.name == name).and_then(|index| model.resolve(index)),
                (None, Some(class)) => model.resolve_class(class),
                (None, None) => None,
            };
            crabsim::time::format_time_exact(resolved.and_then(|resolved| resolved.attributes.process_time).unwrap_or(SimTime::ZERO))
        }
    };
    Ok(match table {
        Some(table) => json!({ "table": table, "default": default }),
        None => json!({ "rules": lines, "default": default }),
    })
}

/// A work plan from its short form: steps by comma, each a place in the model with its process
/// time last if it has one, such as `Saw 0:40, Mill 1:30, Shipping`. A whole step that names a
/// place is a name without a time, so `Station 3` stays a name.
fn work_plan(typed: &str, names: &Names) -> Result<Value, String> {
    let mut steps = Vec::new();
    for (index, piece) in typed.split(',').map(str::trim).enumerate() {
        let place_of = |text: &str| place(text.trim_matches('"'), names).map_err(|why| format!("step {} (`{piece}`): {why}", index + 1));
        if piece.is_empty() {
            return Err(format!("step {} is empty: write a work plan as Saw 0:40, Mill, Shipping", index + 1));
        }
        if let Ok(at) = place(piece.trim_matches('"'), names) {
            steps.push(json!({ "at": at }));
            continue;
        }
        match piece.rsplit_once(char::is_whitespace) {
            Some((name, time)) if crabsim::time::parse_time(time).is_some() => steps.push(json!({ "at": place_of(name.trim())?, "process_time": time })),
            _ => return Err(place_of(piece).expect_err("not a place")),
        }
    }
    Ok(Value::Array(steps))
}

/// The instance or class `wanted` names, for a destination: exactly, either, or by a part only one
/// holds, an instance before a class.
fn place(wanted: &str, names: &Names) -> Result<String, String> {
    if names.instances.iter().any(|placed| placed.name == wanted) || names.classes.iter().any(|class| class == wanted) {
        return Ok(wanted.to_string());
    }
    names.instance(wanted).or_else(|why| names.class(wanted).map_err(|_| why))
}

/// "1st", "2nd", "3rd", "4th" and so on.
pub fn ordinal(place: usize) -> String {
    let suffix = match (place % 10, place % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{place}{suffix}")
}

/// A command, cut short for a message.
fn shown(command: &str) -> String {
    let command = command.trim();
    if command.chars().count() > 30 { format!("{}…", command.chars().take(29).collect::<String>()) } else { command.to_string() }
}

/// The changes `starting_values` asks for first, its first part, as this language's changes.
fn first_values(first: Option<(&str, Value)>) -> Vec<Value> {
    let (built_in, values) = first.unwrap_or(("", Value::Null));
    values.as_object().into_iter().flatten().map(|(attribute, value)| json!({ "change": "set_attribute", "target": { "class": built_in }, "attribute": attribute, "value": value })).collect()
}

/// What a newly placed instance of `class` starts with: a built-in class with the values to set
/// for it in the model first, and values set on the instance itself. A Station works 10 s on each
/// MU to start with: the model's own Station gets it where nothing in the model is built on Station
/// yet, and otherwise the Station placed does, so earlier Stations keep their values. Other classes
/// start with nothing.
pub fn starting_values(model: &Model, class: &str) -> (Option<(&'static str, Value)>, Option<Value>) {
    let Some((_, built_in)) = model.chain(class) else { return (None, None) };
    let Some(values) = template(built_in) else { return (None, None) };
    if model.class(built_in).is_some() {
        return (None, None);
    }
    let built_on = |name: &str| model.chain(name).is_some_and(|(_, root)| root == built_in);
    let in_use = model.instances.iter().any(|instance| built_on(&instance.class)) || model.classes.iter().any(|class| built_on(&class.name));
    if in_use {
        return (None, (class == built_in).then_some(values));
    }
    (Some((built_in, values)), None)
}

/// The values building on a built-in class starts with: a Station works 10 s on each MU, where
/// the built-in Station's default is 0.
pub fn template(built_in: &str) -> Option<Value> {
    match built_in {
        "Station" => Some(json!({ "process_time": "00:00:10" })),
        _ => None,
    }
}

/// A position to the centimetre, as a model file writes it.
fn position(x: f64, y: f64) -> Value {
    let round = |metres: f64| (metres * 100.0).round() / 100.0;
    json!({ "x": round(x), "y": round(y) })
}

/// Two numbers, such as `12 4`.
fn two_numbers(text: &str) -> Option<(f64, f64)> {
    let mut numbers = text.split_whitespace().map(|word| word.parse::<f64>().ok().filter(|number| number.is_finite()));
    let pair = (numbers.next()??, numbers.next()??);
    numbers.next().is_none().then_some(pair)
}

/// Reads a line: commands separated by `;`. A line is either changes to the model, each command
/// giving one or more changes, or one command for the window.
pub fn parse(line: &str, model: &Model, context: &Context) -> Result<Parsed, String> {
    if let Some(rest) = line.trim().strip_prefix("macro ") {
        return macro_command(rest.trim()).map(Parsed::Macro);
    }
    let typed: Vec<&str> = line.split(';').map(str::trim).filter(|command| !command.is_empty()).collect();
    if typed.is_empty() {
        return Err("type a command, such as add Station".to_string());
    }
    let mut expanded = Vec::new();
    for (place, command) in typed.iter().enumerate() {
        expand(command, context, 0, &mut expanded).map_err(|why| format!("{} command ({}): {why}", ordinal(place + 1), shown(command)))?;
    }
    let commands: Vec<&str> = expanded.iter().map(String::as_str).collect();
    let window = |command: &str| -> Option<Result<WindowCommand, String>> {
        let (verb, rest) = command.split_once(' ').map_or((command, ""), |(verb, rest)| (verb, rest.trim()));
        Some(match verb {
            "goto" => parse_time(rest).map(WindowCommand::GoTo).ok_or_else(|| format!("`{rest}` isn't a time: type one such as 300s, 2h, 2d or 1:30:00")),
            "speed" => rest.parse::<f64>().ok().filter(|speed| *speed > 0.0).map(WindowCommand::Speed).ok_or_else(|| format!("`{rest}` isn't a speed: type one such as 100")),
            "seed" => rest.parse::<u64>().map(WindowCommand::Seed).map_err(|_| format!("`{rest}` isn't a seed: type a whole number")),
            "open" if !rest.is_empty() => Ok(WindowCommand::Open(rest.to_string())),
            "open" => Err("open which model file?".to_string()),
            "validate" => Ok(WindowCommand::Validate),
            _ => return None,
        })
    };
    if let [only] = commands.as_slice()
        && let Some(command) = window(only)
    {
        return command.map(Parsed::Window);
    }
    // A macro run alone may mix the two: its lines run in order, model changes side by side as
    // one batch.
    if typed.len() == 1 && typed[0].starts_with('@') && commands.iter().any(|command| window(command).is_some()) {
        let mut lines: Vec<String> = Vec::new();
        let mut batch: Vec<&str> = Vec::new();
        for command in &commands {
            if window(command).is_some() {
                if !batch.is_empty() {
                    lines.push(batch.join("; "));
                    batch.clear();
                }
                lines.push(command.to_string());
            } else {
                batch.push(command);
            }
        }
        if !batch.is_empty() {
            lines.push(batch.join("; "));
        }
        return Ok(Parsed::Sequence(lines));
    }
    if let Some(command) = commands.iter().find(|command| window(command).is_some()) {
        return Err(format!(
            "`{}` is for the window, and a line is either changes to the model or one of goto, speed, seed, open and validate: give it a line of its own",
            shown(command)
        ));
    }
    let mut names = Names::of(model);
    let mut last_placed: Option<String> = None;
    let mut planned = Vec::new();
    for (place, command) in commands.iter().enumerate() {
        // `$last` is the instance the last `add` placed, so far in this line.
        let command = &if command.contains("$last") {
            match &last_placed {
                Some(last) => command.replace("$last", last),
                None => return Err(format!("{} command ({}): $last is the instance the last add placed, and none has yet", ordinal(place + 1), shown(command))),
            }
        } else {
            command.to_string()
        };
        let read = read_command(command, model, context, &mut names, &mut last_placed)
            .map_err(|why| format!("{} command ({}): {why}", ordinal(place + 1), shown(command)))?;
        planned.push(read);
    }
    Ok(Parsed::Changes(planned))
}

/// `macro name = …`, `macro remove name` or `macro keep name`.
fn macro_command(rest: &str) -> Result<MacroCommand, String> {
    if let Some((name, commands)) = rest.split_once('=') {
        let commands: Vec<String> = commands.split(';').map(str::trim).filter(|command| !command.is_empty()).map(str::to_string).collect();
        if commands.is_empty() {
            return Err("a macro needs at least one command, such as macro line = add Station; connect $selected > $last".to_string());
        }
        return Ok(MacroCommand::Save { name: name.trim().to_string(), commands });
    }
    match rest.split_once(' ') {
        Some(("remove", name)) => Ok(MacroCommand::Remove { name: name.trim().to_string() }),
        Some(("keep", name)) => Ok(MacroCommand::Keep { name: name.trim().to_string() }),
        _ => Err("write it as macro name = command; command, macro remove name, or macro keep name".to_string()),
    }
}

/// How deep macros may run macros, so one that runs itself stops.
const MACRO_DEPTH: usize = 8;

/// `command`, or the commands of the macro `@name` runs, its arguments and `$selected` filled in,
/// macros within it run in turn.
fn expand(command: &str, context: &Context, depth: usize, into: &mut Vec<String>) -> Result<(), String> {
    let Some(call) = command.strip_prefix('@') else {
        into.push(command.to_string());
        return Ok(());
    };
    if depth >= MACRO_DEPTH {
        return Err(format!("macros run each other more than {MACRO_DEPTH} deep, as one that runs itself does"));
    }
    let (name, rest) = call.split_once(char::is_whitespace).map_or((call, ""), |(name, rest)| (name, rest.trim()));
    let (_, commands) = context
        .macros
        .iter()
        .find(|(known, _)| known == name)
        .ok_or_else(|| format!("there is no macro `{name}`: list_macros lists them"))?;
    // Arguments are split at commas if there are any, so a name may hold spaces, and otherwise
    // at spaces.
    let arguments: Vec<&str> = if rest.contains(',') { rest.split(',').map(str::trim).collect() } else { rest.split_whitespace().collect() };
    for line in commands {
        let mut filled = line.clone();
        // From the highest, so $1 doesn't eat the start of $12.
        for place in (1..=9).rev() {
            let marker = format!("${place}");
            if filled.contains(&marker) {
                let argument = arguments.get(place - 1).ok_or_else(|| format!("@{name} needs at least {place} argument{}", if place == 1 { "" } else { "s" }))?;
                filled = filled.replace(&marker, argument);
            }
        }
        if filled.contains("$selected") {
            let selected = context.selected.as_deref().ok_or_else(|| format!("@{name} uses $selected: select an instance first"))?;
            filled = filled.replace("$selected", selected);
        }
        for inner in filled.split(';').map(str::trim).filter(|inner| !inner.is_empty()) {
            expand(inner, context, depth + 1, into)?;
        }
    }
    Ok(())
}

/// The macros a line runs by name, at its top level, for counting their runs.
pub fn macros_run(line: &str) -> Vec<String> {
    line.split(';')
        .filter_map(|command| command.trim().strip_prefix('@'))
        .map(|call| call.split_whitespace().next().unwrap_or_default().to_string())
        .collect()
}

fn read_command(command: &str, model: &Model, context: &Context, names: &mut Names, last_placed: &mut Option<String>) -> Result<Planned, String> {
    let (verb, rest) = match command.split_once(' ') {
        Some(("class", rest)) => match rest.trim().split_once(' ') {
            Some((what, rest)) => (format!("class {what}"), rest.trim()),
            None => (format!("class {}", rest.trim()), ""),
        },
        Some(("make", rest)) if rest.trim_start().starts_with("class ") => ("make class".to_string(), rest.trim_start()["class ".len()..].trim()),
        Some((verb, rest)) => (verb.to_string(), rest.trim()),
        None => (command.to_string(), ""),
    };
    let planned = |changes: Vec<Value>| Planned { command: command.to_string(), changes, placed: None, removes: false, notes: Vec::new() };
    if let Some((what, rest)) = command.split_once(' ')
        && matches!(what, "add" | "remove" | "rename")
        && let Some(rest) = rest.trim_start().strip_prefix("failure ")
    {
        // `$selected` stands for the instance selected, as in a macro, which may be several by
        // name in the window.
        let rest = match (&context.selected, rest.contains("$selected")) {
            (Some(selected), true) => rest.replace("$selected", selected),
            (None, true) => return Err("$selected is the instance selected, and none is".to_string()),
            _ => rest.to_string(),
        };
        let (changes, notes) = failure_command(what, rest.trim(), model, names)?;
        return Ok(Planned { notes, removes: what == "remove", ..planned(changes) });
    }
    let split = |text: &str, word: &str| -> Result<(String, String), String> {
        text.split_once(&format!(" {word} "))
            .map(|(left, right)| (left.trim().to_string(), right.trim().to_string()))
            .ok_or_else(|| format!("write it as {verb} … {word} …"))
    };
    match verb.as_str() {
        "add" => {
            let (rest, at) = match rest.rsplit_once(" at ") {
                Some((left, right)) => match two_numbers(right) {
                    Some(at) => (left.trim(), Some(at)),
                    None => return Err(format!("`{}` isn't a place: type two numbers in metres, such as at 12 4", right.trim())),
                },
                None => (rest, None),
            };
            let (class, name) = match rest.split_once(" as ") {
                Some((class, name)) => (names.class(class)?, Some(name.trim().to_string())),
                None => (names.class(rest)?, None),
            };
            if model.is_mu_class(&class) {
                return Err(format!("`{class}` is an MU class, which isn't placed: a Source makes its MUs once its mu_class is set to it, such as set In.mu_class {class}"));
            }
            let name = name.unwrap_or_else(|| next_name(&class, names));
            let length = model.resolve_class(&class).and_then(|resolved| resolved.attributes.dimensions).map_or(1.0, |size| size.length);
            // To the right of the last placed, else of the selection, else where the window says.
            let beside = last_placed.clone().or_else(|| context.selected.clone()).and_then(|name| names.placed(&name).cloned());
            let (x, y) = match (at, beside) {
                (Some(at), _) => at,
                (None, Some(beside)) => (beside.x + beside.length / 2.0 + 2.0 + length / 2.0, beside.y),
                (None, None) => context.at.unwrap_or((0.0, 0.0)),
            };
            let (first, values) = starting_values(model, &class);
            let mut changes = first_values(first);
            let mut add = json!({ "change": "add_instance", "name": name, "class": class, "position": position(x, y) });
            if let Some(values) = values {
                add["attributes"] = values;
            }
            changes.push(add);
            names.instances.push(Placed { name: name.clone(), class, x, y, length });
            *last_placed = Some(name.clone());
            Ok(Planned { placed: Some(name), ..planned(changes) })
        }
        "connect" | "disconnect" => {
            // `>` reads with or without spaces around it, as A>B or A > B.
            let (from, to) = rest
                .split_once('>')
                .map(|(from, to)| (from.trim().to_string(), to.trim().to_string()))
                .ok_or_else(|| format!("write it as {verb} … > …"))?;
            // A cross conveyor's end names its side, as Cross.left.
            let ((from, from_side), (to, to_side)) = (end(&from, names)?, end(&to, names)?);
            let mut change = json!({ "change": verb, "from": from, "to": to });
            if verb == "connect" {
                for (key, side) in [("from_side", from_side), ("to_side", to_side)] {
                    if let Some(side) = side {
                        change[key] = json!(side.name());
                    }
                }
            }
            Ok(planned(vec![change]))
        }
        "rename" => {
            let (name, to) = split(rest, "to")?;
            let name = names.instance(&name)?;
            if let Some(placed) = names.instances.iter_mut().find(|placed| placed.name == name) {
                placed.name = to.clone();
            }
            Ok(planned(vec![json!({ "change": "rename_instance", "name": name, "to": to })]))
        }
        "remove" => {
            let name = names.instance(rest)?;
            names.instances.retain(|placed| placed.name != name);
            Ok(Planned { removes: true, ..planned(vec![json!({ "change": "remove_instance", "name": name })]) })
        }
        "set" | "restore" if rest.contains(".on_change.") => {
            let (target, row, typed) = observer_address(rest, names, model)?;
            let attribute = format!("on_change.{row}");
            let change = if verb == "set" {
                json!({ "change": "set_attribute", "target": target, "attribute": attribute, "value": observer_call(&typed, &target, &row)? })
            } else {
                json!({ "change": "restore_inheritance", "target": target, "attribute": attribute })
            };
            Ok(planned(vec![change]))
        }
        "set" if let Some(cell) = cell_address(rest) => Ok(planned(vec![set_cell(&cell, names, model)?])),
        "restore" if cell_address(rest).is_some() => Err("a cell isn't inherited on its own: a table's rows are, all together, as restore <table>.rows".to_string()),
        "set" if let Some(problem) = read_only_address(rest, names) => Err(problem),
        "set" | "restore" if exits_address(rest, names).is_some() => {
            let (target, side, typed) = exits_address(rest, names).expect("checked")?;
            // Exits are inherited as a whole, so the list the target has now is copied, with this
            // side's destinations replaced, or taken out when none are given.
            let mut exits = current_exits(model, &target);
            let listed: Vec<String> = if verb == "set" {
                typed.split(',').map(str::trim).filter(|piece| !piece.is_empty()).map(|piece| place(piece.trim_matches('"'), names)).collect::<Result<_, _>>()?
            } else {
                Vec::new()
            };
            if listed.is_empty() {
                exits.remove(side.name());
            } else {
                exits.insert(side.name().to_string(), json!(listed));
            }
            let change = if exits.is_empty() {
                json!({ "change": "restore_inheritance", "target": target, "attribute": "exits" })
            } else {
                json!({ "change": "set_attribute", "target": target, "attribute": "exits", "value": Value::Object(exits) })
            };
            Ok(planned(vec![change]))
        }
        "set" | "restore" => {
            let (target, attribute, typed) = address(rest, names, model)?;
            let change = if verb == "set" {
                if typed.trim().is_empty() {
                    return Err(format!("set it to what? Write it as set {}.{} 0:45", target_name(&target), attribute.name()));
                }
                let value = match &attribute {
                    Named::BuiltIn(Attribute::ProcessTime) => process_time(&typed, &target, model)?,
                    Named::BuiltIn(attribute) => value(*attribute, &typed, names)?,
                    Named::Own(_, kind) => own_value(kind, &typed, names, model)?,
                };
                if attribute == Named::BuiltIn(Attribute::OwnAttributes) {
                    let declared = value.as_object().into_iter().flatten();
                    names.declared.extend(declared.filter_map(|(name, declared)| Some((name.clone(), model.own_attribute_type(declared.get("type")?.as_str()?).ok()?))));
                }
                json!({ "change": "set_attribute", "target": target, "attribute": attribute.name(), "value": value })
            } else {
                json!({ "change": "restore_inheritance", "target": target, "attribute": attribute.name() })
            };
            Ok(planned(vec![change]))
        }
        "move" => {
            let (name, to, relative) = match (rest.rsplit_once(" to "), rest.rsplit_once(" by ")) {
                (Some((name, to)), _) => (name, to, false),
                (None, Some((name, by))) => (name, by, true),
                _ => return Err("write it as move … to 12 4, or move … by 2 0".to_string()),
            };
            let name = names.instance(name)?;
            let (dx, dy) = two_numbers(to).ok_or_else(|| format!("`{}` isn't a place: type two numbers in metres", to.trim()))?;
            let placed = names.instances.iter_mut().find(|placed| placed.name == name).expect("found by name");
            let (x, y) = if relative { (placed.x + dx, placed.y + dy) } else { (dx, dy) };
            (placed.x, placed.y) = (x, y);
            Ok(planned(vec![json!({ "change": "move_instance", "name": name, "position": position(x, y) })]))
        }
        "attach" => {
            let changes = attach(rest, model, names)?;
            Ok(planned(changes))
        }
        "derive" => {
            let (parent, name) = split(rest, "as")?;
            let parent = names.class(&parent)?;
            let (first, values) = starting_values(model, &parent);
            let mut changes = first_values(first);
            let mut add = json!({ "change": "add_class", "name": name, "parent": parent });
            if let Some(values) = values {
                add["attributes"] = values;
            }
            changes.push(add);
            names.make_class(&name, &parent);
            names.classes.push(name);
            Ok(planned(changes))
        }
        "class rename" => {
            let (name, to) = split(rest, "to")?;
            let name = names.class(&name)?;
            if let Some(class) = names.classes.iter_mut().find(|class| **class == name) {
                *class = to.clone();
            }
            names.make_class(&to, &name);
            for placed in names.instances.iter_mut().filter(|placed| placed.class == name) {
                placed.class = to.clone();
            }
            Ok(planned(vec![json!({ "change": "rename_class", "name": name, "to": to })]))
        }
        "class duplicate" => {
            let (name, to) = split(rest, "as")?;
            let name = names.class(&name)?;
            names.classes.push(to.clone());
            names.make_class(&to, &name);
            Ok(planned(vec![json!({ "change": "duplicate_class", "name": name, "to": to })]))
        }
        "class remove" => {
            let name = names.class(rest)?;
            Ok(Planned { removes: true, ..planned(vec![json!({ "change": "remove_class", "name": name, "delete_dependents": true })]) })
        }
        "make class" => {
            let (name, from) = split(rest, "from")?;
            let instance = names.instance(&from)?;
            let found = model.instances.iter().find(|candidate| candidate.name == instance).ok_or_else(|| format!("`{instance}` is placed in this line, so make the class after it's saved"))?;
            let mut changes = vec![json!({ "change": "add_class", "name": name, "parent": found.class, "attributes": found.attributes.to_json() })];
            for attribute in Attribute::ALL.into_iter().filter(|&attribute| found.attributes.is_set(attribute)) {
                changes.push(json!({ "change": "restore_inheritance", "target": { "instance": instance }, "attribute": attribute.name() }));
            }
            // Its values of attributes of the user's own go to the class with the others.
            for (attribute, _) in &found.attributes.own_values {
                changes.push(json!({ "change": "restore_inheritance", "target": { "instance": instance }, "attribute": attribute }));
            }
            changes.push(json!({ "change": "set_class", "name": instance, "class": name }));
            names.make_class(&name, &found.class);
            names.classes.push(name);
            Ok(planned(changes))
        }
        other => Err(format!("there is no command `{other}`: there are {}", VERBS.join(", "))),
    }
}

/// A failure profile's name at the start of `text`, in quotes or as one word, and what follows.
fn profile_name(text: &str) -> Result<(String, &str), String> {
    let text = text.trim_start();
    if let Some(quoted) = text.strip_prefix('"') {
        let (name, rest) = quoted.split_once('"').ok_or("a name in quotes needs its closing quote")?;
        if name.trim().is_empty() {
            return Err("a failure profile needs a name".to_string());
        }
        return Ok((name.to_string(), rest));
    }
    let (name, rest) = text.split_once(' ').unwrap_or((text, ""));
    if name.is_empty() {
        return Err("which failure profile? Give its name, in quotes if it has spaces".to_string());
    }
    Ok((name.to_string(), rest))
}

/// The changes `attach` makes (spec issue 141): `attach A to B` moves and turns A, and sets its
/// height, so that its end meets B's along their connection; `attach A` does it to A's one
/// neighbour; `attach A, B, C` lines them up in flow order, the first staying where it is and
/// each of the others attaching to its predecessor among them, through its first entrance. Each
/// is a move, with a turn when its rotation changes, worked out on the model as the line has
/// moved it so far.
fn attach(rest: &str, model: &Model, names: &mut Names) -> Result<Vec<Value>, String> {
    let pairs: Vec<(String, String)> = match rest.rsplit_once(" to ") {
        Some((moving, onto)) => vec![(names.instance(moving)?, names.instance(onto)?)],
        None => {
            let moving = instance_list(rest, names)?;
            match moving.as_slice() {
                [] => return Err("attach what? Write it as attach … to …".to_string()),
                [only] => {
                    let mut neighbours: Vec<&str> = Vec::new();
                    for neighbour in model.predecessors(only).into_iter().chain(model.successors(only)) {
                        if !neighbours.contains(&neighbour) {
                            neighbours.push(neighbour);
                        }
                    }
                    match neighbours.as_slice() {
                        [neighbour] => vec![(only.clone(), neighbour.to_string())],
                        [] => return Err(format!("`{only}` has no connection to attach it by")),
                        several => return Err(format!("`{only}` has {} neighbours: say which, such as attach {only} to {}", several.len(), several[0])),
                    }
                }
                _ => in_flow_order(&moving, model)?,
            }
        }
    };
    // The model as the line has moved it so far, so each attaches to where the last one went.
    let mut working = model.clone();
    for placed in &names.instances {
        if let Some(instance) = working.instances.iter_mut().find(|instance| instance.name == placed.name)
            && let Some(position) = instance.position.as_mut()
        {
            (position.x, position.y) = (placed.x, placed.y);
        }
    }
    let round = |value: f64| {
        let rounded = (value * 1_000.0).round() / 1_000.0;
        if rounded == 0.0 { 0.0 } else { rounded }
    };
    let mut changes = Vec::new();
    for (moving, onto) in pairs {
        let index = |name: &str| working.instances.iter().position(|instance| instance.name == name).ok_or_else(|| format!("`{name}` is placed in this line: attach it once the line is saved"));
        let (a, b) = (index(&moving)?, index(&onto)?);
        let placement = working.attach_placement(a, b).map_err(|reason| format!("can't attach `{moving}` to `{onto}`: {reason}"))?;
        let turned_before = working.resolve(a).and_then(|resolved| resolved.attributes.dimensions).map_or(0.0, |size| size.rotation_degrees);
        working.place(a, placement);
        let at = placement.position;
        changes.push(json!({ "change": "move_instance", "name": moving, "position": { "x": round(at.x), "y": round(at.y), "z": round(at.z) } }));
        let turn = (placement.rotation_degrees - turned_before).rem_euclid(360.0);
        if turn > 1e-9 && turn < 360.0 - 1e-9
            && let Some(size) = working.instances[a].attributes.dimensions
        {
            let mut dimensions = json!({ "length": size.length, "width": size.width, "height": size.height });
            if round(size.rotation_degrees) != 0.0 {
                dimensions["rotation_degrees"] = json!(round(size.rotation_degrees));
            }
            changes.push(json!({ "change": "set_attribute", "target": { "instance": moving }, "attribute": "dimensions", "value": dimensions }));
        }
        if let Some(placed) = names.instances.iter_mut().find(|placed| placed.name == moving) {
            (placed.x, placed.y) = (at.x, at.y);
        }
    }
    Ok(changes)
}

/// Each instance of `list` after the first in flow order, with the one it attaches to: its first
/// predecessor among them, by entrance. The first is the first listed that none of them comes
/// before.
fn in_flow_order(list: &[String], model: &Model) -> Result<Vec<(String, String)>, String> {
    let within = |name: &str| list.iter().any(|listed| listed == name);
    let before = |name: &str| model.predecessors(name).into_iter().find(|predecessor| within(predecessor)).map(str::to_owned);
    let first = list.iter().find(|name| before(name).is_none()).unwrap_or(&list[0]).clone();
    let mut placed = vec![first.clone()];
    let mut pairs = Vec::new();
    while let Some((name, onto)) = list.iter().filter(|name| !placed.contains(name)).find_map(|name| before(name).filter(|onto| placed.contains(onto)).map(|onto| (name.clone(), onto))) {
        placed.push(name.clone());
        pairs.push((name, onto));
    }
    match list.iter().find(|name| !placed.contains(name)) {
        Some(left) => Err(format!("`{left}` isn't connected after `{first}` within the list: attach it on its own")),
        None => Ok(pairs),
    }
}

/// Instances named in a comma-separated list.
fn instance_list(text: &str, names: &Names) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    for wanted in text.split(',').map(str::trim) {
        let name = names.instance(wanted)?;
        if !found.contains(&name) {
            found.push(name);
        }
    }
    Ok(found)
}

/// An instance's failure profiles as the line has them so far, and, if it inherits them, the
/// class it does from.
fn failures_of(model: &Model, names: &Names, instance: &str) -> (Vec<Value>, Option<String>) {
    if let Some(list) = names.failures.get(instance) {
        return (list.clone(), None);
    }
    let Some(index) = model.instances.iter().position(|candidate| candidate.name == instance) else { return (Vec::new(), None) };
    let Some(resolved) = model.resolve(index) else { return (Vec::new(), None) };
    let as_json = |attributes: crabsim_model::Attributes| attributes.to_json()["failures"].as_array().cloned().unwrap_or_default();
    let list = as_json(crabsim_model::Attributes { failures: resolved.attributes.failures.clone(), ..Default::default() });
    match resolved.origin(Attribute::Failures) {
        crabsim_model::Origin::Class(class) if !list.is_empty() => (list, Some(class.clone())),
        _ => (list, None),
    }
}

/// A profile's stream within its object, or its place in the list.
fn stream_of(profile: &Value, place: usize) -> u64 {
    profile["stream"].as_u64().unwrap_or(place as u64)
}

/// `add failure "Jam" to A, B availability 95% repair 2:00 [between constant]` or `… every 8h repair
/// 2:00`, `remove failure "Jam" from A, B` and
/// `rename failure "Jam" of A, B to "Belt jam"`: each instance named gets its whole list set, so a
/// class's list it inherited is copied to it first.
fn failure_command(what: &str, rest: &str, model: &Model, names: &mut Names) -> Result<(Vec<Value>, Vec<String>), String> {
    let (profile, rest) = profile_name(rest)?;
    let rest = rest.trim();
    let mut changes = Vec::new();
    let mut notes = Vec::new();
    let (instances, change): (Vec<String>, Box<dyn Fn(&str, &mut Vec<Value>) -> Result<(), String>>) = match what {
        "add" => {
            let rest = rest.strip_prefix("to ").ok_or("write it as add failure \"Jam\" to Station 3 availability 95% repair 2:00")?;
            // Its availability, or `every 8h`, an exponential time between failures given whole.
            let (targets, values, every) = match (rest.split_once(" availability "), rest.split_once(" every ")) {
                (Some((targets, values)), _) => (targets, values, false),
                (None, Some((targets, values))) => (targets, values, true),
                (None, None) => return Err("give its availability, such as availability 95%, or its mean time between failures, such as every 8h".into()),
            };
            let (first, repair) = values.split_once(" repair ").ok_or("give its repair time, such as repair 2:00")?;
            let first = first.trim();
            let (share, between) = if every {
                let mean = parse_time(first)
                    .filter(|time| *time > SimTime::ZERO)
                    .ok_or_else(|| format!("`{first}` isn't a time between failures: type one such as 8h or 2d"))?;
                (None, Some(json!({ "exponential": { "mean": crabsim::time::format_time_exact(mean) } })))
            } else {
                let share = match first.strip_suffix('%') {
                    // Not divided by 100, which would make 99.9% 0.9990000000000001.
                    Some(percent) => crabsim_model::types::read_number(&crabsim_model::Type::Share, &json!(format!("{}%", percent.trim()))),
                    None => first.parse::<f64>().ok(),
                }
                .filter(|share| *share > 0.0 && *share < 1.0)
                .ok_or_else(|| format!("`{first}` isn't an availability: type one above 0% and below 100%, such as 95%"))?;
                (Some(share), None)
            };
            // An optional `on working time` at the end names its time basis.
            let (repair, basis) = match repair.rsplit_once(" on ") {
                Some((repair, basis)) => {
                    let word = basis.trim().strip_suffix(" time").unwrap_or(basis.trim());
                    let basis = crabsim_model::time_basis_named(word)
                        .ok_or_else(|| format!("`{}` isn't a time basis: write on simulation time, on working time or on processing time", basis.trim()))?;
                    (repair, basis)
                }
                None => (repair, crabsim_model::TimeBasis::Simulation),
            };
            // An optional `between constant`, `between exponential` or `between erlang 3` before it
            // shapes the time between failures, its mean following from the availability.
            let (repair, between) = match repair.split_once(" between ") {
                Some(_) if every => {
                    return Err("`every` gives the time between failures whole, exponential: leave out `between`, or give an availability instead".into());
                }
                Some((repair, shape)) => {
                    let shape = shape.trim();
                    let words: Vec<&str> = shape.split_whitespace().collect();
                    let shaped = match words.as_slice() {
                        ["exponential"] => json!("exponential"),
                        ["constant"] => json!("constant"),
                        ["erlang", k] => match k.parse::<u64>() {
                            Ok(k) if k >= 1 => json!({ "erlang": { "k": k } }),
                            _ => return Err(format!("`{k}` isn't an Erlang k: type a whole number from 1, such as between erlang 3")),
                        },
                        _ => return Err(format!("`{shape}` isn't a time between failures: write between exponential, between constant or between erlang 3")),
                    };
                    (repair, Some(shaped))
                }
                None => (repair, between),
            };
            let repair = repair.trim();
            let time = parse_time(repair).filter(|time| *time > SimTime::ZERO).ok_or_else(|| format!("`{repair}` isn't a repair time: type one such as 120s, 2min or 2:00"))?;
            let repair = crabsim::time::format_time_exact(time);
            let profile = profile.clone();
            (
                instance_list(targets, names)?,
                Box::new(move |instance: &str, list: &mut Vec<Value>| {
                    if list.iter().any(|existing| existing["name"] == profile.as_str()) {
                        return Err(format!("{instance} already has a failure profile named \"{profile}\""));
                    }
                    let stream = list.iter().enumerate().map(|(place, existing)| stream_of(existing, place) + 1).max().unwrap_or(0);
                    let mut added = json!({ "name": profile, "stream": stream });
                    if basis != crabsim_model::TimeBasis::Simulation {
                        added["time_basis"] = json!(crabsim_model::time_basis_name(basis));
                    }
                    if let Some(share) = share {
                        added["availability"] = json!(crabsim_model::types::share_written(share));
                    }
                    added["repair_time"] = json!({ "constant": repair });
                    if let Some(between) = &between {
                        added["time_between_failures"] = between.clone();
                    }
                    list.push(added);
                    Ok(())
                }),
            )
        }
        "remove" => {
            let targets = rest.strip_prefix("from ").ok_or("write it as remove failure \"Jam\" from Station 3")?;
            let profile = profile.clone();
            (
                instance_list(targets, names)?,
                Box::new(move |instance: &str, list: &mut Vec<Value>| {
                    let place = list.iter().position(|existing| existing["name"] == profile.as_str()).ok_or_else(|| format!("{instance} has no failure profile named \"{profile}\""))?;
                    // The others keep their streams, so their failures stay as they were.
                    for (at, existing) in list.iter_mut().enumerate() {
                        if existing.get("stream").is_none() {
                            existing["stream"] = json!(at);
                        }
                    }
                    list.remove(place);
                    Ok(())
                }),
            )
        }
        _ => {
            let rest = rest.strip_prefix("of ").ok_or("write it as rename failure \"Jam\" of Station 3 to \"Belt jam\"")?;
            let (targets, to) = rest.rsplit_once(" to ").ok_or("write it as rename failure \"Jam\" of Station 3 to \"Belt jam\"")?;
            let (to, after) = profile_name(to)?;
            if !after.trim().is_empty() {
                return Err(format!("`{}` follows the new name: put a name with spaces in quotes", after.trim()));
            }
            let profile = profile.clone();
            (
                instance_list(targets, names)?,
                Box::new(move |instance: &str, list: &mut Vec<Value>| {
                    if list.iter().any(|existing| existing["name"] == to.as_str()) {
                        return Err(format!("{instance} already has a failure profile named \"{to}\""));
                    }
                    let existing = list.iter_mut().find(|existing| existing["name"] == profile.as_str()).ok_or_else(|| format!("{instance} has no failure profile named \"{profile}\""))?;
                    existing["name"] = json!(to);
                    Ok(())
                }),
            )
        }
    };
    for instance in instances {
        let (mut list, inherited_from) = failures_of(model, names, &instance);
        let copied = list.len();
        change(&instance, &mut list)?;
        if let Some(class) = inherited_from {
            notes.push(format!("{instance} now has its own failures ({copied} copied from {class})"));
        }
        changes.push(json!({ "change": "set_attribute", "target": { "instance": instance }, "attribute": "failures", "value": list }));
        names.failures.insert(instance, list);
    }
    Ok((changes, notes))
}

/// `Station 3.process_time 0:45` as the instance (or else class) it names, the attribute, and
/// what follows. The name may hold spaces and dots, so each dot is tried until one is followed
/// by an attribute and preceded by a name.
fn address(text: &str, names: &Names, model: &Model) -> Result<(Value, Named, String), String> {
    // Why nothing was found, the likeliest first: an attribute of nobody, somebody without the
    // attribute, neither.
    let (mut no_name, mut no_attribute, mut neither) = (None, None, None);
    for (at, _) in text.match_indices('.') {
        let (name, rest) = (text[..at].trim(), &text[at + 1..]);
        let (wanted, typed) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(attribute, typed)| (attribute, typed));
        match target_of(name, names) {
            Ok(target) => match attribute(wanted, &names.own_attributes(&target, model)) {
                Ok(attribute) => return Ok((target, attribute, typed.to_string())),
                Err(why) => no_attribute = no_attribute.or(Some(why)),
            },
            Err(why) if attribute(wanted, &names.declared).is_ok() => no_name = Some(why),
            Err(why) => neither = neither.or(Some(why)),
        }
    }
    Err(no_name.or(no_attribute).or(neither).unwrap_or_else(|| "write it as name.attribute, such as Station 3.process_time".to_string()))
}

/// A table's cell a command names, `Cycle times[Weld 1, Frame] 45s`.
pub(crate) struct CellAddress<'a> {
    /// The table's name with nothing in brackets.
    name: &'a str,
    /// The cells of the tables it lies in, in brackets, empty for none.
    within: &'a str,
    /// What is in the last brackets: the column and row, or a list's row.
    cell: &'a str,
    /// Where the address ends in the text, and what follows.
    pub end: usize,
    typed: &'a str,
}

/// The cell `text` begins with, if it does: brackets right after a table's name or after an attribute
/// of the user's own, rather than in a value, as in `Mill.process_time Cycle times[this, mu.class]`.
pub(crate) fn cell_address(text: &str) -> Option<CellAddress<'_>> {
    let first = text.find('[')?;
    let name = &text[..first];
    let of_attribute = name.rsplit_once('.').is_some_and(|(_, attribute)| attribute.contains(char::is_whitespace));
    if name.trim().is_empty() || name.ends_with(char::is_whitespace) || of_attribute {
        return None;
    }
    let (mut from, mut end) = (first, first);
    while text[end..].starts_with('[') {
        from = end;
        end += text[end..].find(']')? + 1;
    }
    let typed = &text[end..];
    (typed.is_empty() || typed.starts_with(char::is_whitespace)).then(|| CellAddress { name: name.trim(), within: &text[first..from], cell: &text[from + 1..end - 1], end, typed: typed.trim() })
}

/// The change `set <table>[<column>, <row>] <value>` makes.
fn set_cell(address: &CellAddress, names: &Names, model: &Model) -> Result<Value, String> {
    // Its name, or an attribute of the user's own that is a table.
    let own = address.name.match_indices('.').find_map(|(at, _)| {
        let target = target_of(&address.name[..at], names).ok()?;
        let wanted = address.name[at + 1..].trim();
        let (attribute, _) = names.own_attributes(&target, model).into_iter().find(|(name, _)| name == wanted)?;
        Some(format!("{}.{attribute}", target_name(&target)))
    });
    let name = match own {
        Some(own) => own,
        None => target_name(&target_of(address.name, names)?).to_string(),
    };
    let table = format!("{name}{}", address.within);
    if address.typed.is_empty() {
        return Err(format!("set it to what? Write it as set {table}[{}] 45s, or null to empty the cell", address.cell));
    }
    let (column, row) = match address.cell.split_once(',') {
        Some((column, row)) => (Some(column.trim()), row.trim()),
        None => (None, address.cell.trim()),
    };
    let value = match crate::tables::cell_type(model, &table, column) {
        _ if address.typed == "null" => Value::Null,
        Some(kind) => own_value(&kind, address.typed, names, model)?,
        None => serde_json::from_str(address.typed).unwrap_or_else(|_| json!(address.typed)),
    };
    let mut cell = json!({ "row": row, "value": value });
    if let Some(column) = column {
        cell["column"] = json!(column);
    }
    Ok(json!({ "change": "set_cells", "table": table, "cells": [cell] }))
}

/// An end of a connection: an instance's name, and for a cross conveyor the side after a dot, as
/// `Cross.left`. A name holding a dot is read whole first.
fn end(text: &str, names: &Names) -> Result<(String, Option<crabsim_model::Side>), String> {
    if let Some((name, side)) = text.rsplit_once('.')
        && let Some(side) = crabsim_model::Side::from_name(&side.trim().to_lowercase())
        && names.instances.iter().all(|placed| placed.name != text)
    {
        return Ok((names.instance(name.trim())?, Some(side)));
    }
    Ok((names.instance(text)?, None))
}

/// The instance, or else class, `name` names, as a change's target.
fn target_of(name: &str, names: &Names) -> Result<Value, String> {
    match names.instance(name) {
        Ok(instance) => Ok(json!({ "instance": instance })),
        Err(why) => names.class(name).map(|class| json!({ "class": class })).map_err(|_| why),
    }
}

/// `F03.on_change.failed lines.down_or_up` as the instance (or else class) it names, the
/// attribute its row observes and what follows. The attribute is matched as attributes are, among
/// those it can observe, exactly for an instance placed in the same line.
fn observer_address(text: &str, names: &Names, model: &Model) -> Result<(Value, String, String), String> {
    let (name, rest) = text.split_once(".on_change.").expect("checked");
    let (wanted, typed) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let target = target_of(name.trim(), names)?;
    let class = match (target["instance"].as_str(), target["class"].as_str()) {
        (Some(instance), _) => model.instances.iter().find(|placed| placed.name == instance).map(|placed| placed.class.clone()),
        (None, class) => class.map(str::to_string),
    };
    let observable: Vec<String> = class.map(|class| model.observable_attributes(&class).into_iter().map(|(attribute, _)| attribute).collect()).unwrap_or_default();
    let row = if observable.is_empty() || observable.iter().any(|attribute| attribute == wanted) {
        wanted.to_string()
    } else {
        let listed: Vec<&str> = observable.iter().map(String::as_str).collect();
        find(&listed, wanted, "attribute it observes").map_err(|why| format!("{why}: {} observes {}", target_name(&target), listed.join(", ")))?
    };
    Ok((target, row, typed.trim().to_string()))
}

/// An observer's row as typed after `set …on_change.<attribute>`: `off`, the function as
/// `<module>.<function>` with its `with` as JSON after it if it takes any, or the row as JSON.
fn observer_call(typed: &str, target: &Value, row: &str) -> Result<Value, String> {
    let example = format!("set {}.on_change.{row} lines.down_or_up {{\"group\": \"F03\"}}, or off", target_name(target));
    if typed.is_empty() {
        return Err(format!("set it to what? Write it as {example}"));
    }
    if typed.eq_ignore_ascii_case("off") {
        return Ok(json!("off"));
    }
    if let Ok(json) = serde_json::from_str::<Value>(typed)
        && json.is_object()
    {
        return Ok(json);
    }
    let (function, with) = typed.split_once(char::is_whitespace).map_or((typed, ""), |(function, with)| (function, with.trim()));
    if !function.contains('.') {
        return Err(format!("`{function}` isn't a function: name it as <module>.<function>, such as {example}"));
    }
    if with.is_empty() {
        return Ok(json!({ "function": function }));
    }
    match serde_json::from_str::<Value>(with) {
        Ok(with) if with.is_object() => Ok(json!({ "function": function, "with": with })),
        _ => Err(format!("`{with}` isn't the function's `with`: give it as JSON, such as {example}")),
    }
}

/// Why `set` refuses `F03.failed …`: a read-only attribute, `state`, a state or `mus`, which a run
/// changes and an observer observes. `None` for anything else.
fn read_only_address(text: &str, names: &Names) -> Option<String> {
    text.match_indices('.').find_map(|(at, _)| {
        let wanted = text[at + 1..].split_whitespace().next().unwrap_or_default();
        let problem = crabsim_model::observe::read_only_problem(wanted)?;
        target_of(text[..at].trim(), names).ok().map(|_| problem)
    })
}

/// `Cross.exits.left Mill, Rework` as the instance (or else class) it names, the side, and what
/// follows, if it is written so.
fn exits_address(text: &str, names: &Names) -> Option<Result<(Value, crabsim_model::Side, String), String>> {
    let (name, rest) = text.split_once(".exits.")?;
    let (side, typed) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let Some(side) = crabsim_model::Side::from_name(&side.to_lowercase()) else {
        return Some(Err(format!("`{side}` is no side: write it as {name}.exits.left, with front, back, left or right")));
    };
    let target = match names.instance(name.trim()) {
        Ok(instance) => json!({ "instance": instance }),
        Err(why) => match names.class(name.trim()) {
            Ok(class) => json!({ "class": class }),
            Err(_) => return Some(Err(why)),
        },
    };
    Some(Ok((target, side, typed.to_string())))
}

/// The exits the instance or class `target` has in `model` now, set on it or inherited, as a
/// file writes them.
fn current_exits(model: &Model, target: &Value) -> serde_json::Map<String, Value> {
    let resolved = match (target["instance"].as_str(), target["class"].as_str()) {
        (Some(name), _) => model.instances.iter().position(|instance| instance.name == name).and_then(|index| model.resolve(index)),
        (None, Some(class)) => model.resolve_class(class),
        (None, None) => None,
    };
    resolved
        .and_then(|resolved| resolved.attributes.exits)
        .map(|exits| exits.into_iter().map(|(side, names)| (side.name().to_string(), json!(names))).collect())
        .unwrap_or_default()
}

fn target_name(target: &Value) -> &str {
    target["instance"].as_str().or_else(|| target["class"].as_str()).unwrap_or_default()
}

/// "Mill 3", one more than the highest "Mill n" so far, by the class's own name: an instance of
/// `Machining/Mill` is "Mill 3" too, since `/` can't be in an instance's name (ADR 0040).
fn next_name(class: &str, names: &Names) -> String {
    let class = crabsim_model::own_name(class);
    let prefix = format!("{class} ");
    let highest = names.instances.iter().filter_map(|placed| placed.name.strip_prefix(&prefix)?.parse::<u64>().ok()).max().unwrap_or(0);
    format!("{class} {}", highest + 1)
}

/// What the last command of a line could become, as whole lines: its first words, a macro's name
/// after `@` from `macros`, an instance or class name after the first words or after `>`, `to`,
/// `as` or `from`, or an attribute after a dot.
pub fn complete(line: &str, model: &Model, macros: &[String]) -> Vec<String> {
    let (done, last) = line.rsplit_once(';').map_or(("", line), |(done, last)| (done, last));
    let lead = if done.is_empty() { String::new() } else { format!("{done}; ") };
    let command = last.trim_start();
    let words = |text: &str| -> Vec<String> { VERBS.iter().filter(|verb| verb.starts_with(text) && **verb != text).map(|verb| format!("{lead}{verb} ")).collect() };
    // A macro's name after @.
    if let Some(typed) = command.strip_prefix('@').filter(|typed| !typed.contains(' ')) {
        return macros.iter().filter(|name| name.starts_with(typed) && name.as_str() != typed).map(|name| format!("{lead}@{name} ")).collect();
    }
    let Some(verb) = VERBS.iter().filter(|verb| command.starts_with(&format!("{verb} "))).max_by_key(|verb| verb.len()) else {
        return words(command);
    };
    let names = Names::of(model);
    let mut instance_names: Vec<&str> = names.instances.iter().map(|placed| placed.name.as_str()).collect();
    let class_names: Vec<&str> = names.classes.iter().map(String::as_str).collect();
    // Where the name being typed begins.
    let start = [">", " to ", " as ", " from "]
        .iter()
        .filter_map(|separator| command.rfind(separator).map(|at| at + separator.len()))
        .max()
        .unwrap_or(verb.len() + 1);
    let partial = &command[start.min(command.len())..];
    // A name after `>` begins after any spaces, which the completed line keeps as typed.
    let spaces = partial.len() - partial.trim_start().len();
    let (before, partial) = command.split_at(start.min(command.len()) + spaces);
    // A side after `Cross.` at an end of a connection, or after `Cross.exits.`.
    if let Some((name, typed)) = partial.rsplit_once('.')
        && (matches!(*verb, "connect" | "disconnect") || (name.ends_with(".exits") && matches!(*verb, "set" | "restore")))
        && !typed.contains(' ')
    {
        let instance = name.strip_suffix(".exits").unwrap_or(name);
        let is_cross = model.instances.iter().position(|i| i.name == instance).and_then(|index| model.resolve(index)).is_some_and(|resolved| resolved.built_in == "CrossConveyor");
        if is_cross {
            let space = if *verb == "set" { " " } else { "" };
            return ["front", "back", "left", "right"].iter().filter(|side| side.starts_with(typed) && **side != typed).map(|side| format!("{lead}{before}{name}.{side}{space}")).collect();
        }
    }
    // A destination after `set Cross.exits.left `, completed whole after the last comma.
    if let Some(at) = partial.find(".exits.")
        && *verb == "set"
        && let Some((_, typed)) = partial[at + ".exits.".len()..].split_once(' ')
    {
        let piece = typed[typed.rfind(',').map_or(0, |at| at + 1)..].trim_start();
        let kept = &partial[..partial.len() - piece.len()];
        let lower = piece.to_lowercase();
        let mut pool: Vec<&str> = names.instances.iter().map(|placed| placed.name.as_str()).collect();
        pool.extend(names.classes.iter().map(String::as_str).filter(|class| !model.is_mu_class(class)));
        return pool.iter().filter(|name| !lower.is_empty() && name.to_lowercase().starts_with(&lower) && **name != piece).map(|name| format!("{lead}{before}{kept}{name}")).collect();
    }
    // A value after `set object.attribute ` of an attribute of the user's own: an enum's word, an
    // object's name, or true or false.
    let own_of = |name: &str| target_of(name.trim(), &names).map(|target| names.own_attributes(&target, model)).unwrap_or_default();
    if *verb == "set"
        && let Some((name, kind, typed)) = partial.match_indices('.').find_map(|(dot, _)| {
            let (attribute, typed) = partial[dot + 1..].split_once(' ')?;
            let (name, kind) = own_of(&partial[..dot]).into_iter().find(|(name, _)| name == attribute)?;
            Some((format!("{}.{name}", &partial[..dot]), kind, typed.trim_start()))
        })
    {
        let choices: Vec<String> = match &kind {
            Type::Bool => vec!["true".to_string(), "false".to_string()],
            Type::Enum(name) => model.enum_words(name).unwrap_or_default(),
            Type::Object(_) => names.instances.iter().map(|placed| placed.name.clone()).filter(|_| !typed.is_empty()).collect(),
            _ => Vec::new(),
        };
        let lower = typed.to_lowercase();
        return choices.iter().filter(|choice| choice.to_lowercase().starts_with(&lower) && *choice != typed).map(|choice| format!("{lead}{before}{name} {choice}")).collect();
    }
    // A value after `set object.attribute `: a direction, or a word of a path's short form.
    let value_typed = partial.match_indices('.').find_map(|(dot, _)| {
        let (attribute, typed) = partial[dot + 1..].split_once(' ')?;
        Attribute::ALL.iter().any(|known| known.name() == attribute).then_some((attribute, typed))
    });
    if let Some((attribute, typed)) = value_typed
        && *verb == "set"
    {
        // A word of a process time's lines.
        if attribute == "process_time" {
            let kept = &partial[..partial.len() - typed.len()];
            return line_completions(typed, model, &names).into_iter().map(|completed| format!("{lead}{before}{kept}{completed}")).collect();
        }
        // The order lists a Source may work off.
        if attribute == "orders" {
            let kept = &partial[..partial.len() - typed.len()];
            let lower = typed.trim_start().to_lowercase();
            let lists = names.instances.iter().filter(|placed| model.is_order_list(&placed.class)).map(|placed| &placed.name);
            return lists.filter(|name| name.to_lowercase().starts_with(&lower) && **name != typed.trim_start()).map(|name| format!("{lead}{before}{kept}{name}")).collect();
        }
        // A work plan step's or a detour's name, completed whole after the last comma.
        if matches!(attribute, "work_plan" | "detour") {
            let piece_at = if attribute == "work_plan" { typed.rfind(',').map_or(0, |at| at + 1) } else { 0 };
            let piece = typed[piece_at..].trim_start();
            let kept = &partial[..partial.len() - piece.len()];
            let lower = piece.to_lowercase();
            let mut pool: Vec<&str> = names.instances.iter().map(|placed| placed.name.as_str()).collect();
            pool.extend(names.classes.iter().map(String::as_str).filter(|class| !model.is_mu_class(class)));
            return pool.iter().filter(|name| !lower.is_empty() && name.to_lowercase().starts_with(&lower) && **name != piece).map(|name| format!("{lead}{before}{kept}{name}")).collect();
        }
        let word_at = typed.rfind([' ', ',']).map_or(0, |at| at + 1);
        let word = &typed[word_at..];
        let choices: &[&str] = match attribute {
            "direction" => &["forward", "backward"],
            "path" => crabsim_model::path::next_words(&typed[typed[..word_at].rfind(',').map_or(0, |at| at + 1)..word_at]),
            _ => &[],
        };
        if word.is_empty() && attribute == "path" {
            return Vec::new();
        }
        let kept = &partial[..partial.len() - word.len()];
        return choices
            .iter()
            .filter(|choice| choice.starts_with(&word.to_lowercase()) && **choice != word)
            .map(|choice| format!("{lead}{before}{kept}{choice} "))
            .collect();
    }
    if let Some(dot) = partial.rfind('.')
        && matches!(*verb, "set" | "restore")
    {
        let typed = &partial[dot + 1..];
        let own = own_of(&partial[..dot]);
        return Attribute::ALL
            .iter()
            .map(|attribute| attribute.name())
            .chain(own.iter().map(|(name, _)| name.as_str()))
            .filter(|attribute| attribute.starts_with(typed))
            .map(|attribute| format!("{lead}{before}{}.{attribute} ", &partial[..dot]))
            .collect();
    }
    let classes_first = matches!(*verb, "add" | "derive" | "class rename" | "class duplicate" | "class remove") && start == verb.len() + 1;
    let pool: Vec<&str> = if classes_first {
        // MU classes aren't placed.
        class_names.into_iter().filter(|class| *verb != "add" || !model.is_mu_class(class)).collect()
    } else {
        instance_names.extend(class_names);
        instance_names
    };
    let lower = partial.trim().to_lowercase();
    pool.iter()
        .filter(|name| name.to_lowercase().contains(&lower) && **name != partial.trim())
        .map(|name| format!("{lead}{before}{name}"))
        .collect()
}

/// The ways the value typed after `set …process_time` can go on, each the whole value: the first
/// word of a line, `when`, `otherwise` or `default`, after `|`; and in a line a condition's words,
/// the names it takes, figures, scopes and states, `and`, `or` and `then`, and `default` after
/// `then` or `otherwise`.
fn line_completions(typed: &str, model: &Model, names: &Names) -> Vec<String> {
    let piece_at = typed.rfind('|').map_or(0, |at| at + 1);
    let piece = typed[piece_at..].trim_start();
    // A new line begins after `| `.
    let lead = if piece_at > 0 && !typed[piece_at..].starts_with(' ') { format!("{} ", &typed[..piece_at]) } else { typed[..typed.len() - piece.len()].to_string() };
    let starts = |offered: &str, typed: &str| offered.to_lowercase().starts_with(&typed.to_lowercase()) && offered != typed;
    if !piece.contains(' ') {
        return ["when", "otherwise", "default"].iter().filter(|word| starts(word, piece)).map(|word| format!("{lead}{word} ")).collect();
    }
    // What is typed after the line's last keyword.
    let spaced = format!(" {piece}");
    let Some((keyword, at)) = [" when ", " and ", " or ", " then ", " otherwise "]
        .iter()
        .filter_map(|keyword| spaced.rfind(keyword).map(|at| (keyword.trim(), at + keyword.len() - 1)))
        .max_by_key(|&(_, at)| at)
    else {
        return Vec::new();
    };
    let (done, clause) = piece.split_at(at.min(piece.len()));
    let lead = format!("{lead}{done}");
    let offer = |choices: Vec<String>, kept: &str, typed: &str| -> Vec<String> { choices.into_iter().filter(|choice| starts(choice, typed)).map(|choice| format!("{lead}{kept}{choice}")).collect() };
    if matches!(keyword, "then" | "otherwise") {
        return offer(vec!["default ".to_string()], "", clause);
    }
    // `and`, `or` or `then` once a condition is written.
    let word_at = clause.rfind(' ').map_or(0, |at| at + 1);
    let (written, word) = clause.split_at(word_at);
    let ends_a_value = !written.trim().is_empty() && !["=", "!=", ",", "<", ">", "now", "start", "last", "of", "day"].iter().any(|end| written.trim_end().ends_with(end));
    let mut offered = Vec::new();
    if ends_a_value && !word.is_empty() {
        offered.extend(offer(vec!["and ".to_string(), "or ".to_string(), "then ".to_string()], written, word));
    }
    let instances: Vec<&str> = names.instances.iter().map(|placed| placed.name.as_str()).collect();
    // A list's last name, after its last comma.
    let listed = |rest: &str| -> (String, String) {
        let name = rest[rest.rfind(',').map_or(0, |at| at + 1)..].trim_start();
        let kept = &rest[..rest.len() - name.len()];
        let space = if kept.ends_with(',') { " " } else { "" };
        (format!("{kept}{space}"), name.to_string())
    };
    for (operator, step) in [("class != ", false), ("class = ", false), ("step != ", true), ("step = ", true)] {
        if let Some(rest) = clause.strip_prefix(operator) {
            let (kept, name) = listed(rest);
            let pool: Vec<String> = if step {
                instances.iter().map(|name| name.to_string()).chain(names.classes.iter().filter(|class| !model.is_mu_class(class)).cloned()).collect()
            } else {
                names.classes.iter().filter(|class| model.is_mu_class(class)).cloned().collect()
            };
            offered.extend(pool.into_iter().filter(|class| starts(class, &name)).map(|class| format!("{lead}{operator}{kept}{class} ")));
            return offered;
        }
    }
    for operator in ["orientation != ", "orientation = "] {
        if let Some(typed) = clause.strip_prefix(operator) {
            offered.extend(["lengthwise", "crosswise"].into_iter().filter(|way| starts(way, typed)).map(|way| format!("{lead}{operator}{way} ")));
            return offered;
        }
    }
    // A figure or the state of an instance, by the longest instance name before a dot.
    if let Some(instance) = instances.iter().filter(|name| clause.starts_with(&format!("{name}."))).max_by_key(|name| name.len()) {
        let after = &clause[instance.len() + 1..];
        let kept = format!("{instance}.");
        for state in ["state now = ", "state now != "] {
            if let Some(typed) = after.strip_prefix(state) {
                let states = ["busy", "blocked", "idle", "receiving", "loading", "unloading", "failed", "paused"].iter().map(|state| format!("{state} ")).collect();
                return offer(states, &format!("{kept}{state}"), typed);
            }
        }
        return match after.split_once(' ') {
            None => {
                let built_in = model.instances.iter().position(|placed| placed.name == *instance).and_then(|index| model.resolve(index)).map(|resolved| resolved.built_in);
                let mut choices: Vec<String> = crabsim::figures::Figure::ALL
                    .into_iter()
                    .filter(|figure| crabsim::rules::readable(*figure) && *figure != crabsim::figures::Figure::State && built_in.is_none_or(|built_in| crabsim_model::expect::has_figure(built_in, *figure)))
                    .map(|figure| format!("{} ", figure.name()))
                    .collect();
                choices.push("state now = ".to_string());
                offer(choices, &kept, after)
            }
            Some((figure, scope)) if crabsim::figures::Figure::named(figure).is_some() && (!scope.contains(' ') || scope == "since ") => {
                offer(vec!["now ".to_string(), "since start ".to_string(), "last ".to_string()], &format!("{kept}{figure} "), scope)
            }
            Some(_) => offered,
        };
    }
    if !ends_a_value || word.len() == clause.len() {
        let mut choices: Vec<String> = ["class = ", "class != ", "step = ", "step != ", "orientation = ", "orientation != ", "time of day "].iter().map(|start| start.to_string()).collect();
        choices.extend(instances.iter().map(|name| format!("{name}.")));
        offered.extend(offer(choices, "", clause));
    }
    offered
}

// --- run_commands ---

pub struct RunCommands;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunCommandsInput {
    /// The model file to change, in the models folder, such as `line.json`.
    pub path: String,
    /// One line of commands separated by `;`, such as `add Mill as Drill; connect Split > Drill;
    /// set Drill.process_time 0:20`, applied all or nothing.
    pub commands: Option<String>,
    /// Instead of `commands`, a file in your drafts folder holding them, one command a line or
    /// separated by `;`, removed once the model is written.
    pub file: Option<String>,
    /// The instance `add` places beside when nothing was placed before it in the line, as the
    /// window's selection is. Left out, `add` places at `at`.
    pub selected: Option<String>,
    /// Where `add` places with nothing to place beside, in metres. (0, 0) if left out.
    pub at: Option<[f64; 2]>,
    /// Every problem, rather than alike ones grouped.
    #[serde(default)]
    pub full: bool,
    /// The hash of the file as you read it: the line is refused as a conflict if the file has
    /// changed since.
    pub expected_hash: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct RunCommandsOutput {
    pub path: String,
    /// SHA-256 of the file as saved.
    pub file_hash: String,
    /// How many commands were carried out.
    pub commands: usize,
    /// The instances `add` placed, in order.
    pub placed: Vec<String>,
    /// What the commands did beyond what they say, such as an instance getting its own copy of
    /// the failure profiles it inherited.
    pub notes: Vec<String>,
    /// What the commands removed beyond what they named, such as a removed instance's
    /// connections.
    pub also_removed: crate::edit::AlsoRemoved,
    /// Lines with problems, and values given to unknown code, a rename couldn't reach: change them yourself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_renamed: Vec<crate::edit::NotRenamedOutput>,
    /// Whether the model is valid now.
    pub valid: bool,
    /// How many problems it has now: validate_model gives them.
    pub problems: usize,
    /// For an agent, while nothing is agreed about the model and no request waits: what to do
    /// next, which is to read get_status and propose a request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Why undo can't take this back, if the change history couldn't be written: it is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cant_be_undone: Option<String>,
}

impl Operation for RunCommands {
    const NAME: &'static str = "run_commands";
    const DESCRIPTION: &'static str = "Changes a model file with a line of commands in people's words, the same language as the window's : line, applied as one step, all or nothing, saving the model even with problems, which its answer counts as the change operations' do. The line is `commands`, or `file`, a file in your drafts folder (`.crabsim/drafts/<your name>/`) with one command a line, removed once the model is written. Commands are separated by ; and are: add <class> [as <name>] [at <x> <y>] (placed beside `selected` or the instance added before it in the line, its length plus 2 m to the right, else at `at`; a new Station's process time starts at 10 s as in the window); connect <a> > <b>; disconnect <a> > <b>; rename <a> to <b>; remove <a> (with its connections); set <name>.<attribute> <value> (on an instance, or else a class, a value written as in a model file, such as 0:45); restore <name>.<attribute>; move <a> to <x> <y> or by <dx> <dy> (metres); attach <a> to <b> (moves and turns a, and sets its height, so its end meets b's along their connection: a conveyor's start onto the end of the one before it, or an object's centre half its length past a conveyor's end; one of them must be a conveyor), attach <a> (to its one neighbour) or attach <a>, <b>, <c> (lined up in flow order, the first staying put); set <name>.process_time with when/then lines between |, such as when class = Frame then 30s | otherwise default | default 20s (default the Station's own time, kept as it is when left out; syntax kind process_time_rules); set <name>.path in the short form, such as 4, arc 1.5 90, transition 1 to 2, helix 1.2 2 rise 3, 2 rise 0.5 (negative angles, radii and turns go right); derive <class> as <name>; class rename <a> to <b>; class duplicate <a> as <b>; class remove <a> (with what depends on it); make class <name> from <instance>; add failure <profile> to <a>[, <b>…] availability <95%> repair <2:00> [between exponential|constant|erlang <k>] [on working time] or add failure <profile> to <a> every <8h> repair <2:00> [on working time] (a constant repair time; the time between failures exponential unless between gives its shape, its mean following from the availability, or every gives it whole with its mean in place of the availability; on simulation time unless it says on working or on processing time; each instance gets its own copy, with a stream of its own, and one inheriting its class's profiles gets a copy of them first, said in notes); remove failure <profile> from <a>[, <b>…]; rename failure <profile> of <a>[, <b>…] to <name> (a profile's name in quotes if it has spaces); set <table>[<column>, <row>] <value> (a cell, or with [#2] a list's value; null empties it), and set <name>.process_time <table>[this, mu.class] to read one. Names are matched exactly, or by a part only one name holds, ignoring case, and attributes by part of their name, such as proc for process_time. A command that can't apply refuses the line naming it by place, such as 3rd command. goto, speed, seed, open and validate are for the window: use start_run, read_model or validate_model instead. An agent needs its claim, as for the change operations.";
    const EFFECT: Effect = Effect::Destructive;
    const CHANGES_MODELS: bool = true;
    type Input = RunCommandsInput;
    type Output = RunCommandsOutput;

    fn run(catalogue: &Catalogue, input: RunCommandsInput) -> Result<RunCommandsOutput, OperationError> {
        let given = crate::drafts::one_of(catalogue, "commands", input.commands.clone(), input.file.as_deref(), |text| Ok(commands_of_draft(&text)))?;
        let commands = given.value.clone();
        let ran = run_line(catalogue, input, &commands)?;
        given.written();
        Ok(ran)
    }
}

/// A draft's commands as one line: its lines joined by `;`, blank lines left out.
fn commands_of_draft(text: &str) -> String {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("; ")
}

/// `run_commands` on the line `commands`.
fn run_line(catalogue: &Catalogue, input: RunCommandsInput, commands: &str) -> Result<RunCommandsOutput, OperationError> {
    let (_, text) = read_file(catalogue, &input.path)?;
    // A file with problems is read as far as it can be (spec issue 353).
    let model = crate::edit::start_of(catalogue, &input.path, &text, "run_commands")?.read;
    let macros = crate::macros::Held::open(catalogue)?.macros.iter().map(|r#macro| (r#macro.name.clone(), r#macro.commands.clone())).collect();
    let context = Context { selected: input.selected, at: input.at.map(|[x, y]| (x, y)), macros };
    let planned = match parse(commands, &model, &context).map_err(OperationError::invalid_input)? {
        Parsed::Changes(planned) => planned,
        Parsed::Macro(command) => {
            match command {
                MacroCommand::Save { name, commands } => {
                    crate::macros::save(catalogue, &name, commands, None)?;
                }
                MacroCommand::Remove { name } => crate::macros::remove(catalogue, &name)?,
                MacroCommand::Keep { name } if catalogue.source().is_user() => {
                    crate::macros::keep(catalogue, Some(&name), None, None)?;
                }
                MacroCommand::Keep { .. } => return Err(OperationError::invalid_input("keeping a macro is the user's own: ask the user to keep it")),
            }
            let problems = crate::libraries::load(catalogue, Some(&input.path), &text).err().map_or(0, |problems| problems.len());
            return Ok(RunCommandsOutput { path: input.path, file_hash: crate::edit::hash(&text), commands: 1, placed: Vec::new(), notes: Vec::new(), also_removed: Default::default(), not_renamed: Vec::new(), valid: problems == 0, problems, next: None, cant_be_undone: None });
        }
        Parsed::Sequence(_) => {
            return Err(OperationError::invalid_input("that macro also holds commands for the window, such as goto: run its model changes alone, or the macro in the window"));
        }
        Parsed::Window(command) => {
            let instead = match command {
                WindowCommand::GoTo(_) | WindowCommand::Speed(_) | WindowCommand::Seed(_) => "start_run, which runs a model to a length with a seed",
                WindowCommand::Open(_) => "read_model",
                WindowCommand::Validate => "validate_model",
            };
            return Err(OperationError::invalid_input(format!("that command is for the window: use {instead} instead")));
        }
    };
    // Which command each change came from, to name it in a refusal.
    let mut from_command = Vec::new();
    let mut changes = Vec::new();
    for (place, command) in planned.iter().enumerate() {
        for change in &command.changes {
            from_command.push(place);
            changes.push(serde_json::from_value::<Change>(change.clone()).expect("the parser writes changes the change core reads"));
        }
    }
    // The history words the line as it was typed, macros filled in.
    let wording = crate::edit::shortened(&planned.iter().map(|command| command.command.as_str()).collect::<Vec<_>>().join("; "), changes.len());
    // Saved whatever problems it leaves, as the change operations are, but in the window
    // (spec issue 353, PR E4); each change labelled as a batch's, which `name_commands` reads.
    let labelled = changes.into_iter().enumerate().map(|(place, change)| (format!("changes/{place} ({})", change.kind()), change)).collect();
    let target = crate::edit::ChangeTarget { path: &input.path, expected_hash: input.expected_hash.as_deref(), operation: "run_commands" };
    let edited = crate::edit::change_file(catalogue, target, labelled, Some(wording), catalogue.change_rule(), false).map_err(|mut error| {
        error.message = name_commands(&error.message, &from_command, &planned);
        for problem in &mut error.problems {
            if let Some(change) = &problem.change {
                problem.change = Some(name_commands(change, &from_command, &planned));
            }
        }
        error
    })?;
    let run = macros_run(commands);
    if !run.is_empty() {
        crate::macros::Held::open(catalogue)?.ran(&run);
    }
    Ok(RunCommandsOutput {
        path: input.path,
        file_hash: edited.file_hash,
        commands: planned.len(),
        placed: planned.iter().filter_map(|command| command.placed.clone()).collect(),
        notes: planned.iter().flat_map(|command| command.notes.clone()).collect(),
        also_removed: edited.also,
        not_renamed: edited.not_renamed.into_iter().map(Into::into).collect(),
        valid: edited.problems.is_empty(),
        problems: edited.problems.len(),
        next: edited.next,
        cant_be_undone: edited.cant_be_undone,
    })
}

/// A refusal of a batch with each `changes/n (kind)` named by the command it came from.
fn name_commands(message: &str, from_command: &[usize], planned: &[Planned]) -> String {
    let mut named = String::new();
    let mut rest = message;
    while let Some(at) = rest.find("changes/") {
        named.push_str(&rest[..at]);
        let after = &rest[at + "changes/".len()..];
        let digits = after.chars().take_while(char::is_ascii_digit).count();
        let place = after[..digits].parse::<usize>().ok().and_then(|change| from_command.get(change).copied());
        let tail = &after[digits..];
        // Drop the change's kind in brackets, since the command says what it was.
        let tail = tail.strip_prefix(" (").and_then(|tail| tail.split_once(')').map(|(_, tail)| tail)).unwrap_or(tail);
        match place {
            Some(place) => named.push_str(&format!("{} command ({})", ordinal(place + 1), shown(&planned[place].command))),
            None => named.push_str("changes/"),
        }
        rest = tail;
    }
    named.push_str(rest);
    named
}

/// The changes a line of commands makes of `model`, for changes that are never saved,
/// such as an experiment's variants: macros aren't expanded, and window and macro commands are
/// refused.
pub(crate) fn changes_of(line: &str, model: &Model) -> Result<Vec<Change>, String> {
    match parse(line, model, &Context::default())? {
        Parsed::Changes(planned) => Ok(planned
            .iter()
            .flat_map(|command| command.changes.iter())
            .map(|change| serde_json::from_value::<Change>(change.clone()).expect("the parser writes changes the change core reads"))
            .collect()),
        Parsed::Window(_) => Err("goto, speed, seed, open and validate are for the window".to_string()),
        Parsed::Macro(_) | Parsed::Sequence(_) => Err("macros can't be saved, removed or run here: write their commands out".to_string()),
    }
}
