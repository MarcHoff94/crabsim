//! Attributes of the user's own on objects and MUs (ADR 0044, spec issue 403): declared on a class
//! with a type and a starting value, given another value by name, read by lines, expectations,
//! observers and code, and carried along by renames and libraries.

use crabsim::{RunState, SimTime};
use crabsim_guest::{hook, Answer, Change, Share, Time};
use crabsim_model::crabsim_code::{native::NativeModule, Library as CodeLibrary, Options};
use crabsim_model::expect::{judge, observe, EntryWatches, Verdict};
use crabsim_model::{load, load_library, Attribute, Model, Origin, OwnValue, Renamed, Type};
use serde_json::{json, Value};
use std::sync::Arc;

fn secs(s: u64) -> SimTime {
    SimTime::from_secs(s)
}

/// In -> Press 1 -> Press 2 -> Out, an MU every 10 s, each press with a tool that wears.
fn presses() -> Value {
    json!({
        "format_version": 5,
        "enums": { "Colour": ["red", "blue"] },
        "classes": [
            { "name": "Part", "parent": "MU", "attributes": { "own_attributes": { "weight": { "type": "Float", "default": 2.5 }, "colour": { "type": "Colour" } } } },
            { "name": "Press", "parent": "Station", "attributes": { "process_time": "4", "own_attributes": {
                "tool_wear": { "type": "Share", "default": "5%" },
                "most": { "type": "Float", "default": 3 },
                "spare": { "type": "Object<Press>" },
                "paint": { "type": "Colour", "default": "blue" },
                "due": { "type": "Time", "default": "1min" }
            } } },
            { "name": "Big press", "parent": "Press", "attributes": { "most": 20, "own_attributes": { "strokes": { "type": "Int" } } } }
        ],
        "instances": [
            { "name": "In", "class": "Source", "attributes": { "interval": "10", "mu_class": "Part" } },
            { "name": "Press 1", "class": "Press", "attributes": { "tool_wear": "12.5%", "spare": "Press 2" } },
            { "name": "Press 2", "class": "Big press", "attributes": { "strokes": 3 } },
            { "name": "Out", "class": "Drain" }
        ],
        "connections": [
            { "from": "In", "to": "Press 1", "exit": 1, "entrance": 1 },
            { "from": "Press 1", "to": "Press 2", "exit": 1, "entrance": 1 },
            { "from": "Press 2", "to": "Out", "exit": 1, "entrance": 1 }
        ],
        "scenarios": [{ "name": "Normal" }]
    })
}

fn found(file: &Value) -> Vec<String> {
    load(&file.to_string()).err().unwrap_or_default().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

/// The one problem of the file with `change` made.
fn problem_with(change: impl Fn(&mut Value)) -> String {
    let mut file = presses();
    change(&mut file);
    let found = found(&file);
    assert_eq!(found.len(), 1, "{found:#?}");
    found[0].clone()
}

fn with_time_rules(line: &str) -> Value {
    let mut file = presses();
    file["instances"][1]["attributes"]["process_time"] = json!({ "rules": [line], "default": "4" });
    file
}

fn with_expectation(text: &str) -> Value {
    let mut file = presses();
    file["expectations"] = json!([{ "id": "it", "text": text, "scenarios": ["Normal"] }]);
    file
}

// ---------- In the file ----------

#[test]
fn an_object_has_the_attributes_its_classes_declare_with_the_nearest_value() {
    let model = load(&presses().to_string()).unwrap();
    let second = model.resolve(2).unwrap();
    let own: Vec<(&str, OwnValue, &str, Origin)> = second.own.iter().map(|own| (own.name.as_str(), own.value.clone(), own.declared_by.as_str(), own.origin.clone())).collect();
    let of = |name: &str| own.iter().find(|(own, ..)| *own == name).unwrap_or_else(|| panic!("{name} in {own:?}")).clone();
    assert_eq!(own.len(), 6, "the parent's five and its own");
    assert_eq!(of("tool_wear"), ("tool_wear", OwnValue::Share(0.05), "Press", Origin::Class("Press".into())));
    assert_eq!(of("most"), ("most", OwnValue::Number(20.0), "Press", Origin::Class("Big press".into())));
    assert_eq!(of("strokes"), ("strokes", OwnValue::Number(3.0), "Big press", Origin::Instance));
    assert_eq!(of("spare"), ("spare", OwnValue::Text(String::new()), "Press", Origin::BuiltIn), "no object, its type's own start");
    assert_eq!(second.own("due").unwrap().kind, Type::Time);
    assert_eq!(model.resolve(1).unwrap().own("tool_wear").unwrap().value, OwnValue::Share(0.125));
}

#[test]
fn a_file_with_them_is_saved_in_one_form() {
    let model = load(&presses().to_string()).unwrap();
    let saved = model.save();
    assert_eq!(load(&saved).unwrap(), model);
    assert_eq!(load(&saved).unwrap().save(), saved);
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["format_version"], 5);
    assert_eq!(saved["instances"][1]["attributes"], json!({ "tool_wear": "12.5%", "spare": "Press 2" }));
    assert_eq!(saved["classes"][1]["attributes"]["own_attributes"]["due"], json!({ "type": "Time", "default": "00:01:00" }));
    assert_eq!(saved["classes"][2]["attributes"]["most"], 20);
}

#[test]
fn mu_attributes_of_an_older_file_become_own_attributes() {
    let mut older = presses();
    let declared = older["classes"][0]["attributes"].as_object_mut().unwrap().remove("own_attributes").unwrap();
    older["classes"][0]["attributes"]["mu_attributes"] = declared.clone();
    let model = load(&older.to_string()).unwrap();
    assert_eq!(model, load(&presses().to_string()).unwrap());
    assert!(!model.save().contains("mu_attributes"));
    // A problem points at where the file has it.
    older["classes"][0]["attributes"]["mu_attributes"]["weight"]["default"] = json!("heavy");
    assert_eq!(found(&older), ["/classes/0/attributes/mu_attributes/weight/default: \"heavy\" is not a Float: write a number, such as 1.5"]);
    // Both at once would leave one of them unread.
    older["classes"][0]["attributes"]["own_attributes"] = declared;
    assert!(found(&older).iter().any(|problem| problem.starts_with("/classes/0/attributes/mu_attributes: `mu_attributes` is what `own_attributes` was called before")), "{:#?}", found(&older));
}

#[test]
fn a_value_that_does_not_fit_is_a_problem_where_it_is_given() {
    let given = |name: &str, value: Value| problem_with(|file| file["instances"][1]["attributes"][name] = value.clone());
    assert!(given("tool_wear", json!(true)).starts_with("/instances/1/attributes/tool_wear: true is not a Share"), "{}", given("tool_wear", json!(true)));
    assert!(given("tool_wear", json!([1])).starts_with("/instances/1/attributes/tool_wear: [1] is not a Share"));
    assert_eq!(given("paint", json!("green")), "/instances/1/attributes/paint: \"green\" is not a Colour (red or blue)");
    assert_eq!(given("spare", json!("Pres 2")), "/instances/1/attributes/spare: there is no object `Pres 2`: did you mean `Press 2`?");
    assert_eq!(given("spare", json!("Out")), "/instances/1/attributes/spare: `Out` is of class `Drain`, not an Object<Press>");
    assert_eq!(given("tool_waer", json!("5%")), "/instances/1/attributes/tool_waer: unknown attribute `tool_waer`: did you mean `tool_wear`?");
    assert_eq!(given("strokes", json!(1)), "/instances/1/attributes/strokes: unknown attribute `strokes`: class `Big press` declares it, which this isn't of");
    let on_class = |name: &str, value: Value| problem_with(|file| file["classes"][2]["attributes"][name] = value.clone());
    assert!(on_class("most", json!("a lot")).starts_with("/classes/2/attributes/most: \"a lot\" is not a Float"));
    assert_eq!(on_class("strokes", json!(1)), "/classes/2/attributes/strokes: this class declares `strokes` itself: give its value as the `default` there");
}

#[test]
fn a_declaration_that_cant_be_is_a_problem() {
    let declared = |name: &str, declaration: Value| problem_with(|file| file["classes"][1]["attributes"]["own_attributes"][name] = declaration.clone());
    let of_int = || json!({ "type": "Int" });
    assert!(declared("capacity", of_int()).ends_with("an attribute can't be called `capacity`, the name of a built-in one: give it another, such as `own_capacity`"));
    assert!(declared("working_share", of_int()).contains("an attribute can't be called `working_share`, a figure's name"));
    assert!(declared("failed", of_int()).contains("an attribute can't be called `failed`, which every object has as crabsim's own"), "{}", declared("failed", of_int()));
    assert_eq!(declared("weight", of_int()), "/classes/1/attributes/own_attributes/weight: `weight` is a Float in class `Part`: an attribute has one type in the whole model, on objects and MUs alike");
    assert_eq!(declared("spare", json!({ "type": "Object<Press>", "default": "Out" })), "/classes/1/attributes/own_attributes/spare/default: `Out` is of class `Drain`, not an Object<Press>");
    // Declared on an instance, it would be no class's.
    let on_instance = problem_with(|file| file["instances"][3]["attributes"] = json!({ "own_attributes": { "bays": { "type": "Int" } } }));
    assert!(on_instance.starts_with("/instances/3/attributes/own_attributes: an instance declares no attributes of its own"), "{on_instance}");
}

// ---------- In lines ----------

#[test]
fn a_line_reads_the_deciding_objects_own_attributes_another_objects_and_the_mus() {
    // Each line holds or not from the first MU on, so Press 1 works 9 s or 4 s on it.
    for (condition, holds) in [
        ("this.tool_wear >= 12.5%", true),
        ("this.tool_wear > 12.5%", false),
        ("mu.weight < this.most", true),
        ("this.most <= mu.weight", false),
        ("Press 2.most = 20 and Press 2.strokes = 3", true),
        ("Press 2.strokes = this.most", true),
        ("this.spare = Press 2", true),
        ("this.spare != Press 2", false),
        ("Press 2.spare = none", true),
        ("this.spare = this", false),
        ("this.paint = blue and mu.colour = red", true),
        ("mu.colour = this.paint", false),
        ("this.due = 1min", true),
        ("this.due > 60.5", false),
        ("Press 2.mus now < this.most", true),
        ("this.most <= Press 2.mus now", false),
        ("Press 2.working_share since start >= this.tool_wear", false),
    ] {
        let file = with_time_rules(&format!("when {condition} then 9s"));
        let model = load(&file.to_string()).unwrap_or_else(|problems| panic!("{condition}: {problems:?}"));
        let mut run = model.to_description().build(1);
        run.init().unwrap();
        run.advance_to(secs(15)).unwrap();
        let passed_on = run.state().objects[2].statistics.mus_in == 1;
        assert_eq!(!passed_on, holds, "{condition}");
        assert_eq!(load(&model.save()).unwrap(), model, "{condition}");
    }
}

#[test]
fn a_line_that_does_not_fit_the_attributes_is_a_problem_in_the_line() {
    for (condition, expected) in [
        ("this.tool_waer > 10%", "`Press 1` has no attribute of its own `tool_waer`: did you mean `tool_wear`?"),
        ("this.strokes > 1", "`Press 1` has no attribute of its own `strokes`"),
        ("Press 3.tool_wear > 10%", "there is no instance `Press 3`"),
        ("this.tool_wear > 10", "`10` is not a value of `this.tool_wear`, which is a Share"),
        ("this.paint > red", "`this.paint` is a Colour, compared with = or !="),
        ("this.paint = green", "\"green\" is not a Colour"),
        ("this.spare = Out", "`Out` is of class `Drain`, not an Object<Press>"),
        ("this.tool_wear > this.most", "`this.tool_wear` is a Share and `this.most` is a Float: a line compares values of one type"),
        ("mu.weight > this.paint", "`mu.weight` is a Float and `this.paint` is a Colour"),
        ("Press 2.working_share since start > this.most", "`working_share` and `this.most`, which is a Float, aren't in the same unit"),
        ("mu.tool_wear > 10%", "no MU class has an attribute `tool_wear`"),
        ("this.weight > 1", "`Press 1` has no attribute of its own `weight`"),
    ] {
        let found = found(&with_time_rules(&format!("when {condition} then 9s")));
        assert_eq!(found.len(), 1, "{condition}: {found:?}");
        assert!(found[0].starts_with("/instances/1/attributes/process_time/rules/0: ") && found[0].contains(expected), "{condition}: {}", found[0]);
    }
}

#[test]
fn a_distributions_line_reads_them_too() {
    let mut file = presses();
    file["instances"][1]["attributes"]["distribution"] = json!({ "rules": ["when mu.weight > this.most then to Press 2", "when this.paint = blue then default"], "default": "round_robin" });
    let model = load(&file.to_string()).unwrap();
    let names = model.decision_names();
    let mut run = model.to_description().build(1);
    run.set_recording(crabsim::Recording::only(&[crabsim::OccurrenceType::Decided]));
    let mut occurrences = run.init().unwrap();
    occurrences.extend(run.advance_to(secs(15)).unwrap());
    let made = crabsim::decisions::made(&occurrences, &run.take_decisions());
    let decided = made.iter().map(|made| names.words(made)).find(|words| words.object == "Press 1").unwrap();
    assert_eq!(decided.read, ["line 1: mu.weight = 2.5", "line 1: Press 1.most = 3", "line 2: Press 1.paint = blue"]);
}

// ---------- In expectations ----------

fn end_of(model: &Model, time: SimTime) -> RunState {
    let mut run = model.to_description().build(1);
    run.init().unwrap();
    run.advance_to(time).unwrap();
    run.state()
}

#[test]
fn an_expectation_reads_them_as_the_run_ends() {
    for (line, verdict, mean) in [
        ("Press 1.tool_wear now <= 80%", Verdict::Met, "12.5%"),
        ("every Press.tool_wear now <= 10%", Verdict::NotMet, "12.5%"),
        ("mean Press.tool_wear now <= 10%", Verdict::Met, "8.75%"),
        ("Press 2.strokes now = 3", Verdict::Met, "3"),
        ("Press 1.paint now = blue", Verdict::Met, "1"),
        ("Press 1.paint now != blue", Verdict::NotMet, "1"),
        ("Press 1.spare now = Press 2", Verdict::Met, "1"),
        ("Press 2.spare now = none", Verdict::Met, "1"),
        ("Press 1.due now < 2min", Verdict::Met, "00:01:00"),
    ] {
        let model = load(&with_expectation(line).to_string()).unwrap_or_else(|problems| panic!("{line}: {problems:?}"));
        assert_eq!(model.expectations[0].text, line, "written back as it is");
        let bound = model.bound_expectations();
        let observed = observe(&bound, &end_of(&model, secs(60)), &Default::default(), SimTime::ZERO, secs(60), &EntryWatches::default());
        let judged = judge(&bound[0], &observed, true, secs(60));
        assert_eq!(judged.verdict, verdict, "{line}");
        assert_eq!(bound[0].check.written_value(judged.subjects[0].mean.unwrap()), mean, "{line}");
    }
}

#[test]
fn an_expectation_that_does_not_fit_them_is_a_problem() {
    for (line, expected) in [
        ("Press 1.tool_waer now <= 80%", "`Press 1` has no `tool_waer`: did you mean `tool_wear`?"),
        ("every Press.strokes now >= 1", "`Press` has no `strokes`"),
        ("Press 1.tool_wear now <= 80", "`80` is not a value of `Press 1.tool_wear`, which is a Share"),
        ("Press 1.paint now >= red", "`Press 1.paint` is a Colour, compared with = or !="),
        ("mean Press.paint now = red", "`paint` is a Colour, which has no mean: write `every`"),
        ("Press 1.tool_wear always <= 80%", "an object's own attribute is read `now`"),
        ("Press 1.tool_wear <= 80%", "an object's own attribute is read `now`"),
        ("Press 1.tool_wear now = 50% ± 2%", "takes no tolerance"),
        ("Press 1.tool_wear now", "a comparison comes after `tool_wear now`"),
        ("Part.weight now <= 3", "each MU has a `weight` of its own: a line reads it as the MU enters an object, such as `Assembly.entering_mu.weight <= 3`"),
        ("Press 1.entering_mu.tool_wear <= 80%", "no MU class has an attribute `tool_wear`"),
    ] {
        let found = found(&with_expectation(line));
        assert_eq!(found.len(), 1, "{line}: {found:?}");
        assert!(found[0].starts_with("/expectations/0/text: ") && found[0].contains(expected), "{line}: {}", found[0]);
    }
}

// ---------- In code and observers ----------

hook! {
    /// Wears the tool a little with each MU and says how long the MU then takes.
    fn worn_time(call: Call, by: Share) -> Time {
        let this = call.this();
        let worn = this.value::<Share>("tool_wear").unwrap_or_default().0 + by.0;
        this.set_value("tool_wear", Share(worn)).unwrap();
        Time::from_secs(if worn > 0.2 { 9 } else { 4 })
    }

    fn quick(_call: Call) -> Answer {
        Answer::Default
    }

    fn act(_call: Call) {}

    fn changed(_call: Call, _change: Change<Share>) {}
}

fn code() -> Arc<CodeLibrary> {
    let mut library = CodeLibrary::new();
    let tools = NativeModule::new("tools")
        .function(worn_time::SIGNATURE, worn_time)
        .function(quick::SIGNATURE, quick)
        .function(act::SIGNATURE, act)
        .function(changed::SIGNATURE, changed)
        // One of a module built before functions said what they give back.
        .function("older_hook()", |_, _, _, _| -1);
    library.add_native(tools).unwrap();
    Arc::new(library)
}

fn code_problems(file: &Value) -> Vec<String> {
    let model = load(&file.to_string()).unwrap();
    model.code_problems(&code()).iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

#[test]
fn code_gives_a_process_time_and_changes_an_own_attribute_that_reset_puts_back() {
    let mut file = presses();
    file["instances"][1]["attributes"]["process_time"] = json!({ "code": { "function": "tools.worn_time", "with": { "by": "5%" } }, "default": "4" });
    file["expectations"] = json!([{ "id": "worn", "text": "Press 1.tool_wear now >= 25%", "scenarios": ["Normal"] }]);
    let model = load(&file.to_string()).unwrap();
    assert_eq!(load(&model.save()).unwrap(), model);
    assert!(model.save().contains("\"by\": \"5%\""), "written as it was given");
    let mut run = model.to_description_with_code(code(), Options::default()).unwrap().build(1);
    let mut passed = || {
        run.reset();
        run.init().unwrap();
        // In at 10, 20 and 30 s: worn 17.5%, 22.5% and 27.5%, so 4, 9 and 9 s of work.
        run.advance_to(secs(28)).unwrap();
        let before = run.state().objects[2].statistics.mus_in;
        run.advance_to(secs(39)).unwrap();
        (before, run.state())
    };
    let (before, end) = passed();
    assert_eq!((before, end.objects[2].statistics.mus_in), (1, 3));
    let bound = model.bound_expectations();
    let observed = observe(&bound, &end, &Default::default(), SimTime::ZERO, secs(39), &EntryWatches::default());
    assert_eq!(judge(&bound[0], &observed, true, secs(39)).verdict, Verdict::Met);
    let (before, end) = passed();
    assert_eq!((before, end.objects[2].statistics.mus_in), (1, 3), "Reset put the wear back");
}

#[test]
fn a_function_is_checked_by_what_it_gives_back_where_it_is_named() {
    let hook = |function: &str| json!({ "code": { "function": function } });
    let on = |attribute: &str, value: Value| {
        let mut file = presses();
        file["instances"][1]["attributes"][attribute] = value;
        code_problems(&file)
    };
    let time = |function: &str| json!({ "code": { "function": function }, "default": "4" });
    assert_eq!(on("process_time", time("tools.quick")), ["/instances/1/attributes/process_time/code/function: `tools.quick` gives back an Answer: a process time needs a Time, such as `-> Time`"]);
    assert_eq!(on("process_time", time("tools.act")), ["/instances/1/attributes/process_time/code/function: `tools.act` gives back nothing: a process time needs a Time, such as `-> Time`"]);
    let worn = json!({ "code": { "function": "tools.worn_time", "with": { "by": 0.05 } } });
    assert_eq!(on("distribution", worn.clone()), ["/instances/1/attributes/distribution/code/function: `tools.worn_time` gives back a Time: a distribution needs an Answer, such as `-> Answer`"]);
    assert_eq!(on("distribution", hook("tools.act")), ["/instances/1/attributes/distribution/code/function: `tools.act` gives back nothing: a distribution needs an Answer, such as `-> Answer`"]);
    assert_eq!(on("on_entry", hook("tools.quick")), ["/instances/1/attributes/on_entry/code/function: `tools.quick` gives back an Answer: a function on entry acts and gives back nothing"]);
    assert_eq!(on("on_exit", worn), ["/instances/1/attributes/on_exit/code/function: `tools.worn_time` gives back a Time: a function on exit acts and gives back nothing"]);
    let mut file = presses();
    file["hooks"] = json!({ "after_init": hook("tools.quick") });
    assert_eq!(code_problems(&file), ["/hooks/after_init/code/function: `tools.quick` gives back an Answer: a function of the model's own acts and gives back nothing"]);
    // Each fits where its type is wanted.
    assert!(on("distribution", hook("tools.quick")).is_empty() && on("on_entry", hook("tools.act")).is_empty());
}

#[test]
fn a_function_built_before_it_said_what_it_gives_back_runs_as_it_did_but_gives_no_process_time() {
    let mut file = presses();
    file["instances"][1]["attributes"]["on_entry"] = json!({ "code": { "function": "tools.older_hook" } });
    file["instances"][1]["attributes"]["distribution"] = json!({ "code": { "function": "tools.older_hook" } });
    let model = load(&file.to_string()).unwrap();
    assert!(model.code_problems(&code()).is_empty());
    let mut run = model.to_description_with_code(code(), Options::default()).unwrap().build(1);
    run.init().unwrap();
    run.advance_to(secs(60)).unwrap();
    assert!(run.state().objects[3].statistics.mus_in > 3);
    file["instances"][1]["attributes"]["process_time"] = json!({ "code": { "function": "tools.older_hook" }, "default": "4" });
    assert_eq!(
        code_problems(&file),
        ["/instances/1/attributes/process_time/code/function: what `tools.older_hook` gives back is unknown, as code module `tools` was built before functions said so: build it again (build_code); a process time needs a Time, such as `-> Time`"]
    );
}

#[test]
fn a_parameters_value_may_carry_its_unit_and_a_wrong_one_is_a_problem() {
    let with = |by: Value| {
        let mut file = presses();
        file["instances"][1]["attributes"]["process_time"] = json!({ "code": { "function": "tools.worn_time", "with": { "by": by } }, "default": "4" });
        code_problems(&file)
    };
    assert!(with(json!("5%")).is_empty() && with(json!(0.05)).is_empty());
    let wrong = with(json!("5 m"));
    assert_eq!(wrong.len(), 1);
    assert!(wrong[0].starts_with("/instances/1/attributes/process_time/code/with/by: "), "{wrong:?}");
}

#[test]
fn a_process_time_is_given_by_lines_or_by_code_never_both() {
    let problem = problem_with(|file| file["instances"][1]["attributes"]["process_time"] = json!({ "rules": ["otherwise 5s"], "code": { "function": "tools.worn_time" }, "default": "4" }));
    assert!(problem.starts_with("/instances/1/attributes/process_time"), "{problem}");
    let problem = problem_with(|file| file["instances"][1]["attributes"]["process_time"] = json!({ "code": { "function": "tools.worn_time" } }));
    assert!(problem.contains("default"), "{problem}");
}

#[test]
fn a_work_plan_steps_own_time_wins_over_code() {
    let mut file = presses();
    file["classes"][0]["attributes"]["work_plan"] = json!([{ "at": "Press 1", "process_time": "7" }]);
    file["instances"][1]["attributes"]["process_time"] = json!({ "code": { "function": "tools.worn_time", "with": { "by": "50%" } }, "default": "4" });
    let mut run = load(&file.to_string()).unwrap().to_description_with_code(code(), Options::default()).unwrap().build(1);
    run.init().unwrap();
    run.advance_to(secs(18)).unwrap();
    assert_eq!(run.state().objects[2].statistics.mus_in, 1, "after 7 s, not the 9 s of code");
}

#[test]
fn an_observer_watches_them_by_their_type() {
    let mut file = presses();
    file["classes"][1]["attributes"]["on_change"] = json!({ "tool_wear": { "function": "tools.changed" } });
    let model = load(&file.to_string()).unwrap();
    assert!(model.code_problems(&code()).is_empty(), "{:?}", model.code_problems(&code()));
    let observable = model.observable_attributes("Press");
    assert!(observable.contains(&("tool_wear".to_string(), Type::Share)) && observable.contains(&("spare".to_string(), Type::Object(None))), "{observable:?}");
    file["classes"][1]["attributes"]["on_change"] = json!({ "most": { "function": "tools.changed" } });
    assert_eq!(
        code_problems(&file),
        ["/classes/1/attributes/on_change/most/function: `tools.changed` takes a Change<Share>, but the row's attribute gives a Change<Float>: a row's function observes a value of its attribute's type"]
    );
    let unknown = problem_with(|file| file["instances"][1]["attributes"]["on_change"] = json!({ "strokes": { "function": "tools.act" } }));
    assert!(unknown.contains("a Station has no attribute `strokes` to observe"), "{unknown}");
}

// ---------- Renames ----------

#[test]
fn a_rename_carries_into_their_types_values_and_lines() {
    let mut file = with_time_rules("when this.spare = Press 2 and Press 2.most > 3 or mu.weight > Press 2.most or mu.weight > Press 2.mus now then 9s");
    file["expectations"] = json!([{ "id": "spare", "text": "Press 1.spare now = Press 2", "scenarios": ["Normal"] }, { "id": "worn", "text": "Press 2.tool_wear now <= 80%", "scenarios": ["Normal"] }]);
    file["classes"][2]["attributes"]["spare"] = json!("Press 2");
    let left = crabsim_model::rename_in_file(&mut file, Renamed::Instance, "Press 2", "Stamp");
    assert!(left.is_empty(), "{left:?}");
    assert!(!file.to_string().contains("Press 2"), "{file:#}");
    assert_eq!(file["instances"][1]["attributes"]["process_time"]["rules"][0], "when this.spare = Stamp and Stamp.most > 3 or mu.weight > Stamp.most or mu.weight > Stamp.mus now then 9s");
    load(&file.to_string()).unwrap();

    let mut file = with_expectation("every Press.tool_wear now <= 80%");
    crabsim_model::rename_in_file(&mut file, Renamed::Class, "Press", "Tools/Press");
    assert_eq!(file["classes"][1]["attributes"]["own_attributes"]["spare"]["type"], "Object<Tools/Press>");
    assert_eq!(file["expectations"][0]["text"], "every Tools/Press.tool_wear now <= 80%");
    let renamed = load(&file.to_string()).unwrap();
    let mut in_memory = load(&with_expectation("every Press.tool_wear now <= 80%").to_string()).unwrap();
    in_memory.rename_class("Press", "Tools/Press");
    assert_eq!(renamed, in_memory);

    let mut file = with_time_rules("when this.paint = blue then 9s");
    file["instances"][2]["attributes"]["paint"] = json!("blue");
    file["expectations"] = json!([{ "id": "it", "text": "Press 1.paint now = blue", "scenarios": ["Normal"] }]);
    crabsim_model::rename_enum_word_in_file(&mut file, "Colour", "blue", "navy");
    assert!(!file.to_string().contains("blue"), "{file:#}");
    crabsim_model::rename_enum_in_file(&mut file, "Colour", "Paint");
    assert!(!file.to_string().contains("Colour"), "{file:#}");
    load(&file.to_string()).unwrap();
}

// ---------- Libraries, scenarios and what is worked out before a run ----------

#[test]
fn a_librarys_classes_name_their_own_types() {
    let library = |kind: &str, given: Value| {
        json!({ "format_version": 2, "name": "tools", "version": 1, "enums": { "Colour": ["red", "blue"] }, "classes": [
            { "name": "Press", "parent": "Station", "attributes": { "own_attributes": { "spare": { "type": kind }, "paint": { "type": "Colour" } } } },
            { "name": "Big press", "parent": "Press", "attributes": { "paint": given } }
        ] })
    };
    let read = |file: Value| load_library(&file.to_string()).map_err(|problems| problems.iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect::<Vec<_>>());
    let good = read(library("Object<Press>", json!("blue"))).unwrap();
    assert_eq!(read(serde_json::from_str(&good.save()).unwrap()).unwrap(), good);
    assert_eq!(read(library("Object<Press>", json!("green"))).unwrap_err(), ["/classes/1/attributes/paint: \"green\" is not a Colour (red or blue)"]);
    assert_eq!(read(library("Object<Pres>", json!("blue"))).unwrap_err(), ["/classes/0/attributes/own_attributes/spare/type: there is no class `Pres`: did you mean `Press`?"]);
    assert!(read(library("Object<other/Press>", json!("blue"))).unwrap_err()[0].contains("this library doesn't build on a library `other`"));
}

#[test]
fn a_scenario_sets_a_time_over_code_but_no_share_of_it() {
    let with = |value: &str| {
        let mut file = presses();
        file["instances"][1]["attributes"]["process_time"] = json!({ "code": { "function": "tools.worn_time", "with": { "by": "5%" } }, "default": "4" });
        file["scenarios"] = json!([{ "name": "Quick", "changes": [{ "objects": ["Press 1"], "attribute": "process_time", "value": value }] }]);
        load(&file.to_string()).unwrap()
    };
    let quick = with("2s").in_scenario("Quick").unwrap().unwrap().model;
    assert_eq!((quick.instances[1].attributes.process_time, quick.instances[1].attributes.process_time_code.clone()), (Some(secs(2)), None));
    let problems = with("-10%").in_scenario("Quick").unwrap().unwrap_err();
    assert_eq!(problems[0].pointer, "/scenarios/0/changes/0/objects/0");
    assert!(problems[0].message.contains("comes from the code function `tools.worn_time`, which a value in percent can't change"), "{}", problems[0].message);
}

/// The presses with a scenario, `Test`, of these rows.
fn with_rows(rows: Value) -> Value {
    let mut file = presses();
    file["scenarios"] = json!([{ "name": "Normal" }, { "name": "Test", "changes": rows }]);
    file
}

fn in_test(rows: Value) -> Model {
    load(&with_rows(rows).to_string()).unwrap().in_scenario("Test").unwrap().unwrap_or_else(|problems| panic!("{problems:#?}")).model
}

/// What the scenario of these rows can't run for.
fn row_problems(file: &Value) -> Vec<String> {
    load(&file.to_string()).unwrap().scenario_problems().iter().map(|problem| format!("{}: {}", problem.pointer, problem.message)).collect()
}

fn own(model: &Model, object: usize, name: &str) -> OwnValue {
    model.resolve(object).unwrap().own(name).unwrap().value.clone()
}

#[test]
fn a_scenario_changes_attributes_of_ones_own() {
    let rows = json!([
        { "classes": ["Press"], "attribute": "tool_wear", "value": "70%" },
        { "all": true, "attribute": "most", "value": "-10%" },
        { "objects": ["Press 1"], "attribute": "most", "value": 6 },
        { "classes": ["Station"], "except": { "objects": ["Press 1"] }, "attribute": "due", "value": "+50%" },
        { "objects": ["Press 1"], "attribute": "spare", "value": "" },
        { "classes": ["Big press"], "attribute": "spare", "value": "Press 1" },
        { "objects": ["Press 2"], "attribute": "paint", "value": "red" },
        { "objects": ["Press 2"], "attribute": "strokes", "value": 12 }
    ]);
    let model = in_test(rows.clone());
    let text = |text: &str| OwnValue::Text(text.into());
    assert_eq!([own(&model, 1, "tool_wear"), own(&model, 2, "tool_wear")], [OwnValue::Share(0.7), OwnValue::Share(0.7)], "one with a value of its own too");
    assert_eq!([own(&model, 1, "most"), own(&model, 2, "most")], [OwnValue::Number(6.0), OwnValue::Number(18.0)]);
    assert_eq!([own(&model, 1, "due"), own(&model, 2, "due")], [OwnValue::Time(secs(60)), OwnValue::Time(secs(90))]);
    assert_eq!([own(&model, 1, "spare"), own(&model, 2, "spare")], [text(""), text("Press 1")]);
    assert_eq!([own(&model, 1, "paint"), own(&model, 2, "paint"), own(&model, 2, "strokes")], [text("blue"), text("red"), OwnValue::Number(12.0)]);
    // A class changes with all its objects: the one declaring it in the default there.
    let class = |name: &str, attribute: &str| model.resolve_class(name).unwrap().own(attribute).unwrap().value.clone();
    assert_eq!([class("Press", "tool_wear"), class("Press", "most"), class("Big press", "most"), class("Press", "due")], [OwnValue::Share(0.7), OwnValue::Number(2.7), OwnValue::Number(18.0), OwnValue::Time(secs(60))]);
    assert!(model.check().is_empty(), "{:#?}", model.check());

    // Saved as it was given, and the model itself stays as it is.
    let whole = load(&with_rows(rows.clone()).to_string()).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&whole.save()).unwrap()["scenarios"][1]["changes"], rows);
    assert_eq!(load(&whole.save()).unwrap(), whole);
    assert_eq!(own(&whole, 1, "tool_wear"), OwnValue::Share(0.125));
}

#[test]
fn a_run_of_the_scenario_starts_with_its_values() {
    let mut file = with_rows(json!([{ "classes": ["Press"], "attribute": "tool_wear", "value": "90%" }]));
    file["instances"][1]["attributes"]["process_time"] = json!({ "rules": ["when this.tool_wear >= 80% then 9s"], "default": "4" });
    file["scenarios"][1]["length"] = json!("1min");
    let model = load(&file.to_string()).unwrap();
    let out = |model: &Model| {
        let mut run = model.to_description().build(1);
        run.init().unwrap();
        run.advance_to(secs(29)).unwrap();
        run.state().objects[3].statistics.mus_in
    };
    // MUs come at 10 and 20 s and are through in 4 + 4 s, or in 9 + 4 s: by 29 s two are out, or one.
    assert_eq!((out(&model), out(&model.in_scenario("Test").unwrap().unwrap().model)), (2, 1));
}

#[test]
fn a_value_is_kept_in_its_types_one_form_and_relative_only_where_that_is_one_thing() {
    let saved = |attribute: &str, value: Value| {
        let mut file = with_rows(json!([{ "objects": ["Press 1"], "attribute": attribute, "value": value }]));
        file["classes"][1]["attributes"]["own_attributes"]["note"] = json!({ "type": "String" });
        file["classes"][1]["attributes"]["own_attributes"]["reach"] = json!({ "type": "Length" });
        file["classes"][1]["attributes"]["own_attributes"]["ready"] = json!({ "type": "Bool" });
        let model = load(&file.to_string()).unwrap();
        let problems = row_problems(&file);
        assert!(problems.len() <= 1, "{problems:#?}");
        assert_eq!(load(&model.save()).unwrap(), model);
        match problems.first() {
            Some(problem) => Err(problem.strip_prefix("/scenarios/1/changes/0/value: ").unwrap_or(problem).to_string()),
            None => Ok(serde_json::from_str::<Value>(&model.save()).unwrap()["scenarios"][1]["changes"][0]["value"].clone()),
        }
    };
    assert_eq!(saved("tool_wear", json!(0.5)), Ok(json!("50%")));
    assert_eq!(saved("reach", json!("600 mm")), Ok(json!(0.6)));
    assert_eq!(saved("reach", json!("+12.50%")), Ok(json!("+12.5%")));
    assert_eq!(saved("due", json!("90s")), Ok(json!("00:01:30")));
    assert_eq!(saved("ready", json!(true)), Ok(json!(true)));
    assert_eq!(saved("note", json!("-10%")), Ok(json!("-10%")), "a text is a text");
    let refused = |attribute: &str, value: Value| saved(attribute, value).unwrap_err();
    assert_eq!(refused("tool_wear", json!("-10%")), "`tool_wear` takes only a fixed value, such as \"94%\": 10% less of a share could be read two ways");
    assert_eq!(refused("ready", json!("-10%")), "`ready` takes no relative value");
    assert_eq!(refused("paint", json!("blu")), "\"blu\" is not a Colour (red or blue): did you mean `blue`?");
    assert_eq!(refused("spare", json!("Press 3")), "there is no object `Press 3`: did you mean `Press 1`?");
    assert_eq!(refused("spare", json!("Out")), "`Out` is of class `Drain`, not an Object<Press>");
    // Whatever the objects, and so the file's problem, as for crabsim's own attributes.
    let nothing = with_rows(json!([{ "all": true, "attribute": "due", "value": "-100%" }]));
    assert_eq!(found(&nothing), ["/scenarios/1/changes/0/value: a relative value takes away less than 100%: write the fixed value instead"]);
    assert!(refused("most", json!("many")).contains("is not a Float"), "{}", refused("most", json!("many")));
    assert_eq!(saved("tool_wear", json!(-0.1)), Ok(json!(-0.1)), "as text it would be relative");
}

#[test]
fn a_row_on_an_attribute_that_isnt_there_is_a_problem_at_its_place() {
    let told = |row: Value| {
        let mut file = with_rows(json!([row]));
        file["classes"][1]["attributes"]["own_attributes"]["times"] = json!({ "type": "List<Time>" });
        let problems = row_problems(&file);
        assert_eq!(problems.len(), 1, "{problems:#?}");
        problems[0].strip_prefix("/scenarios/1/changes/0").unwrap().to_string()
    };
    assert_eq!(told(json!({ "all": true, "attribute": "weight", "value": 1 })), "/attribute: `weight` is an attribute of MUs, and a scenario changes only objects' values: give their Sources another `mu_class`");
    assert_eq!(told(json!({ "all": true, "attribute": "times", "value": 1 })), "/attribute: `times` is a List<Time>, and a scenario changes no table's or list's rows");
    assert_eq!(told(json!({ "all": true, "attribute": "tool_ware", "value": 1 })), "/attribute: there is no attribute `tool_ware`: did you mean `tool_wear`?");
    assert_eq!(told(json!({ "objects": ["In"], "attribute": "most", "value": 1 })), "/objects/0: `In` has no `most`: no class of `Source`'s declares it");
    assert_eq!(told(json!({ "objects": ["Press 1"], "attribute": "strokes", "value": 1 })), "/objects/0: `Press 1` has no `strokes`: no class of `Press`'s declares it");
    assert_eq!(told(json!({ "classes": ["Press", "Drain"], "attribute": "most", "value": 1 })), "/classes/1: `Drain` has no `most`: no class it is or derives from declares it, and none derived from it");
    assert_eq!(told(json!({ "all": true, "except": { "classes": ["Press"] }, "attribute": "most", "value": 1 })), ": it reaches no object with `most`");
    // Passed over by a class that only some objects of have it.
    assert_eq!(own(&in_test(json!([{ "classes": ["Press"], "attribute": "strokes", "value": 7 }])), 2, "strokes"), OwnValue::Number(7.0));
    // A class that no longer declares it leaves the model as sound as it was.
    let mut gone = with_rows(json!([{ "all": true, "attribute": "most", "value": 1 }]));
    gone["classes"][1]["attributes"]["own_attributes"].as_object_mut().unwrap().remove("most");
    gone["classes"][2]["attributes"].as_object_mut().unwrap().remove("most");
    assert_eq!(row_problems(&gone).len(), 1);
}

#[test]
fn a_line_may_compare_with_a_text_only_a_scenario_gives_or_takes() {
    let mut file = with_rows(json!([{ "all": true, "attribute": "mode", "value": "fast" }]));
    file["classes"][1]["attributes"]["own_attributes"]["mode"] = json!({ "type": "String", "default": "normal" });
    file["instances"][1]["attributes"]["mode"] = json!("slow");
    file["instances"][1]["attributes"]["process_time"] = json!({ "rules": ["when this.mode = slow then 9s", "when this.mode = fast then 1s", "when this.mode = normal then 4s"], "default": "4" });
    let model = load(&file.to_string()).unwrap();
    let fast = model.in_scenario("Test").unwrap().unwrap().model;
    assert_eq!(own(&fast, 1, "mode"), OwnValue::Text("fast".into()));
    // To run it, it is checked again.
    fast.to_description();
    file["instances"][1]["attributes"]["process_time"]["rules"][0] = json!("when this.mode = slwo then 9s");
    assert!(found(&file)[0].contains("no object ever has `mode` `slwo`"), "{:?}", found(&file));
}

#[test]
fn renaming_reaches_what_a_scenario_gives_ones_own() {
    let mut file = with_rows(json!([
        { "objects": ["Press 1"], "attribute": "spare", "value": "Press 2" },
        { "objects": ["Press 1"], "attribute": "paint", "value": "red" }
    ]));
    file["requests"] = json!([{ "id": "r1", "reason": "try", "agent": "claude", "scenarios": [{ "name": "More", "changes": file["scenarios"][1]["changes"].clone() }] }]);
    assert!(crabsim_model::rename_in_file(&mut file, Renamed::Instance, "Press 2", "Mill").is_empty());
    assert!(crabsim_model::rename_enum_word_in_file(&mut file, "Colour", "red", "crimson").is_empty());
    for changes in [&file["scenarios"][1]["changes"], &file["requests"][0]["scenarios"][0]["changes"]] {
        assert_eq!((&changes[0]["value"], &changes[1]["value"]), (&json!("Mill"), &json!("crimson")));
    }
    assert!(row_problems(&file).is_empty());
}

#[test]
fn an_own_attribute_is_no_built_in_one() {
    assert!(Attribute::ALL.iter().any(|attribute| attribute.name() == "own_attributes"));
    let model = load(&presses().to_string()).unwrap();
    assert_eq!(model.wrong_own_value("tool_wear", &json!("50%")), []);
    assert!(model.wrong_own_value("tool_wear", &json!(true))[0].1.contains("is not a Share"));
    assert_eq!(model.wrong_own_value("nothing", &json!(true)), [], "an unknown one is a problem of its own");
}
