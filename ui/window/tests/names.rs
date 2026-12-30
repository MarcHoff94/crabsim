//! A figure and an attribute each have one name in the window, the one a model file, an
//! expectation, the results store and an agent use (ADR 0045). These tests go through every one of
//! them and fail when the window shows another name for it.

use crabsim::ObjectKind;
use crabsim::figures::Figure;
use crabsim_catalogue::{for_tests, Source};
use crabsim_model::Attribute;
use crabsim_window::figures;
use crabsim_window::stored::StoredRun;
use crabsim_window::workspace::Workspace;
use serde_json::{json, Map, Value};
use std::path::Path;

/// The source of the window: every file it is drawn from, by name.
fn sources() -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<_> = [folder.join("window"), folder].iter().flat_map(|folder| std::fs::read_dir(folder).unwrap()).map(|entry| entry.unwrap().path()).filter(|path| path.extension().is_some_and(|end| end == "rs")).collect();
    files.sort();
    files
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).unwrap();
            // Its own tests come last in a file and draw nothing.
            let drawn = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or_default().to_string();
            (path.file_name().unwrap().to_string_lossy().into_owned(), drawn)
        })
        .collect()
}

/// Each string literal in `source`, with the line it begins on.
fn literals(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (at, line) in source.lines().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let mut rest = line;
        while let Some(start) = rest.find('"') {
            let mut end = start + 1;
            let bytes = rest.as_bytes();
            while end < bytes.len() && bytes[end] != b'"' {
                end += if bytes[end] == b'\\' { 2 } else { 1 };
            }
            if end >= bytes.len() {
                break;
            }
            found.push((at + 1, rest[start + 1..end].to_string()));
            rest = &rest[end + 1..];
        }
    }
    found
}

/// Another name for a figure or an attribute called `name`: its words, with or without the unit it
/// ends in. A name of one word has none.
fn in_words(name: &str) -> Vec<String> {
    if !name.contains('_') {
        return Vec::new();
    }
    let short = ["_share", "_per_hour", "_s"].iter().find_map(|unit| name.strip_suffix(unit)).unwrap_or(name);
    [name, short].iter().filter(|name| name.contains('_') || **name == "throughput").map(|name| name.replace('_', " ")).collect()
}

/// What isn't another name of a figure or an attribute though it reads like one: the glossary's
/// name of a thing.
const THINGS: [&str; 1] = ["mu class"];

/// Names the window once had for a figure, beside those `in_words` gives.
const FORMER: [&str; 22] = [
    "Busy, full", "Busy share", "Blocked share", "Idle share", "Failed share", "every place in work", "start taken", "room at its start", "with free places", "Out at the front",
    "Out at the back", "Out at the left", "Out at the right", "Length taken", "Most length taken", "Mean crossing", "Longest crossing", "MUs in", "MUs out", "Most MUs", "Fewest MUs", "On plan",
];

#[test]
fn no_label_in_the_window_is_another_name_of_a_figure_or_an_attribute() {
    let figures = Figure::ALL.map(Figure::name);
    let attributes = Attribute::ALL.map(Attribute::name);
    let mut others: Vec<(String, &str)> = figures.iter().chain(&attributes).flat_map(|name| in_words(name).into_iter().map(move |words| (words, *name))).collect();
    others.extend(FORMER.map(|former| (former.to_lowercase(), "a figure")));
    let mut wrong = Vec::new();
    for (file, source) in sources() {
        for (line, text) in literals(&source) {
            let label = text.trim().trim_end_matches(':').to_lowercase();
            if THINGS.contains(&label.as_str()) {
                continue;
            }
            if let Some((_, name)) = others.iter().find(|(words, _)| *words == label) {
                wrong.push(format!("{file}:{line} says \"{text}\" for {name}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn every_figure_is_shown_by_its_name_in_statistics_and_a_run_s_tables() {
    for figure in Figure::ALL {
        assert_eq!(figures::header(figure).replace('\n', ""), figure.name());
    }
    // A stored run with every figure for every kind of object has a column for each the store
    // keeps, under its name, or it couldn't be found in the Runs tab.
    let stored: Vec<&str> = Figure::ALL
        .into_iter()
        .filter(|figure| !figure.kinds().is_empty())
        .filter(|figure| !matches!(figure, Figure::Mus | Figure::LeadTime | Figure::State | Figure::Count | Figure::OwnAttribute))
        .map(Figure::name)
        .collect();
    let all: Map<String, Value> = stored.iter().map(|name| (name.to_string(), json!(1.0))).collect();
    let every = json!({ "objects": [{ "name": "All", "class": "Station", "built_in_class": "Station", "figures": all }] });
    let run = StoredRun::from_answers(&json!({}), &every, &json!({}), 1);
    let columns: Vec<&str> = run.tables[0].columns.iter().map(|column| column.figure()).collect();
    for name in &stored {
        assert!(columns.contains(name), "{name} has no column");
    }
    for name in crabsim_window::paths::FIGURES {
        assert!(Figure::named(name).is_some_and(|figure| figure.kinds().len() == 6), "{name}: a figure of every object");
        assert_eq!(crabsim_window::paths::Weigh::Figure(name).label(), name);
    }
    for kind in [ObjectKind::Source, ObjectKind::Station, ObjectKind::Buffer, ObjectKind::Drain, ObjectKind::Conveyor, ObjectKind::CrossConveyor] {
        assert!(figures::shown(kind).iter().all(|figure| figure.applies_to(kind)), "{kind:?}");
    }
}

#[test]
fn every_attribute_is_shown_by_its_name() {
    let mut shown = Vec::new();
    for built_in in crabsim_window::stored::EVERY_OBJECT {
        let model = json!({ "format_version": 5, "instances": [{ "name": "It", "class": built_in, "position": { "x": 0, "y": 0 } }], "connections": [] });
        let folder = std::env::temp_dir().join(format!("crabsim-names-{built_in}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for_tests::put_in(&folder, "it.json", model.to_string());
        let mut workspace = Workspace::open_with(for_tests::settings(&folder, Source::Ui));
        assert!(workspace.open_model("it.json"), "{built_in}");
        for view in workspace.attributes("It").unwrap() {
            assert!(Attribute::ALL.iter().any(|attribute| attribute.name() == view.attribute), "{} isn't an attribute's name", view.attribute);
            shown.push(view.attribute);
        }
        // A class's window has `own_attributes` too, which an instance can't declare.
        shown.extend(workspace.class_attributes(built_in).unwrap().into_iter().map(|view| view.attribute));
        std::fs::remove_dir_all(&folder).unwrap();
    }
    for name in crabsim_window::attributes::weighable() {
        assert!(Attribute::ALL.iter().any(|attribute| attribute.name() == name), "{name}");
    }
    for attribute in Attribute::ALL {
        let of_an_object = crabsim_window::stored::EVERY_OBJECT.iter().any(|built_in| attribute.applies_to(built_in));
        assert!(!of_an_object || shown.iter().any(|name| name == attribute.name()), "no window shows {}", attribute.name());
    }
}
