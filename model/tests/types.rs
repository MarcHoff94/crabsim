//! The types of a model file's values (ADR 0044, spec issue 403, PR T2): every built-in
//! attribute's, values with units and percent signs, the user's enums in models and libraries,
//! and files of the versions before 5.

use crabsim::{Recording, SimTime, Type};
use crabsim_model::{load, load_library, load_what_can_be_read, load_with_libraries, Attribute, Changeable, Enum, LibraryPlaces, Model, Problem, BUILT_IN_CLASSES};
use serde_json::{json, Value};

mod common;
use common::valid_files;

fn found(file: &Value) -> Vec<Problem> {
    load_what_can_be_read(&file.to_string()).1
}

fn assert_found(file: &Value, start: &str, part: &str) {
    let found = found(file);
    assert!(found.iter().any(|problem| problem.pointer == start && problem.message.contains(part)), "no problem at {start} saying {part:?} in {found:#?}");
}

// ---------- The type of every attribute ----------

/// One value of every type, and of everything that is no single value.
fn a_value_of_each() -> Vec<Value> {
    vec![
        json!(3),
        json!(-2),
        json!(1.5),
        json!(true),
        json!("hello there"),
        json!("90"),
        json!("300s"),
        json!("0:20"),
        json!("0.6 m"),
        json!("0.5 m/s"),
        json!("90°"),
        json!("97%"),
        json!("unlimited"),
        json!("forward"),
        json!("batch"),
        json!("each_part"),
        json!("round_robin"),
        json!("routing.every_nth"),
        json!("Station"),
        json!("MU"),
        json!([]),
        json!([1, "left", true]),
        json!([{ "straight": "0.5 m/s" }, { "straight": 2 }]),
        json!([{ "at": 3, "process_time": 20 }]),
        json!({}),
        json!({ "x": 1.5, "y": "2" }),
        json!({ "length": "2 m/s", "width": true, "booking_point": "half" }),
        json!({ "left": [1], "blocked": 4 }),
        json!({ "rules": [3], "default": 20 }),
        json!({ "code": { "function": "nowhere" } }),
        json!({ "colour": { "type": 3 } }),
        json!({ "availability": "1 m", "repair_time": { "constant": 5 } }),
        Value::Null,
    ]
}

fn class_with(built_in: &str, attribute: Attribute, value: &Value) -> Value {
    json!({ "format_version": 5, "classes": [{ "name": "Kind", "parent": built_in, "attributes": { attribute.name(): value } }], "instances": [], "connections": [] })
}

#[test]
fn a_value_of_a_wrong_type_is_found_for_every_attribute_and_the_reader_refuses_it_too() {
    let model = Model::default();
    let mut tried = std::collections::BTreeSet::new();
    for built_in in BUILT_IN_CLASSES {
        for attribute in Attribute::ALL {
            let has_none = |value: &Value| found(&class_with(built_in, attribute, value)).iter().any(|problem| problem.message.contains("no attribute `"));
            if has_none(&json!("hello there")) {
                continue;
            }
            tried.insert(attribute.name());
            let (mut right, mut wrong) = (0, 0);
            for value in a_value_of_each() {
                let refused = model.wrong_types(attribute, built_in, &value);
                let problems = found(&class_with(built_in, attribute, &value));
                let at = format!("/classes/0/attributes/{}", attribute.name());
                if refused.is_empty() {
                    right += 1;
                    // A table's cells are held against its columns, which the value doesn't say
                    // (`Model::wrong_cells`).
                    let cells = |problem: &Problem| attribute == Attribute::Rows && problem.pointer.len() > at.len();
                    let said = problems.iter().find(|problem| problem.message.contains(" is not a") && problem.message.contains(": write ") && !cells(problem));
                    assert_eq!(said, None, "{built_in}.{} given {value} is of its type", attribute.name());
                } else {
                    wrong += 1;
                    assert!(problems.iter().any(|problem| problem.pointer.starts_with(&at)), "{built_in}.{} given {value} has {refused:?}, and the reader takes it: {problems:?}", attribute.name());
                }
            }
            assert!(wrong > 10, "{built_in}.{}: {wrong} values of a wrong type, {right} of its own", attribute.name());
        }
    }
    let missing: Vec<&str> = Attribute::ALL.iter().map(|attribute| attribute.name()).filter(|name| !tried.contains(name)).collect();
    assert_eq!(missing, Vec::<&str>::new(), "every attribute was tried");
}

/// Every valid file as the reader took it and as crabsim saves it.
fn files() -> Vec<Value> {
    let given = valid_files();
    let saved: Vec<Value> = given.iter().map(|file| serde_json::from_str(&load(&file.to_string()).unwrap().save()).unwrap()).collect();
    given.into_iter().chain(saved).collect()
}

#[test]
fn nothing_in_a_valid_file_is_of_a_wrong_type() {
    let mut looked_at = std::collections::BTreeSet::new();
    for file in files() {
        let model = load(&file.to_string()).unwrap();
        let classes = file["classes"].as_array().into_iter().flatten().map(|class| (class["name"].as_str().unwrap(), class));
        let instances = file["instances"].as_array().unwrap().iter().map(|instance| (instance["class"].as_str().unwrap(), instance));
        for (class, given) in classes.chain(instances) {
            let built_in = &model.resolve_class(class).unwrap().built_in;
            for (name, value) in given["attributes"].as_object().into_iter().flatten() {
                let Some(attribute) = Attribute::ALL.into_iter().find(|attribute| attribute.name() == name || (name == "mu_attributes" && *attribute == Attribute::OwnAttributes)) else {
                    assert_eq!(model.wrong_own_value(name, value), [], "{}.{name} = {value}", given["name"]);
                    continue;
                };
                looked_at.insert(attribute.name());
                assert_eq!(model.wrong_types(attribute, built_in, value), [], "{}.{name} = {value}", given["name"]);
            }
        }
    }
    assert!(looked_at.len() > 35, "{looked_at:?}");
}

#[test]
fn a_wrong_value_of_an_attribute_the_model_declares_is_found() {
    let model = load(&coloured().to_string()).unwrap();
    let wrong = |attribute: Attribute, built_in: &str, value: Value| -> Vec<String> { model.wrong_types(attribute, built_in, &value).iter().map(|wrong| format!("{}: {}", wrong.pointer, wrong.message)).collect() };
    assert_eq!(wrong(Attribute::MuValues, "Source", json!({ "colour": "red", "length": "600 mm" })), Vec::<String>::new());
    assert_eq!(wrong(Attribute::MuValues, "Source", json!({ "colour": "gren", "size": "big", "gone": 1 })), ["/colour: \"gren\" is not a Colour (red, blue or green): did you mean `green`?", "/size: \"big\" is not an Int: write a whole number, such as 4"]);
    assert_eq!(wrong(Attribute::OwnAttributes, "MU", json!({ "colour": { "type": "Colour", "default": 3 } })).len(), 1);
    assert_eq!(wrong(Attribute::Unload, "DisassemblyStation", json!([{ "where": { "attribute": "size", "equals": true }, "exit": 1 }])).len(), 1);
}

#[test]
fn a_scenario_rows_value_of_a_wrong_type_is_found() {
    for changeable in Changeable::ALL {
        let wrong = a_value_of_each().iter().filter(|value| changeable.wrong_type(value).is_some()).count();
        assert!(wrong > 15, "{changeable:?}: {wrong}");
        assert!(changeable.wrong_type(&json!([1])).is_some() && changeable.wrong_type(&json!({})).is_some(), "{changeable:?}");
    }
    let speed = Changeable::Of(Attribute::Speed);
    assert_eq!((speed.wrong_type(&json!("30 m/min")), speed.wrong_type(&json!("+20%")), speed.wrong_type(&json!(-1))), (None, None, None), "a number out of range is of its type");
    assert!(speed.wrong_type(&json!("2 m")).is_some());
    assert_eq!(Changeable::Availability.wrong_type(&json!("97%")), None);
}

// ---------- Units and shares ----------

fn belt(attributes: Value) -> Value {
    json!({
        "format_version": 5,
        "classes": [{ "name": "Tote", "parent": "MU", "attributes": { "length": "60 cm", "booking_point": "25%" } }],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10", "mu_class": "Tote" } },
            { "name": "Belt", "class": "Conveyor", "attributes": attributes },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [{ "from": "In", "to": "Belt", "exit": 1, "entrance": 1 }, { "from": "Belt", "to": "Out", "exit": 1, "entrance": 1 }]
    })
}

#[test]
fn a_unit_is_read_and_saved_as_a_number_in_the_base_unit() {
    let model = load(&belt(json!({ "path": [{ "straight": "600 mm" }, { "arc": { "radius": "2 m", "angle": "90°" } }], "speed": "30 m/min", "gap": "5 cm", "max_incline": "10 deg" })).to_string()).unwrap();
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    let belt = &saved["instances"][1]["attributes"];
    assert_eq!((&belt["speed"], &belt["gap"], &belt["max_incline"]), (&json!(0.5), &json!(0.05), &json!(10.0)));
    assert_eq!(belt["path"], json!([{ "straight": 0.6 }, { "arc": { "radius": 2.0, "angle": 90.0 } }]));
    assert_eq!(saved["classes"][0]["attributes"], json!({ "length": 0.6, "booking_point": "25%" }));
    assert_eq!(load(&model.save()).unwrap(), model);
}

#[test]
fn a_value_in_another_types_unit_is_refused() {
    assert_found(&belt(json!({ "path": [{ "straight": "0.5 m/s" }] })), "/instances/1/attributes/path/0/straight", "\"0.5 m/s\" is not a Length");
    assert_found(&belt(json!({ "path": [{ "straight": 2 }], "speed": "0.5 m" })), "/instances/1/attributes/speed", "\"0.5 m\" is not a Speed");
    assert_found(&belt(json!({ "path": [{ "straight": 2 }], "speed": "fast" })), "/instances/1/attributes/speed", "its unit m/s, cm/s, mm/s, m/min or km/h");
    assert_found(&belt(json!({ "path": [{ "straight": 2 }], "max_incline": "10%" })), "/instances/1/attributes/max_incline", "\"10%\" is not an Angle");
}

#[test]
fn a_share_is_saved_as_a_percentage_and_read_either_way() {
    let failing = |availability: Value| {
        let mut file = belt(json!({ "path": [{ "straight": 2 }], "failures": [{ "name": "Jam", "availability": availability, "repair_time": { "constant": "60" } }] }));
        file["classes"][0]["attributes"]["booking_point"] = json!(1);
        file
    };
    let model = load(&failing(json!("97.3%")).to_string()).unwrap();
    assert_eq!(model, load(&failing(json!(0.973)).to_string()).unwrap());
    let saved = model.save();
    assert!(saved.contains("\"availability\": \"97.3%\"") && saved.contains("\"booking_point\": \"100%\""), "{saved}");
    assert_found(&failing(json!("0.97")), "/instances/1/attributes/failures/0/availability", "\"0.97\" is not a Share");
    assert_found(&failing(json!("97 m")), "/instances/1/attributes/failures/0/availability", "write a percentage, such as \"97%\"");
    assert_found(&failing(json!("100%")), "/instances/1/attributes/failures/0/availability", "above 0% and below 100%");
}

// ---------- Enums ----------

/// Parts of three colours, sorted by colour: the reds, which none has but by default, to Reds.
fn coloured() -> Value {
    json!({
        "format_version": 5,
        "enums": { "Colour": ["red", "blue", "green"] },
        "classes": [{ "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "colour": { "type": "Colour" }, "size": { "type": "Int" } } } }],
        "instances": [
            { "name": "Plain", "class": "Source", "attributes": { "interval": "10", "mu_class": "Part" } },
            { "name": "Painted", "class": "Source", "attributes": { "interval": "20", "mu_class": "Part", "mu_values": { "colour": "blue" } } },
            { "name": "Sort", "class": "Station", "attributes": { "process_time": { "rules": ["when mu.colour = green then 5s"], "default": "1" }, "distribution": { "rules": ["when mu.colour = red then to Reds", "otherwise to Others"] } } },
            { "name": "Reds", "class": "Drain" },
            { "name": "Others", "class": "Drain" }
        ],
        "connections": [
            { "from": "Plain", "to": "Sort", "exit": 1, "entrance": 1 },
            { "from": "Painted", "to": "Sort", "exit": 1, "entrance": 2 },
            { "from": "Sort", "to": "Reds", "exit": 1, "entrance": 1 },
            { "from": "Sort", "to": "Others", "exit": 2, "entrance": 1 }
        ],
        "expectations": [{ "id": "no-green", "text": "Others.entering_mu.colour != green", "scenarios": ["Normal"] }],
        "scenarios": [{ "name": "Normal" }]
    })
}

#[test]
fn an_enum_is_read_saved_and_its_first_word_is_the_default() {
    let model = load(&coloured().to_string()).unwrap();
    assert_eq!(model.enums, [Enum::new("Colour", &["red", "blue", "green"])]);
    assert_eq!(model.enum_words("Colour").unwrap(), ["red", "blue", "green"]);
    assert_eq!(model.enum_words("Side").unwrap(), ["front", "back", "left", "right"], "one of crabsim's own");
    let saved = model.save();
    assert!(saved.contains("\"enums\": {\n    \"Colour\": [\n      \"red\""), "{saved}");
    assert_eq!(load(&saved).unwrap(), model);
    let mut run = model.to_description().build(1);
    run.init().unwrap();
    run.advance_to(SimTime::from_secs(605)).unwrap();
    let into = |name: &str| run.state().objects[model.instances.iter().position(|instance| instance.name == name).unwrap()].statistics.mus_in;
    assert!(into("Reds") >= 59 && into("Others") >= 29, "{} and {}", into("Reds"), into("Others"));
}

#[test]
fn a_type_is_named_in_any_case_and_saved_as_crabsim_writes_it() {
    let mut file = coloured();
    file["classes"][0]["attributes"]["mu_attributes"] = json!({ "colour": { "type": "colour" }, "size": { "type": "int" }, "note": { "type": "text" }, "baked": { "type": "TIME" } });
    let saved: Value = serde_json::from_str(&load(&file.to_string()).unwrap().save()).unwrap();
    assert_eq!(saved["classes"][0]["attributes"]["own_attributes"], json!({ "colour": { "type": "Colour" }, "size": { "type": "Int" }, "note": { "type": "String" }, "baked": { "type": "Time" } }));
}

#[test]
fn a_word_an_enum_does_not_have_is_a_problem_wherever_it_is_written() {
    let mut file = coloured();
    file["instances"][1]["attributes"]["mu_values"]["colour"] = json!("purple");
    file["instances"][2]["attributes"]["process_time"]["rules"][0] = json!("when mu.colour = gren then 5s");
    file["instances"][2]["attributes"]["distribution"]["rules"][0] = json!("when mu.colour = Red then to Reds");
    file["expectations"][0]["text"] = json!("Others.entering_mu.colour != violet");
    file["classes"][0]["attributes"]["mu_attributes"]["colour"]["default"] = json!("pink");
    assert_found(&file, "/instances/1/attributes/mu_values/colour", "\"purple\" is not a Colour (red, blue or green)");
    assert_found(&file, "/instances/2/attributes/process_time/rules/0", "did you mean `green`?");
    assert_found(&file, "/instances/2/attributes/distribution/rules/0", "did you mean `red`?");
    assert_found(&file, "/expectations/0/text", "\"violet\" is not a Colour");
    assert_found(&file, "/classes/0/attributes/mu_attributes/colour/default", "\"pink\" is not a Colour");
    // Words have no order.
    let mut file = coloured();
    file["instances"][2]["attributes"]["distribution"]["rules"][0] = json!("when mu.colour > red then to Reds");
    assert_found(&file, "/instances/2/attributes/distribution/rules/0", "`mu.colour` is a Colour, compared with = or !=");
}

#[test]
fn a_type_the_model_does_not_have_is_a_problem() {
    let of_type = |kind: Value| {
        let mut file = coloured();
        file["classes"][0]["attributes"]["mu_attributes"]["size"]["type"] = kind;
        file
    };
    let at = "/classes/0/attributes/mu_attributes/size/type";
    assert_found(&of_type(json!("Color")), at, "there is no type `Color`: did you mean `Colour`?");
    assert_found(&of_type(json!("Table")), at, "an MU's attribute can't be a Table: ");
    assert_found(&of_type(json!("Function")), at, "an attribute of your own can't be a Function yet");
    assert_found(&of_type(json!("Side")), at, "an attribute of your own can't be a Side yet");
    assert_found(&of_type(json!("Object<Statoin>")), at, "there is no class `Statoin`: did you mean `Station`?");
    assert_found(&of_type(json!("Object<Part>")), at, "`Part` is an MU class, not a class of objects");
    assert_found(&of_type(json!(3)), at, "3");
}

#[test]
fn an_enum_that_cant_be_one_is_a_problem() {
    let with = |enums: Value| {
        let mut file = coloured();
        for (name, words) in enums.as_object().unwrap() {
            file["enums"][name] = words.clone();
        }
        file
    };
    assert_found(&with(json!({ "Side": ["a", "b"] })), "/enums/Side", "one of crabsim's own types");
    assert_found(&with(json!({ "int": ["a", "b"] })), "/enums/int", "one of crabsim's own types");
    assert_found(&with(json!({ "My sizes": ["a", "b"] })), "/enums/My sizes", "can't be an enum's name");
    assert_found(&with(json!({ "colour": ["a", "b"] })), "/enums/colour", "but for its capitals");
    assert_found(&with(json!({ "Size": [] })), "/enums/Size", "at least one word");
    assert_found(&with(json!({ "Size": ["big", "big"] })), "/enums/Size/1", "listed twice");
    assert_found(&with(json!({ "Size": ["big, bigger", " big"] })), "/enums/Size/0", "leave out commas");
    assert_found(&with(json!({ "Size": ["big, bigger", " big"] })), "/enums/Size/1", "spaces");
    assert_found(&with(json!({ "Size": "big" })), "/enums/Size", "");
    assert_found(&with(json!({ "Size": ["big", 2] })), "/enums/Size/1", "");
    let mut file = coloured();
    file["enums"] = json!(["red"]);
    assert_found(&file, "/enums", "");
}

/// A project's folder, removed afterwards.
struct Folder(std::path::PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("crabsim-types-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn library(&self, version: u32, words: Value) {
        let folder = self.0.join(format!("libraries/paint/v{version}"));
        std::fs::create_dir_all(&folder).unwrap();
        let library = json!({
            "format_version": 2, "name": "paint", "version": version, "enums": { "Colour": words },
            "classes": [{ "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "colour": { "type": "Colour" } } } }]
        });
        std::fs::write(folder.join("library.json"), library.to_string()).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_librarys_enum_is_the_models_under_the_librarys_name_and_never_saved_in_it() {
    let folder = Folder::new("linked");
    folder.library(1, json!(["red", "blue"]));
    let places = LibraryPlaces::new(&folder.0);
    let mut file = coloured();
    file["libraries"] = json!({ "paint": 1 });
    file["enums"] = json!({ "Size": ["small", "big"] });
    file["classes"] = json!([{ "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "colour": { "type": "paint/Colour", "default": "blue" }, "size": { "type": "Size" } } } }]);
    file["instances"][2]["attributes"]["process_time"] = json!("1");
    file["expectations"] = json!([]);
    file["instances"][0]["attributes"]["mu_class"] = json!("paint/Part");
    let model = load_with_libraries(&file.to_string(), &places).unwrap();
    assert_eq!(model.enums.iter().map(|own| (own.name.as_str(), own.library.as_deref())).collect::<Vec<_>>(), [("Size", None), ("paint/Colour", Some("paint"))]);
    assert_eq!(model.enum_words("paint/Colour").unwrap(), ["red", "blue"]);
    let saved: Value = serde_json::from_str(&model.save()).unwrap();
    assert_eq!(saved["enums"], json!({ "Size": ["small", "big"] }));
    assert_eq!(load_with_libraries(&model.save(), &places).unwrap(), model);

    file["instances"][1]["attributes"]["mu_values"]["colour"] = json!("green");
    let problems = load_with_libraries(&file.to_string(), &places).unwrap_err();
    assert!(problems.iter().any(|problem| problem.pointer == "/instances/1/attributes/mu_values/colour" && problem.message.contains("red or blue")), "{problems:?}");
}

#[test]
fn two_versions_of_a_library_kept_side_by_side_each_have_their_own_words() {
    let folder = Folder::new("kept");
    folder.library(1, json!(["red", "blue"]));
    folder.library(2, json!(["blue", "green"]));
    let user = folder.0.join("libraries/shop/v1");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(user.join("library.json"), json!({ "format_version": 2, "name": "shop", "version": 1, "libraries": { "paint": 1 }, "classes": [{ "name": "Old part", "parent": "paint/Part" }] }).to_string()).unwrap();
    let file = json!({
        "format_version": 5,
        "instances": [
            { "name": "Old", "class": "Source", "attributes": { "interval": "10", "mu_class": "shop/Old part", "mu_values": { "colour": "red" } } },
            { "name": "New", "class": "Source", "attributes": { "interval": "10", "mu_class": "paint/Part", "mu_values": { "colour": "green" } } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [{ "from": "Old", "to": "Out", "exit": 1, "entrance": 1 }, { "from": "New", "to": "Out", "exit": 1, "entrance": 2 }],
        "libraries": { "paint": { "version": 2, "kept": [1] }, "shop": 1 }
    });
    let places = LibraryPlaces::new(&folder.0);
    let model = load_with_libraries(&file.to_string(), &places).unwrap();
    assert_eq!(model.enum_words("paint@1/Colour").unwrap(), ["red", "blue"]);
    let mut wrong = file.clone();
    wrong["instances"][1]["attributes"]["mu_values"]["colour"] = json!("red");
    assert!(load_with_libraries(&wrong.to_string(), &places).is_err(), "`red` is only the older version's");
}

#[test]
fn a_library_file_keeps_its_enums_and_one_of_format_version_1_still_reads() {
    let library = |version: u32| {
        json!({ "format_version": version, "name": "paint", "version": 1, "enums": { "Colour": ["red"] },
            "classes": [{ "name": "Part", "parent": "MU", "attributes": { "booking_point": 0.5, "mu_attributes": { "colour": { "type": "Colour" } } } }] })
    };
    let read = load_library(&library(1).to_string()).unwrap();
    assert_eq!(read, load_library(&library(2).to_string()).unwrap());
    let saved = read.save();
    assert!(saved.contains("\"format_version\": 2") && saved.contains("\"booking_point\": \"50%\"") && saved.contains("\"Colour\": ["), "{saved}");
    assert_eq!(load_library(&saved).unwrap(), read);
    let mut wrong = library(2);
    wrong["enums"]["Colour"] = json!(["red", "red"]);
    assert_eq!(load_library(&wrong.to_string()).unwrap_err()[0].pointer, "/enums/Colour/1");
}

#[test]
fn a_librarys_mu_attributes_name_its_own_enums_or_those_of_a_library_it_builds_on() {
    let declaring = |kind: &str, default: &str| {
        let file = json!({ "format_version": 2, "name": "paint", "version": 1, "libraries": { "basics": 3 }, "enums": { "Colour": ["red"] },
            "classes": [{ "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "colour": { "type": kind, "default": default } } } }] });
        load_library(&file.to_string()).map(|_| ()).map_err(|problems| problems.iter().map(|problem| format!("{}: {}", problem.pointer.trim_start_matches("/classes/0/attributes/mu_attributes"), problem.message)).collect::<Vec<_>>().join("; "))
    };
    assert_eq!(declaring("Colour", "red"), Ok(()));
    assert_eq!(declaring("basics/Shade", "dark"), Ok(()), "a model using both checks it");
    assert_eq!(declaring("Colour", "blue").unwrap_err(), "/colour/default: \"blue\" is not a Colour (red)");
    assert_eq!(declaring("Color", "red").unwrap_err(), "/colour/type: there is no type `Color`: did you mean `Colour`?");
    assert!(declaring("paint/Colour", "red").unwrap_err().contains("without its name in front: `Colour`"), "the name a model using it shows");
    assert!(declaring("other/Colour", "red").unwrap_err().contains("doesn't build on a library `other`"));
}

// ---------- Versions 2 to 4 ----------

/// What version 5 writes in its own way, back as version 4 wrote it: shares as numbers and the
/// types of MU attributes by their old names.
fn as_version_4(file: &mut Value) {
    fn turned(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                for (key, value) in fields.iter_mut() {
                    match (key.as_str(), value.as_str().map(str::to_string)) {
                        ("availability" | "booking_point", Some(share)) => *value = json!(crabsim_model::types::read_number(&Type::Share, &json!(share)).unwrap()),
                        ("type", Some(kind)) => *value = json!(if kind == "String" { "text".to_string() } else { kind.to_lowercase() }),
                        _ => turned(value),
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(turned),
            _ => {}
        }
    }
    file["format_version"] = json!(4);
    for part in ["classes", "instances"] {
        file.get_mut(part).into_iter().for_each(turned);
    }
}

/// Everything that happens in 8 hours of the model.
fn occurrences(model: &Model, seed: u64) -> Vec<crabsim::Occurrence> {
    let mut run = model.to_description().build(seed);
    run.set_recording(Recording::ALL);
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(SimTime::from_secs(8 * 3600)).unwrap());
    occurrences
}

#[test]
fn a_version_4_file_is_the_same_model_and_runs_the_same_seed_for_seed() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
    let trials = ["2-stator-line/models/stator_line", "3-two-parts/models/two_parts", "4-press-shop/models/press_shop", "5-seat-line/models/seat_line", "6-door-line/models/door_line"].map(|name| format!("user-tests/tasks/{name}.json"));
    let models = ["demo", "buffered-line", "conveyor-line", "cross-line"].map(|name| format!("models/{name}.json"));
    for path in models.into_iter().chain(trials) {
        let text = std::fs::read_to_string(format!("{folder}/{path}")).unwrap();
        let model = load(&text).unwrap();
        let saved = model.save();
        let mut older: Value = serde_json::from_str(&saved).unwrap();
        as_version_4(&mut older);
        assert_ne!(older.to_string(), serde_json::from_str::<Value>(&saved).unwrap().to_string());
        let older = load(&older.to_string()).unwrap();
        assert_eq!(older, model, "{path}");
        assert_eq!(older.save(), saved, "{path}");
        for seed in [1, 7] {
            let (before, after) = (occurrences(&older, seed), occurrences(&load(&saved).unwrap(), seed));
            assert!(after.len() > 100 && before == after, "{path} with seed {seed}");
        }
    }
}

// ---------- Renaming an enum in a file ----------

#[test]
fn an_enum_and_a_word_of_it_are_renamed_wherever_a_file_uses_them() {
    use crabsim_model::{enum_attributes_in_file, rename_enum_in_file, rename_enum_word_in_file};
    let mut file = json!({
        "format_version": 5,
        "enums": { "Size": ["small"], "Colour": ["red", "blue"], "Finish": ["red", "matt"] },
        "classes": [
            { "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "colour": { "type": "Colour", "default": "red" }, "finish": { "type": "Finish", "default": "red" }, "note": { "type": "String", "default": "red" } } } }
        ],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "mu_class": "Part", "mu_values": { "colour": "red", "finish": "red", "note": "red" }, "distribution": { "rules": ["when mu.colour = red and mu.note = red then to Work", "when mu.colour is red"] } } },
            { "name": "Work", "class": "DisassemblyStation", "attributes": {
                "process_time": { "rules": ["when mu.colour != red then 30s", "when mu.finish = red then 40s"], "default": "20s" },
                "unload": [{ "where": { "attribute": "colour", "equals": "red" }, "exit": 1 }, { "where": { "attribute": "note", "equals": "red" }, "exit": 2 }]
            } }
        ],
        "expectations": [{ "id": "e1", "text": "Work.entering_mu.colour = red" }, { "id": "e2", "text": "Work.entering_mu.note = red" }],
        "requests": [
            { "id": "r1", "drafts": [{ "id": "d1", "text": "Work.entering_mu.colour != red" }] },
            { "id": "r2", "state": "accepted", "drafts": [{ "id": "d2", "text": "Work.entering_mu.colour = red" }] }
        ]
    });
    assert_eq!(enum_attributes_in_file(&mut file, "Colour"), [("Part".to_string(), "colour".to_string())]);
    let missed = rename_enum_word_in_file(&mut file, "Colour", "red", "crimson");
    rename_enum_in_file(&mut file, "Colour", "Paint");

    let keys: Vec<&String> = file["enums"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["Size", "Paint", "Finish"], "it keeps its place");
    assert_eq!((&file["enums"]["Paint"], &file["enums"]["Finish"]), (&json!(["crimson", "blue"]), &json!(["red", "matt"])));
    let declared = &file["classes"][0]["attributes"]["mu_attributes"];
    assert_eq!(declared["colour"], json!({ "type": "Paint", "default": "crimson" }));
    assert_eq!((&declared["finish"]["default"], &declared["note"]["default"]), (&json!("red"), &json!("red")), "another enum's word and a String stay");
    let source = &file["instances"][0]["attributes"];
    assert_eq!(source["mu_values"], json!({ "colour": "crimson", "finish": "red", "note": "red" }));
    assert_eq!(source["distribution"]["rules"][0], "when mu.colour = crimson and mu.note = red then to Work");
    let work = &file["instances"][1]["attributes"];
    assert_eq!(work["process_time"]["rules"], json!(["when mu.colour != crimson then 30s", "when mu.finish = red then 40s"]));
    assert_eq!((&work["unload"][0]["where"]["equals"], &work["unload"][1]["where"]["equals"]), (&json!("crimson"), &json!("red")));
    assert_eq!((&file["expectations"][0]["text"], &file["expectations"][1]["text"]), (&json!("Work.entering_mu.colour = crimson"), &json!("Work.entering_mu.note = red")));
    assert_eq!(file["requests"][0]["drafts"][0]["text"], "Work.entering_mu.colour != crimson");
    assert_eq!(file["requests"][1]["drafts"][0]["text"], "Work.entering_mu.colour = red", "an answered request is its record");
    // The line that doesn't read is given back.
    assert_eq!(missed.iter().map(|missed| (missed.pointer.as_str(), missed.text.as_str())).collect::<Vec<_>>(), [("/instances/0/attributes/distribution/rules/1", "when mu.colour is red")]);
}

#[test]
fn an_enum_differing_from_another_in_its_capitals_alone_is_told_apart_as_reading_does() {
    use crabsim_model::{enum_attributes_in_file, rename_enum_in_file, rename_enum_word_in_file};
    let part = |name: &str, kind: &str| json!({ "name": name, "parent": "MU", "attributes": { "mu_attributes": { name: { "type": kind, "default": "red" } } } });
    let mut file = json!({
        "enums": { "Colour": ["red"], "colour": ["red"] },
        "classes": [part("a", "Colour"), part("b", "colour"), part("c", "COLOUR")]
    });
    let of = |file: &mut Value, name: &str| enum_attributes_in_file(file, name).into_iter().map(|(class, _)| class).collect::<Vec<_>>();
    assert_eq!((of(&mut file, "Colour"), of(&mut file, "colour")), (vec!["a".to_string(), "c".to_string()], vec!["b".to_string()]), "exactly, else the first");
    rename_enum_word_in_file(&mut file, "colour", "red", "matt");
    rename_enum_in_file(&mut file, "colour", "Finish");
    let declared = |place: usize, name: &str| file["classes"][place]["attributes"]["mu_attributes"][name].clone();
    assert_eq!(declared(0, "a"), json!({ "type": "Colour", "default": "red" }));
    assert_eq!(declared(1, "b"), json!({ "type": "Finish", "default": "matt" }));
    assert_eq!(declared(2, "c"), json!({ "type": "COLOUR", "default": "red" }));
}

#[test]
fn a_word_is_renamed_in_the_rules_a_distribution_falls_back_on() {
    let mut file = json!({
        "enums": { "Colour": ["red"] },
        "classes": [{ "name": "Part", "parent": "MU", "attributes": { "mu_attributes": { "colour": { "type": "Colour", "default": "red" } } } }],
        "instances": [{ "name": "Fork", "class": "Station", "attributes": { "distribution": { "code": "sort.pick", "default": { "rules": ["when mu.colour = red then to A"], "default": { "by_destination": { "then": { "rules": ["when mu.colour = red then to B"] } } } } } } }]
    });
    crabsim_model::rename_enum_word_in_file(&mut file, "Colour", "red", "crimson");
    let default = &file["instances"][0]["attributes"]["distribution"]["default"];
    assert_eq!(default["rules"][0], "when mu.colour = crimson then to A");
    assert_eq!(default["default"]["by_destination"]["then"]["rules"][0], "when mu.colour = crimson then to B");
}

#[test]
fn a_value_that_may_be_given_in_several_ways_says_how_its_one_type_is_written() {
    let wrong = |attribute: Attribute, value: Value| Model::default().wrong_types(attribute, "Station", &value).remove(0).message;
    assert!(wrong(Attribute::ProcessTime, json!("soon")).starts_with("\"soon\" is not a Time: write it as text, such as \"300s\""));
    assert!(wrong(Attribute::ProcessTime, json!(20)).ends_with(", or {rules, table, code, default}"));
    assert_eq!(wrong(Attribute::Distribution, json!(3)), "3 should be \"round_robin\" or {weighted, by_destination, rules, code, default, asked_on_entry}");
}
