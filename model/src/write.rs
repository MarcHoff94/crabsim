//! Saving a model in its one canonical form: keys in a fixed order, which `form` gives, fields an instance doesn't
//! need left out, times as `format_time_exact` writes them, two-space indentation and a final
//! newline. Saving, loading and saving again gives the same bytes.

use crate::{Attributes, Class, Connection, Failures, Instance, Model, TimeDistribution, FORMAT_VERSION};
use crate::layout::Point;
use crate::types::share_written;
use crabsim::time::format_time_exact;
use crabsim::SimTime;
use serde_json::{json, Map, Value};

pub(crate) fn write(model: &Model) -> String {
    let mut file = Map::new();
    if let Some(schema) = &model.schema {
        file.insert("$schema".into(), json!(schema));
    }
    file.insert("format_version".into(), json!(FORMAT_VERSION));
    if let Some(description) = &model.description {
        file.insert("description".into(), json!(description));
    }
    if let Some(layout) = &model.layout {
        let mut fields = Map::new();
        fields.insert("name".into(), json!(layout.name));
        placed(&mut fields, layout.position, layout.rotation_degrees);
        file.insert("layout".into(), Value::Object(fields));
    }
    enums(&mut file, model.enums.iter().filter(|own| own.library.is_none()));
    // A library's classes are the library's: the file names the library in `libraries`.
    if model.own_classes().next().is_some() {
        file.insert("classes".into(), Value::Array(model.own_classes().map(class).collect()));
    }
    let folders = model.kept_folders();
    if !folders.is_empty() {
        file.insert("folders".into(), json!(folders));
    }
    file.insert("instances".into(), Value::Array(model.instances.iter().map(instance).collect()));
    if !model.connections.is_empty() {
        file.insert("connections".into(), Value::Array(model.connections.iter().map(connection).collect()));
    }
    if !model.hooks.is_empty() {
        let mut hooks = Map::new();
        for (key, _, call) in model.hooks.each() {
            if let Some(call) = call {
                hooks.insert(key.into(), json!({ "code": code_call(call) }));
            }
        }
        file.insert("hooks".into(), Value::Object(hooks));
    }
    if !model.libraries.is_empty() {
        let choices = &model.version_choices;
        let entry = |name: &String, version: &u32| {
            let kept = choices.kept.iter().find(|(library, _)| library == name).map(|(_, kept)| kept);
            let uses = choices.uses.iter().find(|(library, _)| library == name).map(|(_, uses)| uses);
            if kept.is_none() && uses.is_none() {
                return json!(version);
            }
            let mut fields = Map::new();
            fields.insert("version".into(), json!(version));
            if let Some(kept) = kept {
                fields.insert("kept".into(), json!(kept));
            }
            if let Some(uses) = uses {
                fields.insert("uses".into(), Value::Object(uses.iter().map(|(library, version)| (library.clone(), json!(version))).collect()));
            }
            Value::Object(fields)
        };
        file.insert("libraries".into(), Value::Object(model.libraries.iter().map(|(name, version)| (name.clone(), entry(name, version))).collect()));
    }
    if !model.scenarios.is_empty() {
        file.insert("scenarios".into(), Value::Array(model.scenarios.iter().map(|own| scenario(model, own)).map(Value::Object).collect()));
    }
    if !model.texts_replaced.is_empty() {
        file.insert("texts_replaced".into(), json!(model.texts_replaced));
    }
    if !model.requests.is_empty() {
        file.insert("requests".into(), Value::Array(model.requests.iter().map(|own| request(model, own)).collect()));
    }
    if !model.expectations.is_empty() {
        file.insert("expectations".into(), Value::Array(model.expectations.iter().map(expectation).collect()));
    }
    // The keys and connections in their order.
    crate::form::fixed_form(Value::Object(file))
}

/// A library file in its one canonical form (ADR 0040, spec issue 339, PR M2): its fields in the
/// order the format lists them, empty lists left out, classes as a model file writes them.
pub(crate) fn write_library(library: &crate::Library) -> String {
    let mut file = Map::new();
    if let Some(schema) = &library.schema {
        file.insert("$schema".into(), json!(schema));
    }
    file.insert("format_version".into(), json!(crate::LIBRARY_FORMAT_VERSION));
    file.insert("name".into(), json!(library.name));
    file.insert("version".into(), json!(library.version));
    if let Some(id) = &library.id {
        file.insert("id".into(), json!(id));
    }
    if let Some(description) = &library.description {
        file.insert("description".into(), json!(description));
    }
    if let Some(crabsim) = &library.crabsim {
        file.insert("crabsim".into(), json!(crabsim));
    }
    if !library.libraries.is_empty() {
        file.insert("libraries".into(), Value::Object(library.libraries.iter().map(|(name, version)| (name.clone(), json!(version))).collect()));
    }
    enums(&mut file, library.enums.iter());
    let folders = library.kept_folders();
    if !folders.is_empty() {
        file.insert("folders".into(), json!(folders));
    }
    if !library.classes.is_empty() {
        file.insert("classes".into(), Value::Array(library.classes.iter().map(class).collect()));
    }
    if !library.code.is_empty() {
        file.insert("code".into(), json!(library.code));
    }
    if !library.moves.is_empty() {
        file.insert("moves".into(), Value::Array(library.moves.iter().map(|step| json!({ "from": step.from, "to": step.to })).collect()));
    }
    crate::form::fixed_library_form(Value::Object(file))
}

/// A layout file in its one canonical form (ADR 0046).
pub(crate) fn write_layout(layout: &crate::Layout) -> String {
    let mut file = Map::new();
    if let Some(schema) = &layout.schema {
        file.insert("$schema".into(), json!(schema));
    }
    file.insert("layout_version".into(), json!(crate::layout::LAYOUT_VERSION));
    if let Some(description) = &layout.description {
        file.insert("description".into(), json!(description));
    }
    if !layout.drawings.is_empty() {
        file.insert("drawings".into(), Value::Array(layout.drawings.iter().map(drawing).collect()));
    }
    if !layout.hall.is_empty() {
        file.insert("hall".into(), hall(&layout.hall));
    }
    crate::form::fixed_layout_form(Value::Object(file))
}

fn hall(hall: &crate::Hall) -> Value {
    let corners = |polygon: &[Point]| Value::Array(polygon.iter().map(|&corner| pair(corner)).collect());
    let mut fields = Map::new();
    if !hall.outline.is_empty() {
        fields.insert("outline".into(), corners(&hall.outline));
    }
    if let Some(height) = hall.wall_height {
        fields.insert("wall_height".into(), json!(height));
    }
    if !hall.pillars.is_empty() {
        fields.insert("pillars".into(), Value::Array(hall.pillars.iter().map(pillars).collect()));
    }
    if !hall.keep_clear.is_empty() {
        let area = |area: &crate::hall::KeepClear| {
            let mut fields = Map::new();
            fields.insert("name".into(), json!(area.name));
            fields.insert("area".into(), corners(&area.area));
            if let Some(up_to) = area.up_to {
                fields.insert("up_to".into(), json!(up_to));
            }
            Value::Object(fields)
        };
        fields.insert("keep_clear".into(), Value::Array(hall.keep_clear.iter().map(area).collect()));
    }
    if hall.clearance != 0.0 {
        fields.insert("clearance".into(), json!(hall.clearance));
    }
    Value::Object(fields)
}

fn pillars(pillars: &crate::hall::Pillars) -> Value {
    use crate::hall::PillarPlace;
    let mut fields = Map::new();
    fields.insert("size".into(), pair(pillars.size));
    match pillars.place {
        PillarPlace::At(at) => {
            fields.insert("at".into(), pair(at));
        }
        PillarPlace::Grid { every, from, to } => {
            for (key, value) in [("every", every), ("from", from), ("to", to)] {
                fields.insert(key.into(), pair(value));
            }
        }
    }
    if let Some(height) = pillars.height {
        fields.insert("height".into(), json!(height));
    }
    Value::Object(fields)
}

/// A point or a size of the hall, `[x, y]`.
fn pair(point: Point) -> Value {
    json!([point.x, point.y])
}

fn drawing(drawing: &crate::Drawing) -> Value {
    let mut fields = Map::new();
    fields.insert("file".into(), json!(drawing.file));
    if let Some(unit) = drawing.unit {
        fields.insert("unit".into(), json!(unit.name()));
    }
    if drawing.scale != crate::layout::Scale::default() {
        fields.insert("scale".into(), json!(drawing.scale.written()));
    }
    if drawing.base_point != Point::default() {
        fields.insert("base_point".into(), point(drawing.base_point));
    }
    placed(&mut fields, drawing.position, drawing.rotation_degrees);
    if drawing.strength != 1.0 {
        fields.insert("strength".into(), json!(share_written(drawing.strength)));
    }
    if !drawing.layers_off.is_empty() {
        fields.insert("layers_off".into(), json!(drawing.layers_off));
    }
    Value::Object(fields)
}

/// Where a layout or a drawing lies, left out where that is at zero and unturned.
fn placed(fields: &mut Map<String, Value>, position: Point, rotation_degrees: f64) {
    if position != Point::default() {
        fields.insert("position".into(), point(position));
    }
    if rotation_degrees != 0.0 {
        fields.insert("rotation_degrees".into(), json!(rotation_degrees));
    }
}

fn point(point: Point) -> Value {
    json!({ "x": point.x, "y": point.y })
}

/// The enums a model or library defines, left out without any.
fn enums<'e>(file: &mut Map<String, Value>, enums: impl Iterator<Item = &'e crate::Enum>) {
    let enums: Map<String, Value> = enums.map(|own| (own.name.clone(), json!(own.words))).collect();
    if !enums.is_empty() {
        file.insert("enums".into(), Value::Object(enums));
    }
}

/// An agreed line.
fn expectation(expectation: &crate::Expectation) -> Value {
    let mut fields = line(expectation);
    if let Some(request) = &expectation.request {
        fields.insert("request".into(), json!(request));
    }
    Value::Object(fields)
}

/// A scenario (ADR 0043), whether it runs by itself only where that isn't its default, which its
/// rows settle. The default isn't known while they have problems, and what is given is kept.
fn scenario(model: &Model, scenario: &crate::Scenario) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("name".into(), json!(scenario.name));
    run_settings(&scenario.run, &mut fields);
    if let Some(by_itself) = scenario.runs_by_itself
        && model.breaks_down_in(scenario) != Some(!by_itself)
    {
        fields.insert("runs_by_itself".into(), json!(by_itself));
    }
    if !scenario.changes.is_empty() {
        fields.insert("changes".into(), Value::Array(scenario.changes.iter().map(changed_value).collect()));
    }
    fields
}

/// A row of a scenario.
pub(crate) fn changed_value(change: &crate::ChangedValue) -> Value {
    let mut fields = Map::new();
    if change.all {
        fields.insert("all".into(), json!(true));
    }
    let names = |fields: &mut Map<String, Value>, objects: &[String], classes: &[String]| {
        for (key, names) in [("objects", objects), ("classes", classes)] {
            if !names.is_empty() {
                fields.insert(key.into(), json!(names));
            }
        }
    };
    names(&mut fields, &change.objects, &change.classes);
    if !change.except.is_empty() {
        let mut except = Map::new();
        names(&mut except, &change.except.objects, &change.except.classes);
        fields.insert("except".into(), Value::Object(except));
    }
    fields.insert("attribute".into(), json!(change.attribute.name()));
    if let Some(profile) = &change.profile {
        fields.insert("profile".into(), json!(profile));
    }
    fields.insert("value".into(), change.value.to_json());
    Value::Object(fields)
}

/// A scenario a request proposes, or a removal, `removes` alone.
fn scenario_draft(model: &Model, draft: &crate::ScenarioDraft) -> Value {
    let Some(proposed) = &draft.scenario else {
        return json!({ "removes": draft.replaces.clone().unwrap_or_default() });
    };
    let mut fields = scenario(model, proposed);
    if let Some(replaces) = &draft.replaces {
        fields.insert("replaces".into(), json!(replaces));
    }
    Value::Object(fields)
}

/// What an expectation and a draft line share, in that order.
fn line(line: &crate::Expectation) -> Map<String, Value> {
    let mut fields = Map::new();
    fields.insert("id".into(), json!(line.id));
    fields.insert("text".into(), json!(line.text));
    if !line.scenarios.is_empty() {
        fields.insert("scenarios".into(), json!(line.scenarios));
    }
    if let Some(assumptions) = &line.assumptions {
        fields.insert("assumptions".into(), json!(assumptions));
    }
    if let Some(source) = &line.source {
        fields.insert("source".into(), json!(source));
    }
    fields
}

/// A draft line, or a removal, `removes` alone.
fn draft(draft: &crate::Draft) -> Value {
    let Some(drafted) = &draft.line else {
        return json!({ "removes": draft.replaces.clone().unwrap_or_default() });
    };
    let mut fields = line(drafted);
    // An answered request's drafts are its record: one from before scenarios keeps its stage.
    if let Some(in_stage) = &drafted.in_stage {
        if in_stage.validation {
            fields.insert("stage".into(), json!(in_stage.stage()));
        }
        run_settings(&in_stage.run, &mut fields);
    }
    if let Some(replaces) = &draft.replaces {
        fields.insert("replaces".into(), json!(replaces));
    }
    Value::Object(fields)
}

/// One entry of a request's thread.
fn said(said: &crate::Said) -> Value {
    let mut fields = Map::new();
    fields.insert("at".into(), json!(said.at));
    fields.insert("by".into(), json!(said.by));
    if let Some(answer) = said.answer {
        fields.insert("answer".into(), json!(answer.name()));
    }
    if let Some(comment) = &said.comment {
        fields.insert("comment".into(), json!(comment));
    }
    Value::Object(fields)
}

/// A check's run settings, each only where given.
fn run_settings(run: &crate::RunSettings, fields: &mut Map<String, Value>) {
    if let Some(length) = run.length {
        fields.insert("length".into(), time(length));
    }
    if let Some(warm_up) = run.warm_up {
        fields.insert("warm_up".into(), time(warm_up));
    }
    if let Some(observations) = run.observations {
        fields.insert("observations".into(), json!(observations));
    }
}

/// A request, waiting left out as the default.
fn request(model: &Model, request: &crate::Request) -> Value {
    let mut fields = Map::new();
    fields.insert("id".into(), json!(request.id));
    for (key, value) in [("words", &request.words), ("reason", &request.reason), ("agent", &request.agent), ("restatement", &request.restatement)] {
        if let Some(value) = value {
            fields.insert(key.into(), json!(value));
        }
    }
    if !request.scenarios.is_empty() {
        fields.insert("scenarios".into(), Value::Array(request.scenarios.iter().map(|draft| scenario_draft(model, draft)).collect()));
    }
    if !request.drafts.is_empty() {
        fields.insert("drafts".into(), Value::Array(request.drafts.iter().map(draft).collect()));
    }
    if !request.thread.is_empty() {
        fields.insert("thread".into(), Value::Array(request.thread.iter().map(said).collect()));
    }
    if let Some(publish) = &request.publish {
        let mut entry = serde_json::Map::new();
        if let Some(module) = &publish.module {
            entry.insert("module".into(), json!(module));
        }
        if let Some(from) = &publish.from {
            entry.insert("from".into(), json!(from));
        }
        entry.insert("library".into(), json!(publish.library));
        entry.insert("version".into(), json!(publish.version));
        fields.insert("publish".into(), Value::Object(entry));
    }
    if let Some(using) = &request.use_library {
        let mut entry = json!({ "library": using.library, "version": using.version });
        if !using.versions.is_empty() {
            entry["versions"] = json!(using.versions);
        }
        fields.insert("use_library".into(), entry);
    }
    if let Some(grant) = &request.grant {
        fields.insert("grant".into(), json!({ "library": grant.library }));
    }
    if let Some(import) = &request.import_library {
        fields.insert("import_library".into(), json!(import));
    }
    if let Some(discard) = &request.discard_library_draft {
        fields.insert("discard_library_draft".into(), json!({ "library": discard.library }));
    }
    if request.state != crate::RequestState::default() {
        fields.insert("state".into(), json!(request.state.name()));
    }
    Value::Object(fields)
}

fn time(time: SimTime) -> Value {
    json!(format_time_exact(time))
}

fn class(class: &Class) -> Value {
    let mut fields = Map::new();
    fields.insert("name".into(), json!(class.name));
    if !class.refines_built_in() {
        fields.insert("parent".into(), json!(class.parent));
    }
    if !class.attributes.is_empty() {
        fields.insert("attributes".into(), attributes(&class.attributes));
    }
    Value::Object(fields)
}

fn instance(instance: &Instance) -> Value {
    let mut fields = Map::new();
    fields.insert("name".into(), json!(instance.name));
    fields.insert("class".into(), json!(instance.class));
    if let Some(stream) = instance.stream {
        fields.insert("stream".into(), json!(stream));
    }
    if let Some(position) = instance.position {
        let mut at = Map::new();
        at.insert("x".into(), json!(position.x));
        at.insert("y".into(), json!(position.y));
        if position.z != 0.0 {
            at.insert("z".into(), json!(position.z));
        }
        fields.insert("position".into(), Value::Object(at));
    }
    if !instance.attributes.is_empty() {
        fields.insert("attributes".into(), attributes(&instance.attributes));
    }
    Value::Object(fields)
}

fn connection(connection: &Connection) -> Value {
    let mut fields = Map::new();
    fields.insert("from".into(), json!(connection.from));
    fields.insert("to".into(), json!(connection.to));
    fields.insert("exit".into(), json!(connection.exit));
    fields.insert("entrance".into(), json!(connection.entrance));
    if let Some(description) = &connection.description {
        fields.insert("description".into(), json!(description));
    }
    if let Some(side) = connection.from_side {
        fields.insert("from_side".into(), json!(side.name()));
    }
    if let Some(side) = connection.to_side {
        fields.insert("to_side".into(), json!(side.name()));
    }
    Value::Object(fields)
}

pub(crate) fn attributes(attributes: &Attributes) -> Value {
    let mut fields = Map::new();
    if let Some(interval) = attributes.interval {
        fields.insert("interval".into(), time(interval));
    }
    if let Some(process_time) = attributes.process_time {
        let value = match (&attributes.process_time_rules, &attributes.process_time_code) {
            (Some(lines), _) => match attributes.process_time_table() {
                Some(lookup) => json!({ "table": lookup.text(), "default": time(process_time) }),
                None => json!({ "rules": lines, "default": time(process_time) }),
            },
            (None, Some(code)) => json!({ "code": code_call(code), "default": time(process_time) }),
            (None, None) => time(process_time),
        };
        fields.insert("process_time".into(), value);
    }
    if let Some(failures) = &attributes.failures {
        fields.insert("failures".into(), Value::Array(failures.iter().map(self::failures).collect()));
    }
    if let Some(count) = attributes.starting_mus {
        fields.insert("starting_mus".into(), json!(count));
    }
    if let Some(capacity) = attributes.capacity {
        fields.insert("capacity".into(), self::capacity(capacity));
    }
    if let Some(carrier) = attributes.carrier {
        fields.insert("capacity".into(), json!({ "x": carrier.x, "y": carrier.y, "z": carrier.z }));
    }
    if let Some(start) = attributes.start {
        fields.insert("start".into(), json!(crate::start_name(start)));
    }
    if let Some(start) = attributes.join_start {
        fields.insert("start".into(), json!(crate::join_start_name(start)));
    }
    if let Some(limit) = attributes.limit {
        fields.insert("limit".into(), json!(limit));
    }
    if let Some(orders) = &attributes.orders {
        fields.insert("orders".into(), json!(orders));
    }
    if let Some(repeat) = attributes.repeat_orders {
        fields.insert("repeat_orders".into(), json!(repeat));
    }
    if let Some(declared) = &attributes.own_attributes {
        fields.insert("own_attributes".into(), own_attributes(declared));
    }
    if let Some(main) = &attributes.main {
        fields.insert("main".into(), Value::Object(choose(main)));
    }
    if let Some(parts) = &attributes.parts {
        fields.insert("parts".into(), Value::Array(parts.iter().map(part).collect()));
    }
    if let Some(parts_time) = attributes.parts_time {
        fields.insert("parts_time".into(), json!(crate::parts_time_name(parts_time)));
    }
    if let Some(unload) = &attributes.unload {
        fields.insert("unload".into(), Value::Array(unload.iter().map(unload_line).collect()));
    }
    if let Some(load_time) = attributes.load_time {
        fields.insert("load_time".into(), time(load_time));
    }
    if let Some(unload_time) = attributes.unload_time {
        fields.insert("unload_time".into(), time(unload_time));
    }
    if let Some(places) = &attributes.places {
        fields.insert("places".into(), Value::Array(places.iter().map(|place| json!({ "process_time": time(place.process_time) })).collect()));
    }
    if let Some(load_place) = attributes.load_place {
        fields.insert("load_place".into(), json!(load_place));
    }
    if let Some(unload_place) = attributes.unload_place {
        fields.insert("unload_place".into(), json!(unload_place));
    }
    if let Some(index_time) = attributes.index_time {
        fields.insert("index_time".into(), time(index_time));
    }
    if let Some(dwelling_time) = attributes.dwelling_time {
        fields.insert("dwelling_time".into(), time(dwelling_time));
    }
    if let Some(strategy) = attributes.exit_strategy {
        fields.insert("exit_strategy".into(), json!(crate::exit_strategy_name(strategy)));
    }
    if let Some(width) = attributes.histogram_bar_width {
        fields.insert("histogram_bar_width".into(), json!(width));
    }
    if let Some(freezes) = attributes.stop_freezes_dwelling {
        fields.insert("stop_freezes_dwelling".into(), json!(freezes));
    }
    if let Some(dimensions) = attributes.dimensions {
        let mut size = Map::new();
        size.insert("length".into(), json!(dimensions.length));
        size.insert("width".into(), json!(dimensions.width));
        size.insert("height".into(), json!(dimensions.height));
        if dimensions.rotation_degrees != 0.0 {
            size.insert("rotation_degrees".into(), json!(dimensions.rotation_degrees));
        }
        fields.insert("dimensions".into(), Value::Object(size));
    }
    if let Some(description) = &attributes.description {
        fields.insert("description".into(), json!(description));
    }
    if let Some(notes) = &attributes.state_notes {
        let notes: Map<String, Value> = notes.iter().map(|(state, note)| (state.name().to_string(), json!(note))).collect();
        fields.insert("state_notes".into(), Value::Object(notes));
    }
    if let Some(strategy) = &attributes.distribution {
        fields.insert("distribution".into(), distribution(strategy));
    }
    if let Some(class) = &attributes.mu_class {
        fields.insert("mu_class".into(), json!(class));
    }
    if let Some(values) = &attributes.mu_values {
        fields.insert("mu_values".into(), mu_values(values));
    }
    for (key, value) in [("length", attributes.length), ("width", attributes.width)] {
        if let Some(value) = value {
            fields.insert(key.into(), json!(value));
        }
    }
    if let Some(share) = attributes.booking_point {
        fields.insert("booking_point".into(), json!(share_written(share)));
    }
    if let Some(path) = &attributes.path {
        fields.insert("path".into(), crate::path::to_json(path));
    }
    for (key, value) in [("speed", attributes.speed), ("gap", attributes.gap)] {
        if let Some(value) = value {
            fields.insert(key.into(), json!(value));
        }
    }
    if let Some(accumulating) = attributes.accumulating {
        fields.insert("accumulating".into(), json!(accumulating));
    }
    if let Some(direction) = attributes.direction {
        fields.insert("direction".into(), json!(direction.name()));
    }
    for (key, value) in [("min_radius", attributes.min_radius), ("max_incline", attributes.max_incline)] {
        if let Some(value) = value {
            fields.insert(key.into(), json!(value));
        }
    }
    if let Some(plan) = &attributes.work_plan {
        fields.insert("work_plan".into(), work_plan(plan));
    }
    if let Some(detour) = &attributes.detour {
        fields.insert("detour".into(), json!(detour));
    }
    for (key, value) in [("switch_time", attributes.switch_time), ("release_time", attributes.release_time)] {
        if let Some(value) = value {
            fields.insert(key.into(), time(value));
        }
    }
    if let Some(turns) = &attributes.turns {
        // In the order sides are always written: front, back, left, right.
        let mut sides = turns.clone();
        sides.sort();
        fields.insert("turns".into(), json!(sides.iter().map(|side| side.name()).collect::<Vec<_>>()));
    }
    if let Some(turn_time) = attributes.turn_time {
        fields.insert("turn_time".into(), time(turn_time));
    }
    if let Some(exits) = &attributes.exits {
        fields.insert("exits".into(), crate::write::exits(exits));
    }
    if let Some(hook) = &attributes.on_entry {
        fields.insert("on_entry".into(), code_hook(hook));
    }
    if let Some(hook) = &attributes.on_exit {
        fields.insert("on_exit".into(), code_hook(hook));
    }
    if let Some(hook) = &attributes.on_change {
        fields.insert("on_change".into(), change_hook(hook));
    }
    if let Some(columns) = &attributes.columns {
        fields.insert("columns".into(), crate::tables::write_columns(columns));
    }
    if let Some(kind) = &attributes.value_type {
        fields.insert("value_type".into(), json!(kind.to_string()));
    }
    if let Some(index) = &attributes.row_index {
        fields.insert("row_index".into(), json!(index));
    }
    if let Some(rows) = &attributes.rows {
        fields.insert("rows".into(), crate::tables::write_cells(rows));
    }
    if let Some(file) = &attributes.csv_file {
        fields.insert("csv_file".into(), json!(file));
    }
    if let Some(writes) = attributes.csv_writes {
        fields.insert("csv_writes".into(), json!(crate::csv_writes_name(writes)));
    }
    if let Some(reset) = attributes.reset_to_default {
        fields.insert("reset_to_default".into(), json!(reset));
    }
    if let Some(limit) = attributes.row_limit {
        fields.insert("row_limit".into(), json!(limit));
    }
    for (name, value) in &attributes.own_values {
        fields.insert(name.clone(), own_value(value));
    }
    Value::Object(fields)
}

/// A cross conveyor's exits as a file writes them: by side, front, back, left, right.
pub(crate) fn exits(exits: &crate::Exits) -> Value {
    Value::Object(exits.iter().map(|(side, names)| (side.name().to_string(), json!(names))).collect())
}

/// A Source's own values for its MUs, as a file writes them: only those set.
pub(crate) fn mu_values(values: &crate::MuValues) -> Value {
    let mut fields = Map::new();
    for (key, value) in [("length", values.length), ("width", values.width)] {
        if let Some(value) = value {
            fields.insert(key.into(), json!(value));
        }
    }
    if let Some(share) = values.booking_point {
        fields.insert("booking_point".into(), json!(share_written(share)));
    }
    if let Some(plan) = &values.work_plan {
        fields.insert("work_plan".into(), work_plan(plan));
    }
    for (attribute, value) in &values.attributes {
        let value = match value {
            crate::SourceMuValue::Value(value) => own_value(value),
            crate::SourceMuValue::Sequence => json!({ "from": "sequence" }),
        };
        fields.insert(attribute.clone(), value);
    }
    Value::Object(fields)
}

/// The value of an attribute of the user's own as a file writes it: a whole number without a point, a
/// time as text, a share with its percent sign.
pub(crate) fn own_value(value: &crate::OwnValue) -> Value {
    match value {
        crate::OwnValue::Number(number) if number.fract() == 0.0 && number.abs() < 9e15 => json!(*number as i64),
        crate::OwnValue::Number(number) => json!(number),
        crate::OwnValue::Share(share) => json!(share_written(*share)),
        crate::OwnValue::Bool(value) => json!(value),
        crate::OwnValue::Time(at) => time(*at),
        crate::OwnValue::Text(text) => json!(text),
        crate::OwnValue::List(values) => crate::tables::write_cells(values),
    }
}

/// The attributes of the user's own a class declares, each with its type and its default when the
/// file gives one.
fn own_attributes(declared: &[crate::OwnAttribute]) -> Value {
    Value::Object(
        declared
            .iter()
            .map(|attribute| {
                let mut fields = Map::new();
                fields.insert("type".into(), json!(attribute.kind.to_string()));
                if let Some(table) = &attribute.table {
                    if attribute.kind == crate::Type::Table {
                        fields.insert("columns".into(), crate::tables::write_columns(&table.columns.columns));
                    }
                    if let Some(index) = &table.columns.row_index {
                        fields.insert("row_index".into(), json!(index));
                    }
                    if let Some(writes) = table.csv_writes {
                        fields.insert("csv_writes".into(), json!(crate::csv_writes_name(writes)));
                    }
                    if let Some(reset) = table.reset_to_default {
                        fields.insert("reset_to_default".into(), json!(reset));
                    }
                    if let Some(limit) = table.row_limit {
                        fields.insert("row_limit".into(), json!(limit));
                    }
                }
                if let Some(default) = &attribute.default {
                    fields.insert("default".into(), own_value(default));
                }
                (attribute.name.clone(), Value::Object(fields))
            })
            .collect(),
    )
}

fn choose(choose: &crate::Choose) -> Map<String, Value> {
    let mut fields = Map::new();
    match choose {
        crate::Choose::Entrance(entrance) => fields.insert("entrance".into(), json!(entrance)),
        crate::Choose::Class(class) => fields.insert("class".into(), json!(class)),
    };
    fields
}

fn part(part: &crate::PartLine) -> Value {
    let mut fields = choose(&part.choose);
    fields.insert(
        "count".into(),
        match &part.count {
            crate::PartsCount::Fixed(count) => json!(count),
            crate::PartsCount::Attribute(attribute) => json!(format!("mu.{attribute}")),
        },
    );
    if let Some(process_time) = part.process_time {
        fields.insert("process_time".into(), time(process_time));
    }
    if let Some(attribute) = &part.matching {
        fields.insert("match".into(), json!(attribute));
    }
    Value::Object(fields)
}

fn unload_line(line: &crate::UnloadLine) -> Value {
    let mut fields = Map::new();
    match &line.choose {
        crate::UnloadChoose::Class(class) => fields.insert("class".into(), json!(class)),
        crate::UnloadChoose::Where { attribute, equals } => fields.insert("where".into(), json!({ "attribute": attribute, "equals": own_value(equals) })),
    };
    let count = crate::unload_count_written(line.count);
    fields.insert("count".into(), if count == "1" { json!(1) } else { json!(count) });
    fields.insert("exit".into(), json!(line.exit));
    Value::Object(fields)
}

/// A work plan as a file writes it: each step `{"at": ...}`, with its process time if it has one.
pub(crate) fn work_plan(plan: &[crate::WorkStep]) -> Value {
    Value::Array(
        plan.iter()
            .map(|step| {
                let mut fields = Map::new();
                fields.insert("at".into(), json!(step.at));
                if let Some(process_time) = step.process_time {
                    fields.insert("process_time".into(), time(process_time));
                }
                Value::Object(fields)
            })
            .collect(),
    )
}

/// A capacity as a file writes it: a number, or `"unlimited"`.
pub(crate) fn capacity(capacity: crate::Capacity) -> Value {
    match capacity {
        crate::Capacity::Limited(limit) => json!(limit),
        crate::Capacity::Unlimited => json!("unlimited"),
    }
}

/// A distribution strategy, with every field of a weighted one written out but `drains` when it
/// counts every Drain.
pub(crate) fn distribution(strategy: &crate::DistributionStrategy) -> Value {
    use crabsim::distribution::{Order, Rank};
    match strategy {
        crate::DistributionStrategy::RoundRobin => json!("round_robin"),
        crate::DistributionStrategy::Weighted(weighted) => {
            let mut fields = Map::new();
            fields.insert("by".into(), json!(weighted.by.name()));
            fields.insert("order".into(), json!(match weighted.order { Order::Smallest => "smallest", Order::Largest => "largest" }));
            fields.insert("rank".into(), json!(match weighted.rank { Rank::Route => "route", Rank::Successor => "successor" }));
            if let Some(drains) = &weighted.drains {
                fields.insert("drains".into(), json!(drains));
            }
            json!({ "weighted": fields })
        }
        crate::DistributionStrategy::ByDestination(then) => json!({ "by_destination": { "then": distribution(then) } }),
        crate::DistributionStrategy::Rules(rules) => {
            let mut fields = Map::new();
            fields.insert("rules".into(), json!(rules.lines));
            if rules.default != crate::DistributionStrategy::RoundRobin {
                fields.insert("default".into(), distribution(&rules.default));
            }
            Value::Object(fields)
        }
        crate::DistributionStrategy::Code(code) => {
            let mut fields = Map::new();
            fields.insert("code".into(), code_call(&code.code));
            if code.default != crate::DistributionStrategy::RoundRobin {
                fields.insert("default".into(), distribution(&code.default));
            }
            if let Some(point) = code.asked_on_entry {
                fields.insert("asked_on_entry".into(), json!(crate::trigger_point_name(point)));
            }
            Value::Object(fields)
        }
    }
}

/// A call of code, with `with` left out when it is empty.
pub(crate) fn code_call(call: &crate::CodeCall) -> Value {
    let mut fields = Map::new();
    fields.insert("function".into(), json!(call.function));
    if !call.with.is_empty() {
        fields.insert("with".into(), Value::Object(call.with.clone()));
    }
    Value::Object(fields)
}

/// A hook on entry or exit, with `at` left out when it is the booking point alone.
pub(crate) fn code_hook(hook: &crate::CodeHook) -> Value {
    let mut fields = Map::new();
    fields.insert("code".into(), code_call(&hook.code));
    if hook.at != [crabsim::TriggerPoint::BookingPoint] {
        fields.insert("at".into(), json!(hook.at.iter().map(|&point| crate::trigger_point_name(point)).collect::<Vec<_>>()));
    }
    Value::Object(fields)
}

/// An observer (ADR 0038 amended): its rows in their order, each a call or `"off"`.
pub(crate) fn change_hook(hook: &crate::ChangeHook) -> Value {
    Value::Object(
        hook.rows
            .iter()
            .map(|row| {
                let value = match &row.call {
                    crate::RowCall::Code(call) => code_call(call),
                    crate::RowCall::Off => Value::String("off".into()),
                };
                (row.attribute.clone(), value)
            })
            .collect(),
    )
}

fn time_distribution(distribution: &TimeDistribution) -> Value {
    match *distribution {
        TimeDistribution::Constant(t) => json!({ "constant": time(t) }),
        TimeDistribution::Uniform { min, max } => json!({ "uniform": { "min": time(min), "max": time(max) } }),
        TimeDistribution::Normal { mean, std } => json!({ "normal": { "mean": time(mean), "std": time(std) } }),
        TimeDistribution::Erlang { mean, k } => json!({ "erlang": { "mean": time(mean), "k": k } }),
        TimeDistribution::Exponential(mean) => json!({ "exponential": { "mean": time(mean) } }),
    }
}

fn failures(failures: &Failures) -> Value {
    let mut fields = Map::new();
    fields.insert("name".into(), json!(failures.name));
    if let Some(stream) = failures.stream {
        fields.insert("stream".into(), json!(stream));
    }
    if failures.time_basis != crate::TimeBasis::Simulation {
        fields.insert("time_basis".into(), json!(crate::time_basis_name(failures.time_basis)));
    }
    if let Some(availability) = failures.availability {
        fields.insert("availability".into(), json!(share_written(availability)));
    }
    fields.insert("repair_time".into(), time_distribution(&failures.repair_time));
    if let Some(between) = &failures.time_between_failures {
        let between = match between {
            crate::TimeBetweenFailures::Exponential => json!("exponential"),
            crate::TimeBetweenFailures::Constant => json!("constant"),
            crate::TimeBetweenFailures::Erlang { k } => json!({ "erlang": { "k": k } }),
            crate::TimeBetweenFailures::Given(given) => time_distribution(given),
        };
        fields.insert("time_between_failures".into(), between);
    }
    Value::Object(fields)
}
