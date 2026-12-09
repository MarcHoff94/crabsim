//! Slimmer answers (spec issue 258, PR 3), through `call(name, JSON)`: `get_attributes` without
//! what isn't set and an equal model hash unless `all`, and `run_results` by default with only
//! what decides unless `figures: "all"`.

mod common;

use common::{write_models, Setup};
use serde_json::{json, Value};

#[test]
fn get_attributes_leaves_out_what_is_set_nowhere_and_an_equal_model_hash_unless_all() {
    let setup = Setup::new("slim-attributes");
    write_models(&setup.folder);
    let slim = setup.ok("get_attributes", json!({ "path": "demo.json", "target": { "class": "Buffer" } }));
    common::assert_fits_its_schema(&setup.catalogue, "get_attributes", &slim);
    let from = |got: &Value| got["attributes"].as_array().unwrap().iter().map(|attribute| attribute["from"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(!from(&slim).iter().any(|from| from == "not_set"), "{slim:#}");
    assert!(slim.get("model_hash").is_none(), "crabsim saved it, so the hashes are equal");
    assert!(slim["file_hash"].is_string());

    let all = setup.ok("get_attributes", json!({ "path": "demo.json", "target": { "class": "Buffer" }, "all": true }));
    assert!(from(&all).iter().any(|from| from == "not_set"), "histogram_bar_width is set nowhere: {all:#}");
    assert_eq!(all["model_hash"], all["file_hash"]);
    assert!(from(&all).len() > from(&slim).len());
}

#[test]
fn run_results_gives_by_default_the_drains_throughput_and_lead_time_the_verdicts_and_the_bottleneck() {
    let setup = Setup::new("slim-results");
    write_models(&setup.folder);
    let run = setup.start(json!({ "model": "wide-line.json", "seed": 3, "length": "4:00:00", "observations": 2 }));
    setup.finished(&run);
    let slim = setup.ok("run_results", json!({ "run": run }));
    common::assert_fits_its_schema(&setup.catalogue, "run_results", &slim);
    let objects = slim["objects"].as_array().unwrap();
    assert!(!objects.is_empty());
    for object in objects {
        assert_eq!(object["built_in_class"], "Drain", "{object:#}");
        let figures: Vec<&String> = object["figures"].as_object().unwrap().keys().collect();
        assert_eq!(figures, ["mean_lead_time_s", "throughput_per_hour"], "{object:#}");
    }
    let bottleneck = &slim["bottleneck"];
    let found = setup.ok("find_bottleneck", json!({ "run": run }));
    assert_eq!(bottleneck, &found["likely"], "the same rule as find_bottleneck");
    assert!(bottleneck["upstream"].is_array() && bottleneck["instance"].is_string());

    let all = setup.ok("run_results", json!({ "run": run, "figures": "all" }));
    assert!(all.get("bottleneck").is_none());
    assert!(all["objects"].as_array().unwrap().len() > objects.len(), "the summary of every figure has the busiest and most blocked too");
    assert!(all.to_string().len() > slim.to_string().len());
    let named = setup.ok("run_results", json!({ "run": run, "objects": ["W5"] }));
    assert!(named["objects"][0]["figures"]["working_share"].is_object(), "objects named give every figure, as before");
}
