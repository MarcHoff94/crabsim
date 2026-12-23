//! Variants (spec issue 255, PR 1), through `call(name, JSON)`: an experiment runs a model and
//! variants of it, each a run of its own with the same seeds, never saving a variant, and
//! `experiment_table` compares them, with differences from the base and the agreed lines.

mod common;

use common::Setup;
use serde_json::{json, Value};

/// In every 10 s, into a Mill of 12 s that fails now and then, then Out: the Mill can't keep up.
/// The line agreed wants 300 an hour out.
fn line() -> String {
    json!({
        "format_version": 4,
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10" } },
            { "name": "Mill", "class": "Station", "attributes": {
                "process_time": "12",
                "failures": [{ "name": "Wear", "availability": 0.9, "repair_time": { "erlang": { "mean": "00:01:00", "k": 2 } } }]
            } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "In", "to": "Mill", "exit": 1, "entrance": 1 },
            { "from": "Mill", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "expectations": [{ "id": "e1", "text": "Out.throughput_per_hour since start >= 300/h", "scenarios": ["With breakdowns"] }],
        "scenarios": [{ "name": "With breakdowns", "length": "8h", "observations": 4 }]
    })
    .to_string()
}

fn faster(label: &str, time: &str) -> Value {
    json!({ "label": label, "commands": format!("set Mill.process_time {time}") })
}

fn setup(name: &str) -> Setup {
    let setup = Setup::new(name);
    setup.ok("write_model", json!({ "path": "line.json", "text": line() }));
    setup
}

fn experiment(setup: &Setup, variants: Value) -> Value {
    let started = setup.ok("start_run", json!({ "model": "line.json", "scenario": "With breakdowns", "seed": 5, "label": "as it is", "variants": variants }));
    setup.catalogue.wait_for_runs();
    started
}

#[test]
fn variants_run_beside_the_base_with_the_same_seeds_and_are_never_saved() {
    let setup = setup("variants-run");
    let before = setup.folder.read("line.json");
    let started = experiment(&setup, json!([faster("8 s", "8"), { "label": "6 s", "commands": "set Mill.process_time 6" }]));
    assert_eq!(setup.folder.read("line.json"), before, "the file is untouched");
    let variants = started["variants"].as_array().unwrap();
    assert_eq!(variants.iter().map(|variant| variant["label"].clone()).collect::<Vec<_>>(), [json!("8 s"), json!("6 s")]);

    // Each a run of its own, grouped under the base, its model the variant's.
    let base = started["run"].as_str().unwrap();
    let sql = format!("SELECT id, label, experiment, seed, observations FROM runs WHERE experiment = '{base}' ORDER BY number");
    let rows = setup.ok("query_results", json!({ "sql": sql }))["rows"].clone();
    assert_eq!(rows.as_array().unwrap().len(), 3);
    for row in rows.as_array().unwrap() {
        assert_eq!((row[3].clone(), row[4].clone()), (json!("5"), json!(4)));
    }
    let eight = variants[0]["run"].as_str().unwrap();
    let text = setup.ok("query_results", json!({ "sql": format!("SELECT model_text FROM runs WHERE id = '{eight}'") }))["rows"][0][0].clone();
    assert!(text.as_str().unwrap().contains("00:00:08"), "{text}");
    // Observation k of every variant had observation k's seed.
    let seeds = setup.ok("query_results", json!({ "sql": format!(
        "SELECT number, count(DISTINCT seed) FROM observations WHERE run IN (SELECT id FROM runs WHERE experiment = '{base}') GROUP BY number") }))["rows"].clone();
    assert_eq!(seeds.as_array().unwrap().len(), 4);
    assert!(seeds.as_array().unwrap().iter().all(|row| row[1] == 1), "{seeds}");
}

#[test]
fn the_table_gives_each_variant_s_figures_differences_and_whether_it_meets_the_lines() {
    let setup = setup("variants-table");
    let started = experiment(&setup, json!([faster("8 s", "8"), { "label": "6 s", "commands": "set Mill.process_time 6" }]));
    let table = setup.ok("experiment_table", json!({ "run": started["variants"][1]["run"] }));
    common::assert_fits_its_schema(&setup.catalogue, "experiment_table", &table);
    assert_eq!(table["experiment"], started["run"]);
    assert_eq!(table["figures"], json!(["Out.throughput_per_hour"]));
    let rows = table["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!((rows[0]["base"].clone(), rows[0]["label"].clone()), (json!(true), json!("as it is")));
    assert_eq!(rows[2]["commands"], "set Mill.process_time 6");
    assert_eq!(rows[1]["commands"], "set Mill.process_time 8");
    for row in rows {
        assert_eq!(row["state"], "done");
    }
    // The base can't keep up, so misses the line; a faster Mill passes more, clearly.
    assert_eq!((rows[0]["meets_every_line"].clone(), rows[0]["not_met"].clone()), (json!(false), json!(["e1"])));
    assert!(rows[0]["figures"][0].get("difference").is_none());
    let base_mean = rows[0]["figures"][0]["mean"].as_f64().unwrap();
    for row in &rows[1..] {
        let cell = &row["figures"][0];
        assert!(cell["mean"].as_f64().unwrap() > base_mean, "{cell}");
        assert!(cell["difference"]["value"].as_f64().unwrap() > 0.0 && cell["difference"]["clear"] == true, "{cell}");
    }
    assert_eq!(rows[2]["meets_every_line"], true, "{}", rows[2]);

    // Columns chosen, one an instance of no model refused.
    let chosen = setup.ok("experiment_table", json!({ "run": started["run"], "figures": ["Mill.working_share", "Out.mus_in"] }));
    assert_eq!(chosen["rows"][0]["figures"].as_array().unwrap().len(), 2);
    let refused = setup.error("experiment_table", json!({ "run": started["run"], "figures": ["Lathe.working_share"] }));
    assert!(refused.message.contains("Lathe"), "{}", refused.message);
    // A run of no experiment.
    let alone = setup.start(json!({ "model": "line.json", "length": "1h", "observations": 2 }));
    assert!(setup.error("experiment_table", json!({ "run": alone })).message.contains("isn't part of an experiment"));
}

#[test]
fn a_variant_that_cant_apply_is_refused_naming_it_and_nothing_runs() {
    let setup = setup("variants-refused");
    let refused = |variants: Value| setup.error("start_run", json!({ "model": "line.json", "length": "1h", "variants": variants })).message;
    let wrong = refused(json!([faster("ok", "8"), { "label": "lathe", "commands": "set Lathe.process_time 6" }]));
    assert!(wrong.contains("variants/1 (lathe)") && wrong.contains("Lathe"), "{wrong}");
    // Variants take commands only since spec issue 353's PR E5.
    let change = refused(json!([{ "label": "odd", "changes": [{ "change": "set_attribute", "target": { "instance": "Mill" }, "attribute": "process_time", "value": "8" }] }]));
    assert!(change.contains("variants/0 (odd)") && change.contains("`commands`"), "{change}");
    let odd = refused(json!([{ "label": "odd", "commands": "fly Mill" }]));
    assert!(odd.contains("variants/0 (odd): commands"), "{odd}");
    let twice = refused(json!([faster("same", "8"), faster("same", "7")]));
    assert!(twice.contains("labelled `same` too"), "{twice}");
    // Capped at 10,000 observations in all.
    let many = setup.error("start_run", json!({ "model": "line.json", "length": "1h", "observations": 5000, "variants": [faster("a", "8"), faster("b", "7")] })).message;
    assert!(many.contains("15000") && many.contains("10000"), "{many}");
    let runs = setup.ok("query_results", json!({ "sql": "SELECT count(*) FROM runs" }));
    assert_eq!(runs["rows"][0][0], 0, "nothing ran");
}

#[test]
fn an_agent_runs_variants_without_a_claim() {
    let setup = Setup::agent("variants-agent");
    setup.folder.write("line.json", &line());
    let started = setup.ok("start_run", json!({ "model": "line.json", "length": "1h", "observations": 2, "variants": [faster("8 s", "8")] }));
    assert_eq!(started["variants"].as_array().unwrap().len(), 1);
    setup.catalogue.wait_for_runs();
    let table = setup.ok("experiment_table", json!({ "run": started["run"] }));
    assert_eq!(table["rows"].as_array().unwrap().len(), 2);
}

#[test]
fn a_sweep_runs_every_combination_of_its_values_as_a_variant() {
    let setup = setup("variants-sweep");
    let started = setup.ok(
        "start_run",
        json!({ "model": "line.json", "length": "2h", "observations": 2, "sweep": ["Mill.process_time 6s, 9s", "In.interval 8..12 step 2"] }),
    );
    setup.catalogue.wait_for_runs();
    let labels: Vec<&str> = started["variants"].as_array().unwrap().iter().map(|variant| variant["label"].as_str().unwrap()).collect();
    assert_eq!(
        labels,
        [
            "Mill.process_time 6s, In.interval 8",
            "Mill.process_time 6s, In.interval 10",
            "Mill.process_time 6s, In.interval 12",
            "Mill.process_time 9s, In.interval 8",
            "Mill.process_time 9s, In.interval 10",
            "Mill.process_time 9s, In.interval 12"
        ]
    );
    let table = setup.ok("experiment_table", json!({ "run": started["run"] }));
    let rows = table["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 7);
    assert_eq!(rows[1]["commands"], "set Mill.process_time 6s; set In.interval 8");
    // A Source every 8 s with a 6 s Mill passes more than one every 12 s.
    let mean = |row: usize| rows[row]["figures"][0]["mean"].as_f64().unwrap();
    assert!(mean(1) > mean(3), "{table}");
}

#[test]
fn a_sweep_is_capped_and_refused_naming_its_line() {
    let setup = setup("variants-sweep-cap");
    let refused = |sweep: Value, observations: u32| setup.error("start_run", json!({ "model": "line.json", "length": "1h", "observations": observations, "sweep": sweep })).message;
    let many = refused(json!(["Mill.process_time 1..100", "In.interval 1..100"]), 2);
    assert!(many.contains("asks for 10000 variants, each of 2 observations"), "{many}");
    let backwards = refused(json!(["Mill.process_time 10..1"]), 2);
    assert!(backwards.contains("sweep/0") && backwards.contains("runs up"), "{backwards}");
    let bare = refused(json!(["Mill.process_time"]), 2);
    assert!(bare.contains("give the values"), "{bare}");
    let unknown = refused(json!(["Lathe.process_time 5, 6"]), 2);
    assert!(unknown.contains("Lathe"), "{unknown}");
    // Just within the cap: 9 variants and the base, of 1,000 observations each.
    let started = setup.ok("start_run", json!({ "model": "line.json", "length": "1s", "observations": 1000, "sweep": ["Mill.process_time 1..9"] }));
    assert_eq!(started["variants"].as_array().unwrap().len(), 9);
    setup.catalogue.wait_for_runs();
    assert!(setup.error("start_run", json!({ "model": "line.json", "length": "1s", "observations": 1000, "sweep": ["Mill.process_time 1..10"] })).message.contains("asks for 10 variants"));
}
