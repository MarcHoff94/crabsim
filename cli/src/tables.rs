//! Operation outputs as tables for people: what agents read as JSON.

use serde_json::Value;

/// Rows under headers, each column as wide as its widest cell, numbers to the right.
pub fn table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|header| header.chars().count()).collect();
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let numeric: Vec<bool> = (0..headers.len())
        .map(|column| !rows.is_empty() && rows.iter().all(|row| row.get(column).is_none_or(|cell| cell.is_empty() || looks_numeric(cell))))
        .collect();
    let line = |cells: Vec<&str>| {
        let padded: Vec<String> = cells
            .iter()
            .enumerate()
            .map(|(column, cell)| if numeric[column] { format!("{cell:>w$}", w = widths[column]) } else { format!("{cell:<w$}", w = widths[column]) })
            .collect();
        padded.join("  ").trim_end().to_string() + "\n"
    };
    let mut text = line(headers.to_vec());
    for row in rows {
        text += &line(row.iter().map(String::as_str).collect());
    }
    text
}

fn looks_numeric(cell: &str) -> bool {
    cell.trim_end_matches(" %").trim_end_matches(" s").parse::<f64>().is_ok()
}

/// A JSON value as a cell.
fn cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A query's result as a table.
pub fn query(result: &Value) -> String {
    let headers: Vec<&str> = result["columns"].as_array().into_iter().flatten().map(|column| column.as_str().unwrap_or_default()).collect();
    let rows: Vec<Vec<String>> =
        result["rows"].as_array().into_iter().flatten().map(|row| row.as_array().into_iter().flatten().map(cell).collect()).collect();
    let mut text = table(&headers, &rows);
    text += &format!("{} row{}", rows.len(), if rows.len() == 1 { "" } else { "s" });
    if result["truncated"] == true {
        text += ", stopped at the cap: narrow the query or aggregate";
    }
    text + "\n"
}

/// A figure's amount as people read it: shares as percentages, times as they are.
fn amount(statistic: &str, value: &Value) -> String {
    match value {
        Value::Number(number) => {
            let x = number.as_f64().unwrap_or_default();
            if statistic.ends_with("_share") || statistic == "availability" {
                format!("{:.1} %", x * 100.0)
            } else if statistic.ends_with("_s") {
                crabsim::time::format_time_exact(crabsim::SimTime::from_secs_f64(x))
            } else {
                // Results come rounded to 4 significant digits already.
                format!("{x}")
            }
        }
        other => cell(other),
    }
}

/// A run's results, as `run_results` gives them: its settings, its observations, then each
/// object's figures.
pub fn results(results: &Value) -> String {
    let label = results["label"].as_str().map_or(String::new(), |label| format!(" \"{label}\""));
    let mut text = format!(
        "{}{label}: {}, seed {}, {} observation{} of {} after a warm-up of {}, {}\n",
        cell(&results["run"]),
        cell(&results["model"]),
        cell(&results["seed"]),
        results["observations"],
        if results["observations"] == 1 { "" } else { "s" },
        cell(&results["length"]),
        cell(&results["warm_up"]),
        cell(&results["state"]),
    );
    text += &format!(
        "Started {} by {}, finished {}, crabsim {} ({}), model SHA-256 {}\n\n",
        cell(&results["started"]),
        cell(&results["agent"]),
        if results["finished"].is_null() { "not yet".to_string() } else { cell(&results["finished"]) },
        cell(&results["crabsim_version"]),
        cell(&results["crabsim_build"]),
        cell(&results["model_hash"]).chars().take(12).collect::<String>(),
    );
    let failed = results["failed_observations"].as_array().map_or(0, Vec::len);
    let ended = results["observation_runs"].as_array().map_or_else(|| "".to_string(), |runs| format!("{} of ", runs.len()));
    text += &format!(
        "{ended}{} observations ended, {}: {} events and {:.3} s of wall time between them\n",
        results["observations"],
        if failed == 0 { "none failed".to_string() } else { format!("{failed} failed") },
        results["events"],
        results["wall_time_s"].as_f64().unwrap_or_default(),
    );
    // Every observation when asked for, otherwise those that failed.
    let shown = if results["observation_runs"].is_array() { &results["observation_runs"] } else { &results["failed_observations"] };
    let observations: Vec<Vec<String>> = shown
        .as_array()
        .into_iter()
        .flatten()
        .map(|observation| {
            let error = match (&observation["error"], &observation["error_time"]) {
                (Value::String(error), Value::String(time)) => format!("at {time}: {error}"),
                _ => String::new(),
            };
            vec![
                cell(&observation["observation"]),
                cell(&observation["seed"]),
                cell(&observation["events"]),
                format!("{:.3} s", observation["wall_time_s"].as_f64().unwrap_or_default()),
                error,
            ]
        })
        .collect();
    if !observations.is_empty() {
        text += &table(&["Observation", "Seed", "Events", "Wall time", "Error"], &observations);
    }
    for object in results["objects"].as_array().into_iter().flatten() {
        let why: Vec<String> = object["why"].as_array().into_iter().flatten().map(|why| cell(why).replace('_', " ")).collect();
        text += &format!("\n{} ({}, {}): {}\n", cell(&object["name"]), cell(&object["class"]), cell(&object["built_in_class"]), why.join(", "));
        let mut rows = Vec::new();
        for statistic in crabsim_catalogue::STATISTICS {
            let key = statistic;
            let Some(figure) = object["figures"].get(key) else { continue };
            // A run of one observation gives each figure's value alone.
            if figure.is_number() {
                rows.push(vec![key.to_string(), amount(key, figure), String::new(), amount(key, figure), amount(key, figure)]);
                continue;
            }
            let interval = match figure["ci95"].as_array() {
                Some(bounds) => format!("{} to {}", amount(key, &bounds[0]), amount(key, &bounds[1])),
                None => String::new(),
            };
            rows.push(vec![key.to_string(), amount(key, &figure["mean"]), interval, amount(key, &figure["min"]), amount(key, &figure["max"])]);
        }
        text += &table(&["Statistic", "Mean", "95% interval", "Min", "Max"], &rows);
    }
    text += &files(results);
    if results["expectations"].is_array() {
        text += "\n";
        text += &expectations(&results["expectations"]);
    }
    text
}

/// The CSV files the run's code read and wrote (ADR 0047), as `run_results` gives them.
fn files(results: &Value) -> String {
    let mut text = String::new();
    for read in results["files_read"].as_array().into_iter().flatten() {
        let why_not = read["why_not"].as_str().map_or(String::new(), |why| format!(", but {why}"));
        let changed = if read["changed_since"] == true { ", which has changed since" } else { "" };
        let kept = if read["kept"] == true { " as the crabsim file kept it, not the file beside it" } else { "" };
        text += &format!("Its code read {}{kept}{why_not}{changed}\n", cell(&read["file"]));
    }
    for written in results["files_written"].as_array().into_iter().flatten() {
        let file = cell(&written["file"]);
        if written["itself"] == true {
            text += &format!("Its first observation wrote {file}\n");
        }
        if let Some(count) = written["observations"].as_u64().filter(|count| *count > 0) {
            text += &format!("{count} observation{} wrote {file}, each its own in {}\n", if count == 1 { "" } else { "s" }, cell(&results["files_folder"]));
        }
        for failed in written["failed"].as_array().into_iter().flatten() {
            text += &format!("Observation {}'s {file}: {}\n", failed["observation"], cell(&failed["why"]));
        }
    }
    if let Some(more) = results["more_files"].as_u64() {
        text += &format!("{more} more files are in the results store's files_read and files_written\n");
    }
    if text.is_empty() { text } else { format!("\n{text}") }
}

/// What `list_unseen` gives, each text whole, without anything a terminal would take as more than
/// words, since it is someone else's.
pub fn unseen(waiting: &Value) -> String {
    let plain = |value: &Value| value.as_str().unwrap_or_default().chars().filter(|c| *c == '\n' || !c.is_control()).collect::<String>();
    let mut text = String::new();
    for waits in waiting["texts"].as_array().into_iter().flatten() {
        let kind = match waits["kind"].as_str() {
            Some("guidance") => "Guidance for agents",
            Some("skill") => "A skill for agents",
            Some("profile") => "An agent profile",
            _ => "A file beside the texts for agents",
        };
        text += &format!("{kind}: {}\n", plain(&waits["name"]).replace('\n', " "));
        for starts in waits["starts"].as_array().into_iter().flatten() {
            text += &format!("  starts on this computer: {}\n", plain(starts).replace('\n', " "));
        }
        for file in waits["files"].as_array().into_iter().flatten() {
            text += &format!("  {} ({} bytes)\n", plain(&file["file"]).replace('\n', " "), file["size"]);
            match file["text"].is_string() {
                true => text.extend(plain(&file["text"]).lines().map(|line| format!("  | {line}\n"))),
                false => text += "  | not shown: it is no text, or a very long one\n",
            }
        }
        text.push('\n');
    }
    let code = &waiting["code"];
    if code.is_object() {
        let files: Vec<String> = code["files"].as_array().into_iter().flatten().map(|file| plain(file).replace('\n', " ")).collect();
        text += &format!("Code that may read and write CSV files in {}: {}\n\n", plain(&code["folder"]), files.join(", "));
    }
    match text.is_empty() {
        true => "Nothing in it waits for your yes.\n".to_string(),
        false => text + "Agents get the texts, and code uses the CSV files, only once you say yes with --allow texts,code\n",
    }
}

/// Each expectation's verdict, as `run_results` gives them: what it reached, and why or what next.
pub fn expectations(expectations: &Value) -> String {
    let mut rows = Vec::new();
    for expectation in expectations.as_array().into_iter().flatten() {
        let reached = match (&expectation["met"], &expectation["extreme"], &expectation["mean"]) {
            (Value::String(met), _, _) => format!("{met} met"),
            (_, Value::String(extreme), _) => extreme.clone(),
            (_, _, Value::String(mean)) => mean.clone(),
            _ => String::new(),
        };
        let interval = match expectation["ci95"].as_array() {
            Some(bounds) => format!("{} to {}", cell(&bounds[0]), cell(&bounds[1])),
            None => String::new(),
        };
        let mut notes = Vec::new();
        for subject in expectation["subjects"].as_array().into_iter().flatten().filter(|subject| subject["verdict"] != "met") {
            let value = [&subject["mean"], &subject["extreme"], &subject["why"]].into_iter().find(|value| value.is_string()).map(cell).unwrap_or_default();
            notes.push(format!("{} {}: {value}", cell(&subject["name"]), cell(&subject["verdict"]).replace('_', " ")));
        }
        let violation = &expectation["violation"];
        if violation.is_object() {
            // For which MUs an object takes, the MU's class and step say what was wrong with it.
            let which = if violation["class"].is_string() { format!(" (class {}, step {})", cell(&violation["class"]), cell(&violation["step"])) } else { String::new() };
            notes.push(format!("first broken at {} by MU {}{which} in {}, observation {}", cell(&violation["time"]), cell(&violation["mu"]), cell(&violation["object"]), cell(&violation["observation"])));
        }
        notes.extend([&expectation["why"], &expectation["advice"]].into_iter().filter(|value| value.is_string()).map(cell));
        rows.push(vec![cell(&expectation["id"]), cell(&expectation["verdict"]).replace('_', " "), cell(&expectation["text"]), reached, interval, notes.join("; ")]);
    }
    let mut text = String::from("Expectations\n");
    text += &table(&["Id", "Verdict", "Expectation", "Reached", "95% interval", "Notes"], &rows);
    text
}

/// The vocabulary of figures, as `list_figures` gives it.
pub fn figures(figures: &Value) -> String {
    let rows: Vec<Vec<String>> = figures["figures"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|figure| {
            let list = |key: &str| figure[key].as_array().into_iter().flatten().map(cell).collect::<Vec<_>>().join(", ");
            vec![cell(&figure["name"]), cell(&figure["unit"]), list("of"), list("scopes"), cell(&figure["meaning"])]
        })
        .collect();
    table(&["Figure", "Unit", "Of", "Scopes", "Meaning"], &rows)
}

/// The form of a kind of line or value, its examples with their meanings, and its rules.
pub fn syntax(syntax: &Value) -> String {
    let mut text = format!("{}\n\n{}\n\nExamples\n", cell(&syntax["what"]), cell(&syntax["form"]));
    for example in syntax["examples"].as_array().into_iter().flatten() {
        text += &format!("  {}\n      {}\n", cell(&example["text"]), cell(&example["means"]));
    }
    text += "\nRules\n";
    for note in syntax["notes"].as_array().into_iter().flatten() {
        text += &format!("- {}\n", cell(note));
    }
    text
}

/// What `run_commands` did.
pub fn ran(edited: &Value) -> String {
    let count = edited["commands"].as_u64().unwrap_or_default();
    let mut text = format!("{count} command{} applied to {}, now SHA-256 {}\n", if count == 1 { "" } else { "s" }, cell(&edited["path"]), cell(&edited["file_hash"]));
    if edited["valid"] == false {
        let problems = edited["problems"].as_u64().unwrap_or_default();
        text += &format!("It has {problems} problem{}: crabsim validate lists them\n", if problems == 1 { "" } else { "s" });
    }
    for note in edited["notes"].as_array().into_iter().flatten() {
        text += &format!("{}\n", cell(note));
    }
    let also = &edited["also_removed"];
    for (what, key) in [("instances", "instances"), ("classes", "classes")] {
        let names: Vec<String> = also[key].as_array().into_iter().flatten().map(cell).collect();
        if !names.is_empty() {
            text += &format!("Also removed the {what} {}\n", names.join(", "));
        }
    }
    let connections: Vec<String> = also["connections"].as_array().into_iter().flatten().map(|c| format!("{} -> {}", cell(&c["from"]), cell(&c["to"]))).collect();
    if !connections.is_empty() {
        text += &format!("Also removed the connections {}\n", connections.join(", "));
    }
    text
}

/// What `get_attributes` gives, as a table.
pub fn attributes(name: &str, got: &Value) -> String {
    let chain: Vec<String> = got["chain"].as_array().into_iter().flatten().map(cell).collect();
    let mut text = format!("{name} ({})\n", chain.join(", "));
    if got["changed_outside"] == true {
        text += "The file was changed outside crabsim, or crabsim never saved it: crabsim adopt it before changing it\n";
    }
    let rows: Vec<Vec<String>> = got["attributes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|attribute| {
            let from = match attribute["from"].as_str().unwrap_or_default() {
                "class" => format!("class {}", cell(&attribute["class"])),
                "built_in" => "built in".to_string(),
                "not_set" => "not set".to_string(),
                other => other.to_string(),
            };
            let value = attribute.get("value").map_or(String::new(), |value| match value {
                Value::String(text) => text.clone(),
                other => other.to_string(),
            });
            vec![cell(&attribute["attribute"]), value, from, cell(&attribute["type"])]
        })
        .collect();
    text += &table(&["Attribute", "Value", "From", "Type"], &rows);
    for (field, what) in [("successors", "Successors, by exit"), ("predecessors", "Predecessors, by entrance")] {
        if let Some(list) = got[field].as_array() {
            let names: Vec<String> = list.iter().map(cell).collect();
            text += &format!("{what}: {}\n", if names.is_empty() { "none".to_string() } else { names.join(", ") });
        }
    }
    text
}

/// What `adopt_model` did.
pub fn adopted(adopted: &Value) -> String {
    let mut text = format!("{} adopted as it is, SHA-256 {}\n", cell(&adopted["path"]), cell(&adopted["file_hash"]));
    let problems = adopted["problems"].as_array().map_or(0, Vec::len);
    if problems > 0 {
        text += &format!("It has {problems} problem{}: crabsim validate it, or write it again\n", if problems == 1 { "" } else { "s" });
    }
    text
}

/// A model file's change history, newest first.
pub fn history(history: &Value) -> String {
    let entries = history["entries"].as_array().map_or(&[][..], Vec::as_slice);
    if entries.is_empty() {
        return format!("{} has no change history yet.\n", cell(&history["path"]));
    }
    let rows: Vec<Vec<String>> = entries
        .iter()
        .map(|entry| vec![cell(&entry["at"]), cell(&entry["author"]), if entry["undone"] == true { "undone".to_string() } else { String::new() }, cell(&entry["what"])])
        .collect();
    let mut text = table(&["When", "Who", "", "What"], &rows);
    if history["more"] == true {
        text += "There are older changes: give --limit to see more\n";
    }
    text
}

/// What `undo_model` or `redo_model` did, its entries under `field`.
pub fn stepped(stepped: &Value, field: &str, done: &str) -> String {
    let mut text = String::new();
    for entry in stepped[field].as_array().into_iter().flatten() {
        text += &format!("{done}: {} ({}, {})\n", cell(&entry["what"]), cell(&entry["author"]), cell(&entry["at"]));
    }
    text + &format!("{} is now SHA-256 {}\n", cell(&stepped["path"]), cell(&stepped["file_hash"]))
}

/// The changes `steps` steps of undo would reverse that the user didn't make: an agent's, or a
/// change from outside crabsim. One line each, empty if there are none.
pub fn undo_asks(history: &Value, steps: usize) -> String {
    let mut text = String::new();
    let mut groups = Vec::new();
    for entry in history["entries"].as_array().into_iter().flatten().filter(|entry| entry["undone"] != true) {
        if !groups.contains(&&entry["group"]) {
            if groups.len() == steps {
                break;
            }
            groups.push(&entry["group"]);
        }
        if entry["yours"] != true || entry["kind"] == "adopted" {
            text += &format!("  {} ({}, {})\n", cell(&entry["what"]), cell(&entry["author"]), cell(&entry["at"]));
        }
    }
    text
}

/// Who holds each model file: the user, or an agent's claim with its goal and what it's doing,
/// and the blocked agents.
pub fn editors(editors: &Value) -> String {
    let mut rows = Vec::new();
    for file in editors["files"].as_array().into_iter().flatten() {
        let path = cell(&file["path"]);
        if file["user_since"].is_string() {
            rows.push(vec![path.clone(), "the user".to_string(), String::new(), String::new(), String::new(), cell(&file["user_since"])]);
        }
        let claim = &file["claim"];
        if claim.is_object() {
            let who = if claim["paused"] == true { format!("{} (paused)", cell(&claim["agent"])) } else { cell(&claim["agent"]) };
            rows.push(vec![path.clone(), who, cell(&claim["client"]), cell(&claim["goal"]), cell(&claim["doing"]), cell(&claim["since"])]);
        }
    }
    let mut text = if rows.is_empty() { "Nobody holds any model file.
".to_string() } else { table(&["File", "Who", "Harness", "Goal", "Doing", "Since"], &rows) };
    let blocked: Vec<String> = editors["blocked"].as_array().into_iter().flatten().map(|agent| format!("{} ({})", cell(&agent["agent"]), cell(&agent["client"]))).collect();
    if !blocked.is_empty() {
        text += &format!("Blocked: {}
", blocked.join(", "));
    }
    text
}

/// What `compare_runs` gives, as a table per object.
pub fn compared(compared: &Value) -> String {
    let side = |side: &Value| {
        let label = side["label"].as_str().map_or(String::new(), |label| format!(" \"{label}\""));
        format!("{}{label}", cell(&side["run"]))
    };
    let pairing = match compared["pairing"].as_str() {
        Some("paired") => "paired".to_string(),
        _ => format!("not paired, because {}", cell(&compared["why_unpaired"])),
    };
    let mut text = format!("{} minus {}: {pairing}\n", side(&compared["b"]), side(&compared["a"]));
    for warning in compared["warnings"].as_array().into_iter().flatten() {
        text += &format!("Warning: {}\n", cell(warning));
    }
    for dropped in compared["dropped"].as_array().into_iter().flatten() {
        text += &format!("Left out: {}\n", cell(&dropped["reason"]));
    }
    for object in compared["objects"].as_array().into_iter().flatten() {
        let common = object.get("why_not_common").map_or(String::new(), |why| format!(" (no common random numbers: {})", cell(why)));
        text += &format!("\n{}{common}\n", cell(&object["name"]));
        let mut rows = Vec::new();
        for statistic in crabsim_catalogue::STATISTICS {
            let Some(figure) = object["figures"].get(statistic) else { continue };
            let interval = match figure["ci95"].as_array() {
                Some(bounds) => format!("{} to {}", amount(statistic, &bounds[0]), amount(statistic, &bounds[1])),
                None => String::new(),
            };
            let relative = figure["relative"].as_f64().map_or(String::new(), |share| format!("{:+.1} %", share * 100.0));
            rows.push(vec![
                statistic.to_string(),
                amount(statistic, &figure["a"]),
                amount(statistic, &figure["b"]),
                amount(statistic, &figure["difference"]),
                interval,
                relative,
                if figure["clear"] == true { "yes".to_string() } else { "no".to_string() },
                cell(&figure["method"]),
            ]);
        }
        text += &table(&["Statistic", "a", "b", "Difference", "95% interval", "Relative", "Clear", "Method"], &rows);
    }
    let unchanged: Vec<String> = compared["unchanged"].as_array().into_iter().flatten().map(cell).collect();
    if !unchanged.is_empty() {
        text += &format!("\nUnchanged in every observation: {}\n", unchanged.join(", "));
    }
    for (which, key) in [("a", "only_in_a"), ("b", "only_in_b")] {
        let names: Vec<String> = compared[key].as_array().into_iter().flatten().map(cell).collect();
        if !names.is_empty() {
            text += &format!("\nOnly in {which}'s model: {}\n", names.join(", "));
        }
    }
    text
}

/// `count` and a noun, made plural unless there is one.
fn counted(count: u64, noun: &str) -> String {
    let plural = if noun.ends_with('s') { format!("{noun}es") } else { format!("{noun}s") };
    format!("{count} {}", if count == 1 { noun } else { &plural })
}

/// A list of names with its full count, such as "Sources (12): A, B, and 10 more".
fn listed(what: &str, list: &Value, none: &str) -> String {
    let count = list["count"].as_u64().unwrap_or_default();
    if count == 0 {
        return format!("{none}\n");
    }
    let names: Vec<String> = list["names"].as_array().into_iter().flatten().map(cell).collect();
    let more = count.saturating_sub(names.len() as u64);
    let more = if more > 0 { format!(", and {more} more") } else { String::new() };
    format!("{what} ({count}): {}{more}\n", names.join(", "))
}

/// What `describe_model` gives.
pub fn described(described: &Value) -> String {
    let mut text = String::new();
    if let Some(description) = described["description"].as_str() {
        text += &format!("{description}\n");
    }
    let problems = described["problems"]["count"].as_u64().unwrap_or_default();
    text += &format!(
        "{}, {}\n\n",
        counted(described["instances"].as_u64().unwrap_or_default(), "instance"),
        if problems == 0 { "valid".to_string() } else { format!("with {}", counted(problems, "problem")) }
    );
    let rows: Vec<Vec<String>> = described["classes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|class| vec![cell(&class["class"]), cell(&class["built_in_class"]), cell(&class["instances"])])
        .collect();
    text += &table(&["Class", "Built-in class", "Instances"], &rows);
    if let Some(more) = described["more_classes"].as_u64() {
        text += &format!("and {} more\n", counted(more, "class"));
    }
    text += "\n";
    text += &listed("Sources", &described["sources"], "No Sources");
    text += &listed("Drains", &described["drains"], "No Drains");
    for (what, key, width) in [("Branch points", "branch_points", "successor"), ("Merge points", "merge_points", "predecessor")] {
        let points = &described[key];
        let count = points["count"].as_u64().unwrap_or_default();
        if count == 0 {
            text += &format!("No {}\n", what.to_lowercase());
            continue;
        }
        let widest: Vec<String> = points["widest"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|point| format!("{} ({})", cell(&point["name"]), counted(point[format!("{width}s")].as_u64().unwrap_or_default(), width)))
            .collect();
        let more = count.saturating_sub(widest.len() as u64);
        let more = if more > 0 { format!(", and {more} more") } else { String::new() };
        text += &format!("{what} ({count}), widest first: {}{more}\n", widest.join(", "));
    }
    text += "\n";
    for flow in described["flows"].as_array().into_iter().flatten() {
        let source = cell(&flow["source"]);
        let drains = flow["drains"].as_array().map_or(&[][..], Vec::as_slice);
        if drains.is_empty() {
            text += &format!("{source} reaches no Drain\n");
        }
        for reach in drains {
            let fewest = reach["fewest_objects"].as_u64().unwrap_or_default();
            let past = match reach["most_objects"].as_u64() {
                Some(most) if most == fewest => counted(most, "object"),
                Some(most) => format!("{fewest} to {most} objects"),
                None => format!("at least {}, through a loop", counted(fewest, "object")),
            };
            text += &format!("{source} reaches {} past {past}\n", cell(&reach["drain"]));
        }
        if let Some(more) = flow["more_drains"].as_u64() {
            text += &format!("{source} reaches {} more\n", counted(more, "Drain"));
        }
    }
    let sources = described["sources"]["count"].as_u64().unwrap_or_default();
    let shown = described["flows"].as_array().map_or(0, Vec::len) as u64;
    if sources > shown {
        text += &format!("and the flows of {} more\n", counted(sources - shown, "Source"));
    }
    text += "\n";
    let loops = &described["loops"];
    match loops["count"].as_u64().unwrap_or_default() {
        0 => text += "No loops\n",
        count => {
            text += &format!("Loops ({count}):\n");
            for example in loops["examples"].as_array().into_iter().flatten() {
                let cycle: Vec<String> = example["cycle"].as_array().into_iter().flatten().map(cell).collect();
                let length = example["cycle_length"].as_u64().unwrap_or_default();
                let round = if cycle.len() as u64 == length { format!(" -> {}", cycle[0]) } else { " -> ...".to_string() };
                text += &format!("  {}{round}, in a group of {}\n", cycle.join(" -> "), counted(example["objects"].as_u64().unwrap_or_default(), "object"));
            }
        }
    }
    text += &listed("Unreachable", &described["unreachable"], "Nothing is unreachable");
    text += &listed("Dead ends", &described["dead_ends"], "No dead ends");
    if problems == 0 {
        text += "No problems\n";
    } else {
        text += &format!("\n{}:\n", counted(problems, "problem"));
        for problem in described["problems"]["first"].as_array().into_iter().flatten() {
            let pointer = problem["pointer"].as_str().filter(|pointer| !pointer.is_empty()).unwrap_or("/");
            let name = problem["name"].as_str().map_or(String::new(), |name| format!(" \"{name}\""));
            text += &format!("  {pointer}{name}: {}\n", cell(&problem["message"]));
        }
        let shown = described["problems"]["first"].as_array().map_or(0, Vec::len) as u64;
        if problems > shown {
            text += &format!("  and {} more: crabsim validate gives them all\n", problems - shown);
        }
    }
    text
}

/// Instances with their classes, and a distance when they have one.
fn instances(list: &Value) -> String {
    let with_distance = list.as_array().is_some_and(|list| list.iter().any(|node| node.get("distance").is_some()));
    let rows: Vec<Vec<String>> = list
        .as_array()
        .into_iter()
        .flatten()
        .map(|node| {
            let mut row = vec![cell(&node["name"]), cell(&node["class"]), cell(&node["built_in_class"])];
            if with_distance {
                row.insert(0, cell(&node["distance"]));
            }
            row
        })
        .collect();
    if rows.is_empty() {
        return "none\n".to_string();
    }
    if with_distance { table(&["Distance", "Name", "Class", "Built-in class"], &rows) } else { table(&["Name", "Class", "Built-in class"], &rows) }
}

/// "N instances", and that the list stops short when it does.
fn total(answer: &Value, shown: &str) -> String {
    let count = answer["count"].as_u64().unwrap_or_default();
    let cut = if answer["truncated"] == true { format!(", the first {} shown", answer[shown].as_array().map_or(0, Vec::len)) } else { String::new() };
    format!("{}{cut}\n", counted(count, "instance"))
}

/// What `query_model` answers, by its kind.
pub fn answer(answer: &Value) -> String {
    let path = |path: &Value| path.as_array().into_iter().flatten().map(cell).collect::<Vec<_>>().join(" -> ");
    match answer["kind"].as_str().unwrap_or_default() {
        "neighbours" => {
            let name = cell(&answer["name"]);
            format!(
                "Predecessors of {name}:\n{}\nSuccessors of {name}, in the order tried:\n{}",
                instances(&answer["predecessors"]),
                instances(&answer["successors"])
            )
        }
        kind @ ("upstream" | "downstream") => {
            let within = answer["steps"].as_u64().map_or(String::new(), |steps| format!(", within {}", counted(steps, "step")));
            let what = if kind == "upstream" { "Upstream" } else { "Downstream" };
            format!("{what} of {}{within}:\n{}{}", cell(&answer["name"]), instances(&answer["instances"]), total(answer, "instances"))
        }
        "paths" => {
            let (from, to) = (cell(&answer["from"]), cell(&answer["to"]));
            if answer["shortest"].is_null() {
                return format!("No route from {from} to {to}\n");
            }
            let count = answer["count"].as_u64().unwrap_or_default();
            let more = if answer["more"] == true { "More than " } else { "" };
            // For one MU class, and the steps only the run decides.
            let mut class = String::new();
            if let Some(name) = answer["mu_class"].as_str() {
                class += &format!("For {name} MUs, as the rules decide\n");
            }
            for step in answer["depends_on_run"].as_array().into_iter().flatten() {
                let lines: Vec<String> = step["lines"].as_array().into_iter().flatten().map(cell).collect();
                class += &format!("{} -> {} only when the run lets {} hold\n", cell(&step["from"]), cell(&step["to"]), lines.join("; "));
            }
            if let Some(weighted) = answer.get("weighted") {
                let first = if weighted["order"] == "largest" { "largest" } else { "smallest" };
                let mut text = format!("By {}, {first} total first:\n", cell(&weighted["by"]));
                for route in weighted["routes"].as_array().into_iter().flatten() {
                    text += &format!("  {:>10}  {}\n", cell(&route["total"]), path(&route["instances"]));
                }
                let weightless: Vec<String> = weighted["weightless"].as_array().into_iter().flatten().map(cell).collect();
                if !weightless.is_empty() {
                    text += &format!("Weighing 0, without the value: {}\n", weightless.join(", "));
                }
                if weighted["exact"] == false {
                    text += "Loops on the way stopped the search before every route was tried, so a heavier route may exist\n";
                }
                text += &format!("{more}{} from {from} to {to}\n", counted(count, "path"));
                return text + &class;
            }
            let mut text = format!("Shortest: {}\n", path(&answer["shortest"]));
            let others = answer["others"].as_array().map_or(&[][..], Vec::as_slice);
            if !others.is_empty() {
                text += "Others, shortest first:\n";
                for other in others {
                    text += &format!("  {}\n", path(other));
                }
            }
            text += &format!("{more}{} from {from} to {to}\n", counted(count, "path"));
            text + &class
        }
        "subgraph_around" => {
            let steps = answer["steps"].as_u64().unwrap_or_default();
            let mut text = format!("Within {} of {}, either way:\n", counted(steps, "step"), cell(&answer["name"]));
            text += &instances(&answer["nodes"]);
            if answer["truncated"] == true {
                text += "and more, left out: give fewer steps\n";
            }
            text += "Connections between them:\n";
            for edge in answer["edges"].as_array().into_iter().flatten() {
                text += &format!("  {} -> {}, exit {}, entrance {}", cell(&edge["from"]), cell(&edge["to"]), edge["exit"], edge["entrance"]);
                if let Some(description) = edge["description"].as_str() {
                    text += &format!(": {description}");
                }
                text.push('\n');
            }
            text
        }
        "find_instances" => {
            let rows: Vec<Vec<String>> = answer["instances"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|found| {
                    let values: Vec<String> = found["values"].as_object().into_iter().flatten().map(|(key, value)| format!("{key} = {}", cell(value))).collect();
                    vec![cell(&found["name"]), cell(&found["class"]), cell(&found["built_in_class"]), values.join("; ")]
                })
                .collect();
            let found = if rows.is_empty() { String::new() } else { table(&["Name", "Class", "Built-in class", "Values"], &rows) };
            found + &total(answer, "instances")
        }
        "distribution" => {
            let name = cell(&answer["name"]);
            if answer["strategy"] == "round_robin" {
                let successors: Vec<String> = answer["successors"].as_array().into_iter().flatten().map(|successor| cell(&successor["name"])).collect();
                return format!("{name} takes its successors round robin, in turn: {}\n", successors.join(", "));
            }
            let weighted = &answer["weighted"]["weighted"];
            let first = if weighted["order"] == "largest" { "largest" } else { "smallest" };
            let what = if weighted["rank"] == "successor" { "its own" } else { "its best route onward to a Drain" };
            let mut text = format!("{name} ranks its successors by {what}, {} {first} first:\n", cell(&weighted["by"]));
            let rows: Vec<Vec<String>> = answer["successors"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|successor| {
                    let total = if successor["total"].is_null() { "no route".to_string() } else { cell(&successor["total"]) };
                    vec![cell(&successor["place"]), cell(&successor["name"]), cell(&successor["exit"]), total]
                })
                .collect();
            text += &table(&["place", "successor", "exit", "total"], &rows);
            text += "Those sharing a place take MUs in turn.\n";
            text
        }
        "class_tree" => {
            let mut text = String::new();
            for class in answer["classes"].as_array().into_iter().flatten() {
                let indent = "  ".repeat(class["depth"].as_u64().unwrap_or_default() as usize);
                let kind = class["parent"].as_str().map_or("built in".to_string(), |parent| format!("derived from {parent}"));
                let sets: Vec<String> = class["sets"].as_object().into_iter().flatten().map(|(key, value)| format!("{key} = {}", cell(value))).collect();
                let sets = if sets.is_empty() { String::new() } else { format!(", sets {}", sets.join("; ")) };
                text += &format!(
                    "{indent}{} ({kind}){sets}: {} of its own, {} in all\n",
                    cell(&class["name"]),
                    counted(class["instances_direct"].as_u64().unwrap_or_default(), "instance"),
                    class["instances_total"].as_u64().unwrap_or_default()
                );
                if let Some(names) = class["instances"].as_array().filter(|names| !names.is_empty()) {
                    text += &format!("{indent}  {}\n", names.iter().map(cell).collect::<Vec<_>>().join(", "));
                }
            }
            if answer["truncated"] == true {
                text += "Instance names stop at 1,000: ask about one class with --class\n";
            }
            text
        }
        other => format!("{other}: {answer}\n"),
    }
}

/// A size as people read it.
pub fn size(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.1} KB", bytes as f64 / 1e3),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

/// What `export_model` wrote.
/// `validate_model`'s answer: problems, then warnings.
pub fn validated(validated: &Value) -> String {
    let list = |what: &str, items: &Value| {
        let items = items.as_array().map_or(&[][..], Vec::as_slice);
        let mut text = format!("{}\n", if items.is_empty() { format!("No {what}s") } else { format!("{}:", counted(items.len() as u64, what)) });
        for item in items {
            let pointer = item["pointer"].as_str().filter(|pointer| !pointer.is_empty()).unwrap_or("/");
            let name = item["name"].as_str().map_or(String::new(), |name| format!(" \"{name}\""));
            text += &format!("  {pointer}{name}: {}\n", cell(&item["message"]));
        }
        text
    };
    let mut text = list("problem", &validated["problems"]);
    if validated["valid"] == true {
        text += &list("warning", &validated["warnings"]);
    }
    text
}

pub fn exported(exported: &Value) -> String {
    let mut text = String::new();
    for file in exported["files"].as_array().into_iter().flatten() {
        text += &format!("Wrote {} ({})\n", cell(&file["path"]), size(file["bytes"].as_u64().unwrap_or_default()));
    }
    text += &format!(
        "{}, {} and {}, as {}\n",
        counted(exported["instances"].as_u64().unwrap_or_default(), "instance"),
        counted(exported["classes"].as_u64().unwrap_or_default(), "class"),
        counted(exported["connections"].as_u64().unwrap_or_default(), "connection"),
        cell(&exported["format"])
    );
    text
}

/// The catalogue's operations, a line each: name, effect and the first sentence of what it does.
pub fn operations(operations: &[crabsim_catalogue::OperationInfo]) -> String {
    let rows: Vec<Vec<String>> = operations
        .iter()
        .map(|operation| {
            let first = operation.description.split(". ").next().unwrap_or(operation.description).trim_end_matches('.');
            let effect = serde_json::to_value(operation.effect).ok().as_ref().map(cell).unwrap_or_default().replace('_', " ");
            let user = if operation.user_only { " (user only)" } else { "" };
            vec![operation.name.to_string(), format!("{effect}{user}"), format!("{first}.")]
        })
        .collect();
    let mut text = table(&["Operation", "Effect", "What it does"], &rows);
    text += "\n`crabsim operations <name>` gives one in full, with its input and output schemas, and `crabsim call --models <folder> [--agent <name>] <name> '<json>'` runs it.\n";
    text
}

/// What waits to be saved, as `get_saving` gives it, such as `3 changes and 1 run since ...`.
pub fn unsaved(unsaved: &Value) -> Option<String> {
    let unsaved: crabsim_catalogue::Unsaved = serde_json::from_value(unsaved.clone()).ok()?;
    Some(format!("{} since {}", unsaved.count(), unsaved.since))
}

/// Where a model stands, as `get_status` gives it.
pub fn status(status: &Value) -> String {
    let mut text = format!("{}: {}\n", cell(&status["path"]), cell(&status["summary"]));
    for scenario in status["scenarios"].as_array().into_iter().flatten() {
        text += &format!("  {}: {}\n", cell(&scenario["name"]), cell(&scenario["summary"]));
        for problem in scenario["problems"].as_array().into_iter().flatten() {
            text += &format!("    {}\n", cell(&problem["message"]));
        }
    }
    let requests: Vec<Vec<String>> = status["requests"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|request| {
            let state = match request["waiting_for"].as_str() {
                Some(whom) => format!("waiting for the {whom}"),
                None => cell(&request["state"]).replace('_', " "),
            };
            let lines: Vec<String> = match request["state"].as_str() {
                Some("waiting" | "declined") => request["drafts"].as_array().into_iter().flatten().map(|draft| cell(&draft["id"])).chain(request["removes"].as_array().into_iter().flatten().map(|id| format!("-{}", cell(id))))
                    .chain(request["scenarios"].as_array().into_iter().flatten().map(|proposal| cell(&proposal["scenario"]["name"])))
                    .chain(request["removes_scenarios"].as_array().into_iter().flatten().map(|name| format!("-{}", cell(name))))
                    .collect(),
                _ => request["lines"].as_array().into_iter().flatten().map(cell).collect(),
            };
            let origin = match request["words"].as_str() {
                Some(words) => format!("\"{words}\""),
                None => format!("its agent's own: {}", cell(&request["reason"])),
            };
            let said = match request["restatement"].as_str() {
                Some(restatement) => format!("{origin}: {restatement}"),
                None => origin,
            };
            let latest = request["thread"].as_array().and_then(|thread| thread.last()).map(|said| {
                let answer = said["answer"].as_str().map(|answer| answer.replace('_', " "));
                match (answer, said["comment"].as_str()) {
                    (Some(answer), Some(comment)) => format!("{} said {answer}: {comment}", cell(&said["by"])),
                    (Some(answer), None) => format!("{} said {answer}", cell(&said["by"])),
                    (None, comment) => format!("{}: {}", cell(&said["by"]), comment.unwrap_or_default()),
                }
            });
            vec![cell(&request["id"]), state, lines.join(", "), said, latest.unwrap_or_default()]
        })
        .collect();
    if !requests.is_empty() {
        text += "\nRequests\n";
        text += &table(&["Id", "State", "Lines and scenarios", "Words and restatement", "Latest said"], &requests);
    }
    // A row for each scenario a line counts in, the line's own cells on the first alone.
    let line = |expectation: &Value, request: String| -> Vec<Vec<String>> {
        // A layout rule counts in no scenario: one row, judged on the model as it is.
        let rule = &expectation["layout_rule"];
        if rule.is_object() {
            let verdict = expectation["verdict"].as_str().unwrap_or("unchecked").replace('_', " ");
            return vec![vec![cell(&expectation["id"]), request, cell(&expectation["text"]), "layout rule".to_string(), verdict, cell(&rule["found"]), cell(&rule["why"])]];
        }
        let judged = expectation["scenarios"].as_array().cloned().unwrap_or_default();
        judged
            .iter()
            .enumerate()
            .map(|(place, judged)| {
                let verdict = match (judged["verdict"].as_str(), judged["current"] == true) {
                    (None, _) if judged["proposed"] == true => "runs once accepted".to_string(),
                    (None, _) => "unchecked".to_string(),
                    (Some(verdict), true) => verdict.replace('_', " "),
                    (Some(verdict), false) => format!("{} before a change", verdict.replace('_', " ")),
                };
                let notes: Vec<String> = [&judged["cannot_be_met"], &judged["note"]].into_iter().filter(|value| value.is_string()).map(cell).collect();
                let own = |text: String| if place == 0 { text } else { String::new() };
                vec![own(cell(&expectation["id"])), own(request.clone()), own(cell(&expectation["text"])), cell(&judged["scenario"]), verdict, cell(&judged["found"]), notes.join("; ")]
            })
            .collect()
    };
    let expectations: Vec<Vec<String>> = status["expectations"].as_array().into_iter().flatten().flat_map(|expectation| line(expectation, expectation["request"].as_str().map_or_else(|| "yours".to_string(), str::to_string))).collect();
    if !expectations.is_empty() {
        text += "\nAgreed\n";
        text += &table(&["Id", "Request", "Expectation", "Scenario", "Verdict", "Found", "Notes"], &expectations);
    }
    let drafts: Vec<Vec<String>> = status["requests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|request| request["state"] == "waiting")
        .flat_map(|request| {
            request["drafts"].as_array().into_iter().flatten().flat_map(move |draft| {
                let of = match draft["replaces"].as_str() {
                    Some(out) => format!("{}, replacing {out}", cell(&request["id"])),
                    None => cell(&request["id"]),
                };
                line(draft, of)
            })
        })
        .collect();
    if !drafts.is_empty() {
        text += "\nDrafts\n";
        text += &table(&["Id", "Request", "Expectation", "Scenario", "Verdict", "Found", "Notes"], &drafts);
    }
    let proposed: Vec<Vec<String>> = status["requests"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|request| request["state"] == "waiting")
        .flat_map(|request| {
            request["scenarios"].as_array().into_iter().flatten().map(move |proposal| {
                let of = match proposal["replaces"].as_str() {
                    Some(out) => format!("{}, replacing {out}", cell(&request["id"])),
                    None => cell(&request["id"]),
                };
                vec![cell(&proposal["scenario"]["name"]), of, crabsim_catalogue::scenario_words(&proposal["scenario"])]
            })
        })
        .collect();
    if !proposed.is_empty() {
        text += "\nProposed scenarios\n";
        text += &table(&["Scenario", "Request", "How it runs"], &proposed);
    }
    text += &format!("\nNext: {}\n", cell(&status["next"]));
    text
}

/// How a run's user code performed, apart from the engine (spec issue 156): each hook function at
/// each object, slowest first, and the code's share of the wall time.
pub fn code_performance(functions: &[Value], share: f64) -> String {
    let mut functions: Vec<&Value> = functions.iter().collect();
    functions.sort_by(|a, b| b["wall_time_s"].as_f64().unwrap_or(0.0).total_cmp(&a["wall_time_s"].as_f64().unwrap_or(0.0)));
    let rows: Vec<Vec<String>> = functions
        .iter()
        .map(|function| {
            vec![
                function["function"].as_str().unwrap_or_default().to_string(),
                function["object"].as_str().unwrap_or("-").to_string(),
                function["calls"].to_string(),
                function["fuel"].to_string(),
                format!("{:.6}", function["wall_time_s"].as_f64().unwrap_or(0.0)),
                format!("{:.2}", function["mean_call_us"].as_f64().unwrap_or(0.0)),
            ]
        })
        .collect();
    format!(
        "\nCode, {:.1}% of the wall time\n{}",
        share * 100.0,
        table(&["Function", "Object", "Calls", "Fuel", "Wall time (s)", "Per call (µs)"], &rows)
    )
}

/// What came of making the crabsim file at `file` of a folder.
pub fn made_from_folder(made: &crabsim_catalogue::FromFolder, file: &std::path::Path) -> String {
    let mut text = format!(
        "Made {} with {} and {}, {}. The folder is as it was. Commands work on the file with --file.\n",
        file.display(),
        counted(made.models.len() as u64, "model"),
        counted(made.runs as u64, "run"),
        size(made.bytes)
    );
    if !made.csv_files.is_empty() {
        text += &format!("CSV files are read from beside the crabsim file, so copy those your models need there: {}.\n", some_of(&made.csv_files));
    }
    if !made.left.is_empty() {
        text += &format!("Left in the folder, as no part of a project: {}.\n", some_of(&made.left));
    }
    made.notes.iter().for_each(|note| text += &format!("{note}\n"));
    text
}

/// The first few of `names`, and how many more there are.
fn some_of(names: &[String]) -> String {
    const NAMED: usize = 5;
    let more = names.len().saturating_sub(NAMED);
    let named = names.iter().take(NAMED).map(String::as_str).collect::<Vec<_>>().join(", ");
    if more == 0 { named } else { format!("{named} and {more} more") }
}

/// What a copy written to `to` for someone else holds.
pub fn shared(copy: &Value, to: &std::path::Path) -> String {
    let names = |list: &Value| -> Vec<String> { list.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() };
    let (runs, code) = (names(&copy["runs"]), names(&copy["readable_code"]));
    let results = if runs.is_empty() { "without results".to_string() } else { format!("with the results of {}", some_of(&runs)) };
    let mut text = format!("Wrote {}, {}, {results} and without the undo history.\n", to.display(), size(copy["bytes"].as_u64().unwrap_or(0)));
    if !code.is_empty() {
        text += &format!("Whoever gets it can read the code in {}.\n", some_of(&code));
    }
    text
}

/// How large a crabsim file is, by part and by run.
pub fn sizes(sizes: &Value) -> String {
    let bytes = |value: &Value| size(value.as_u64().unwrap_or(0));
    let parts = [("Models, code, libraries, layouts", "models"), ("Drawings", "drawings"), ("CSV files last read", "csv"), ("Results", "results"), ("Undo history", "history"), ("Unused", "free")];
    let mut rows: Vec<Vec<String>> = parts.iter().map(|(name, part)| vec![name.to_string(), bytes(&sizes["parts"][part])]).collect();
    rows.push(vec!["All".to_string(), bytes(&sizes["bytes"])]);
    let mut text = table(&["Part", "Size"], &rows);
    let runs: Vec<Vec<String>> = sizes["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|run| {
            let is = |key: &str| run[key] == true;
            let note = if is("latest_check") { "latest check" } else if is("old") { "old" } else { "" };
            vec![cell(&run["run"]), run["label"].as_str().unwrap_or("").to_string(), cell(&run["model"]), run["scenario"].as_str().unwrap_or("").to_string(), cell(&run["state"]), bytes(&run["bytes"]), note.to_string()]
        })
        .collect();
    if !runs.is_empty() {
        text += "\n";
        text += &table(&["Run", "Label", "Model", "Scenario", "State", "Size", ""], &runs);
        text += "\n`crabsim make-smaller` deletes old runs with --old-runs, others with --forget, the undo history with --history.\n";
    }
    text
}

/// What making a crabsim file smaller did.
pub fn made_smaller(done: &Value, history: bool) -> String {
    let forgotten = done["forgotten"].as_array().map_or(0, Vec::len) as u64;
    let deleted = match (forgotten, history) {
        (0, false) => String::new(),
        (0, true) => "Deleted the undo history. ".to_string(),
        (runs, false) => format!("Deleted {}. ", counted(runs, "run")),
        (runs, true) => format!("Deleted {} and the undo history. ", counted(runs, "run")),
    };
    let bytes = |key: &str| size(done[key].as_u64().unwrap_or(0));
    format!("{deleted}The file was {} and is {}.\n", bytes("bytes_before"), bytes("bytes"))
}

/// Which folder a crabsim file is written to at each save.
pub fn readable_folder(now: &Value) -> String {
    let Some(folder) = now["folder"].as_str() else { return "This crabsim file has no readable folder.\n".to_string() };
    let mut text = format!("Each save is written to {folder}, {} so far.\n", counted(now["files"].as_u64().unwrap_or(0), "file"));
    if let Some(problem) = now["problem"].as_str() {
        text += &format!("Not all of the last one is: {problem}.\n");
    }
    text
}
