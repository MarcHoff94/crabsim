//! `crabsim debug`: debugging user code at the terminal (spec issue 156, PRs 3c-1 and 3c-2), over
//! the catalogue's debug operations, one key and Enter a command.

use crabsim_catalogue::{Catalogue, OperationError};
use serde_json::{json, Value};
use std::io::{BufRead, Write};

pub const HELP: &str = "\
  c, Enter   continue to the next stop (Enter repeats the last c, s or i)
  s          step: at a line, to the next line; before a call, into its first line, or to the
             next call when its module has no debug information
  i          step into: as s, and into the functions a line calls
  b SPEC ... set breakpoints and run on: each `key=value,...` with function, object, hook (on_entry,
             on_exit, distribution, process_time, on_change, timer), on_change (an observer's row by its
             attribute, `object=F03,on_change=failed`), call (the nth) and after (a time), or a line
             of code: `line=12`, `file=src/lib.rs,line=12`, `module=routing,line=12`, or `lib.rs:12`;
             `b` alone is every call, `b none` runs to the end
  o NAME ... show these instances at every stop too (`o` alone: none)
  t [FUNCTION] [JSON]  call another function, or with other values, at the stop, on a copy
  q          quit
  ?          this list";

/// A breakpoint as typed, such as `object=Fork,hook=distribution,call=3`, or a bare name: a
/// function if it has a dot, else an instance.
pub fn breakpoint(typed: &str) -> Result<Value, OperationError> {
    let mut breakpoint = json!({});
    // `src/lib.rs:12`, a file's line.
    if let Some((file, line)) = typed.rsplit_once(':')
        && let Ok(line) = line.trim().parse::<u32>()
        && !typed.contains('=')
    {
        return Ok(json!({ "file": file.trim(), "line": line }));
    }
    for part in typed.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        let (key, value) = match part.split_once('=') {
            Some((key, value)) => (key.trim(), value.trim()),
            None if part.contains('.') => ("function", part),
            None => ("object", part),
        };
        let value = match key {
            "call" | "line" => json!(value.parse::<u64>().map_err(|_| OperationError::invalid_input(format!("`{key}` is a number, not `{value}`")))?),
            "function" | "object" | "hook" | "attribute" | "after" | "file" | "module" => json!(value),
            // `on_change=failed`, an observer's row on `failed`.
            "on_change" => {
                breakpoint["hook"] = json!("on_change");
                breakpoint["attribute"] = json!(value);
                continue;
            }
            other => return Err(OperationError::invalid_input(format!("a breakpoint has function, object, hook, on_change (a row's attribute), call and after, or line, file and module, not `{other}`"))),
        };
        breakpoint[key] = value;
    }
    Ok(breakpoint)
}

/// Runs the debugger on `start`, debug_start's input, reading commands from `input`.
pub fn run(catalogue: &Catalogue, start: Value, input: impl BufRead, out: &mut impl Write) -> Result<bool, OperationError> {
    let stop = catalogue.call("debug_start", start)?;
    show(out, &stop);
    let mut objects: Vec<String> = Vec::new();
    let mut last = "c".to_string();
    let _ = writeln!(out, "Type ? for the commands.");
    let _ = write!(out, "> ");
    let _ = out.flush();
    for line in input.lines() {
        let Ok(line) = line else { break };
        let line = if line.trim().is_empty() { last.clone() } else { line.trim().to_string() };
        let (command, rest) = line.split_once(' ').map_or((line.as_str(), ""), |(command, rest)| (command, rest.trim()));
        let answer = match command {
            "c" | "continue" => {
                last = "c".to_string();
                catalogue.call("debug_continue", json!({ "objects": objects })).map(|stop| show(out, &stop))
            }
            "s" | "step" => {
                last = "s".to_string();
                catalogue.call("debug_step", json!({ "objects": objects })).map(|stop| show(out, &stop))
            }
            "i" | "into" => {
                last = "i".to_string();
                catalogue.call("debug_step", json!({ "into": true, "objects": objects })).map(|stop| show(out, &stop))
            }
            "b" | "break" => {
                let breakpoints: Result<Vec<Value>, _> = match rest {
                    "" => Ok(vec![json!({})]),
                    "none" => Ok(Vec::new()),
                    specs => specs.split_whitespace().map(breakpoint).collect(),
                };
                breakpoints.and_then(|breakpoints| {
                    last = "c".to_string();
                    catalogue.call("debug_continue", json!({ "breakpoints": breakpoints, "objects": objects })).map(|stop| show(out, &stop))
                })
            }
            "o" | "objects" => {
                objects = rest.split(',').map(str::trim).filter(|name| !name.is_empty()).map(str::to_string).collect();
                let _ = writeln!(out, "Shown at every stop: {}", if objects.is_empty() { "the call's object and neighbours".to_string() } else { objects.join(", ") });
                Ok(())
            }
            "t" | "try" => {
                let (function, with) = match rest.find('{') {
                    Some(at) => (rest[..at].trim(), Some(&rest[at..])),
                    None => (rest, None),
                };
                let mut input = json!({});
                if !function.is_empty() {
                    input["function"] = json!(function);
                }
                let with = with.map(serde_json::from_str::<Value>).transpose().map_err(|error| OperationError::invalid_input(format!("the values aren't JSON: {error}")));
                with.and_then(|with| {
                    if let Some(with) = with {
                        input["with"] = with;
                    }
                    catalogue.call("debug_try", input).map(|outcome| show_outcome(out, &outcome, "tried"))
                })
            }
            "q" | "quit" => break,
            "?" | "help" => {
                let _ = writeln!(out, "{HELP}");
                Ok(())
            }
            other => {
                let _ = writeln!(out, "`{other}` isn't a command. Type ? for the commands.");
                Ok(())
            }
        };
        if let Err(error) = answer {
            let _ = writeln!(out, "{}", error.message);
        }
        let _ = write!(out, "> ");
        let _ = out.flush();
    }
    let _ = catalogue.call("debug_stop", json!({}));
    let _ = writeln!(out);
    Ok(true)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// A stop, as the terminal shows it.
pub fn show(out: &mut impl Write, stop: &Value) {
    let _ = writeln!(out);
    if let Some(ended) = stop["ended"].as_str() {
        let _ = writeln!(out, "{}  ended: {ended}", text(&stop["time"]));
    }
    let call = &stop["call"];
    let at_line = &stop["line"];
    if call.is_object() {
        let how = if at_line.is_object() { format!("stopped in {} at {}:{}", text(&call["function"]), text(&at_line["module"]), text(&at_line["at"])) } else { format!("stopped before {}", text(&call["function"])) };
        let mut said = format!("{}  {how} ({})", text(&stop["time"]), text(&call["hook"]));
        if let Some(object) = call["object"].as_str() {
            said += &format!(" at {object}");
        }
        if let Some(at) = call["at"].as_str() {
            said += &format!(", {at}");
        }
        if let Some(to) = call["to"].as_str() {
            said += &format!(", to {to}");
        }
        let _ = writeln!(out, "{said}");
        if call["mu"].is_object() {
            let mu = &call["mu"];
            let step = mu["step"].as_str().map(|step| format!(", next {step}")).unwrap_or_default();
            let _ = writeln!(out, "  MU {} of {}{step}", mu["id"], text(&mu["class"]));
        }
        if let Some(data) = call["data"].as_u64() {
            let _ = writeln!(out, "  timer data {data}");
        }
        let changed = &call["changed"];
        if changed.is_object() {
            let _ = writeln!(out, "  {} changed from {} to {}", text(&changed["attribute"]), text(&changed["old"]), text(&changed["new"]));
        }
    }
    if at_line.is_object() {
        for line in at_line["source"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "  {}", text(line));
        }
        for (at, frame) in at_line["stack"].as_array().into_iter().flatten().enumerate() {
            let _ = writeln!(out, "  {} {}", if at == 0 { "in" } else { "  " }, text(frame));
        }
        for variable in at_line["variables"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "    {}", text(variable));
        }
    }
    for object in stop["objects"].as_array().into_iter().flatten() {
        let mus: Vec<String> = object["mus"].as_array().into_iter().flatten().map(ToString::to_string).collect();
        let held = object["holds"].as_u64().unwrap_or_default();
        let mut said = format!("  {:<12} {:<24} {:<10} {held} MUs", text(&object["role"]), text(&object["name"]), text(&object["state"]));
        if !mus.is_empty() {
            said += &format!(" ({}{})", mus.join(", "), if held as usize > mus.len() { ", …" } else { "" });
        }
        if let Some(left) = object["work_left"].as_str() {
            said += &format!(", {left} left");
        }
        let _ = writeln!(out, "{said}");
    }
    for line in stop["log"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "  log: {}", text(line));
    }
    if stop["outcome"].is_object() {
        show_outcome(out, &stop["outcome"], "will");
    }
    for note in stop["notes"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "  note: {}", text(note));
    }
}

fn show_outcome(out: &mut impl Write, outcome: &Value, how: &str) {
    let _ = writeln!(out, "  {how} {}: {} fuel, {:.3} ms", text(&outcome["function"]), outcome["fuel"], outcome["wall_ms"].as_f64().unwrap_or_default());
    if let Some(answer) = outcome["answer"].as_str() {
        let _ = writeln!(out, "    answer {answer}");
    }
    for (key, label) in [("read", "read"), ("actions", "does"), ("log", "logs")] {
        for line in outcome[key].as_array().into_iter().flatten() {
            let _ = writeln!(out, "    {label} {}", text(line));
        }
    }
    if let Some(error) = outcome["error"].as_str() {
        let _ = writeln!(out, "    fails: {error}");
    }
}
