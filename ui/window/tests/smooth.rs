//! The window has to stay smooth on a large model too: what a change made in it costs the drawing
//! thread, which is not the change itself, and what the change costs away from it. No window.

use crabsim::{Position, WallClock};
use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_window::view::ViewState;
use crabsim_window::workspace::{ModelChange, Refusal, Workspace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Instant;

/// The demo with a work plan as long as the trial network's, about 3 MB of text.
fn folder_with_a_long_plan(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("crabsim-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let mut model: Value = serde_json::from_str(include_str!("../../../models/demo.json")).unwrap();
    let station = model["instances"].as_array().unwrap().iter().find(|instance| instance["class"] != "Source").unwrap()["name"].clone();
    let plan: Vec<Value> = (0..65_535).map(|_| json!({ "at": station })).collect();
    let mut classes = model["classes"].as_array().cloned().unwrap_or_default();
    classes.push(json!({ "name": "Long", "parent": "MU", "attributes": { "work_plan": plan } }));
    model["classes"] = Value::Array(classes);
    let user = Catalogue::open(for_tests::settings(&folder, Source::Cli)).unwrap();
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

/// `cargo test -p crabsim-window --profile ui --test smooth -- --nocapture` prints the times.
#[test]
fn a_change_on_a_large_model_reads_it_no_more_than_it_must() {
    let folder = folder_with_a_long_plan("smooth");
    let text = for_tests::read_in(&folder, "line.json");
    let read = least(|| drop(crabsim_model::load(&text).unwrap()));
    let mut workspace = Workspace::open_with(for_tests::settings(&folder, Source::Ui));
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
    // What the click that asks to publish the model's code does before its dialog opens.
    let publishing = least(|| drop(workspace.module_publishing("routing")));
    println!("asking to publish a module {publishing:.1} ms; reading the file {read:.0} ms; a folder added or removed {:.0} ms; an object moved {moved:.0} ms; an object's values {attributes:.0} ms", folder_added_and_removed / 2.0);
    // Against reading the file once on the same machine, so a slow one passes too. A debug build
    // checks its shortcuts by reading the model again.
    if !cfg!(debug_assertions) {
        assert!(folder_added_and_removed / 2.0 < 3.0 * read, "a folder reads the whole file several times over");
        assert!(moved < 8.0 * read, "a move reads the whole file many times over");
        assert!(attributes < read, "an object's values read the whole file again");
        assert!(publishing < 0.25 * read, "asking to publish a module reads the model");
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// What the window does for a change on its drawing thread: hand it over, look in each frame
/// whether it is saved, take it in and draw the model anew. The change itself is made beside it.
#[test]
fn a_change_on_a_large_model_costs_the_drawing_thread_a_frame_or_two() {
    let folder = folder_with_a_long_plan("smooth-behind");
    let text = for_tests::read_in(&folder, "line.json");
    let read = least(|| drop(crabsim_model::load(&text).unwrap()));
    let mut workspace = Workspace::open_with(for_tests::settings(&folder, Source::Ui));
    assert!(workspace.open_model("line.json"));
    let first = workspace.model().instances[0].name.clone();
    let mut worst = [f64::MAX; 3];
    let mut whole = f64::MAX;
    for n in 0..4 {
        let to = Position { x: f64::from(n) + 1.0, y: 0.0, z: 0.0 };
        let name = first.clone();
        let from = Instant::now();
        let timed = |what: &mut dyn FnMut()| {
            let from = Instant::now();
            what();
            from.elapsed().as_secs_f64() * 1000.0
        };
        let asked = timed(&mut || {
            let name = name.clone();
            workspace.save_behind("Moving", move |workspace| Box::new(workspace.move_instance(&name, to, false)));
            workspace.save_next();
        });
        let mut frame = 0.0_f64;
        let mut saved = None;
        while saved.is_none() {
            // A frame that finds nothing new: what the window asks of the workspace in each.
            let mut change = None;
            let took = timed(&mut || {
                saved = workspace.saved();
                if saved.is_none() {
                    change = workspace.check();
                }
            });
            assert_eq!(change, None, "the file isn't looked at while it is being written");
            if saved.is_none() {
                frame = frame.max(took);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
        saved.unwrap().unwrap().downcast::<Result<(), Refusal>>().unwrap().unwrap();
        let taken_in = timed(&mut || {
            picked_up(&mut workspace);
            let session = workspace.session(WallClock::new());
            session.sync().unwrap();
            let mut view = ViewState::new(workspace.description());
            view.set_shapes(workspace.shapes());
            view.set_exit_lists(workspace.exit_lists());
            view.set_end_fits(workspace.end_fits());
        });
        whole = whole.min(from.elapsed().as_secs_f64() * 1000.0);
        for (worst, took) in worst.iter_mut().zip([asked, frame, taken_in]) {
            *worst = worst.min(took);
        }
        assert_eq!(workspace.model().instances[0].position.unwrap().x, to.x);
    }
    let [asked, frame, taken_in] = worst;
    println!("reading the file {read:.0} ms; a move is saved and drawn after {whole:.0} ms, of which the drawing thread hands it over in {asked:.1} ms, looks for it in {frame:.2} ms a frame and takes it in in {taken_in:.1} ms");
    if !cfg!(debug_assertions) {
        assert!(asked < read && taken_in < read, "the drawing thread does work that belongs beside it");
        assert!(frame < read / 10.0, "a frame waits for the change being saved");
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// A scenario's table on 3,000 Stations of 30 classes, 200 rows changing them, every object shown:
/// the drawing thread works out the lines and the cells in view, never what the scenario changes.
#[test]
fn a_scenarios_table_on_a_large_model_costs_a_frame_a_few_milliseconds() {
    use crabsim_window::scenario_table::{Change, Named, Table, To};
    use crabsim_window::scenarios::Facts;
    let name = |station: usize| format!("Station {}", station + 1);
    // Each class with twenty attributes of the user's own.
    let own: serde_json::Map<String, serde_json::Value> = (0..20).map(|at| (format!("own_{at}"), serde_json::json!({ "type": if at == 0 { "Object" } else { "Time" } }))).collect();
    let classes: Vec<_> = (0..30).map(|of| serde_json::json!({ "name": format!("Cell {of}"), "parent": "Station", "attributes": { "own_attributes": own, "process_time": "45s", "failures": [{ "name": "Fault", "availability": 0.97, "repair_time": { "erlang": { "mean": "300", "k": 2 } } }] } })).collect();
    let instances: Vec<_> = (0..3000).map(|at| serde_json::json!({ "name": name(at), "class": format!("Cell {}", at % 30), "position": { "x": (at % 60) * 3, "y": (at / 60) * 3 } })).collect();
    let of_classes = (0..30).map(|of| serde_json::json!({ "classes": [format!("Cell {of}")], "attribute": "availability", "value": format!("{}%", 60 + of) }));
    let of_objects = (0..170).map(|at| serde_json::json!({ "objects": [name(at * 7)], "attribute": "process_time", "value": format!("{}s", 40 + at) }));
    let rows: Vec<_> = of_classes.chain(of_objects).collect();
    let text = serde_json::json!({ "format_version": 5, "classes": classes, "instances": instances, "connections": [], "scenarios": [{ "name": "A bad month", "length": "1d", "changes": rows }] }).to_string();
    let read = least(|| drop(crabsim_model::load(&text).unwrap()));
    let model = crabsim_model::load(&text).unwrap();
    let scenario = &model.scenarios[0];

    // Beside the drawing thread.
    let behind = least(|| drop(Facts::worked_out(&model, Some("a hash"))));
    let mistakes = least(|| drop(crabsim_window::scenario_table::likely_mistakes(&model)));
    let facts = Facts::worked_out(&model, Some("a hash"));
    let what = |label: &str| facts.whats(&[Named::All]).into_iter().find(|what| what.label() == label).unwrap();
    let change = Change::Set { lines: vec![Named::Object(name(1))], what: what("process_time"), to: To::Value(facts.read(&what("process_time"), "50s").unwrap()) };
    let made = least(|| drop(change.on(&model, "A bad month").unwrap()));

    // On it.
    let mut table = Table::default();
    let opens = least(|| {
        table = Table::default();
        assert!(table.follow(scenario, &facts));
        for of in 0..30 {
            table.show_all(&Named::Class(format!("Cell {of}")), true);
        }
        assert!(table.follow(scenario, &facts));
    });
    assert!(table.lines().len() > 3000);
    let still = least(|| assert!(table.follow(scenario, &facts)));
    // The lines a window shows, none drawn before.
    let mut first = 0;
    let cells = least(|| {
        first += 60;
        for line in first..first + 60 {
            for column in 0..table.columns().len() {
                table.cell("A bad month", &facts, line, column);
            }
        }
    });
    // Every line chosen, and one value typed for all.
    let typed = least(|| {
        table = Table::default();
        assert!(table.follow(scenario, &facts));
        table.show_all(&Named::Class("Cell 0".to_string()), true);
        table.add_lines((0..3000).map(|at| Named::Object(name(at))));
        table.add_column(what("process_time"));
        assert!(table.follow(scenario, &facts));
        table.begin("A bad month", &facts, true);
        table.typing.as_mut().unwrap().text = "51s".to_string();
        assert!(table.enter("A bad month", &facts, None).is_some());
    });
    // For every line, what can be changed is listed, and an object picked from all of them.
    let offers = least(|| assert!(table.columns_to_add(&facts).len() > 20));
    let mut object = Table::default();
    object.add_lines((0..3000).map(|at| Named::Object(name(at))));
    object.add_column(what("own_0"));
    assert!(object.follow(scenario, &facts));
    let picks = least(|| {
        object.begin("A bad month", &facts, false);
        assert!(object.typing.as_ref().unwrap().offered.len() > 2999);
    });
    println!("reading the file {read:.0} ms; beside the drawing thread what the scenario changes {behind:.0} ms, its likely mistakes {mistakes:.0} ms and a cell's rows {made:.0} ms; on it the lines {opens:.1} ms once, a frame {still:.3} ms, 60 new lines' cells {cells:.2} ms, a value for 3,000 objects {typed:.1} ms, what they can have changed {offers:.1} ms, a list of 3,000 objects {picks:.1} ms");
    if !cfg!(debug_assertions) {
        assert!(cells < read / 5.0 && still < read / 50.0 && opens < read, "the drawing thread does work that belongs beside it");
    }
}

/// Selecting objects of a large model hands the reading of their values over, whichever number of
/// them: each one's are read, since the window shows what they share.
#[test]
fn selecting_a_thousand_objects_costs_the_drawing_thread_a_frame_at_most() {
    use crabsim_window::several::Several;
    let instances: Vec<Value> = (0..3000).map(|at| json!({ "name": format!("Station {}", at + 1), "class": "Station", "position": { "x": (at % 60) * 3, "y": (at / 60) * 3 } })).collect();
    let folder = std::env::temp_dir().join(format!("crabsim-ui-smooth-several-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let text = json!({ "format_version": 5, "instances": instances, "connections": [] }).to_string();
    let user = Catalogue::open(for_tests::settings(&folder, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": text })).unwrap();
    drop(user);
    let mut workspace = Workspace::open_with(for_tests::settings(&folder, Source::Ui));
    assert!(workspace.open_model("line.json"));
    let (mut handed_over, mut taken_in, mut whole) = (f64::MAX, f64::MAX, f64::MAX);
    for _ in 0..3 {
        let mut several = Several::default();
        let selection: Vec<u32> = (0..1000).collect();
        let from = Instant::now();
        let question = several.follow(&selection, |id| workspace.model().instances[id as usize].name.clone()).unwrap();
        let number = question.number;
        workspace.read_behind(move |workspace| Box::new(question.read(workspace)));
        handed_over = handed_over.min(from.elapsed().as_secs_f64() * 1000.0);
        let read = loop {
            if let Some(crabsim_window::workspace::Came::Read(read)) = workspace.came().pop() {
                break read.downcast::<Option<crabsim_window::several::SharedValues>>().unwrap();
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let taking = Instant::now();
        several.came(number, *read);
        taken_in = taken_in.min(taking.elapsed().as_secs_f64() * 1000.0);
        whole = whole.min(from.elapsed().as_secs_f64() * 1000.0);
        assert!(several.drawn().values.is_some_and(|values| !values.is_empty()));
    }
    println!("the values 1,000 Stations of 3,000 share show after {whole:.0} ms, of which the drawing thread hands the reading over in {handed_over:.1} ms and takes it in in {taken_in:.2} ms");
    if !cfg!(debug_assertions) {
        assert!(handed_over < whole / 4.0 && taken_in < whole / 4.0, "the drawing thread does work that belongs beside it");
    }
    let _ = std::fs::remove_dir_all(&folder);
}
