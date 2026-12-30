//! The catalogue's model file operations and the models folder's limits, through
//! `call(name, JSON)`, as an agent uses them.

mod common;

use common::{demo_text, Setup, TempFolder, BROKEN, SMALL};
use crabsim_catalogue::{Catalogue, Settings, Source};
use serde_json::{json, Value};
use std::path::Path;

fn problems_of(text: &str) -> Value {
    let problems = crabsim_model::load(text).expect_err("has problems");
    serde_json::to_value(
        problems
            .iter()
            .map(|p| match &p.name {
                Some(name) => json!({ "pointer": p.pointer, "name": name, "message": p.message }),
                None => json!({ "pointer": p.pointer, "message": p.message }),
            })
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

#[test]
fn every_operation_is_listed_with_a_description_and_object_schemas() {
    let setup = Setup::new("listing");
    let names: Vec<_> = setup.catalogue.operations().map(|operation| operation.name).collect();
    for expected in ["validate_model", "list_models", "read_model", "write_model", "copy_model", "delete_model", "query_results"] {
        assert!(names.contains(&expected), "{expected} missing from {names:?}");
    }
    for operation in setup.catalogue.operations() {
        assert!(operation.description.len() > 40, "{} needs a description an agent can use", operation.name);
        assert_eq!(operation.input_schema["type"], "object", "{}", operation.name);
        assert_eq!(operation.output_schema["type"], "object", "{}", operation.name);
        jsonschema::validator_for(&operation.input_schema).unwrap_or_else(|error| panic!("{}: {error}", operation.name));
        jsonschema::validator_for(&operation.output_schema).unwrap_or_else(|error| panic!("{}: {error}", operation.name));
    }
}

#[test]
fn operations_are_marked_read_only_or_destructive() {
    let setup = Setup::new("effects");
    let effect = |name: &str| serde_json::to_value(setup.catalogue.operations().find(|o| o.name == name).unwrap().effect).unwrap();
    for name in ["validate_model", "list_models", "read_model", "query_results"] {
        assert_eq!(effect(name), "read_only", "{name}");
    }
    for name in ["write_model", "delete_model"] {
        assert_eq!(effect(name), "destructive", "{name}");
    }
    assert_eq!(effect("copy_model"), "additive");
}

/// The example in the overview's text, the JSON after "A small valid model".
fn example_in(overview: &str) -> &str {
    let from = overview.find("A small valid model").expect("the overview has an example");
    let start = overview[from..].find("```json\n").expect("in a JSON block") + from + "```json\n".len();
    let end = overview[start..].find("\n```").expect("closed") + start;
    &overview[start..end]
}

#[test]
fn model_file_format_gives_an_overview_with_a_valid_canonical_example_and_the_files() {
    let setup = Setup::new("format");
    let format = setup.ok("model_file_format", json!({}));
    common::assert_fits_its_schema(&setup.catalogue, "model_file_format", &format);
    assert_eq!(format["topic"], "overview");
    let overview = format["text"].as_str().unwrap();
    let example = example_in(overview);
    let model = crabsim_model::load(example).unwrap_or_else(|problems| panic!("the example has problems: {problems:?}"));
    assert_eq!(model.save().trim_end(), example, "the example is in canonical form");
    assert!(!model.classes.is_empty(), "the example shows a derived class");
    let names: Vec<&str> = format["topics"].as_array().unwrap().iter().map(|topic| topic["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["objects", "classes", "mu_classes", "carriers", "conveyors", "layouts", "rules", "expectations", "statistics", "code"]);
    for name in &names {
        assert!(overview.contains(&format!("`{name}`")), "the overview lists {name}");
    }
    assert!(overview.len() < 8_000, "the overview is short: {} bytes", overview.len());

    // The overview and each topic are files in `.crabsim/format`, the JSON Schema beside it, the
    // example passing the schema (spec issue 258).
    let crabsim = setup.folder.path.join(".crabsim");
    assert_eq!(Path::new(format["index"].as_str().unwrap()), crabsim.join("format").join("index.md"));
    assert_eq!(std::fs::read_to_string(crabsim.join("format/index.md")).unwrap(), format!("{overview}\n"), "the index is the overview");
    assert!(!crabsim.join("model-file-format.md").exists(), "no one file to read whole");
    let schema: Value = serde_json::from_str(&std::fs::read_to_string(crabsim.join("model-file.schema.json")).unwrap()).unwrap();
    assert_eq!(schema, crabsim_model::schema::schema());
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(validator.is_valid(&serde_json::from_str::<Value>(example).unwrap()), "the example passes the schema");
    assert!(!schema.to_string().contains("docs/"), "the schema points to nothing an agent can't reach");
    let mut parts = vec![overview.to_string()];
    for name in &names {
        let topic = setup.ok("model_file_format", json!({ "topic": name }));
        assert_eq!(topic["topic"], *name);
        let text = topic["text"].as_str().unwrap().to_string();
        assert!(text.starts_with("## "), "{name} is its section: {text}");
        assert!(!text[3..].contains("\n## "), "{name} is one section");
        assert!(overview.contains(&format!("`{name}.md`")), "the overview names {name}'s file");
        assert_eq!(std::fs::read_to_string(crabsim.join(format!("format/{name}.md"))).unwrap(), format!("{text}\n"), "{name}'s file is its topic");
        parts.push(text);
    }
    assert_eq!(parts.len(), 11, "the overview and every topic");
    let refused = setup.err("model_file_format", json!({ "topic": "belts" }));
    assert!(refused["message"].as_str().unwrap().contains("objects, classes, mu_classes"), "{refused}");
}

#[test]
fn the_format_files_are_written_again_when_they_differ() {
    let setup = Setup::new("format-files");
    let document = setup.folder.path.join(".crabsim").join("format").join("index.md");
    let old = setup.folder.path.join(".crabsim").join("model-file-format.md");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "the one file an older crabsim wrote").unwrap();
    setup.ok("model_file_format", json!({ "topic": "code" }));
    assert!(!old.exists(), "the one file goes");
    let written = std::fs::read_to_string(&document).unwrap();
    std::fs::write(&document, "from another build").unwrap();
    setup.ok("model_file_format", json!({}));
    assert_eq!(std::fs::read_to_string(&document).unwrap(), written);
    let files = crabsim_catalogue::write_format_files(setup.catalogue.folder()).unwrap();
    assert_eq!(files.0, document);
}

/// The `code` topic says how to write a module, showing crabsim's example whole, and links to the
/// design behind it at the commit this crabsim was built from (spec issue 258).
#[test]
fn the_code_topic_shows_the_example_module_and_links_to_files_that_exist() {
    let setup = Setup::new("code-topic");
    let topic = setup.ok("model_file_format", json!({ "topic": "code" }));
    let text = topic["text"].as_str().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let example = std::fs::read_to_string(root.join("code-examples/routing/src/lib.rs")).unwrap().replace("\r\n", "\n");
    assert!(text.contains(example.trim_end()), "the example module's own source");
    for word in ["hook!", "crate-type = [\"cdylib\"", "wasm32-unknown-unknown", "with_state", "Answer::Successor", "code/"] {
        assert!(text.contains(word), "it says {word}");
    }
    let commit = crabsim_catalogue::BUILD.trim_end_matches("-dirty");
    let commit = if commit == "unknown" { "master" } else { commit };
    assert!(text.contains(&format!("rev = \"{commit}\"")), "crabsim-guest at the build's commit");
    let links: Vec<&str> = text.split("](https://github.com/MarcHoff94/crabsim/").skip(1).map(|rest| rest.split(')').next().unwrap()).collect();
    assert_eq!(links.len(), 3, "{links:?}");
    for link in links {
        let (_, path) = link.split_once(&format!("/{commit}/")).unwrap_or_else(|| panic!("pinned to {commit}: {link}"));
        assert!(root.join(path).exists(), "{path} is in the repository");
    }
}

/// The format's `changes` topic is gone (spec issue 353, PR E4): each change operation words its
/// own fields in its schema, which edit_model's, gone since E8, left to the topic.
#[test]
fn each_change_operation_words_its_fields_in_its_schema_rather_than_a_format_topic() {
    let setup = Setup::new("format-changes");
    let refused = setup.err("model_file_format", json!({ "topic": "changes" }));
    assert!(refused["message"].as_str().unwrap().contains("there is no topic `changes`"), "{refused}");
    for name in crabsim_catalogue::change_operations() {
        let operation = setup.catalogue.operations().find(|operation| operation.name == name).unwrap();
        assert!(operation.description.len() > 40, "{name}");
        let schema = operation.input_schema.to_string();
        assert!(!schema.contains("edit_model") && !operation.description.contains("edit_model"), "{name} names edit_model");
    }
}

#[test]
fn the_format_covers_every_attribute_state_and_statistic() {
    let setup = Setup::new("format-covers");
    let topic = |name: &str| setup.ok("model_file_format", json!({ "topic": name }))["text"].as_str().unwrap().to_string();
    let classes = topic("classes");
    for attribute in crabsim_model::Attribute::ALL {
        assert!(classes.contains(&format!("`{}`", attribute.name())), "the attributes' table has no {}", attribute.name());
    }
    let objects = topic("objects");
    for part in ["MU", "Source", "Station", "Buffer", "Drain", "round robin", "blocked", "availability", "stream", "time_basis"] {
        assert!(objects.contains(part), "objects doesn't mention {part}");
    }
    let statistics = topic("statistics");
    for statistic in crabsim_catalogue::STATISTICS {
        assert!(statistics.contains(&format!("`{statistic}`")), "statistics doesn't name {statistic}");
    }
    for state in crabsim_model::State::ALL {
        assert!(statistics.contains(state.name()), "statistics doesn't name the state {}", state.name());
    }
    for (name, parts) in [
        ("conveyors", &["path", "helix", "accumulating", "booking point", "CrossConveyor", "switch_time", "exits", "from_side"][..]),
        ("mu_classes", &["booking_point", "mu_values", "work_plan", "detour", "by_destination"][..]),
        ("rules", &["when", "otherwise", "among those free", "and wait", "process_time", "default"][..]),
        ("expectations", &["entering_mu", "±", "requests", "drafts", "scenarios", "run_scenarios"][..]),
        ("code", &["on_entry", "on_exit", "asked_on_entry", "before_init", "booking_point"][..]),
    ] {
        let text = topic(name);
        for part in parts {
            assert!(text.contains(part), "{name} doesn't mention {part}");
        }
    }
}

/// A harness may not show an operation's output schema to the model, so what an output means is
/// in the description.
#[test]
fn descriptions_say_what_their_outputs_mean() {
    let setup = Setup::new("descriptions");
    let description = |name: &str| setup.catalogue.operations().find(|o| o.name == name).unwrap().description;
    for (name, parts) in [
        ("run_status", &["`here`"][..]),
        ("run_results", &["added up", "`why`", "busiest", "20 or fewer", "mean_lead_time_s"][..]),
        ("start_run", &["paired", "stream", "10 observations", "`wait`"][..]),
    ] {
        for part in parts {
            assert!(description(name).contains(part), "{name} doesn't say {part}: {}", description(name));
        }
    }
}

/// The model file's schema is about 7 KB, so it comes from `model_file_format` alone rather than
/// in every operation a model passes through, which a harness would carry in every session.
#[test]
fn a_model_in_an_operation_is_json_text_pointing_to_model_file_format() {
    let setup = Setup::new("schemas");
    for operation in setup.catalogue.operations() {
        if operation.name == "model_file_format" {
            continue;
        }
        for schema in [&operation.input_schema, &operation.output_schema] {
            let text = schema.to_string();
            assert!(!text.contains("contentSchema") && !text.contains("ModelFile"), "{} carries the model file's schema", operation.name);
        }
    }
    for (name, text) in [
        ("validate_model", &setup.catalogue.operations().find(|o| o.name == "validate_model").unwrap().input_schema["properties"]["text"]),
        ("write_model", &setup.catalogue.operations().find(|o| o.name == "write_model").unwrap().input_schema["properties"]["text"]),
        ("read_model", &setup.catalogue.operations().find(|o| o.name == "read_model").unwrap().output_schema["properties"]["text"]),
    ] {
        assert_eq!(text["type"], "string", "{name}");
        assert_eq!(text["contentMediaType"], "application/json", "{name}");
        assert!(text["description"].as_str().unwrap().contains("model_file_format"), "{name}: {text}");
    }
}

/// A harness may check a tool's input against its schema before calling it, so every input an
/// operation accepts must pass that schema, above all the shortest ones that leave out optional
/// fields.
#[test]
fn the_shortest_inputs_an_operation_accepts_pass_its_input_schema() {
    let setup = Setup::new("short-inputs");
    let inputs = [
        ("validate_model", json!({ "path": "line.json" })),
        ("validate_model", json!({ "text": SMALL })),
        ("list_models", json!({})),
        ("read_model", json!({ "path": "line.json" })),
        ("write_model", json!({ "path": "line.json", "text": SMALL })),
        ("copy_model", json!({ "from": "line.json", "to": "copy.json" })),
        ("delete_model", json!({ "path": "line.json" })),
        ("model_file_format", json!({})),
        ("get_attributes", json!({ "path": "line.json", "target": { "instance": "Mill" } })),
        ("run_commands", json!({ "path": "line.json", "commands": "remove Mill" })),
        ("list_macros", json!({})),
        ("save_macro", json!({ "name": "line", "commands": ["add Station"] })),
        ("remove_macro", json!({ "name": "line" })),
        ("keep_macro", json!({ "name": "line" })),
        ("adopt_model", json!({ "path": "line.json" })),
        ("get_history", json!({ "path": "line.json" })),
        ("undo_model", json!({ "path": "line.json" })),
        ("redo_model", json!({ "path": "line.json" })),
        ("describe_model", json!({ "path": "line.json" })),
        ("describe_model", json!({ "run": "run-1" })),
        ("query_model", json!({ "path": "line.json", "query": { "kind": "neighbours", "name": "Mill" } })),
        ("query_model", json!({ "run": "run-1", "query": { "kind": "find_instances" } })),
        ("query_model", json!({ "path": "line.json", "query": { "kind": "class_tree" } })),
        ("export_model", json!({ "path": "line.json", "format": "cypher" })),
        ("export_model", json!({ "run": "run-1", "format": "neo4j-csv" })),
        ("compare_runs", json!({ "a": "run-1", "b": "run-2" })),
        ("experiment_table", json!({ "run": "run-1" })),
        ("claim_model", json!({ "path": "line.json", "goal": "a faster line", "doing": "adding a mill" })),
        ("release_model", json!({ "path": "line.json" })),
        ("get_editors", json!({})),
        ("take_model", json!({ "path": "line.json" })),
        ("revoke_claim", json!({ "path": "line.json" })),
        ("block_agent", json!({ "agent": "agent-1" })),
        ("unblock_agent", json!({ "agent": "agent-1" })),
        ("start_run", json!({ "model": "line.json", "length": "1d" })),
        ("run_status", json!({ "run": "run-1" })),
        ("cancel_run", json!({ "run": "run-1" })),
        ("run_results", json!({ "run": "run-1" })),
        ("find_bottleneck", json!({ "run": "run-1" })),
        ("get_decisions", json!({ "run": "run-1" })),
        ("get_performance", json!({ "run": "run-1" })),
        ("debug_start", json!({ "path": "line.json" })),
        ("debug_continue", json!({})),
        ("debug_step", json!({})),
        ("debug_try", json!({})),
        ("debug_stop", json!({})),
        ("get_code", json!({})),
        ("write_code", json!({"path": "line.json", "module": "m", "file": "src/lib.rs", "text": ""})),
        ("edit_code", json!({"path": "line.json", "module": "m", "file": "src/lib.rs", "edits": []})),
        ("undo_code", json!({"path": "line.json", "module": "m", "file": "src/lib.rs"})),
        ("adopt_code", json!({"path": "line.json", "module": "m", "file": "src/lib.rs"})),
        ("build_code", json!({"path": "line.json"})),
        ("allow_rust", json!({})),
        ("remove_library", json!({"library": "sorting", "version": 1})),
        ("label_run", json!({ "run": "run-1" })),
        ("forget_run", json!({ "run": "run-1" })),
        ("query_results", json!({ "sql": "SELECT 1" })),
        ("list_figures", json!({})),
        ("syntax", json!({ "kind": "time" })),
        ("run_scenarios", json!({ "path": "line.json" })),
        ("get_status", json!({ "path": "line.json" })),
        ("answer_request", json!({ "path": "line.json", "request": "r1", "answer": "accept" })),
        ("wait_for_answer", json!({ "path": "line.json" })),
        ("take_answers", json!({ "path": "line.json", "agent": "claude-code" })),
        ("get_library", json!({ "path": "line.json", "library": "crabsim" })),
        ("use_library", json!({ "path": "line.json", "library": "robots", "version": 1 })),
        ("discard_library_draft", json!({ "path": "line.json", "library": "robots" })),
        ("list_libraries", json!({})),
        ("switch_operation", json!({ "operation": "list_libraries", "on": true })),
        ("get_saving", json!({})),
        ("set_saving", json!({ "automatic": true })),
        ("save_project", json!({})),
        ("save_copy", json!({ "to": "copy.crabsim" })),
        ("share_copy", json!({ "to": "shared.crabsim" })),
        ("get_size", json!({})),
        ("make_smaller", json!({})),
        ("set_readable_folder", json!({})),
        ("get_readable_folder", json!({})),
        ("discard_unsaved", json!({})),
        ("list_mcp_servers", json!({})),
        ("add_mcp_server", json!({ "name": "cad", "command": "npx" })),
        ("get_library_folders", json!({})),
        ("add_library_folder", json!({ "folder": "/libraries" })),
        ("remove_library_folder", json!({ "folder": "/libraries" })),
        ("check_libraries", json!({})),
        ("skip_library_version", json!({ "library": "robots", "version": 2 })),
        ("put_in_library_folder", json!({ "library": "robots" })),
        ("lock_library", json!({ "library": "robots", "locked": true })),
        ("set_mcp_server", json!({ "name": "cad" })),
        ("remove_mcp_server", json!({ "name": "cad" })),
        ("try_mcp_server", json!({ "name": "cad" })),
        ("export_library", json!({ "library": "robots" })),
        ("import_library", json!({ "file": "robots-v1.crablib" })),
        ("add_instances", json!({ "path": "line.json" })),
        ("remove_instances", json!({ "path": "line.json", "names": [] })),
        ("rename_instance", json!({ "path": "line.json", "name": "Mill", "to": "Lathe" })),
        ("move_instances", json!({ "path": "line.json", "moves": [] })),
        ("change_class", json!({ "path": "line.json", "instances": [] })),
        ("set_instance_values", json!({ "path": "line.json" })),
        ("connect", json!({ "path": "line.json" })),
        ("disconnect", json!({ "path": "line.json", "connections": [] })),
        ("set_connection", json!({ "path": "line.json", "from": "In", "to": "Mill" })),
        ("set_model_description", json!({ "path": "line.json", "description": "" })),
        ("use_layout", json!({ "path": "line.json", "layout": "hall 3" })),
        ("get_layouts", json!({})),
        ("set_layout", json!({ "path": "layouts/hall 3.json" })),
        ("draw_model", json!({ "path": "line.json" })),
        ("read_drawing", json!({ "path": "layouts/hall 3.json" })),
        ("add_classes", json!({ "path": "line.json" })),
        ("remove_classes", json!({ "path": "line.json", "names": [] })),
        ("rename_class", json!({ "path": "line.json", "name": "Mill", "to": "Lathe" })),
        ("set_parent", json!({ "path": "line.json", "classes": [] })),
        ("set_class_values", json!({ "path": "line.json" })),
        ("add_folder", json!({ "path": "line.json", "folder": "Cells" })),
        ("move_to_folder", json!({ "path": "line.json", "names": [], "folder": "" })),
        ("add_request", json!({ "path": "line.json" })),
        ("revise_request", json!({ "path": "line.json", "id": "r1" })),
        ("withdraw_request", json!({ "path": "line.json", "id": "r1" })),
        ("set_enums", json!({ "path": "line.json", "enums": [] })),
        ("rename_enum", json!({ "path": "line.json", "name": "Colour", "to": "Paint" })),
        ("get_rows", json!({ "path": "line.json", "table": "Times" })),
        ("write_rows", json!({ "table": "Times", "file": "times.csv" })),
        ("set_cells", json!({ "path": "line.json", "table": "Times", "cells": [] })),
        ("add_rows", json!({ "path": "line.json", "table": "Times" })),
        ("sort_rows", json!({ "path": "line.json", "table": "Times", "by": [] })),
        ("remove_rows", json!({ "path": "line.json", "table": "Times", "rows": [] })),
        ("add_draft", json!({ "path": "line.json", "request": "r1", "draft": {} })),
        ("set_draft", json!({ "path": "line.json", "request": "r1", "id": "d1", "draft": {} })),
        ("remove_draft", json!({ "path": "line.json", "request": "r1", "id": "d1" })),
        ("add_scenario", json!({ "path": "line.json", "name": "Slow" })),
        ("set_scenario", json!({ "path": "line.json", "name": "Slow" })),
        ("remove_scenario", json!({ "path": "line.json", "name": "Slow" })),
        ("add_expectations", json!({ "path": "line.json" })),
        ("set_expectation", json!({ "path": "line.json", "id": "e1" })),
        ("remove_expectations", json!({ "path": "line.json", "ids": [] })),
        ("set_stream", json!({ "path": "line.json", "name": "In", "stream": 1 })),
        ("list_unseen", json!({})),
        ("allow_unseen", json!({})),
    ];
    for operation in setup.catalogue.operations() {
        assert!(inputs.iter().any(|(name, _)| *name == operation.name), "add the shortest input of {} here", operation.name);
    }
    for (name, input) in inputs {
        let operation = setup.catalogue.operations().find(|o| o.name == name).unwrap();
        for (whose, schema) in [("its", &operation.input_schema), ("an agent's", &operation.agent_input_schema)] {
            let validator = jsonschema::validator_for(schema).unwrap();
            let errors: Vec<_> = validator.iter_errors(&input).map(|error| error.to_string()).collect();
            assert!(errors.is_empty(), "{name} accepts {input}, but {whose} schema refuses it: {errors:?}");
        }
    }
}

/// Every field name in a schema, and every keyword used as a keyword, never a field's name.
fn names_and_keywords(schema: &Value, names: &mut std::collections::BTreeSet<String>, keywords: &mut std::collections::BTreeSet<String>) {
    let Value::Object(fields) = schema else { return };
    for (keyword, inner) in fields {
        keywords.insert(keyword.clone());
        match (keyword.as_str(), inner) {
            ("const" | "enum" | "default" | "examples" | "required", _) => {}
            ("properties", Value::Object(named)) => named.iter().for_each(|(name, inner)| {
                names.insert(name.clone());
                names_and_keywords(inner, names, keywords);
            }),
            ("$defs", Value::Object(named)) => named.values().for_each(|inner| names_and_keywords(inner, names, keywords)),
            (_, Value::Array(schemas)) => schemas.iter().for_each(|inner| names_and_keywords(inner, names, keywords)),
            (_, inner) => names_and_keywords(inner, names, keywords),
        }
    }
}

/// Issue 58: what an agent loads of a tool is its description and this schema.
#[test]
fn an_agents_input_schema_has_every_field_without_what_tells_a_model_nothing() {
    let setup = Setup::new("agent-schemas");
    for operation in setup.catalogue.operations() {
        let (mut names, mut keywords) = Default::default();
        names_and_keywords(&operation.input_schema, &mut names, &mut keywords);
        let (mut agents_names, mut agents_keywords) = Default::default();
        names_and_keywords(&operation.agent_input_schema, &mut agents_names, &mut agents_keywords);
        assert_eq!(agents_names, names, "{}", operation.name);
        for keyword in ["$schema", "title", "format"] {
            assert!(!agents_keywords.contains(keyword), "{}'s schema for agents has {keyword}", operation.name);
        }
        let prose = agents_keywords.contains("description");
        assert_eq!(prose, !["query_model", "debug_continue", "debug_step", "debug_try", "debug_stop"].contains(&operation.name) && keywords.contains("description"), "{}", operation.name);
    }
    let export = setup.catalogue.operations().find(|o| o.name == "export_model").unwrap();
    assert!(export.agent_input_schema["properties"]["format"].is_object(), "a field called format stays");
}

#[test]
fn an_unknown_operation_or_an_input_that_doesnt_fit_is_invalid_input() {
    let setup = Setup::new("bad-input");
    let error = setup.err("frobnicate", json!({}));
    assert_eq!(error["kind"], "invalid_input");
    assert!(error["message"].as_str().unwrap().contains("validate_model"), "names what exists: {error}");

    let error = setup.err("read_model", json!({ "file": "x.json" }));
    assert_eq!(error["kind"], "invalid_input");
    let error = setup.err("validate_model", json!({}));
    assert_eq!(error["kind"], "invalid_input");
}

#[test]
fn validate_model_reports_every_problem_by_path_or_by_text() {
    let setup = Setup::new("validate");
    setup.folder.write("broken.json", BROKEN);
    setup.folder.write("plant/small.json", SMALL);

    let by_path = setup.ok("validate_model", json!({ "path": "broken.json" }));
    let by_text = setup.ok("validate_model", json!({ "text": BROKEN }));
    assert_eq!(by_path["problems"], by_text["problems"]);
    assert_eq!(by_path["changed_outside"], true, "only a file can be changed outside");
    assert!(by_text.get("changed_outside").is_none());
    assert_eq!(by_path["valid"], false);
    assert_eq!(by_path["problems"], problems_of(BROKEN));
    assert_eq!(by_path["problems"].as_array().unwrap().len(), 3);

    let valid = setup.ok("validate_model", json!({ "path": "plant/small.json" }));
    assert_eq!(valid, json!({ "valid": true, "problems": [], "warnings": [], "changed_outside": true }));

    let missing = setup.err("validate_model", json!({ "path": "nothing.json" }));
    assert_eq!(missing["kind"], "not_found");
}

/// A model that runs, with one of each warning: Orphan no Source reaches, Stuck with no route to
/// a Drain, Split naming a Drain that isn't there, and Even weighing by an interval, which no
/// Station has, so its successors all rank the same.
const WARNED: &str = r#"{"format_version":2,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Split","class":"Station","attributes":{"distribution":{"weighted":{"by":"process_time","drains":["Out","Gone"]}}}},
  {"name":"Even","class":"Station","attributes":{"distribution":{"weighted":{"by":"interval"}}}},
  {"name":"A","class":"Station","attributes":{"process_time":"5"}},
  {"name":"B","class":"Station","attributes":{"process_time":"7"}},
  {"name":"Stuck","class":"Station"},
  {"name":"Orphan","class":"Station"},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Split","exit":1,"entrance":1},
  {"from":"Split","to":"Even","exit":1,"entrance":1},
  {"from":"Split","to":"Stuck","exit":2,"entrance":1},
  {"from":"Even","to":"A","exit":1,"entrance":1},
  {"from":"Even","to":"B","exit":2,"entrance":1},
  {"from":"A","to":"Out","exit":1,"entrance":1},
  {"from":"B","to":"Out","exit":1,"entrance":2},
  {"from":"Orphan","to":"Out","exit":1,"entrance":3}]}"#;

#[test]
fn validate_model_warns_about_what_can_run_but_is_probably_a_mistake() {
    let setup = Setup::new("validate-warnings");
    let validated = setup.ok("validate_model", json!({ "text": WARNED }));
    common::assert_fits_its_schema(&setup.catalogue, "validate_model", &validated);
    assert_eq!(validated["valid"], true, "warnings never stop a run: {validated:#}");
    let warnings: Vec<(&str, &str, &str)> = validated["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| (warning["pointer"].as_str().unwrap(), warning["name"].as_str().unwrap(), warning["message"].as_str().unwrap()))
        .collect();
    let has = |pointer: &str, name: &str, part: &str| warnings.iter().any(|(p, n, m)| *p == pointer && *n == name && m.contains(part));
    assert!(has("/instances/1/attributes/distribution/weighted/drains/1", "Split", "`Gone` isn't a Drain"), "{warnings:#?}");
    assert!(has("/instances/2/attributes/distribution/weighted", "Even", "interval weighs nothing"), "{warnings:#?}");
    assert!(has("/instances/5", "Stuck", "no route to a Drain"), "{warnings:#?}");
    assert!(has("/instances/6", "Orphan", "no Source reaches it"), "{warnings:#?}");
    assert_eq!(warnings.len(), 4, "{warnings:#?}");

    // A model with problems gives those, and no warnings.
    let broken = setup.ok("validate_model", json!({ "text": BROKEN }));
    assert_eq!(broken["warnings"], json!([]));
}

#[test]
fn list_models_lists_only_json_files_that_are_model_files_even_broken_ones() {
    let setup = Setup::new("list-only-models");
    setup.folder.write("line.json", SMALL);
    // A model file with problems is still a model file, so it is listed to show them.
    setup.folder.write("broken.json", r#"{"format_version":2,"instances":[
  {"name":"x","class":"Nothing"}]}"#);
    // So is one that isn't JSON any more, part way through being written by hand.
    setup.folder.write("half.json", r#"{ "format_version": 1, "instances": [ "#);
    // A JSON Schema names `format_version` among its properties, but not at its top level.
    setup.folder.write("model-file.schema.json", r#"{ "$schema": "https://json-schema.org/draft/2020-12/schema", "properties": { "format_version": { "const": 1 } } }"#);
    setup.folder.write("settings.json", r#"{ "theme": "dark" }"#);
    setup.folder.write("list.json", "[1, 2, 3]");
    setup.folder.write("empty.json", "");

    let listed = setup.ok("list_models", json!({}));
    assert_eq!(listed["models"], json!(["broken.json", "half.json", "line.json"]));
}

#[test]
fn list_models_lists_json_files_in_the_folder_and_below_but_never_crabsims_own() {
    let setup = Setup::new("list");
    setup.folder.write("b.json", SMALL);
    setup.folder.write("a.json", SMALL);
    setup.folder.write("plant/hall 2/line.json", SMALL);
    setup.folder.write("notes.txt", "not a model");
    setup.folder.write(".crabsim/sneaky.json", SMALL);
    // The store exists once a store operation has run.
    setup.ok("query_results", json!({ "sql": "SELECT 1" }));
    assert!(setup.folder.join(".crabsim/results.sqlite").is_file());

    let listed = setup.ok("list_models", json!({}));
    assert_eq!(listed["models"], json!(["a.json", "b.json", "plant/hall 2/line.json"]));
    let under = setup.ok("list_models", json!({ "folder": "plant" }));
    assert_eq!(under["models"], json!(["plant/hall 2/line.json"]));

    assert_eq!(setup.err("list_models", json!({ "folder": ".crabsim" }))["kind"], "outside_models_folder");
    assert_eq!(setup.err("list_models", json!({ "folder": "elsewhere" }))["kind"], "not_found");
}

#[test]
fn read_model_gives_the_files_text_exactly() {
    let setup = Setup::new("read");
    setup.folder.write("small.json", SMALL);
    let read = setup.ok("read_model", json!({ "path": "small.json" }));
    assert_eq!(read["path"], "small.json");
    assert_eq!(read["text"], SMALL);
    assert_eq!(read["changed_outside"], true, "crabsim never saved it");
    assert_eq!(read["file_hash"].as_str().unwrap().len(), 64);
    assert_eq!(setup.err("read_model", json!({ "path": "gone.json" }))["kind"], "not_found");
    assert_eq!(setup.err("read_model", json!({ "path": "notes.txt" }))["kind"], "invalid_input");
}

#[test]
fn write_model_saves_a_valid_model_canonical_and_an_invalid_one_as_given_with_its_problems() {
    let setup = Setup::new("write");
    let written = setup.ok("write_model", json!({ "path": "new/small.json", "text": SMALL }));
    assert_eq!(written, json!({ "path": "new/small.json", "saved": "canonical", "problems": [] }));
    let canonical = crabsim_model::load(SMALL).unwrap().save();
    assert_ne!(canonical, SMALL, "the test needs a model that isn't canonical yet");
    assert_eq!(setup.folder.read("new/small.json"), canonical);

    // A value of the wrong type is never saved (ADR 0044), other problems are.
    let refused = setup.err("write_model", json!({ "path": "draft.json", "text": BROKEN }));
    assert_eq!((&refused["kind"], &refused["problems"][0]["pointer"]), (&json!("invalid_input"), &json!("/instances/0/attributes/interval")), "{refused}");
    assert!(!setup.folder.path.join("draft.json").exists());
    let broken = BROKEN.replace(r#""interval":"soon""#, r#""mu_class":"Nobody""#);
    let written = setup.ok("write_model", json!({ "path": "draft.json", "text": broken }));
    assert_eq!(written["saved"], "as_given");
    assert_eq!(written["problems"], problems_of(&broken));
    assert_eq!(setup.folder.read("draft.json"), broken);

    let not_json = "{ this is work in progress";
    let written = setup.ok("write_model", json!({ "path": "draft.json", "text": not_json, "overwrite": true }));
    assert_eq!(written["saved"], "as_given");
    assert_eq!(setup.folder.read("draft.json"), not_json, "it replaces what was there");
}

#[test]
fn copy_model_copies_but_never_overwrites() {
    let setup = Setup::new("copy");
    setup.folder.write("small.json", SMALL);
    setup.folder.write("other.json", BROKEN);

    let copied = setup.ok("copy_model", json!({ "from": "small.json", "to": "variants/small 2.json" }));
    assert_eq!(copied, json!({ "path": "variants/small 2.json", "changed_outside": true }), "a copy of a file written by hand");
    assert_eq!(setup.folder.read("variants/small 2.json"), SMALL);

    let refused = setup.err("copy_model", json!({ "from": "small.json", "to": "other.json" }));
    assert_eq!(refused["kind"], "already_exists");
    assert_eq!(setup.folder.read("other.json"), BROKEN);
    assert_eq!(setup.err("copy_model", json!({ "from": "gone.json", "to": "x.json" }))["kind"], "not_found");
}

#[test]
fn delete_model_deletes_files_only() {
    let setup = Setup::new("delete");
    setup.folder.write("small.json", SMALL);
    setup.folder.write("plant.json/inside.json", SMALL);
    setup.ok("adopt_model", json!({ "path": "small.json" }));

    assert_eq!(setup.ok("delete_model", json!({ "path": "small.json" })), json!({ "deleted": "small.json" }));
    assert!(!setup.folder.join("small.json").exists());
    assert_eq!(setup.err("delete_model", json!({ "path": "small.json" }))["kind"], "not_found");
    // A folder whose name ends in .json is still a folder.
    assert_eq!(setup.err("delete_model", json!({ "path": "plant.json" }))["kind"], "not_found");
    assert!(setup.folder.join("plant.json/inside.json").is_file());
}

/// Every model operation, on `path`.
fn every_operation_on(path: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("validate_model", json!({ "path": path })),
        ("read_model", json!({ "path": path })),
        ("write_model", json!({ "path": path, "text": SMALL })),
        ("copy_model", json!({ "from": path, "to": "copy.json" })),
        ("copy_model", json!({ "from": "small.json", "to": path })),
        ("delete_model", json!({ "path": path })),
        ("run_scenarios", json!({ "path": path })),
        ("get_status", json!({ "path": path })),
    ]
}

#[test]
fn no_model_operation_reaches_outside_the_models_folder() {
    let outside = TempFolder::new("outside");
    outside.write("secret.json", SMALL);
    let setup = Setup::new("inside");
    setup.folder.write("small.json", SMALL);
    let absolute = outside.join("secret.json").to_string_lossy().into_owned();
    let escapes = [
        "../secret.json".to_string(),
        "plant/../../secret.json".to_string(),
        format!("../{}/secret.json", outside.path.file_name().unwrap().to_string_lossy()),
        absolute,
        "/secret.json".to_string(),
        "C:secret.json".to_string(),
        "small.json:stream".to_string(),
    ];
    for path in &escapes {
        for (name, input) in every_operation_on(path) {
            let error = setup.err(name, input.clone());
            assert_eq!(error["kind"], "outside_models_folder", "{name} {input}: {error}");
        }
    }
    assert_eq!(outside.read("secret.json"), SMALL, "nothing outside changed");
    assert!(!outside.join("copy.json").exists());
}

#[test]
fn crabsims_own_folder_never_changes_through_model_operations() {
    let setup = Setup::new("own-folder");
    setup.folder.write("small.json", SMALL);
    setup.ok("query_results", json!({ "sql": "SELECT 1" }));
    setup.folder.write(".crabsim/notes.json", SMALL);
    let store_before = std::fs::read(setup.folder.join(".crabsim/results.sqlite")).unwrap();

    for path in [".crabsim/notes.json", ".crabsim/results.sqlite", ".CRABSIM/notes.json", "./.crabsim/x.json", "plant/../.crabsim/notes.json"] {
        for (name, input) in every_operation_on(path) {
            let error = setup.err(name, input.clone());
            assert!(["outside_models_folder", "invalid_input"].contains(&error["kind"].as_str().unwrap()), "{name} {input}: {error}");
        }
    }
    assert_eq!(setup.folder.read(".crabsim/notes.json"), SMALL);
    assert_eq!(std::fs::read(setup.folder.join(".crabsim/results.sqlite")).unwrap(), store_before);
}

/// Makes `link` a link to the folder `target`: a junction on Windows, which needs no special
/// rights, and a symbolic link elsewhere.
fn link_folder(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "a junction can be made");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[test]
fn a_link_leading_out_of_the_models_folder_is_refused_and_never_listed() {
    let outside = TempFolder::new("linked-outside");
    outside.write("secret.json", SMALL);
    let setup = Setup::new("links");
    setup.folder.write("small.json", SMALL);
    link_folder(&setup.folder.join("linked"), &outside.path);
    setup.ok("query_results", json!({ "sql": "SELECT 1" }));
    link_folder(&setup.folder.join("into-own"), &setup.folder.join(".crabsim"));
    assert!(setup.folder.join("linked/secret.json").is_file(), "the link works");

    for path in ["linked/secret.json", "linked/new.json", "into-own/results.sqlite.json"] {
        for (name, input) in every_operation_on(path) {
            let error = setup.err(name, input.clone());
            assert_eq!(error["kind"], "outside_models_folder", "{name} {input}: {error}");
        }
    }
    assert_eq!(setup.ok("list_models", json!({}))["models"], json!(["small.json"]));
    assert_eq!(setup.err("list_models", json!({ "folder": "linked" }))["kind"], "outside_models_folder");
    assert_eq!(outside.read("secret.json"), SMALL);
    assert!(!outside.join("new.json").exists());
}

#[test]
fn a_link_that_stays_inside_the_models_folder_is_followed() {
    let setup = Setup::new("inner-link");
    setup.folder.write("real/small.json", SMALL);
    link_folder(&setup.folder.join("alias"), &setup.folder.join("real"));
    assert_eq!(setup.ok("read_model", json!({ "path": "alias/small.json" }))["text"], SMALL);
}

#[test]
fn a_folder_holding_source_code_is_refused_as_a_models_folder() {
    for (what, file) in [("Cargo.toml", "Cargo.toml"), (".git", ".git/HEAD"), ("a .rs file", "deep/down/main.rs")] {
        let folder = TempFolder::new("source");
        folder.write("model.json", SMALL);
        folder.write(file, "");
        let opened = Catalogue::open(Settings::new(&folder.path, Source::Mcp));
        let error = opened.err().unwrap_or_else(|| panic!("a folder holding {what} must be refused"));
        assert_eq!(serde_json::to_value(error.kind).unwrap(), "invalid_input");
        assert!(error.message.contains("source code"), "{error}");
        assert!(!folder.join(".crabsim").exists(), "nothing was written");
    }
    let missing = Catalogue::open(Settings::new(std::env::temp_dir().join("crabsim-no-such-folder"), Source::Cli));
    assert_eq!(serde_json::to_value(missing.err().unwrap().kind).unwrap(), "not_found");
}

#[test]
fn a_code_modules_sources_may_sit_in_the_code_folder() {
    let folder = TempFolder::new("code-sources");
    folder.write("model.json", SMALL);
    folder.write("code/routing.wasm", "");
    folder.write("code/routing/Cargo.toml", "");
    folder.write("code/routing/src/lib.rs", "");
    assert!(Catalogue::open(Settings::new(&folder.path, Source::Mcp)).is_ok());
    // Only the models folder's own `code/`.
    let folder = TempFolder::new("code-deeper");
    folder.write("model.json", SMALL);
    folder.write("lines/code/lib.rs", "");
    assert!(Catalogue::open(Settings::new(&folder.path, Source::Mcp)).is_err());
}

#[test]
fn the_repositorys_own_models_folder_opens_but_the_repository_doesnt() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    assert!(Catalogue::open(Settings::new(repository.join("models"), Source::Cli)).is_ok());
    assert!(Catalogue::open(Settings::new(&repository, Source::Cli)).is_err());
    let catalogue = Catalogue::open(Settings::new(repository.join("models"), Source::Cli)).unwrap();
    let valid = catalogue.call("validate_model", json!({ "text": demo_text() })).unwrap();
    assert_eq!(valid["valid"], true);
}

#[test]
fn crabsims_own_folder_is_refused_even_before_it_exists() {
    let setup = Setup::new("no-own-folder-yet");
    // Opening marks a new folder as read in (ADR 0040), so crabsim's folder is taken away again.
    std::fs::remove_dir_all(setup.folder.join(".crabsim")).unwrap();
    let error = setup.err("write_model", json!({ "path": ".crabsim/results.json", "text": SMALL }));
    assert_eq!(error["kind"], "outside_models_folder");
    assert!(!setup.folder.join(".crabsim").exists());
}

#[test]
fn a_link_round_in_a_circle_doesnt_stop_list_models() {
    let setup = Setup::new("circle");
    setup.folder.write("plant/small.json", SMALL);
    link_folder(&setup.folder.join("plant").join("again"), &setup.folder.path);
    assert_eq!(setup.ok("list_models", json!({}))["models"], json!(["plant/small.json"]));
}

#[test]
fn a_link_round_in_a_circle_doesnt_stop_opening_the_folder() {
    let folder = TempFolder::new("circle-open");
    folder.write("plant/small.json", SMALL);
    link_folder(&folder.join("plant").join("again"), &folder.path);
    assert!(Catalogue::open(Settings::new(&folder.path, Source::Mcp)).is_ok());
}

/// Asked for no topic, `model_file_format` answers with the topic `overview`. In the owner's battery
/// trial (2026-12-02) an agent then asked for `overview` by name and was refused, so the name it
/// gives is one it takes, and its input names every topic it takes.
#[test]
fn the_overview_is_a_topic_by_name_too() {
    let setup = Setup::new("format-overview");
    let unnamed = setup.ok("model_file_format", json!({}));
    let named = setup.ok("model_file_format", json!({ "topic": "overview" }));
    assert_eq!(named["topic"], json!("overview"));
    assert_eq!(named["text"], unnamed["text"]);
    let refused = setup.err("model_file_format", json!({ "topic": "belts" }));
    assert!(refused["message"].as_str().unwrap().contains("overview, objects"), "{refused}");
    let info = setup.catalogue.operations().into_iter().find(|operation| operation.name == "model_file_format").unwrap();
    let input = serde_json::to_string(&info.input_schema).unwrap();
    for (name, _) in unnamed["topics"].as_array().unwrap().iter().map(|topic| (topic["name"].as_str().unwrap(), ())) {
        assert!(input.contains(name), "the input names `{name}`: {input}");
    }
}
