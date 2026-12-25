//! crabsim's operations in crabsim's words, for the chat's tool call lines and permission cards,
//! such as "Changed line.json: connect Split > Mill 2" (ADR 0031). A call of a change operation,
//! and an `edit_model` batch in a conversation recorded before them, is worded in the command
//! language, as the change history words it (spec issue 353, PR E4).

use serde_json::Value;

/// The longest a line shows of what a call does, all of it shown when the line is expanded.
const LINE_LENGTH: usize = 160;

fn text<'a>(input: &'a Value, key: &str) -> &'a str {
    input[key].as_str().unwrap_or("?")
}

/// What an operation does to its input, as an order and as done, such as ("Read where line.json
/// stands", "Read where line.json stands") or ("Change line.json", "Changed line.json").
fn phrases(operation: &str, input: &Value) -> (String, String) {
    let path = text(input, "path");
    let run = text(input, "run");
    let same = |phrase: String| (phrase.clone(), phrase);
    if crabsim_catalogue::change_operations().contains(&operation) {
        return (format!("Change {path}"), format!("Changed {path}"));
    }
    match operation {
        "edit_model" | "run_commands" => (format!("Change {path}"), format!("Changed {path}")),
        "set_layout" => (format!("Change {path}"), format!("Changed {path}")),
        "write_model" => (format!("Write {path}"), format!("Wrote {path}")),
        "copy_model" => (format!("Copy {} to {}", text(input, "from"), text(input, "to")), format!("Copied {} to {}", text(input, "from"), text(input, "to"))),
        "delete_model" => (format!("Delete {path}"), format!("Deleted {path}")),
        "adopt_model" => (format!("Adopt {path} as it is"), format!("Adopted {path} as it is")),
        "claim_model" => (format!("Claim {path}: {}", text(input, "goal")), format!("Claimed {path}: {}", text(input, "goal"))),
        "release_model" => (format!("Release {path}"), format!("Released {path}")),
        "undo_model" => (format!("Undo the latest change to {path}"), format!("Undid the latest change to {path}")),
        "redo_model" => (format!("Redo a change to {path}"), format!("Redid a change to {path}")),
        "start_run" => (format!("Start a run of {}", text(input, "model")), format!("Started a run of {}", text(input, "model"))),
        "run_scenarios" => {
            let names: Vec<&str> = input["names"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let which = if names.is_empty() { "its scenarios".to_string() } else { names.join(", ") };
            (format!("Check {path} in {which}"), format!("Checked {path} in {which}"))
        }
        "cancel_run" => (format!("Cancel {run}"), format!("Cancelled {run}")),
        "label_run" => (format!("Label {run}"), format!("Labelled {run}")),
        "forget_run" => (format!("Forget {run}"), format!("Forgot {run}")),
        "write_rows" => (format!("Write {}'s rows to {}", text(input, "table"), text(input, "file")), format!("Wrote {}'s rows to {}", text(input, "table"), text(input, "file"))),
        "export_model" => (format!("Export {path}"), format!("Exported {path}")),
        "save_macro" => (format!("Save the macro {}", text(input, "name")), format!("Saved the macro {}", text(input, "name"))),
        "remove_macro" => (format!("Remove the macro {}", text(input, "name")), format!("Removed the macro {}", text(input, "name"))),
        // Only reads, but it can take minutes, so the line says while it runs that it waits.
        "wait_for_answer" => (format!("Wait for your answer to the requests in {path}"), format!("Waited for your answer to the requests in {path}")),
        "get_status" => same(format!("Read where {path} stands")),
        "read_model" => same(format!("Read {path}")),
        "describe_model" => same(format!("Summed up {path}")),
        "query_model" => same(format!("Asked about {path}'s structure")),
        "get_attributes" => {
            let target = input["target"].as_object().and_then(|target| target.values().next()).and_then(Value::as_str).unwrap_or("?");
            same(format!("Read {target}'s values in {path}"))
        }
        "get_rows" => same(format!("Read {}'s rows in {}", input["table"].as_str().unwrap_or("a table"), input["run"].as_str().unwrap_or(path))),
        "validate_model" => same(format!("Validated {}", input["path"].as_str().unwrap_or("a model"))),
        "get_layouts" => same(match input["path"].as_str() {
            Some(path) => format!("Read {path}"),
            None => "Read the layouts".to_string(),
        }),
        "read_drawing" => same(match ["walls", "pillars", "keep_clear"].iter().any(|part| input[part].as_array().is_some_and(|layers| !layers.is_empty())) {
            true => format!("Looked for the hall in the drawing of {path}"),
            false => format!("Read the drawing of {path}"),
        }),
        "draw_model" => same(match input["around"].as_array().filter(|around| !around.is_empty()) {
            Some(around) => format!("Looked at {path} around {}", around.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
            None => format!("Looked at {path} from above"),
        }),
        "list_models" => same("Listed the models".to_string()),
        "model_file_format" => same(match input["topic"].as_str() {
            Some(topic) => format!("Read the model file format on {}", topic.replace('_', " ")),
            None => "Read the model file format".to_string(),
        }),
        "list_figures" => same("Read the figures crabsim measures".to_string()),
        "syntax" => {
            let what = match input["kind"].as_str().unwrap_or_default() {
                "expectation" => "an expectation",
                "entering_mu" => "a limit on each entering MU",
                "distribution_rules" => "distribution rules",
                "process_time_rules" => "a process time by MU",
                "failures" => "failures",
                "work_plan" => "a work plan",
                "time" => "a time",
                "on_change" => "an observer",
                "scenario" => "a scenario",
                "types" => "values of each type",
                "hall" => "a layout's hall",
                _ => "a line",
            };
            same(format!("Read how to write {what}"))
        }
        "get_editors" => same("Read who holds the models".to_string()),
        "get_history" => same(format!("Read {path}'s change history")),
        "run_status" => same(format!("Read how {run} stands")),
        "run_results" => same(format!("Read {run}'s results")),
        "find_bottleneck" => same(format!("Found {run}'s bottleneck")),
        "experiment_table" => same(format!("Read the table of experiment {run}")),
        "get_decisions" => {
            let about = match (input["mu"].as_u64(), input["object"].as_str()) {
                (Some(mu), _) => format!("MU {mu}'s decisions"),
                (None, Some(object)) => format!("{object}'s decisions"),
                (None, None) => "the decisions".to_string(),
            };
            same(format!("Read {about} in {run}"))
        }
        "get_performance" => same(format!("Read how fast {run} ran")),
        "debug_start" => match input["path"].as_str() {
            Some(path) => same(format!("Started debugging {path}'s code")),
            None => same(format!("Started debugging the code of {run}")),
        },
        "debug_continue" => same("Ran the debugged run on to its next stop".to_string()),
        "debug_step" => same("Stepped the debugged run on".to_string()),
        "debug_try" => same(format!("Tried {} at the stop", input["function"].as_str().unwrap_or("other values"))),
        "debug_stop" => same("Stopped debugging".to_string()),
        "get_library" => match input["class"].as_str() {
            Some(class) => same(format!("Read {class} in library {} of {path}", text(input, "library"))),
            None => same(format!("Read library {} of {path}", text(input, "library"))),
        },
        "list_libraries" => same("Listed the installed libraries".to_string()),
        "get_code" => match (input["module"].as_str(), input["file"].as_str()) {
            (Some(module), Some(file)) => same(format!("Read {module}'s {file}")),
            (Some(module), None) => same(format!("Read code module {module}")),
            _ => same("Read the code modules".to_string()),
        },
        "write_code" => same(format!("Wrote {}'s {}", text(input, "module"), text(input, "file"))),
        "edit_code" => same(format!("Changed {}'s {}", text(input, "module"), text(input, "file"))),
        "undo_code" => {
            let way = if input["redo"].as_bool() == Some(true) { "Redid" } else { "Undid" };
            same(format!("{way} a change to {}'s {}", text(input, "module"), text(input, "file")))
        }
        "adopt_code" => same(format!("Adopted {}'s {} as changed outside crabsim", text(input, "module"), text(input, "file"))),
        "build_code" => match input["module"].as_str() {
            Some(module) => same(format!("Built {module} for {}", text(input, "path"))),
            None => same(format!("Built {}'s code", text(input, "path"))),
        },
        "compare_runs" => same(format!("Compared {} with {}", text(input, "a"), text(input, "b"))),
        "query_results" => same("Queried the results store".to_string()),
        "list_macros" => same("Read the macros".to_string()),
        other => same(format!("crabsim: {}", other.replace('_', " "))),
    }
}

/// An `edit_model` batch's changes, in a conversation recorded before crabsim's change operations
/// took its place, one line each, in the command language as those operations word them.
pub fn changes(input: &Value) -> Vec<String> {
    input["changes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|change| {
            crabsim_catalogue::recorded_call(change)
                .and_then(|(operation, call)| crabsim_catalogue::word_call(operation, &call))
                .map(|lines| lines.join("; "))
                .unwrap_or_else(|| format!("{} (not a change crabsim knows)", change["change"].as_str().unwrap_or("?")))
        })
        .collect()
}

/// What a change operation does, after its phrase: its changes, an `edit_model` batch's and
/// `run_commands`' line.
fn what(operation: &str, input: &Value) -> Option<String> {
    match operation {
        "edit_model" => Some(changes(input).join("; ")).filter(|changes| !changes.is_empty()),
        "run_commands" => input["commands"].as_str().map(str::to_string),
        "set_layout" => crabsim_catalogue::word_layout_call(input).map(|changes| changes.join("; ")),
        operation => crabsim_catalogue::word_call(operation, input).map(|changes| changes.join("; ")).filter(|changes| !changes.is_empty()),
    }
}

fn short(text: String) -> String {
    if text.chars().count() <= LINE_LENGTH { text } else { format!("{}…", text.chars().take(LINE_LENGTH).collect::<String>()) }
}

/// A tool call's line for one of crabsim's operations: as an order while it waits or runs, as
/// done once it has, and saying it didn't when it failed.
pub fn line(operation: &str, input: &Value, done: Option<bool>) -> String {
    let (order, past) = phrases(operation, input);
    let phrase = match done {
        Some(true) => past,
        Some(false) => format!("Didn't: {}", lower_first(&order)),
        None => order,
    };
    short(match what(operation, input) {
        Some(what) => format!("{phrase}: {what}"),
        None => phrase,
    })
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// A permission card's title for one of crabsim's changing operations, such as "Change line.json?".
pub fn asking(operation: &str, input: &Value) -> String {
    format!("{}?", phrases(operation, input).0)
}

/// What a permission card lists under its title: a change operation's changes one a line, as
/// an `edit_model` batch's, `run_commands`' line, or the other operations' input, a field a line.
pub fn details(operation: &str, input: &Value) -> Vec<String> {
    match operation {
        "edit_model" => changes(input),
        "run_commands" => input["commands"].as_str().map(|line| vec![line.to_string()]).unwrap_or_default(),
        "set_layout" => crabsim_catalogue::word_layout_call(input).unwrap_or_else(|| fields(input)),
        operation => crabsim_catalogue::word_call(operation, input).unwrap_or_else(|| fields(input)),
    }
}

/// An input's fields, one a line, such as "goal: a faster line".
pub fn fields(input: &Value) -> Vec<String> {
    match input.as_object() {
        Some(fields) => fields.iter().map(|(key, value)| short(format!("{key}: {}", value.as_str().map_or_else(|| value.to_string(), str::to_string)))).collect(),
        None if input.is_null() => Vec::new(),
        None => vec![short(input.to_string())],
    }
}
