//! The Status window's mix check for a "needed" line (spec issue 255, PR 4): worked out without a
//! run through `query_model`, in words. No window.

use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_window::status::is_needed_line;
use crabsim_window::workspace::Workspace;
use serde_json::json;

#[test]
fn the_mix_check_says_the_lines_mix_the_models_and_how_many_stations_are_needed() {
    let path = std::env::temp_dir().join(format!("crabsim-ui-needed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    let text = json!({
        "format_version": 3,
        "classes": [
            { "name": "Frame", "parent": "MU" },
            { "name": "Door", "parent": "MU" },
            { "name": "Weld", "parent": "Station", "attributes": { "process_time": { "rules": ["when class = Frame then 90s"], "default": "30" } } }
        ],
        "instances": [
            { "name": "Frames", "class": "Source", "attributes": { "interval": "200", "mu_class": "Frame" } },
            { "name": "Doors", "class": "Source", "attributes": { "interval": "100", "mu_class": "Door" } },
            { "name": "Weld 1", "class": "Weld" },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "Frames", "to": "Weld 1", "exit": 1, "entrance": 1 },
            { "from": "Doors", "to": "Weld 1", "exit": 1, "entrance": 2 },
            { "from": "Weld 1", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "expectations": [{ "id": "welds", "text": "Weld.count = needed for 48/h, 25% Frame" }]
    });
    Catalogue::open(for_tests::settings(&path, Source::Cli)).unwrap().call("write_model", json!({ "path": "line.json", "text": text.to_string() })).unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&path, Source::Ui));
    assert!(workspace.open_model("line.json"));
    assert!(is_needed_line("Weld.count = needed for 48/h, 25% Frame"));
    assert!(!is_needed_line("Weld 1.working_share since start >= 50%"));
    let words = workspace.check_mix("welds", "Weld.count = needed for 48/h, 25% Frame").unwrap();
    assert_eq!(
        words,
        [
            "The line's mix: 25% Frame, 75% Door",
            "The model sends 33.33% Frame, 66.67% Door: further from the line's than its tolerance, so a run won't meet it",
            "Weld has 1, 1 needed: 48/h × 45s mean ÷ capacity 1 = 0.6, so 1",
        ]
    );
    workspace.wait_for_runs();
    drop(workspace);
    let _ = std::fs::remove_dir_all(&path);
}
