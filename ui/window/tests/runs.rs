//! The Runs tab (spec issue 255, PR 3): the project's runs, newest first, an experiment's variants
//! grouped under it, and the experiment's table as the window shows it. No window.

use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_window::runs::{grouped, Runs, Shown};
use crabsim_window::workspace::Workspace;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Source every 10 s into a Press of 8 s, then Out: about 360 an hour, agreed as at least 300.
const LINE: &str = r#"{"format_version":4,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Press","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Press","exit":1,"entrance":1},
  {"from":"Press","to":"Out","exit":1,"entrance":1}],
  "expectations":[{"id":"e1","text":"Out.throughput_per_hour since start >= 300/h","scenarios":["A shift"]}],
  "scenarios":[{"name":"A shift","length":"4h","observations":3}]}"#;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-runs-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let user = Catalogue::open(for_tests::settings(&path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A run on its own, then an experiment of the line and two variants, its Press slower, both in
/// a scenario, whose expectations they judge.
fn runs(workspace: &Workspace) -> String {
    let catalogue = workspace.catalogue().unwrap();
    catalogue.call("start_run", json!({ "model": "line.json", "scenario": "A shift", "label": "alone" })).unwrap();
    let started = catalogue
        .call(
            "start_run",
            json!({ "model": "line.json", "scenario": "A shift", "label": "press", "variants": [
                { "label": "9 s", "commands": "set Press.process_time 9" },
                { "label": "13 s", "commands": "set Press.process_time 13" }
            ] }),
        )
        .unwrap();
    workspace.wait_for_runs();
    started["run"].as_str().unwrap().to_string()
}

#[test]
fn a_runs_bottleneck_comes_with_what_is_next_in_line_and_how_close_it_is() {
    let folder = Folder::new("next");
    let user = Catalogue::open(for_tests::settings(&folder.0, Source::Cli)).unwrap();
    let paint = LINE.replace(r#"{"name":"Out","class""#, r#"{"name":"Paint","class":"Station","position":{"x":3,"y":3},"attributes":{"process_time":"7.9"}},{"name":"Out","class""#).replace(
        r#"{"from":"Press","to":"Out","exit":1,"entrance":1}"#,
        r#"{"from":"Press","to":"Paint","exit":1,"entrance":1},{"from":"Paint","to":"Out","exit":1,"entrance":1}"#,
    );
    user.call("write_model", json!({ "path": "two.json", "text": paint })).unwrap();
    drop(user);
    let workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    let started = workspace.catalogue().unwrap().call("start_run", json!({ "model": "two.json", "length": "4h", "observations": 2 })).unwrap();
    workspace.wait_for_runs();

    let run = workspace.run_results(started["run"].as_str().unwrap(), 2).unwrap();
    let likely = run.bottleneck.expect("two Stations");
    assert_eq!((likely.instance.as_str(), likely.next.len(), likely.next[0].0.as_str()), ("Press", 1, "Paint"));
    let behind = likely.full_or_interrupted - likely.next[0].1;
    assert!(behind > 0.0 && behind < 0.02, "a hundredth behind: {behind}");
}

#[test]
fn quick_runs_are_marked_and_can_be_hidden() {
    let folder = Folder::new("quick");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    let catalogue = workspace.catalogue().unwrap();
    catalogue.call("start_run", json!({ "model": "line.json", "length": "1h", "observations": 1, "label": "checked" })).unwrap();
    let quick = catalogue.call("start_run", json!({ "model": "line.json", "length": "1h", "quick": true, "label": "try" })).unwrap()["run"].as_str().unwrap().to_string();
    workspace.wait_for_runs();

    let mut runs = Runs { rows: Some(workspace.runs()), ..Runs::default() };
    let marked = |runs: &Runs| runs.visible(Some("line.json")).iter().map(|run| (run.label.clone().unwrap_or_default(), run.quick)).collect::<Vec<_>>();
    assert_eq!(marked(&runs), [("try".to_string(), true), ("checked".to_string(), false)]);
    assert!(runs.any_quick(Some("line.json")) && !runs.any_quick(Some("other.json")), "nothing to hide for another model");
    assert!(workspace.run_results(&quick, 1).unwrap().quick, "its results say so too");
    runs.hide_quick = true;
    assert_eq!(marked(&runs), [("checked".to_string(), false)]);
    // A link to a quick run lists them again, or the run shown would have no row.
    runs.go_to(&quick);
    assert_eq!(marked(&runs).len(), 2);
}

#[test]
fn the_runs_list_groups_an_experiments_variants_under_it_newest_first() {
    let folder = Folder::new("list");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    let experiment = runs(&workspace);

    let rows = workspace.runs().unwrap();
    // The check opening the model ran is a check's, not listed; the experiment is newest.
    assert_eq!(rows.len(), 2, "{rows:#?}");
    let (newest, alone) = (&rows[0], &rows[1]);
    assert_eq!(newest.id, experiment);
    assert!(newest.is_experiment());
    assert_eq!(newest.name(), format!("press ({experiment})"));
    assert_eq!(newest.variants.iter().map(|variant| variant.label.as_deref()).collect::<Vec<_>>(), [Some("9 s"), Some("13 s")], "in the order given");
    assert!(newest.variants.iter().all(|variant| variant.state == "done" && variant.observations == 3), "{:#?}", newest.variants);
    assert!(!alone.is_experiment());
    assert_eq!((alone.label.as_deref(), alone.model.as_str()), (Some("alone"), "line.json"));
    // The observations ended are counted by the list's own query (issue 292): all of them, once done.
    assert_eq!((alone.ended, alone.observations_words().as_str()), (3, "3 obs."));
    let going = crabsim_window::runs::RunRow { ended: 1, ..alone.clone() };
    assert_eq!(going.observations_words(), "1/3 obs.");

    // Folding and opening, as the tab does.
    let mut tab = Runs { rows: Some(Ok(rows)), ..Runs::default() };
    assert!(!tab.is_unfolded(&experiment));
    tab.toggle(&experiment);
    assert!(tab.is_unfolded(&experiment));
    tab.toggle(&experiment);
    assert!(!tab.is_unfolded(&experiment));
    tab.show(Shown::Experiment(experiment.clone()));
    assert_eq!(tab.shown_experiment(), Some(experiment.as_str()));
    assert!(tab.wants_reading(), "its table is read once shown");
    assert!(!tab.going(), "everything finished");
    tab.close();
    assert!(tab.shown.is_none() && tab.table.is_none());

    // A link to a variant shows its own results and unfolds its experiment; to the experiment, its table.
    let variant = tab.rows.as_ref().unwrap().as_ref().unwrap()[0].variants[1].id.clone();
    tab.go_to(&variant);
    assert_eq!(tab.shown_run(), Some(variant.as_str()));
    assert!(tab.is_unfolded(&experiment));
    tab.go_to(&experiment);
    assert_eq!(tab.shown_experiment(), Some(experiment.as_str()));
}

#[test]
fn a_runs_results_show_its_settings_verdicts_and_every_objects_figures_and_are_kept_once_it_ended() {
    let folder = Folder::new("results");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    runs(&workspace);
    let rows = workspace.runs().unwrap();
    let alone = rows.iter().find(|row| row.label.as_deref() == Some("alone")).unwrap().clone();

    let run = workspace.run_results(&alone.id, alone.ended).unwrap();
    assert_eq!((run.id.as_str(), run.label.as_deref(), run.observations, run.state.as_str()), (alone.id.as_str(), Some("alone"), 3, "done"));
    assert!(run.settings_words().contains("3 observations"), "{}", run.settings_words());
    assert_eq!(run.verdicts.len(), 1);
    assert_eq!((run.verdicts[0].id.as_str(), run.verdicts[0].verdict.as_str()), ("e1", "met"));
    assert_eq!(run.bottleneck.as_ref().map(|likely| likely.instance.as_str()), Some("Press"));
    let headings: Vec<&str> = run.tables.iter().map(|table| table.heading).collect();
    assert_eq!(headings, ["Drains", "Stations", "Sources"]);
    let press = &run.table("Stations").unwrap().rows[0];
    assert_eq!(press.0, "Press");
    let busy = run.table("Stations").unwrap().columns.iter().position(|column| column.figure() == "working_share").unwrap();
    let busy = press.1[busy].expect("a busy share");
    assert!((busy.mean - 0.8).abs() < 0.05 && busy.ci95.is_some(), "{busy:?}");

    // The open model is the one it ran, until the file changes.
    assert!(!alone.older(workspace.model_hash()), "{:?} against {:?}", alone.model_hash, workspace.model_hash());
    assert!(alone.older(Some("another")));
    let probe = Runs { rows: Some(Ok(rows.clone())), ..Runs::default() };
    let variant = rows.iter().find(|row| row.is_experiment()).unwrap().variants[0].id.clone();
    assert!(!probe.older(&variant, workspace.model_hash()), "a variant is as old as its base, though its commands changed the model it ran");

    // Once ended it is kept: shown again, it needs no reading.
    let mut tab = Runs { rows: Some(Ok(rows)), ..Runs::default() };
    tab.show(Shown::Run(alone.id.clone()));
    assert!(tab.wants_reading());
    let question = tab.ask(&alone.id).unwrap();
    assert_eq!(tab.ask(&alone.id), None, "one question at a time");
    tab.read_run(question, Ok(run.clone()));
    tab.close();
    tab.show(Shown::Run(alone.id.clone()));
    assert!(!tab.wants_reading(), "a run that ended is kept");
    tab.forget_kept(&alone.id);
    assert!(tab.wants_reading(), "relabelled or forgotten, it is read again");
    let late = tab.ask(&alone.id).unwrap();
    tab.forget_kept(&alone.id);
    tab.read_run(late, Ok(run));
    assert!(tab.unread() && tab.kept.is_empty(), "an answer from before it was relabelled doesn't count");

    // The list shows the open model's runs, found by a search.
    assert_eq!(tab.visible(Some("line.json")).len(), 2);
    assert!(tab.visible(Some("other.json")).is_empty());
    tab.all_models = true;
    assert_eq!(tab.visible(Some("other.json")).len(), 2);
    tab.search = "ALONE".to_string();
    assert_eq!(tab.visible(None).iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), [alone.id.as_str()]);
    tab.search = "13 s".to_string();
    assert_eq!(tab.visible(None).len(), 1, "an experiment is found by a variant's label");

    // What its line is about, for the verdict badges.
    let judged = workspace.judged(&alone.id).unwrap();
    assert_eq!((judged["e1"].subject.as_str(), judged["e1"].aggregate.as_str()), ("Out", "one"));

    // Label and forget, as its right-click menu does.
    workspace.label_run(&alone.id, Some("by hand")).unwrap();
    assert_eq!(workspace.run_results(&alone.id, 3).unwrap().label.as_deref(), Some("by hand"));
    workspace.forget_run(&alone.id).unwrap();
    assert!(workspace.runs().unwrap().iter().all(|row| row.id != alone.id));
}

#[test]
fn a_variant_whose_base_isnt_read_shows_alone_and_a_queued_run_keeps_the_tab_reading() {
    let answer = json!({ "rows": [
        ["run-9", "late", "line.json", "running", 2, "t9", "run-7"],
        ["run-8", null, "line.json", "queued", 2, "t8", "run-1"],
        ["run-7", null, "line.json", "finished", 2, "t7", "run-7"]
    ] });
    let rows = grouped(&answer);
    assert_eq!(rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["run-8", "run-7"]);
    assert_eq!(rows[1].variants[0].name(), "late (run-9)");
    let tab = Runs { rows: Some(Ok(rows)), ..Runs::default() };
    assert!(tab.going());
}

#[test]
fn the_experiments_table_gives_each_variants_figures_its_difference_from_the_base_and_its_lines() {
    let folder = Folder::new("table");
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    let experiment = runs(&workspace);

    let table = workspace.experiment_table(&experiment).unwrap();
    assert_eq!((table.experiment.as_str(), table.model.as_str(), table.observations), (experiment.as_str(), "line.json", 3));
    assert_eq!(table.figures, ["Out.throughput_per_hour"]);
    assert!(!table.going());
    let labels: Vec<&str> = table.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, ["press", "9 s", "13 s"]);

    let (base, slower) = (&table.rows[0], &table.rows[2]);
    assert!(base.base && !slower.base);
    let base_cell = base.cells[0].as_ref().unwrap();
    assert!(base_cell.difference.is_none(), "the base has no difference");
    assert!((base_cell.mean - 360.0).abs() < 10.0, "{base_cell:?}");
    assert_eq!(base.lines_text(), "all met");

    // A Press of 13 s makes about 277 an hour, clearly fewer than the base, and misses the line.
    let cell = slower.cells[0].as_ref().unwrap();
    assert!((cell.mean - 277.0).abs() < 10.0, "{cell:?}");
    assert!(cell.clear(), "{cell:?}");
    assert!(cell.difference_text().unwrap().starts_with('-'), "{:?}", cell.difference_text());
    assert_eq!(slower.lines_text(), "not met: e1");
    assert!(slower.changes.contains("Press.process_time 13"), "{}", slower.changes);
}

#[test]
fn another_model_opening_closes_what_shows_unless_it_is_that_models_or_every_model_is_listed() {
    let answer = json!({ "rows": [
        ["run-3", "late", "other.json", "done", 2, "t3", null],
        ["run-2", "fast", "line.json", "done", 2, "t2", "run-1"],
        ["run-1", "press", "line.json", "done", 2, "t1", null]
    ] });
    let mut runs = Runs { rows: Some(Ok(grouped(&answer))), ..Runs::default() };
    let shown = [Shown::Experiment("run-1".into()), Shown::Run("run-2".into())];
    for shown in shown {
        runs.show(shown.clone());
        runs.close_another_models(Some("line.json"));
        assert_eq!(runs.shown, Some(shown.clone()), "the same model's stays, a variant's too");
        runs.all_models = true;
        runs.close_another_models(Some("other.json"));
        assert_eq!(runs.shown, Some(shown), "listed on the left, so it stays");
        // Another model opening, or All models unticked while it is open.
        runs.all_models = false;
        runs.close_another_models(Some("other.json"));
        assert_eq!(runs.shown, None);
    }
}

/// Issue 383: the tab said "No runs of this model yet" after a check had named run-1 and run-2.
#[test]
fn an_empty_list_says_that_checks_are_not_in_it() {
    let mut runs = Runs { rows: Some(Ok(Vec::new())), ..Runs::default() };
    assert!(runs.why_empty(Some("line.json")).contains("that check a scenario aren't listed here"));
    runs.all_models = true;
    assert!(runs.why_empty(Some("line.json")).contains("that check a scenario aren't listed here"));
    runs.search = "press".to_string();
    assert_eq!(runs.why_empty(Some("line.json")), "No runs found.");
}
