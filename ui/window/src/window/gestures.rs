//! Gestures in the whole window, as a person makes them (ADR 0050): the window is opened on a
//! models folder of its own, given a mouse and a keyboard, and drawn frame by frame as the program
//! draws it, without a screen.

use super::*;
use crabsim_catalogue::{Catalogue, Settings, Source};
use egui::{pos2, vec2, Event, Key as Pressed, Modifiers, PointerButton, Pos2};
use serde_json::{json, Value};

/// How long a gesture may wait for what goes on behind the window.
const PATIENCE: Duration = Duration::from_secs(20);

/// The open window with a hand on its mouse and keyboard.
struct Stage {
    folder: PathBuf,
    ctx: egui::Context,
    ui: Ui,
    session: Session,
    /// Where the pointer is, and whether the left button is down.
    at: Pos2,
    down: bool,
    time: f64,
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
        let mut stage = Stage { folder, ctx: egui::Context::default(), ui, session, at: pos2(800.0, 30.0), down: false, time: 0.0 };
        let wall = stage.ui.clock.elapsed();
        open_model(&mut stage.ui, &stage.session, models[0].0, wall);
        stage.settle();
        assert_eq!(stage.ui.workspace.problem_count(), 0, "{} has problems", models[0].0);
        stage
    }

    /// One frame, in the program's order: what the mouse did, then egui's pass.
    fn frame(&mut self, mut events: Vec<Event>, mouse: Mouse) {
        // As bevy_egui's `EguiWantsInput::wants_any_pointer_input` has it from the pass before.
        let egui_has_the_mouse = self.ctx.is_pointer_over_egui() || self.ctx.egui_wants_pointer_input() || self.ctx.egui_is_using_pointer() || self.ctx.any_popup_open();
        before_panels(&mut self.ui, &self.session, &mouse, egui_has_the_mouse);
        events.insert(0, Event::PointerMoved(self.at));
        self.time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1600.0, 1000.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let ctx = self.ctx.clone();
        let mut output = ctx.run_ui(input, |_| panels(&ctx, &mut self.ui, &self.session));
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
        while self.ui.workspace.saving() && !asked_about_a_change(&self.ui) {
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
        let centre = self.ui.view.objects().iter().find(|object| object.name == name).unwrap_or_else(|| panic!("no object {name}")).centre;
        let (canvas, camera) = (self.ui.canvas.unwrap(), self.ui.camera.unwrap());
        let at = camera.to_screen(centre, Point { x: canvas.width() as f64, y: canvas.height() as f64 });
        canvas.min + vec2(at.x as f32, at.y as f32)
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
