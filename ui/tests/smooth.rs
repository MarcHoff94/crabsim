//! The window has to stay smooth on a large model too: what a change made in it costs the drawing
//! thread, the change itself and picking the saved file up. No window.

use crabsim::Position;
use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_ui::workspace::{ModelChange, Workspace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Instant;

/// The demo with a work plan as long as the trial network's, about 3 MB of text.
fn folder_with_a_long_plan(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let mut model: Value = serde_json::from_str(include_str!("../../models/demo.json")).unwrap();
    let station = model["instances"].as_array().unwrap().iter().find(|instance| instance["class"] != "Source").unwrap()["name"].clone();
    let plan: Vec<Value> = (0..65_535).map(|_| json!({ "at": station })).collect();
    let mut classes = model["classes"].as_array().cloned().unwrap_or_default();
    classes.push(json!({ "name": "Long", "parent": "MU", "attributes": { "work_plan": plan } }));
    model["classes"] = Value::Array(classes);
    let user = Catalogue::open(Settings::new(&folder, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
    folder
}

/// The least of three times, in milliseconds.
fn least(mut what: impl FnMut()) -> f64 {
    (0..3)
        .map(|_| {
            let from = Instant::now();
            what();
            from.elapsed().as_secs_f64() * 1000.0
        })
        .fold(f64::MAX, f64::min)
}

fn picked_up(workspace: &mut Workspace) {
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
}

/// `cargo test -p crabsim-ui --profile ui --test smooth -- --nocapture` prints the times.
#[test]
fn a_change_on_a_large_model_reads_it_no_more_than_it_must() {
    let folder = folder_with_a_long_plan("smooth");
    let text = std::fs::read_to_string(folder.join("line.json")).unwrap();
    let read = least(|| drop(crabsim_model::load(&text).unwrap()));
    let mut workspace = Workspace::open(&folder);
    assert!(workspace.open_model("line.json"));
    let folder_added_and_removed = least(|| {
        workspace.add_folder("Cells", false).unwrap();
        picked_up(&mut workspace);
        assert_eq!(workspace.model().folders(), ["Cells"]);
        workspace.remove_folder("Cells", false).unwrap();
        picked_up(&mut workspace);
        assert!(workspace.model().folders().is_empty());
    });
    let first = workspace.model().instances[0].name.clone();
    let mut x = 0.0;
    let moved = least(|| {
        x += 1.0;
        workspace.move_instance(&first, Position { x, y: 0.0, z: 0.0 }, false).unwrap();
        picked_up(&mut workspace);
    });
    let attributes = least(|| drop(workspace.attributes(&first).unwrap()));
    println!("reading the file {read:.0} ms; a folder added or removed {:.0} ms; an object moved {moved:.0} ms; an object's values {attributes:.0} ms", folder_added_and_removed / 2.0);
    // Against reading the file once on the same machine, so a slow one passes too. A debug build
    // checks its shortcuts by reading the model again.
    if !cfg!(debug_assertions) {
        assert!(folder_added_and_removed / 2.0 < 3.0 * read, "a folder reads the whole file several times over");
        assert!(moved < 8.0 * read, "a move reads the whole file many times over");
        assert!(attributes < read, "an object's values read the whole file again");
    }
    let _ = std::fs::remove_dir_all(&folder);
}
