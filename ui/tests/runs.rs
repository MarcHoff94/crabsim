//! The Runs tab (spec issue 255, PR 3): the folder's runs, newest first, an experiment's variants
//! grouped under it, and the experiment's table as the window shows it. No window.

use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_ui::runs::{grouped, Runs};
use crabsim_ui::workspace::Workspace;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Source every 10 s into a Press of 8 s, then Out: about 360 an hour, agreed as at least 300.
const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
  {"name":"Press","class":"Station","position":{"x":3,"y":0},"attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain","position":{"x":6,"y":0}}],"connections":[
  {"from":"In","to":"Press","exit":1,"entrance":1},
  {"from":"Press","to":"Out","exit":1,"entrance":1}],
  "expectations":[{"id":"e1","text":"Out.throughput_per_hour since start >= 300/h","stage":"validation"}]}"#;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-runs-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        let user = Catalogue::open(Settings::new(&path, Source::Cli)).unwrap();
        user.call("write_model", json!({ "path": "line.json", "text": LINE })).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A run on its own, then an experiment of the line and two variants, its Press slower.
fn runs(workspace: &Workspace) -> String {
    let catalogue = workspace.catalogue().unwrap();
    catalogue.call("start_run", json!({ "model": "line.json", "length": "4h", "observations": 3, "label": "alone" })).unwrap();
    let started = catalogue
        .call(
            "start_run",
            json!({ "model": "line.json", "length": "4h", "observations": 3, "label": "press", "variants": [
                { "label": "9 s", "commands": "set Press.process_time 9" },
                { "label": "13 s", "commands": "set Press.process_time 13" }
            ] }),
        )
        .unwrap();
    workspace.wait_for_runs();
    started["run"].as_str().unwrap().to_string()
}

#[test]
fn the_runs_list_groups_an_experiments_variants_under_it_newest_first() {
    let folder = Folder::new("list");
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("line.json"));
    workspace.wait_for_runs();
    let experiment = runs(&workspace);

    let rows = workspace.runs().unwrap();
    // The check opening the model ran is a stage's, not listed; the experiment is newest.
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
    let going = crabsim_ui::runs::RunRow { ended: 1, ..alone.clone() };
    assert_eq!(going.observations_words(), "1/3 obs.");

    // Folding and opening, as the tab does.
    let mut tab = Runs { rows: Some(Ok(rows)), ..Runs::default() };
    assert!(!tab.is_unfolded(&experiment));
    tab.toggle(&experiment);
    assert!(tab.is_unfolded(&experiment));
    tab.toggle(&experiment);
    assert!(!tab.is_unfolded(&experiment));
    tab.open_table(&experiment);
    assert_eq!(tab.open.as_deref(), Some(experiment.as_str()));
    assert!(!tab.going(), "everything finished");
    tab.close_table();
    assert!(tab.open.is_none() && tab.table.is_none());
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
    let mut workspace = Workspace::open(&folder.0);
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
