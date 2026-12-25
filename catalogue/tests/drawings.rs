//! `read_drawing` (ADR 0046, spec issue 416, PR L10): what a DXF's layers hold, and the hall
//! found in the layers named, on drawings another library made (`ui/dxf/tests/files/make.py`).

mod common;

use common::{assert_fits_its_schema, Setup};
use serde_json::{json, Value};
use std::fmt::Write;

const PLACE: &str = "layouts/hall 3.json";

/// The user with a layout that shows this drawing of the DXF reader's test files.
fn showing(name: &str, file: &str) -> Setup {
    let setup = Setup::new(name);
    let from = format!("{}/../ui/dxf/tests/files/{file}", env!("CARGO_MANIFEST_DIR"));
    setup.ok("set_layout", json!({ "path": PLACE, "drawings": [{ "file": file, "from": from }] }));
    setup
}

fn read(setup: &Setup, mut input: Value) -> Value {
    input["path"] = json!(PLACE);
    let read = setup.ok("read_drawing", input);
    assert_fits_its_schema(&setup.catalogue, "read_drawing", &read);
    read
}

/// A drawing in metres of these entities, each its pairs of a code and a value.
fn drawing(entities: &str) -> String {
    let mut text = String::from("0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n6\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    for pair in entities.split_whitespace() {
        let (code, value) = pair.split_once('=').unwrap();
        writeln!(text, "{code}\n{value}").unwrap();
    }
    text + "0\nENDSEC\n0\nEOF\n"
}

/// A layout showing a drawing of these entities.
fn of(name: &str, entities: &str) -> Setup {
    let setup = Setup::new(name);
    setup.folder.write("layouts/drawings/made.dxf", &drawing(entities));
    setup.ok("set_layout", json!({ "path": PLACE, "drawings": [{ "file": "made.dxf" }] }));
    setup
}

/// Pillars half a metre wide on the layer `P`, each a circle.
fn pillars_at(places: impl IntoIterator<Item = (f64, f64)>) -> String {
    places.into_iter().fold(String::new(), |mut words, (x, y)| {
        write!(words, " 0=CIRCLE 8=P 10={x} 20={y} 40=0.25").unwrap();
        words
    })
}

fn notes(read: &Value) -> String {
    read["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_drawings_layers_are_told_with_what_they_hold() {
    let setup = showing("drawings-layers", "hall_r2018.dxf");
    let read = read(&setup, json!({}));
    assert_eq!((&read["file"], &read["unit"]), (&json!("hall_r2018.dxf"), &json!("mm")));
    assert_eq!((&read["from"], &read["to"]), (&json!({ "x": -2.0, "y": -4.553 }), &json!({ "x": 73.662, "y": 52.4 })));
    let layers = read["layers"].as_array().unwrap();
    let layer = |name: &str| layers.iter().find(|layer| layer["name"] == name).unwrap_or_else(|| panic!("no {name}: {read}"));
    assert_eq!(layer("Pillars"), &json!({ "name": "Pillars", "holds": { "block": 15, "fill (closed)": 15 }, "blocks": ["PILLAR (15)"], "sizes": ["0.5 x 0.5 (15)"] }));
    assert_eq!(layer("Doors")["texts"], json!(["GATE 1", "GATE 2"]));
    assert_eq!(layer("Rooms")["texts"], json!(["Müllraum Ø500", "STORE racks and bins, 120 places"]));
    assert_eq!(layer("Dimensions")["holds"], json!({ "dimension": 1, "leader": 1 }), "a dimension is one thing, not its lines and texts");
    assert_eq!((&layer("Alt")["off"], layer("Walls").get("off")), (&json!(true), None));
    assert!(notes(&read).contains("point (1)"), "{read}");
    assert!(read.get("hall").is_none(), "{read}");

    // Every version of the file holds the same.
    let binary = showing("drawings-layers-binary", "hall_binary.dxf");
    assert_eq!(self::read(&binary, json!({}))["layers"], read["layers"]);
}

#[test]
fn a_hall_is_found_in_the_layers_named_and_set_as_it_was_given() {
    let setup = showing("drawings-hall", "hall_r2018.dxf");
    let before = setup.folder.read(PLACE);
    let found = read(&setup, json!({ "file": "HALL_r2018.dxf", "walls": ["walls"], "pillars": ["Pillars"], "keep_clear": ["Aisles"] }));
    let hall = json!({
        // Inside the line of 300 mm the walls are drawn with.
        "outline": [[0.0, 0.0], [72.0, 0.0], [72.0, 48.0], [0.0, 48.0]],
        "pillars": [{ "size": [0.5, 0.5], "every": [12.0, 12.0], "from": [12.0, 12.0], "to": [60.0, 36.0] }],
        // Its edge, its hatch and the room for its name are one area.
        "keep_clear": [{ "name": "AISLE 4.0 m", "area": [[0.0, 30.0], [72.0, 30.0], [72.0, 34.0], [0.0, 34.0]] }]
    });
    assert_eq!((&found["hall"], &found["pillar_count"]), (&hall, &json!(15)), "{found}");
    assert!(found.get("layers").is_none(), "{found}");
    assert_eq!(setup.folder.read(PLACE), before, "nothing was changed");

    setup.ok("set_layout", json!({ "path": PLACE, "hall": found["hall"] }));
    assert_eq!(setup.ok("get_layouts", json!({ "path": PLACE }))["layouts"][0]["hall"], hall);
    // Only the parts asked for are given, so the others stay when it is set.
    assert_eq!(read(&setup, json!({ "pillars": ["Pillars"] }))["hall"], json!({ "pillars": hall["pillars"] }));
}

#[test]
fn walls_pillars_and_areas_are_found_however_they_are_drawn() {
    let setup = showing("drawings-plant", "plant.dxf");
    let found = read(&setup, json!({ "walls": ["A-WALL"], "pillars": ["A-COLS"], "keep_clear": ["A-AREA"] }));
    let hall = &found["hall"];
    assert_eq!(hall["outline"], json!([[0.0, 0.0], [60.0, 0.0], [60.0, 24.0], [36.0, 24.0], [36.0, 48.0], [0.0, 48.0]]), "the inner of the two lines each wall has");
    assert_eq!(
        hall["pillars"],
        json!([
            { "size": [0.4, 0.4], "every": [12.0, 12.0], "from": [6.0, 6.0], "to": [30.0, 18.0] },
            { "size": [0.4, 0.4], "every": [12.0, 0.0], "from": [6.0, 28.0], "to": [30.0, 28.0] },
            { "size": [0.5, 0.5], "at": [42.0, 6.0] },
            { "size": [0.5, 0.5], "at": [54.0, 6.0] },
            { "size": [0.4, 0.6], "at": [42.0, 18.0] },
            { "size": [0.566, 0.566], "at": [54.0, 18.0] }
        ])
    );
    let areas = hall["keep_clear"].as_array().unwrap();
    assert_eq!(areas.iter().map(|area| area["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Main aisle", "A-AREA", "A-AREA 2"]);
    assert_eq!(areas[0]["area"], json!([[0.0, 20.0], [20.0, 20.0], [20.0, 23.0], [0.0, 23.0]]));
    let round = areas[1]["area"].as_array().unwrap();
    assert!((12..40).contains(&round.len()), "two half circles in a few corners: {round:?}");
    let notes = notes(&found);
    for said in ["1 shape on `A-COLS` left out, larger than 3 m", "thinner than 40 mm", "1 is turned", "1 line on `A-AREA` left out", "smaller than 0.1 m²"] {
        assert!(notes.contains(said), "{said}: {notes}");
    }
    setup.ok("set_layout", json!({ "path": PLACE, "hall": hall }));

    // Walls with gates don't close, so the rectangle around them is a guess, and said to be one.
    let gates = read(&setup, json!({ "walls": ["A-WALL-GATES"] }));
    assert_eq!(gates["hall"]["outline"], json!([[-0.3, -0.3], [60.3, -0.3], [60.3, 48.3], [-0.3, 48.3]]));
    assert!(self::notes(&gates).contains("don't close around a hall"), "{gates}");
}

#[test]
fn a_hall_is_found_where_the_drawing_lies_in_the_layout() {
    let setup = showing("drawings-placed", "site_plan_without_unit.dxf");
    // Without a unit nothing has a size: the refusal says how large it is in its own.
    let refused = setup.err("read_drawing", json!({ "path": PLACE }));
    assert!(refused["message"].as_str().unwrap().contains("names no unit") && refused["message"].as_str().unwrap().contains("75662"), "{refused}");
    // Far from its zero, turned by a quarter and moved.
    setup.ok(
        "set_layout",
        json!({ "path": PLACE, "drawings": [{ "file": "site_plan_without_unit.dxf", "unit": "mm", "base_point": { "x": 3_456_000_000.0, "y": 5_512_000_000.0 }, "position": { "x": 50, "y": 10 }, "rotation_degrees": 90 }] }),
    );
    let found = read(&setup, json!({ "walls": ["Walls"], "pillars": ["Pillars"] }));
    assert_eq!(found["hall"]["outline"], json!([[2.0, 10.0], [50.0, 10.0], [50.0, 82.0], [2.0, 82.0]]), "{found}");
    assert_eq!(found["hall"]["pillars"], json!([{ "size": [0.5, 0.5], "every": [12.0, 12.0], "from": [14.0, 22.0], "to": [38.0, 70.0] }]));
    // A drawing at 1:100 in metres is a hundred times as large.
    let scaled = of("drawings-scaled", &pillars_at([(0.0, 0.0), (0.1, 0.0), (0.2, 0.0)]).replace("40=0.25", "40=0.0025"));
    scaled.ok("set_layout", json!({ "path": PLACE, "drawings": [{ "file": "made.dxf", "unit": "m", "scale": "1:100" }] }));
    assert_eq!(read(&scaled, json!({ "pillars": ["P"] }))["hall"]["pillars"], json!([{ "size": [0.5, 0.5], "every": [10.0, 0.0], "from": [0.0, 0.0], "to": [20.0, 0.0] }]));
}

/// The places of all pillars of a hall as given.
fn places(hall: &Value) -> Vec<(i64, i64)> {
    let layout = json!({ "layout_version": 1, "hall": hall }).to_string();
    let hall = crabsim_model::load_layout(&layout).unwrap().hall;
    let mut places: Vec<(i64, i64)> = hall.pillars.iter().flat_map(|pillars| pillars.middles().collect::<Vec<_>>()).map(|at| ((at.x * 1000.0).round() as i64, (at.y * 1000.0).round() as i64)).collect();
    places.sort_unstable();
    places
}

#[test]
fn pillars_are_grouped_into_grids_and_each_is_there_once() {
    // Bays of 48 m in seven, which no short number is, one pillar left out for a gate, and two of
    // their own.
    let bay = 48.0 / 7.0;
    let mut at: Vec<(f64, f64)> = (0..8).flat_map(|x| (0..5).map(move |y| (f64::from(x) * bay, f64::from(y) * 9.0))).collect();
    at.retain(|place| *place != (3.0 * bay, 0.0));
    at.extend([(1.5, 2.25), (40.0, 50.0)]);
    let setup = of("drawings-grids", &pillars_at(at.clone()));
    let found = read(&setup, json!({ "pillars": ["P"] }));
    assert_eq!(found["pillar_count"], at.len());
    let entries = found["hall"]["pillars"].as_array().unwrap();
    // To the left of the gate, to its right and behind it, then the two.
    assert_eq!(entries.len(), 5, "{found}");
    assert_eq!(entries[0]["every"], json!([6.857, 9.0]), "{found}");
    let mut expected: Vec<(i64, i64)> = at.iter().map(|(x, y)| ((x * 1000.0).round() as i64, (y * 1000.0).round() as i64)).collect();
    expected.sort_unstable();
    let given = places(&found["hall"]);
    assert_eq!(given.len(), expected.len(), "{found}");
    assert!(given.iter().zip(&expected).all(|(a, b)| (a.0 - b.0).abs() <= 1 && (a.1 - b.1).abs() <= 1), "{given:?}\n{expected:?}");
}

#[test]
fn pillars_that_stand_anywhere_are_folded_for_an_agent_and_all_given_when_asked() {
    // Places from a fixed sequence, no three of them evenly apart.
    let at: Vec<(f64, f64)> = (0..200).map(|place: i64| ((place * place * 7 % 997) as f64 * 1.013, (place * 389 % 1009) as f64 * 1.007)).collect();
    let setup = of("drawings-anywhere", &pillars_at(at));
    let agent = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&setup.folder.path, crabsim_catalogue::Source::Mcp)).unwrap();
    let folded = agent.call("read_drawing", json!({ "path": PLACE, "pillars": ["P"] })).unwrap();
    assert_eq!((folded["hall"]["pillars"].as_array().unwrap().len(), &folded["pillar_count"]), (50, &json!(200)));
    assert!(notes(&folded).contains("`full: true` gives them all"), "{folded}");
    let full = agent.call("read_drawing", json!({ "path": PLACE, "pillars": ["P"], "full": true })).unwrap();
    assert_eq!(places(&full["hall"]).len(), 200);
}

#[test]
fn what_cant_be_a_hall_is_said_rather_than_given() {
    // An outline that crosses itself, and a layer of lines that close nothing.
    let setup = of(
        "drawings-not",
        "0=LINE 8=Cross 10=0 20=0 11=20 21=10 0=LINE 8=Cross 10=20 20=10 11=20 21=0 0=LINE 8=Cross 10=20 20=0 11=0 21=12 0=LINE 8=Cross 10=0 20=12 11=0 21=0 0=LINE 8=Open 10=0 20=0 11=9 21=9",
    );
    let crossing = read(&setup, json!({ "walls": ["Cross"], "keep_clear": ["Cross"] }));
    assert_eq!(crossing["hall"], json!({ "outline": [[0.0, 0.0], [20.0, 0.0], [20.0, 12.0], [0.0, 12.0]] }), "{crossing}");
    assert!(notes(&crossing).contains("rectangle around") && notes(&crossing).contains("one area left out"), "{crossing}");
    let open = read(&setup, json!({ "pillars": ["Open"], "keep_clear": ["Open"] }));
    assert_eq!((&open["hall"], &open["pillar_count"]), (&json!({}), &json!(0)));
    assert!(notes(&open).contains("1 line that closes nothing"), "{open}");

    let missing = setup.err("read_drawing", json!({ "path": PLACE, "pillars": ["Stützen"] }));
    assert_eq!(missing["kind"], "not_found");
    assert!(setup.err("read_drawing", json!({ "path": PLACE, "file": "other.dxf" }))["message"].as_str().unwrap().contains("it shows `made.dxf`"));
    setup.ok("set_layout", json!({ "path": "layouts/empty.json" }));
    assert!(setup.err("read_drawing", json!({ "path": "layouts/empty.json" }))["message"].as_str().unwrap().contains("shows no drawing"));
    setup.folder.write("layouts/drawings/broken.dxf", "0\nEOF\n");
    setup.ok("set_layout", json!({ "path": PLACE, "drawings": [{ "file": "broken.dxf" }] }));
    assert!(setup.err("read_drawing", json!({ "path": PLACE }))["message"].as_str().unwrap().contains("several drawings"));
    assert!(setup.err("read_drawing", json!({ "path": PLACE, "file": "broken.dxf" }))["message"].as_str().unwrap().contains("isn't a DXF"));
}

/// Whatever is in a file, what is found in it can be set: damaged drawings, every layer taken for
/// everything.
#[test]
fn what_is_found_in_a_damaged_drawing_can_still_be_set() {
    let mut state = 11u64;
    let mut next = move || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize
    };
    let mut found_something = 0;
    for name in ["plant.dxf", "hall_r2018.dxf", "hall_r12.dxf"] {
        let setup = showing(&format!("drawings-damaged-{name}"), name);
        let whole = std::fs::read(setup.folder.join(&format!("layouts/drawings/{name}"))).unwrap();
        // The tables of layers and blocks stay readable, the numbers after them don't.
        let numbers: Vec<usize> = (whole.len() / 2..whole.len()).filter(|&at| whole[at].is_ascii_digit() && whole[at - 1].is_ascii_digit()).collect();
        for _ in 0..12 {
            let mut broken = whole.clone();
            for _ in 0..60 {
                broken[numbers[next() % numbers.len()]] = b"0123456789"[next() % 10];
            }
            std::fs::write(setup.folder.join(&format!("layouts/drawings/{name}")), broken).unwrap();
            let Ok(told) = setup.catalogue.call("read_drawing", json!({ "path": PLACE })) else { continue };
            let layers: Vec<&Value> = told["layers"].as_array().unwrap().iter().map(|layer| &layer["name"]).collect();
            let found = setup.ok("read_drawing", json!({ "path": PLACE, "walls": layers, "pillars": layers, "keep_clear": layers, "full": true }));
            setup.ok("set_layout", json!({ "path": PLACE, "hall": found["hall"] }));
            found_something += usize::from(found["hall"].get("pillars").is_some());
        }
    }
    assert!(found_something > 10, "{found_something}");
}
