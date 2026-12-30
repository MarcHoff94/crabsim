//! Gestures in the whole window, as a person makes them (ADR 0050): the window is opened on a
//! models folder of its own, given a mouse and a keyboard, and drawn frame by frame as the program
//! draws it, without a screen.

use super::*;
use crabsim_catalogue::{Catalogue, Settings, Source};
use egui::{pos2, vec2, Event, Key as Pressed, Modifiers, PointerButton, Pos2};
use serde_json::{json, Value};

/// Those about crabsim files.
mod files;
/// Those about libraries shared with others.
mod shared;

/// How long a gesture may wait for what goes on behind the window.
const PATIENCE: Duration = Duration::from_secs(20);

/// The open window with a hand on its mouse and keyboard.
struct Stage {
    folder: PathBuf,
    ctx: egui::Context,
    ui: Ui,
    session: Session,
    /// The window's size.
    size: egui::Vec2,
    /// Where the pointer is, and whether the left button is down.
    at: Pos2,
    down: bool,
    time: f64,
    /// Every text the last frame drew that can be seen, with where it is, topmost last.
    drawn: Vec<(String, egui::Rect)>,
    /// How long the frames took since the test last asked (`Stage::frames`).
    took: Vec<Duration>,
}

impl Stage {
    /// The window on a new folder holding `models`, each a file name and its text, the first of
    /// them open.
    fn open(name: &str, models: &[(&str, &str)]) -> Stage {
        let folder = std::env::temp_dir().join(format!("crabsim-window-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let models_folder = folder.join("models");
        std::fs::create_dir_all(&models_folder).unwrap();
        // Written by crabsim: a file it never saved asks before its first change.
        let user = Catalogue::open(Settings::new(&models_folder, Source::Cli)).unwrap();
        for (path, text) in models {
            user.call("write_model", json!({ "path": path, "text": text })).unwrap();
        }
        let mut settings = Settings::new(&models_folder, Source::Ui);
        settings.home = Some(folder.join("home"));
        let (mut ui, session) = Ui::open(Workspace::open_with(settings), None);
        ui.set_waker(Arc::new(|| {}));
        let mut stage = Stage { folder, ctx: egui::Context::default(), ui, session, size: vec2(1600.0, 1000.0), at: pos2(800.0, 30.0), down: false, time: 0.0, drawn: Vec::new(), took: Vec::new() };
        let wall = stage.ui.clock.elapsed();
        open_model(&mut stage.ui, &stage.session, models[0].0, wall);
        stage.settle();
        assert_eq!(stage.ui.workspace.problem_count(), 0, "{} has problems", models[0].0);
        stage
    }

    /// One frame, in the program's order: what the mouse did, then egui's pass.
    fn frame(&mut self, mut events: Vec<Event>, mouse: Mouse) {
        let began = std::time::Instant::now();
        // As bevy_egui's `EguiWantsInput::wants_any_pointer_input` has it from the pass before.
        let egui_has_the_mouse = self.ctx.is_pointer_over_egui() || self.ctx.egui_wants_pointer_input() || self.ctx.egui_is_using_pointer() || self.ctx.any_popup_open();
        before_panels(&mut self.ui, &self.session, &mouse, egui_has_the_mouse);
        events.insert(0, Event::PointerMoved(self.at));
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let ctx = self.ctx.clone();
        let mut output = ctx.run_ui(input, |_| panels(&ctx, &mut self.ui, &self.session));
        self.took.push(began.elapsed());
        self.drawn = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::epaint::Shape::Text(text) => {
                    let at = text.visual_bounding_rect().intersect(clipped.clip_rect);
                    at.is_positive().then(|| (text.galley.text().to_string(), at))
                }
                _ => None,
            })
            .collect();
        // Nothing puts them on a graphics card, which egui otherwise takes for a mistake.
        output.textures_delta.clear();
    }

    fn mouse(&self) -> Mouse {
        Mouse { at: Some(self.at.to_vec2()), left: MouseButton { held: self.down, ..Default::default() }, ..Default::default() }
    }

    /// A frame in which nothing is done.
    fn rest(&mut self) {
        self.frame(Vec::new(), self.mouse());
    }

    /// Frames until everything asked for is saved and read, and a few more to draw it.
    fn settle(&mut self) {
        let until = std::time::Instant::now() + PATIENCE;
        self.rest();
        while (self.ui.workspace.saving() || self.ui.files.busy()) && !asked_about_a_change(&self.ui) {
            assert!(std::time::Instant::now() < until, "a change is still being saved");
            std::thread::sleep(Duration::from_millis(1));
            self.rest();
        }
        (0..3).for_each(|_| self.rest());
    }

    fn move_to(&mut self, at: Pos2) {
        let moved = at - self.at;
        self.at = at;
        self.frame(Vec::new(), Mouse { moved, ..self.mouse() });
    }

    /// Presses the left button where the pointer is, or lets go of it.
    fn button(&mut self, down: bool) {
        self.down = down;
        let left = MouseButton { held: down, pressed: down, released: !down };
        self.frame(vec![Event::PointerButton { pos: self.at, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE }], Mouse { left, ..self.mouse() });
    }

    /// Drags with the left button, in steps as a hand does.
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.move_to(from);
        self.button(true);
        (1..=8).for_each(|step| self.move_to(from + (to - from) * (step as f32 / 8.0)));
        self.button(false);
    }

    /// Clicks the topmost place showing `words`, as a person finds a button.
    fn click(&mut self, words: &str) {
        let at = self.shown(words).unwrap_or_else(|| panic!("nothing says {words:?}, only {:?}", self.words()));
        self.click_at(at);
    }

    fn click_at(&mut self, at: Pos2) {
        self.move_to(at);
        // egui takes what is under the pointer from the frame before.
        self.rest();
        self.button(true);
        self.button(false);
        // A window or a list that opens takes a frame to find its size, drawing nothing.
        (0..3).for_each(|_| self.rest());
    }

    fn double_click(&mut self, object: &str) {
        let at = self.object(object);
        self.click_at(at);
        self.click_at(at);
    }

    /// Where the topmost text that is `words` is, or else that begins with them.
    fn shown(&self, words: &str) -> Option<Pos2> {
        let topmost = |is: &dyn Fn(&str) -> bool| self.drawn.iter().rev().find(|(text, _)| is(text.trim())).map(|(_, at)| at.center());
        topmost(&|text| text == words).or_else(|| topmost(&|text| text.starts_with(words)))
    }

    fn words(&self) -> Vec<&str> {
        self.drawn.iter().map(|(text, _)| text.as_str()).collect()
    }

    /// Whether any text on the screen has `words` in it.
    fn says(&self, words: &str) -> bool {
        self.drawn.iter().any(|(text, _)| text.contains(words))
    }

    /// The window of the open object `name`, filling the canvas so that all its values are in view.
    fn open_object(&mut self, name: &str) {
        self.double_click(name);
        self.click("Maximize");
    }

    /// Turns the wheel over `at`.
    fn scroll(&mut self, at: Pos2, notches: f32) {
        self.move_to(at);
        self.frame(Vec::new(), Mouse { notches, ..self.mouse() });
        self.rest();
    }

    /// Clicks a field showing `old`, takes that out and types `new` in its place.
    fn change(&mut self, old: &str, new: &str) {
        self.click(old);
        let all = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        self.frame(vec![Event::Key { key: Pressed::A, physical_key: None, pressed: true, repeat: false, modifiers: all }], self.mouse());
        self.write(new);
    }

    /// The figure drawn right of `name`, such as in an object's window during a run.
    fn figure(&self, name: &str) -> Option<&str> {
        let (_, row) = self.drawn.iter().rev().find(|(text, _)| text == name)?;
        self.drawn.iter().filter(|(_, at)| at.left() > row.right() && at.y_range().contains(row.top() + 2.0)).min_by(|a, b| a.1.left().total_cmp(&b.1.left())).map(|(text, _)| text.as_str())
    }

    /// Holds up all saving until what this gives is dropped, as a slow disk would.
    fn hold_saving(&mut self) -> std::sync::mpsc::Sender<()> {
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let work = move |_: &mut Workspace| -> Result<(), ()> {
            let _ = held.recv();
            Ok(())
        };
        save_change(&mut self.ui, "Holding up saving", false, work, |_, _| ());
        hold
    }

    /// An agent takes the model at `path`, so that a change of the user's is refused.
    fn an_agent_claims(&self, path: &str) -> Catalogue {
        let agent = Catalogue::open(Settings::new(self.folder.join("models"), Source::Mcp)).unwrap();
        agent.call("claim_model", json!({ "path": path, "goal": "find the bottleneck", "doing": "tuning times" })).unwrap();
        agent
    }

    /// Frames until `wanted`, which comes from a thread behind the window.
    fn until(&mut self, what: &str, wanted: impl Fn(&Stage) -> bool) {
        let until = std::time::Instant::now() + PATIENCE;
        while !wanted(self) {
            assert!(std::time::Instant::now() < until, "waited for {what}, seeing {:?}", self.words());
            std::thread::sleep(Duration::from_millis(1));
            self.rest();
        }
    }

    /// Types `text`, a key at a time.
    fn write(&mut self, text: &str) {
        text.chars().for_each(|letter| self.frame(vec![Event::Text(letter.to_string())], self.mouse()));
    }

    /// Presses a key that types `text`.
    fn key(&mut self, key: Pressed, text: &str) {
        let press = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
        let mut events = vec![press(true)];
        if !text.is_empty() {
            events.push(Event::Text(text.to_string()));
        }
        events.push(press(false));
        self.frame(events, self.mouse());
    }

    /// Where the object called `name` is in the window.
    fn object(&self, name: &str) -> Pos2 {
        self.on_screen(self.ui.view.objects().iter().find(|object| object.name == name).unwrap_or_else(|| panic!("no object {name}")).centre)
    }

    fn on_screen(&self, floor: Point) -> Pos2 {
        let (canvas, camera) = (self.ui.canvas.unwrap(), self.ui.camera.unwrap());
        let at = camera.to_screen(floor, Point { x: canvas.width() as f64, y: canvas.height() as f64 });
        canvas.min + vec2(at.x as f32, at.y as f32)
    }

    /// Zooms in on an object with the wheel until it is large enough to grip.
    fn zoom_to(&mut self, object: &str) {
        let at = self.object(object);
        (0..15).for_each(|_| self.scroll(at, 1.0));
    }

    /// The model file as it is on the disk.
    fn file(&self, path: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.folder.join("models").join(path)).unwrap()).unwrap()
    }

    /// The instance called `name` in the model file.
    fn instance(&self, path: &str, name: &str) -> Value {
        self.file(path)["instances"].as_array().unwrap().iter().find(|instance| instance["name"] == name).unwrap_or_else(|| panic!("no {name} in {path}")).clone()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// The longest any frame of a common gesture may take on a large model: far more than it takes, so
/// that a busy machine passes, and only what a person would call stuck fails. On GitHub's machines
/// the slowest took 48 ms optimised, on 2026-12-29, and in the cloud 26 ms, and 76 ms unoptimised.
const LONGEST_FRAME: Duration = Duration::from_millis(if cfg!(debug_assertions) { 1000 } else { 250 });

const LINE: &str = r#"{ "format_version": 5,
    "instances": [
        { "name": "In", "class": "Source", "stream": 0, "position": { "x": 5, "y": 5 }, "attributes": { "interval": "00:00:20" } },
        { "name": "Press", "class": "Station", "stream": 1, "position": { "x": 10, "y": 5 }, "attributes": { "process_time": "00:00:15" } },
        { "name": "Out", "class": "Drain", "stream": 2, "position": { "x": 15, "y": 5 } }
    ],
    "connections": [{ "from": "In", "to": "Press", "exit": 1, "entrance": 1 }, { "from": "Press", "to": "Out", "exit": 1, "entrance": 1 }]
}"#;

#[test]
fn an_object_dragged_is_saved_where_it_was_let_go_and_undo_puts_it_back() {
    let mut stage = Stage::open("drag", &[("line.json", LINE)]);
    let before = stage.instance("line.json", "Press")["position"].clone();
    let at = stage.object("Press");
    stage.drag(at, at + vec2(0.0, 120.0));
    stage.settle();
    let after = stage.instance("line.json", "Press")["position"].clone();
    assert_eq!(after["x"].as_f64(), before["x"].as_f64(), "it was dragged straight down");
    assert!(after["y"].as_f64() < Some(4.0), "down the window is down in the model: {after}");
    stage.key(Pressed::U, "u");
    stage.settle();
    assert_eq!(stage.instance("line.json", "Press")["position"], before);
}

const OTHER: &str = r#"{ "format_version": 5,
    "instances": [
        { "name": "Store", "class": "Source", "stream": 0, "position": { "x": 5, "y": 5 }, "attributes": { "interval": "00:00:20" } },
        { "name": "Oven", "class": "Station", "stream": 1, "position": { "x": 10, "y": 5 }, "attributes": { "process_time": "00:00:07" } },
        { "name": "Shop", "class": "Drain", "stream": 2, "position": { "x": 15, "y": 5 } }
    ],
    "connections": [{ "from": "Store", "to": "Oven", "exit": 1, "entrance": 1 }, { "from": "Oven", "to": "Shop", "exit": 1, "entrance": 1 }]
}"#;

/// 40 lines of 50 Stations each, with a Source and a Drain: 2,080 objects.
fn large() -> String {
    let (mut instances, mut connections) = (Vec::new(), Vec::new());
    for line in 0..40 {
        let names: Vec<String> = (0..52).map(|at| format!("L{line} S{at}")).collect();
        for (at, name) in names.iter().enumerate() {
            let (class, attributes) = match at {
                0 => ("Source", json!({ "interval": "00:00:20" })),
                51 => ("Drain", json!({})),
                _ => ("Station", json!({ "process_time": "00:00:15" })),
            };
            instances.push(json!({ "name": name, "class": class, "stream": instances.len(), "position": { "x": 4 * at, "y": 4 * line }, "attributes": attributes }));
        }
        connections.extend(names.windows(2).map(|pair| json!({ "from": pair[0], "to": pair[1], "exit": 1, "entrance": 1 })));
    }
    json!({ "format_version": 5, "instances": instances, "connections": connections }).to_string()
}

#[test]
fn a_connection_is_dragged_from_one_object_to_another() {
    let apart = LINE.replace(r#", { "from": "Press", "to": "Out", "exit": 1, "entrance": 1 }"#, "");
    let mut stage = Stage::open("connect", &[("line.json", &apart)]);
    assert_eq!(stage.file("line.json")["connections"].as_array().unwrap().len(), 1);
    let press = stage.ui.view.objects().iter().find(|object| object.name == "Press").unwrap().id;
    let handle = stage.on_screen(stage.ui.view.handle_of(press).unwrap());
    let to = stage.object("Out");
    stage.drag(handle, to);
    stage.settle();
    let connections = stage.file("line.json")["connections"].clone();
    assert!(connections.as_array().unwrap().iter().any(|one| one["from"] == "Press" && one["to"] == "Out"), "{connections}");
    assert_eq!(stage.instance("line.json", "Press")["position"]["x"].as_f64(), Some(10.0), "it wasn't dragged along");
}

#[test]
fn a_class_dragged_from_the_libraries_panel_is_placed_where_it_is_dropped() {
    let mut stage = Stage::open("place", &[("line.json", LINE)]);
    stage.write("t3");
    stage.settle();
    let from = stage.shown("Buffer").unwrap();
    let to = stage.object("Press") + vec2(0.0, 150.0);
    stage.drag(from, to);
    stage.settle();
    let placed = stage.instance("line.json", "Buffer 1");
    assert_eq!(placed["class"], "Buffer");
    let at = stage.object("Buffer 1");
    assert!((at - to).length() < 10.0, "dropped at {to:?}, it is at {at:?}");
}

#[test]
fn a_value_typed_in_an_objects_window_is_saved_with_enter() {
    let mut stage = Stage::open("value", &[("line.json", LINE)]);
    stage.open_object("Press");
    stage.click("\u{25b8} Process");
    stage.change("00:00:15", "40s");
    assert_eq!(stage.instance("line.json", "Press")["attributes"]["process_time"], "00:00:15", "it waits to be applied");
    stage.key(Pressed::Enter, "");
    stage.settle();
    assert_eq!(stage.instance("line.json", "Press")["attributes"]["process_time"], "00:00:40");
    // The window reads what was saved behind itself.
    stage.until("the saved value", |stage| stage.shown("00:00:40").is_some());
}

#[test]
fn a_question_takes_enter_and_esc_and_nothing_behind_it_does() {
    let mut stage = Stage::open("question", &[("line.json", LINE)]);
    let at = stage.object("Press");
    stage.click_at(at);
    let selected = stage.ui.view.selected();
    assert!(selected.is_some());
    // Esc says no. Without a question it would unselect the object.
    stage.write("d");
    stage.rest();
    assert!(stage.says("Remove Press?"), "{:?}", stage.words());
    stage.key(Pressed::Escape, "");
    stage.settle();
    assert!(!stage.says("Remove Press?"));
    assert_eq!(stage.ui.view.selected(), selected, "Esc went to the question alone");
    assert_eq!(stage.file("line.json")["instances"].as_array().unwrap().len(), 3);
    // A key that is a command on the canvas does nothing behind a question.
    stage.write("d");
    stage.rest();
    stage.write("i");
    stage.key(Pressed::Enter, "");
    stage.settle();
    assert_eq!(stage.file("line.json")["instances"].as_array().unwrap().len(), 2, "Enter took the marked answer, Remove");
    assert!(stage.says("Out"), "i would have changed what the canvas writes: {:?}", stage.words());
    assert!(stage.ui.windows.is_empty(), "Enter would have opened the object's window");
}

#[test]
fn a_run_started_while_a_change_is_saved_runs_with_the_change() {
    let mut stage = Stage::open("run", &[("line.json", LINE)]);
    stage.open_object("Press");
    stage.click("\u{25b8} Process");
    stage.change("00:00:15", "40s");
    let hold = stage.hold_saving();
    stage.key(Pressed::Enter, "");
    stage.click("Start");
    (0..10).for_each(|_| stage.rest());
    assert!(!stage.ui.view.run_in_progress(), "the change isn't saved yet");
    drop(hold);
    stage.until("the run", |stage| stage.ui.view.run_in_progress());
    // During a run the row says what the Station works with now.
    stage.until("the run's own value", |stage| stage.says("such as 25s"));
    assert_eq!(stage.figure("process_time"), Some("00:00:40"));
    assert_eq!(stage.instance("line.json", "Press")["attributes"]["process_time"], "00:00:40");
}

#[test]
fn a_run_isnt_started_when_the_change_before_it_is_refused() {
    let mut stage = Stage::open("refused", &[("line.json", LINE)]);
    let _agent = stage.an_agent_claims("line.json");
    let hold = stage.hold_saving();
    let at = stage.object("Press");
    stage.drag(at, at + vec2(0.0, 60.0));
    stage.click("Start");
    drop(hold);
    stage.settle();
    (0..10).for_each(|_| stage.rest());
    assert!(asked_about_a_change(&stage.ui), "the agent holds the model: {:?}", stage.words());
    assert!(!stage.ui.view.run_in_progress());
    // Taking the change back doesn't start the run either.
    stage.key(Pressed::Escape, "");
    stage.settle();
    assert!(!asked_about_a_change(&stage.ui) && !stage.ui.view.run_in_progress());
}

/// The frame that hears of the refusal can be the one in which the button is let go.
#[test]
fn a_run_isnt_started_when_its_click_ends_as_the_change_is_refused() {
    let mut stage = Stage::open("refused-late", &[("line.json", LINE)]);
    let _agent = stage.an_agent_claims("line.json");
    let at = stage.object("Press");
    stage.drag(at, at + vec2(0.0, 60.0));
    // Let go of, the move is given to its thread in the frame that also presses Start.
    let start = stage.shown("Start").unwrap();
    stage.at = start;
    stage.button(true);
    // The refusal is there by the next frame. Were it not, this would only try less.
    std::thread::sleep(Duration::from_millis(500));
    stage.button(false);
    stage.settle();
    (0..10).for_each(|_| stage.rest());
    assert!(asked_about_a_change(&stage.ui), "the agent holds the model: {:?}", stage.words());
    assert!(!stage.ui.view.run_in_progress());
}

#[test]
fn reset_drops_or_keeps_the_values_changed_during_the_run() {
    let mut stage = Stage::open("reset", &[("line.json", LINE)]);
    stage.open_object("Press");
    let changed_in_a_run = |stage: &mut Stage| {
        stage.click("Start");
        stage.until("the run", |stage| stage.says("such as 25s"));
        stage.click("such as 25s");
        stage.write("40s");
        stage.key(Pressed::Enter, "");
        stage.until("the change", |stage| stage.figure("process_time") == Some("00:00:40 (configured 00:00:15)"));
        stage.click("Reset");
    };
    changed_in_a_run(&mut stage);
    assert!(stage.says("Reset drops 1 change"), "{:?}", stage.words());
    stage.key(Pressed::Enter, "");
    stage.until("the reset", |stage| !stage.ui.view.run_in_progress());
    stage.settle();
    assert_eq!(stage.instance("line.json", "Press")["attributes"]["process_time"], "00:00:15");

    // The run settings, behind the three dots between Animate and Chat, which have no text.
    let dots = stage.shown("Animate on").unwrap().lerp(stage.shown("Chat \u{25c2}").unwrap(), 0.45);
    stage.click_at(dots);
    stage.click("Keep changes on Reset");
    stage.click_at(dots);
    changed_in_a_run(&mut stage);
    stage.until("the reset", |stage| !stage.ui.view.run_in_progress());
    stage.settle();
    assert_eq!(stage.instance("line.json", "Press")["attributes"]["process_time"], "00:00:40");
}

#[test]
fn another_model_opened_leaves_no_window_on_an_object_of_the_first() {
    let mut stage = Stage::open("another", &[("line.json", LINE), ("other.json", OTHER)]);
    // The object of the other model in the same place has the same number.
    stage.double_click("Press");
    stage.click("\u{25b8} Process");
    assert!(!stage.ui.windows.is_empty());
    stage.click("other.json");
    stage.settle();
    assert!(stage.says("Oven") && !stage.says("Press"), "{:?}", stage.words());
    assert!(stage.ui.windows.is_empty() && stage.ui.view.selected().is_none());
    stage.double_click("Oven");
    assert!(stage.says("process_time 00:00:07"), "{:?}", stage.words());
}

/// Nothing a person does may make the window wait, on a large model too (Marcus, 2026-12-24).
#[test]
fn no_frame_takes_long_on_a_large_model() {
    let mut stage = Stage::open("speed", &[("large.json", &large())]);
    let mut said = Vec::new();
    let mut slow = Vec::new();
    let mut timed = |stage: &mut Stage, what: &str, gesture: &dyn Fn(&mut Stage)| {
        stage.took.clear();
        gesture(stage);
        stage.took.sort();
        let (middle, slowest) = (stage.took[stage.took.len() / 2], *stage.took.last().unwrap());
        said.push(format!("{what}: {} frames, middle {:.1} ms, slowest {:.1} ms", stage.took.len(), middle.as_secs_f64() * 1000.0, slowest.as_secs_f64() * 1000.0));
        if slowest > LONGEST_FRAME {
            slow.push(what.to_string());
        }
    };
    timed(&mut stage, "moving over the canvas", &|stage| (0..60).for_each(|step| stage.move_to(pos2(500.0 + 8.0 * step as f32, 200.0 + 6.0 * step as f32))));
    timed(&mut stage, "a rectangle around half of it", &|stage| stage.drag(pos2(330.0, 110.0), pos2(960.0, 700.0)));
    timed(&mut stage, "unselecting", &|stage| stage.key(Pressed::Escape, ""));
    timed(&mut stage, "zooming in", &|stage| stage.zoom_to("L20 S1"));
    timed(&mut stage, "an object dragged and saved", &|stage| {
        let at = stage.object("L20 S1");
        stage.drag(at, at + vec2(0.0, 40.0));
        stage.settle();
    });
    timed(&mut stage, "undo", &|stage| {
        stage.key(Pressed::U, "u");
        stage.settle();
    });
    timed(&mut stage, "an object's window opened", &|stage| stage.open_object("L20 S1"));
    timed(&mut stage, "a value changed and saved", &|stage| {
        stage.click("\u{25b8} Process");
        stage.change("00:00:15", "40s");
        stage.key(Pressed::Enter, "");
        stage.settle();
    });
    timed(&mut stage, "a run", &|stage| {
        stage.click("Start");
        stage.until("the run", |stage| stage.ui.view.run_in_progress());
        (0..100).for_each(|_| stage.rest());
    });
    println!("{}", said.join("\n"));
    assert!(slow.is_empty(), "a frame took longer than {LONGEST_FRAME:?}: {}\n{}", slow.join(", "), said.join("\n"));
}
