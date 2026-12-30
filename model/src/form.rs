//! The fixed form of a file: the order of its keys at every level and of its connections, in one
//! place. `read` takes the fields it knows from here, and `write` saves through it, so a valid
//! model's save and a file with problems (ADR 0041) come out in the same order. Only the order
//! changes: every value stays as it is, readable or not.

use serde_json::{Map, Value};
use std::collections::HashMap;

pub(crate) const TOP_LEVEL: [&str; 16] = ["$schema", "format_version", "description", "layout", "enums", "classes", "folders", "instances", "connections", "hooks", "libraries", "stages", "scenarios", "texts_replaced", "requests", "expectations"];
/// A library file's fields (ADR 0040, spec issue 339, PR M2).
pub(crate) const LIBRARY_TOP_LEVEL: [&str; 13] = ["$schema", "format_version", "name", "version", "id", "description", "crabsim", "libraries", "enums", "folders", "classes", "code", "moves"];
/// A layout file's fields (ADR 0046).
pub(crate) const LAYOUT_TOP_LEVEL: [&str; 5] = ["$schema", "layout_version", "description", "drawings", "hall"];
pub(crate) const DRAWING: [&str; 8] = ["file", "unit", "scale", "base_point", "position", "rotation_degrees", "strength", "layers_off"];
/// A layout's hall, its pillars and the areas kept clear in it.
pub(crate) const HALL: [&str; 5] = ["outline", "wall_height", "pillars", "keep_clear", "clearance"];
pub(crate) const PILLARS: [&str; 6] = ["size", "at", "every", "from", "to", "height"];
pub(crate) const KEEP_CLEAR: [&str; 3] = ["name", "area", "up_to"];
/// The layout a model stands in.
pub(crate) const LAYOUT_USE: [&str; 3] = ["name", "position", "rotation_degrees"];
/// A point seen from above.
pub(crate) const POINT: [&str; 2] = ["x", "y"];
pub(crate) const MOVE: [&str; 2] = ["from", "to"];
pub(crate) const HOOKS: [&str; 4] = ["before_init", "after_init", "before_reset", "after_reset"];
pub(crate) const LIFECYCLE_HOOK: [&str; 1] = ["code"];
/// A model's entry for a library, when it is more than a version (ADR 0040, spec issue 339, PR M4).
pub(crate) const LIBRARY_USE: [&str; 3] = ["version", "kept", "uses"];
pub(crate) const STAGES: [&str; 2] = ["verification", "validation"];
/// An agreed line's fields, and `state` and `question`, which files written before requests held
/// drafts have (ADR 0030, amended on 2026-11-28), read to convert them.
pub(crate) const EXPECTATION: [&str; 12] = ["id", "text", "scenarios", "stage", "assumptions", "source", "request", "length", "warm_up", "observations", "state", "question"];
/// A request's fields, and `expectations` and `accepted`, which older files have.
pub(crate) const REQUEST: [&str; 16] = ["id", "words", "reason", "agent", "restatement", "scenarios", "drafts", "thread", "publish", "use_library", "grant", "import_library", "discard_library_draft", "state", "expectations", "accepted"];
pub(crate) const DRAFT: [&str; 11] = ["id", "text", "scenarios", "stage", "assumptions", "source", "length", "warm_up", "observations", "replaces", "removes"];
pub(crate) const SAID: [&str; 4] = ["at", "by", "answer", "comment"];
pub(crate) const PUBLISH: [&str; 4] = ["module", "from", "library", "version"];
pub(crate) const USE_LIBRARY: [&str; 3] = ["library", "version", "versions"];
pub(crate) const GRANT: [&str; 1] = ["library"];
pub(crate) const DISCARD_LIBRARY_DRAFT: [&str; 1] = ["library"];
pub(crate) const IMPORT_LIBRARY: [&str; 2] = ["file", "clashes"];
pub(crate) const CLASH: [&str; 3] = ["library", "version", "choice"];
pub(crate) const RUN_SETTINGS: [&str; 3] = ["length", "warm_up", "observations"];
/// A scenario's fields (ADR 0043), and `replaces` and `removes`, which one a request proposes has.
pub(crate) const SCENARIO: [&str; 8] = ["name", "length", "warm_up", "observations", "runs_by_itself", "changes", "replaces", "removes"];
/// A row of a scenario: which objects have which attribute at which value there.
pub(crate) const CHANGE: [&str; 7] = ["all", "objects", "classes", "except", "attribute", "profile", "value"];
pub(crate) const EXCEPT: [&str; 2] = ["objects", "classes"];
pub(crate) const INSTANCE: [&str; 5] = ["name", "class", "stream", "position", "attributes"];
pub(crate) const POSITION: [&str; 3] = ["x", "y", "z"];
pub(crate) const CONNECTION: [&str; 7] = ["from", "to", "exit", "entrance", "description", "from_side", "to_side"];
pub(crate) const CLASS: [&str; 3] = ["name", "parent", "attributes"];
pub(crate) const ATTRIBUTES: [&str; 58] = [
    "interval",
    "process_time",
    "failures",
    "starting_mus",
    "capacity",
    "start",
    "limit",
    "orders",
    "repeat_orders",
    "own_attributes",
    "main",
    "parts",
    "parts_time",
    "unload",
    "load_time",
    "unload_time",
    "places",
    "load_place",
    "unload_place",
    "index_time",
    "dwelling_time",
    "exit_strategy",
    "histogram_bar_width",
    "stop_freezes_dwelling",
    "dimensions",
    "description",
    "state_notes",
    "distribution",
    "mu_class",
    "mu_values",
    "length",
    "width",
    "booking_point",
    "path",
    "speed",
    "gap",
    "accumulating",
    "direction",
    "min_radius",
    "max_incline",
    "work_plan",
    "detour",
    "switch_time",
    "release_time",
    "turns",
    "turn_time",
    "exits",
    "on_entry",
    "on_exit",
    "on_change",
    "columns",
    "value_type",
    "row_index",
    "rows",
    "csv_file",
    "csv_writes",
    "reset_to_default",
    "row_limit",
];
/// A distribution or a process time by rules.
pub(crate) const RULES: [&str; 2] = ["rules", "default"];
/// A process time by code.
pub(crate) const CODE_TIME: [&str; 2] = ["code", "default"];
/// A process time from a table.
pub(crate) const TABLE_TIME: [&str; 2] = ["table", "default"];
/// A table's column, by one of the first three and, in a column of tables, with their columns.
pub(crate) const COLUMN: [&str; 6] = ["name", "object", "class", "type", "columns", "row_index"];
pub(crate) const FAILURES: [&str; 6] = ["name", "stream", "time_basis", "availability", "repair_time", "time_between_failures"];
/// The parameters of every shape of time distribution, each shape having some of them.
const TIME_PARAMETERS: [&str; 5] = ["min", "max", "mean", "std", "k"];
pub(crate) const CARRIER: [&str; 3] = ["x", "y", "z"];
/// An attribute of the user's own, all but the first and last of a table or list.
pub(crate) const OWN_ATTRIBUTE: [&str; 7] = ["type", "columns", "row_index", "csv_writes", "reset_to_default", "row_limit", "default"];
/// An Assembly station's main MU, by one of these.
pub(crate) const CHOOSE: [&str; 2] = ["entrance", "class"];
pub(crate) const PART: [&str; 5] = ["entrance", "class", "count", "process_time", "match"];
pub(crate) const UNLOAD: [&str; 4] = ["class", "where", "count", "exit"];
pub(crate) const UNLOAD_WHERE: [&str; 2] = ["attribute", "equals"];
pub(crate) const PLACE: [&str; 1] = ["process_time"];
pub(crate) const DIMENSIONS: [&str; 4] = ["length", "width", "height", "rotation_degrees"];
/// A distribution by a built-in strategy other than round robin, which is a word.
pub(crate) const DISTRIBUTION: [&str; 2] = ["weighted", "by_destination"];
pub(crate) const WEIGHTED: [&str; 4] = ["by", "order", "rank", "drains"];
pub(crate) const CODE_DISTRIBUTION: [&str; 3] = ["code", "default", "asked_on_entry"];
/// The values a Source can change for the MUs it makes, before those of the MU class's own
/// attributes, which stay in the order written.
pub(crate) const MU_VALUES: [&str; 4] = ["length", "width", "booking_point", "work_plan"];
pub(crate) const WORK_STEP: [&str; 2] = ["at", "process_time"];
/// The kinds of segment a path has (ADR 0024), each with its fields.
pub(crate) const SEGMENTS: [(&str, &[&str]); 4] =
    [("straight", &["length", "rise"]), ("arc", &["radius", "angle", "rise"]), ("transition", &["length", "to_radius", "rise"]), ("helix", &["radius", "turns", "rise"])];
pub(crate) const CODE_CALL: [&str; 2] = ["function", "with"];
pub(crate) const CODE_HOOK: [&str; 2] = ["code", "at"];

/// A model file's text in its fixed form (ADR 0041), whatever its problems: the keys crabsim knows
/// in the order [`crate::Model::save`] writes them at every level, those it doesn't after them in
/// the order read, the connections sorted as a save sorts them, two-space indentation and a final
/// newline. Nothing else changes: no value is rewritten, added or left out. For a model without
/// problems save the [`crate::Model`] instead, which also writes each value in its one form; what a
/// save wrote, this leaves as it is.
pub fn fixed_form(mut file: Value) -> String {
    model(&mut file);
    rows_on_one_line(text(&file))
}

/// The same for a library file, as a model's draft of a library is one.
pub fn fixed_library_form(mut file: Value) -> String {
    library(&mut file);
    rows_on_one_line(text(&file))
}

/// The same for a layout file, each of its points on one line.
pub fn fixed_layout_form(mut file: Value) -> String {
    layout(&mut file);
    points_on_one_line(&text(&file))
}

/// A file's text with every list that holds nothing but numbers on one line, as `[72.0, 48.0]`: a
/// hall's points would otherwise take four lines each. No text in a file holds a line break, so a
/// line ending in `[` opens a list.
fn points_on_one_line(text: &str) -> String {
    let mut lines = text.lines().peekable();
    let mut joined = String::with_capacity(text.len());
    while let Some(line) = lines.next() {
        joined.push_str(line);
        if line.ends_with('[') {
            let mut numbers: Vec<&str> = Vec::new();
            while let Some(number) = lines.next_if(|line| line.trim_start().starts_with(|c: char| c == '-' || c.is_ascii_digit())) {
                numbers.push(number);
            }
            match lines.next_if(|line| !numbers.is_empty() && line.trim_start().starts_with(']')) {
                Some(end) => {
                    let numbers: Vec<&str> = numbers.iter().map(|number| number.trim_start()).collect();
                    joined.push_str(&numbers.join(" "));
                    joined.push_str(end.trim_start());
                }
                // Something else is in it too.
                None => numbers.iter().for_each(|number| {
                    joined.push('\n');
                    joined.push_str(number);
                }),
            }
        }
        joined.push('\n');
    }
    joined
}

/// What saving a model gives when only its folders changed: `saved`, the text of its last save,
/// with `folders` in place of its own: those a save keeps, sorted and each once, without the ones
/// that classes' paths name. Writing a large model whole takes tens of milliseconds. `saved` must
/// be a save's text, which the caller checks; `None` when it has no `instances` where a save
/// writes them.
pub fn saved_with_folders(saved: &str, folders: &[String]) -> Option<String> {
    // A line that starts so is a key of the file itself: deeper ones are indented further, and a
    // text can't hold a line break. A save writes the folders just before the instances.
    let after = saved.find("\n  \"instances\":")?;
    let before = saved[..after].find("\n  \"folders\":").unwrap_or(after);
    let mut text = String::with_capacity(saved.len() + 64);
    text.push_str(&saved[..before]);
    if !folders.is_empty() {
        let lines: Vec<String> = folders.iter().map(|folder| format!("\n    {}", Value::from(folder.as_str()))).collect();
        text.push_str(&format!("\n  \"folders\": [{}\n  ],", lines.join(",")));
    }
    text.push_str(&saved[after..]);
    Some(text)
}

fn text(file: &Value) -> String {
    let mut text = serde_json::to_string_pretty(file).expect("JSON always serialises");
    text.push('\n');
    text
}

/// A file's text with every row of a table, a list in a list that holds nothing but values, on one
/// line: `["Frame", "0:00:45"]`. No text in a file holds a line break, so a line holding only `[` opens
/// a list in a list.
fn rows_on_one_line(text: String) -> String {
    let mut lines = text.split_inclusive('\n').peekable();
    // Indented, unlike a list that is the whole file.
    let opens = |line: &str| line.starts_with(' ') && line.trim() == "[";
    if !lines.clone().any(opens) {
        return text;
    }
    let mut joined = String::with_capacity(text.len());
    while let Some(line) = lines.next() {
        if !opens(line) {
            joined.push_str(line);
            continue;
        }
        joined.push_str(line.trim_end_matches('\n'));
        // Its values' lines, as far as they are single values.
        let ends = |line: &str| line.trim_start().starts_with(']');
        let mut cells: Vec<&str> = Vec::new();
        while let Some(cell) = lines.next_if(|line| !ends(line) && !line.trim_end().ends_with(['[', '{']) && !line.trim_start().starts_with('}')) {
            cells.push(cell);
        }
        match lines.next_if(|line| ends(line)) {
            Some(end) => {
                for (place, cell) in cells.iter().enumerate() {
                    joined.push_str(if place > 0 { " " } else { "" });
                    joined.push_str(cell.trim());
                }
                joined.push_str(end.trim_start());
            }
            // A list or a group of fields is among them.
            None => {
                joined.push('\n');
                cells.iter().for_each(|cell| joined.push_str(cell));
            }
        }
    }
    joined
}

/// Puts the object's known keys first, in their order, the others after them as they came, and
/// gives its fields. `None` for anything but an object, which is left alone.
fn ordered<'v>(value: &'v mut Value, known: &[&str]) -> Option<&'v mut Map<String, Value>> {
    let fields = value.as_object_mut()?;
    let place = |key: &str| known.iter().position(|known| *known == key).unwrap_or(known.len());
    // What crabsim saved is in order already, so usually there is nothing to build again.
    if !fields.keys().map(|key| place(key)).is_sorted() {
        let mut entries: Vec<(String, Value)> = std::mem::take(fields).into_iter().collect();
        entries.sort_by_key(|(key, _)| place(key));
        fields.extend(entries);
    }
    Some(fields)
}

/// Gives each of the object's fields, in order, to `inside`, by its key.
fn within(value: &mut Value, known: &[&str], mut inside: impl FnMut(&str, &mut Value)) {
    for (key, value) in ordered(value, known).into_iter().flatten() {
        inside(key, value);
    }
}

/// Gives each item of a list to `item`.
fn each(value: &mut Value, item: impl FnMut(&mut Value)) {
    value.as_array_mut().into_iter().flatten().for_each(item);
}

/// Gives each value of a table whose keys are the model's own, which stay in their order.
fn rows(value: &mut Value, row: impl FnMut(&mut Value)) {
    value.as_object_mut().into_iter().flat_map(|fields| fields.values_mut()).for_each(row);
}

fn leaf(value: &mut Value, known: &[&str]) {
    ordered(value, known);
}

fn model(file: &mut Value) {
    within(file, &TOP_LEVEL, |key, value| match key {
        "layout" => placed(value, &LAYOUT_USE),
        "classes" => each(value, class),
        "instances" => each(value, instance),
        "connections" => each(value, |connection| leaf(connection, &CONNECTION)),
        "hooks" => within(value, &HOOKS, |_, hook| within(hook, &LIFECYCLE_HOOK, |_, call| leaf(call, &CODE_CALL))),
        "libraries" => rows(value, |entry| leaf(entry, &LIBRARY_USE)),
        "stages" => within(value, &STAGES, |_, settings| leaf(settings, &RUN_SETTINGS)),
        "scenarios" => each(value, scenario),
        "requests" => each(value, request),
        "expectations" => each(value, |expectation| leaf(expectation, &EXPECTATION)),
        _ => {}
    });
    sort_connections(file);
}

fn library(file: &mut Value) {
    within(file, &LIBRARY_TOP_LEVEL, |key, value| match key {
        "classes" => each(value, class),
        "moves" => each(value, |step| leaf(step, &MOVE)),
        _ => {}
    });
}

fn layout(file: &mut Value) {
    within(file, &LAYOUT_TOP_LEVEL, |key, value| {
        match key {
            "drawings" => each(value, |drawing| placed(drawing, &DRAWING)),
            "hall" => within(value, &HALL, |key, value| match key {
                "pillars" => each(value, |pillars| leaf(pillars, &PILLARS)),
                "keep_clear" => each(value, |area| leaf(area, &KEEP_CLEAR)),
                _ => {}
            }),
            _ => {}
        }
    });
}

/// What lies somewhere, its points in it.
fn placed(value: &mut Value, known: &[&str]) {
    within(value, known, |key, value| {
        if matches!(key, "position" | "base_point") {
            leaf(value, &POINT);
        }
    });
}

/// Sorts the connections, whose order in the file means nothing: by the place of the instance each
/// leaves, then by exit, which reads as each object's exits in turn. One naming no instance comes
/// after those that do, and one whose exit or entrance isn't a number after its neighbours, those
/// alike staying as they came.
fn sort_connections(file: &mut Value) {
    let Some(mut connections) = file.get_mut("connections").and_then(Value::as_array_mut).map(std::mem::take) else { return };
    // Each instance's place looked up once, not per comparison, and the names borrowed: on 6,006
    // objects the sort took half of an edit_model call before (issue 106).
    let instances = file.get("instances").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let mut places: HashMap<&str, usize> = HashMap::with_capacity(instances.len());
    for (index, instance) in instances.iter().enumerate() {
        if let Some(name) = instance.get("name").and_then(Value::as_str) {
            places.entry(name).or_insert(index);
        }
    }
    let end = |connection: &Value, key: &str| -> (usize, String) {
        let name = connection.get(key).and_then(Value::as_str).unwrap_or_default();
        match places.get(name) {
            Some(&place) => (place, String::new()),
            None => (usize::MAX, name.to_owned()),
        }
    };
    let number = |connection: &Value, key: &str| connection.get(key).and_then(Value::as_u64).unwrap_or(u64::MAX);
    connections.sort_by_cached_key(|connection| (end(connection, "from"), number(connection, "exit"), end(connection, "to"), number(connection, "entrance")));
    file["connections"] = Value::Array(connections);
}

fn class(value: &mut Value) {
    within(value, &CLASS, |key, value| {
        if key == "attributes" {
            attributes(value);
        }
    });
}

fn instance(value: &mut Value) {
    within(value, &INSTANCE, |key, value| match key {
        "position" => leaf(value, &POSITION),
        "attributes" => attributes(value),
        _ => {}
    });
}

fn scenario(value: &mut Value) {
    within(value, &SCENARIO, |key, value| {
        if key == "changes" {
            each(value, |change| {
                within(change, &CHANGE, |key, value| {
                    if key == "except" {
                        leaf(value, &EXCEPT);
                    }
                })
            });
        }
    });
}

fn request(value: &mut Value) {
    within(value, &REQUEST, |key, value| match key {
        "scenarios" => each(value, scenario),
        "drafts" => each(value, |draft| leaf(draft, &DRAFT)),
        "thread" => each(value, |said| leaf(said, &SAID)),
        "publish" => leaf(value, &PUBLISH),
        "use_library" => leaf(value, &USE_LIBRARY),
        "grant" => leaf(value, &GRANT),
        "discard_library_draft" => leaf(value, &DISCARD_LIBRARY_DRAFT),
        "import_library" => within(value, &IMPORT_LIBRARY, |key, value| {
            if key == "clashes" {
                each(value, |clash| leaf(clash, &CLASH));
            }
        }),
        _ => {}
    });
}

fn attributes(value: &mut Value) {
    within(value, &ATTRIBUTES, |key, value| match key {
        "process_time" => within(value, if value.get("code").is_some() { &CODE_TIME } else if value.get("table").is_some() { &TABLE_TIME } else { &RULES }, |key, value| {
            if key == "code" {
                leaf(value, &CODE_CALL);
            }
        }),
        // One profile alone is an object, as older files write it.
        "failures" if value.is_object() => failures(value),
        "failures" => each(value, failures),
        "capacity" => leaf(value, &CARRIER),
        "own_attributes" => rows(value, |declared| {
            within(declared, &OWN_ATTRIBUTE, |key, value| {
                if key == "columns" {
                    each(value, column);
                }
            })
        }),
        "columns" => each(value, column),
        "main" => leaf(value, &CHOOSE),
        "parts" => each(value, |part| leaf(part, &PART)),
        "unload" => each(value, |line| {
            within(line, &UNLOAD, |key, value| {
                if key == "where" {
                    leaf(value, &UNLOAD_WHERE);
                }
            })
        }),
        "places" => each(value, |place| leaf(place, &PLACE)),
        "dimensions" => leaf(value, &DIMENSIONS),
        "state_notes" => leaf(value, &crate::State::ALL.map(crate::State::name)),
        "distribution" => distribution(value),
        "mu_values" => within(value, &MU_VALUES, |key, value| {
            if key == "work_plan" {
                work_plan(value);
            }
        }),
        "path" => each(value, |segment| {
            for (kind, body) in segment.as_object_mut().into_iter().flatten() {
                if let Some((_, fields)) = SEGMENTS.iter().find(|(known, _)| known == kind) {
                    leaf(body, fields);
                }
            }
        }),
        "work_plan" => work_plan(value),
        "exits" => leaf(value, &crabsim::Side::ALL.map(crabsim::Side::name)),
        "on_entry" | "on_exit" => within(value, &CODE_HOOK, |key, value| {
            if key == "code" {
                leaf(value, &CODE_CALL);
            }
        }),
        "on_change" => rows(value, |row| leaf(row, &CODE_CALL)),
        _ => {}
    });
}

fn column(value: &mut Value) {
    within(value, &COLUMN, |key, value| {
        if key == "columns" {
            each(value, column);
        }
    });
}

fn work_plan(value: &mut Value) {
    each(value, |step| leaf(step, &WORK_STEP));
}

fn failures(value: &mut Value) {
    within(value, &FAILURES, |key, value| {
        if matches!(key, "repair_time" | "time_between_failures") {
            rows(value, |shape| leaf(shape, &TIME_PARAMETERS));
        }
    });
}

/// A distribution, which is one kind of strategy, with another one inside as its default.
fn distribution(value: &mut Value) {
    let known: &[&str] = if value.get("code").is_some() {
        &CODE_DISTRIBUTION
    } else if value.get("rules").is_some() {
        &RULES
    } else {
        &DISTRIBUTION
    };
    within(value, known, |key, value| match key {
        "weighted" => leaf(value, &WEIGHTED),
        "by_destination" => rows(value, distribution),
        "code" => leaf(value, &CODE_CALL),
        "default" => distribution(value),
        _ => {}
    });
}
