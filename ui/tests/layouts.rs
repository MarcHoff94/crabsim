//! The Layout panel, through the workspace as the window asks (ADR 0046, spec issue 416, L3):
//! adding a DXF, its unit and size, its layers, strength and place, layouts shown alone and under
//! the open model, and what changes beside the window. The drawings are the reader's own
//! test files.

use crabsim_catalogue::{Settings, Source};
use crabsim_model::layout::{LengthUnit, Scale};
use crabsim_model::{Drawing, LayoutUse};
use crabsim_ui::drawing_files::Standing;
use crabsim_ui::layouts::{read, size_words, Answered, LayoutChange, Layouts, Moving, Naming, Step};
use crabsim_ui::view::Point;
use crabsim_ui::workspace::{Came, Refusal, Workspace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const MODEL: &str = r#"{ "format_version": 5, "instances": [
    { "name": "Source", "class": "Source", "position": { "x": 5, "y": 5 }, "exits": ["Drain"] },
    { "name": "Drain", "class": "Drain", "position": { "x": 15, "y": 5 } }
] }"#;

fn dxf(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("dxf/tests/files").join(name)
}

/// The window's part of the panel, without a window.
struct Desk {
    folder: PathBuf,
    workspace: Workspace,
    layouts: Layouts,
    longest: Duration,
}

impl Desk {
    fn new(name: &str) -> Desk {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-layouts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("models")).unwrap();
        std::fs::write(folder.join("models/line.json"), MODEL).unwrap();
        let mut settings = Settings::new(folder.join("models"), Source::Ui);
        settings.home = Some(folder.join("home"));
        let mut workspace = Workspace::open_with(settings);
        workspace.open_model("line.json");
        // Written by hand here, so taken as it is first, as the window offers.
        workspace.adopt().unwrap();
        Desk { folder, workspace, layouts: Layouts::default(), longest: Duration::ZERO }
    }

    /// One frame of the window with the panel open.
    fn frame(&mut self) {
        let from = Instant::now();
        self.workspace.check();
        let use_ = self.workspace.latest().layout.clone();
        self.layouts.stand(self.workspace.root(), use_.as_ref());
        while let Some(next) = self.layouts.next(true) {
            self.workspace.read_results_behind(move |catalogue| Box::new(read(catalogue, &next)));
        }
        for came in self.workspace.came() {
            if let Came::Read(answer) = came {
                self.layouts.came(*answer.downcast::<Answered>().unwrap());
            }
        }
        self.layouts.read_drawings(None);
        self.longest = self.longest.max(from.elapsed());
        std::thread::sleep(Duration::from_millis(2));
    }

    /// Frames until `done`.
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Layouts) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(&mut self.layouts) {
            assert!(Instant::now() < deadline, "timed out: {what}");
            self.frame();
        }
    }

    /// Makes a change as the window does, and what follows from it.
    fn make(&mut self, change: LayoutChange) -> Result<(), Refusal> {
        let made = self.workspace.change_layout(&change, false);
        match &made {
            Ok(()) => {
                self.layouts.made(&change);
                if change.connects {
                    self.workspace.use_layout(Some(&LayoutUse::new(change.layout.clone())), false)?;
                }
            }
            Err(refusal) => self.layouts.not_made(&change, Some(&refusal.to_string())),
        }
        made
    }

    /// Adds a DXF by its path, as far as it goes without asking anything.
    fn choose(&mut self, path: &std::path::Path) -> Step {
        self.until("the list", |layouts| layouts.listed().is_some());
        self.layouts.begin_adding();
        self.layouts.choose_path(&format!("\"{}\"", path.display()));
        self.until("reading", |layouts| !matches!(layouts.adding_step(), Some(Step::Reading(_))));
        self.layouts.adding_step().unwrap()
    }

    fn add(&mut self, path: &std::path::Path) {
        assert_eq!(self.choose(path), Step::Add);
        let connect = self.layouts.model_use().is_none();
        let change = self.layouts.add(connect).unwrap();
        self.make(change).unwrap();
        self.until("it shows", |layouts| layouts.on_canvas().iter().any(|drawing| drawing.shows) && layouts.adding.is_none());
    }

    fn drawing(&self) -> Drawing {
        self.layouts.shown().unwrap().unwrap().drawings[0].clone()
    }

    fn file(&self, path: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.folder.join("models").join(path)).unwrap()).unwrap()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn a_first_drawing_makes_a_layout_the_open_model_then_stands_in() {
    let mut desk = Desk::new("first");
    desk.add(&dxf("hall_r2018.dxf"));
    assert_eq!(desk.file("line.json")["layout"]["name"], "hall_r2018");
    assert!(desk.folder.join("models/layouts/drawings/hall_r2018.dxf").is_file(), "the DXF is copied into the folder");
    assert_eq!(desk.layouts.selected(), Some("hall_r2018"));
    assert_eq!(desk.layouts.alone(), None);
    // What the file has switched off is off, and can be switched on.
    assert_eq!(desk.drawing().layers_off, ["Alt"]);
    let shown = desk.layouts.on_canvas();
    assert_eq!(shown[0].place.metres, 0.001);
    let names: Vec<&str> = shown[0].ready.contents.layers.iter().map(|layer| layer.name.as_str()).collect();
    let on: Vec<&str> = names.iter().zip(&shown[0].layers).filter(|(_, on)| **on).map(|(name, _)| *name).collect();
    assert_eq!(on.len(), names.len() - 1);
    assert!(!on.contains(&"Alt"));
    // It lies where its own zero is the layout's: the hall's corner, a wall's half width further.
    let extent = desk.layouts.extent(None).unwrap();
    assert!(extent.min.x < 0.0 && extent.min.x > -3.0 && extent.max.x > 72.0, "{extent:?}");
    assert!(desk.longest < Duration::from_millis(200), "no frame waits for a file: {:?}", desk.longest);
}

#[test]
fn a_drawing_without_a_unit_asks_for_one_and_says_the_size_each_gives() {
    let mut desk = Desk::new("unit");
    assert_eq!(desk.choose(&dxf("site_plan_without_unit.dxf")), Step::Unit);
    let size = |desk: &Desk, unit| size_words(desk.layouts.adding_size(unit).unwrap());
    assert_eq!(size(&desk, LengthUnit::Millimetre), "75.7 \u{d7} 57.0 m");
    assert_eq!(size(&desk, LengthUnit::Metre), "75.7 \u{d7} 57.0 km");
    let adding = desk.layouts.adding.as_mut().unwrap();
    (adding.unit, adding.scale) = (Some(LengthUnit::Centimetre), "1:0.1".to_string());
    assert_eq!(size(&desk, LengthUnit::Centimetre), "75.7 \u{d7} 57.0 m", "with the scale");
    desk.layouts.adding.as_mut().unwrap().confirmed = true;
    assert_eq!(desk.layouts.adding_step(), Some(Step::Add));
    let change = desk.layouts.add(true).unwrap();
    desk.make(change).unwrap();
    desk.until("it shows", |layouts| !layouts.on_canvas().is_empty());
    let drawing = desk.drawing();
    assert_eq!((drawing.unit, drawing.scale), (Some(LengthUnit::Centimetre), Scale::parse("1:0.1").unwrap()));
    // Thousands of kilometres from its zero, its lower left corner lies at the layout's.
    assert!(drawing.base_point.x > 3.4e9);
    let extent = desk.layouts.extent(None).unwrap();
    assert!(extent.min.x.abs() < 0.01 && extent.min.y.abs() < 0.01 && (extent.max.x - 75.7).abs() < 0.1, "{extent:?}");
}

#[test]
fn what_is_set_shows_at_once_and_is_saved_as_one_change() {
    let mut desk = Desk::new("setting");
    desk.add(&dxf("hall_r2018.dxf"));
    let file = "hall_r2018.dxf";
    let before = desk.layouts.revision();
    // A slider dragged shows each step, and is saved once.
    for strength in [0.8, 0.6, 0.4] {
        desk.layouts.edit(file, |drawing| drawing.strength = strength);
        assert_eq!(desk.layouts.on_canvas()[0].strength, strength as f32);
    }
    assert!(desk.layouts.revision() > before);
    desk.layouts.switch_layers(file, &["GRID".to_string()], false);
    let change = desk.layouts.save().unwrap();
    assert_eq!(change.input["drawings"], json!([{ "file": file, "strength": "40%", "layers_off": ["Alt", "GRID"] }]), "only what changed");
    assert!(desk.layouts.save().is_none(), "nothing is left to save");
    desk.make(change).unwrap();
    // Turned and moved, about the layout's place in the model too.
    desk.workspace.use_layout(Some(&LayoutUse { rotation_degrees: 90.0, ..LayoutUse::new("hall_r2018") }), false).unwrap();
    desk.until("the model stands turned", |layouts| layouts.model_use().is_some_and(|use_| use_.rotation_degrees == 90.0));
    desk.layouts.move_on_canvas(Some(Moving::Drawing(file.to_string())));
    let at = desk.layouts.on_canvas()[0].place.at;
    desk.layouts.move_by(Point { x: 3.0, y: 1.0 });
    let moved = desk.layouts.on_canvas()[0].place.at;
    assert!((moved.x - at.x - 3.0).abs() < 1e-9 && (moved.y - at.y - 1.0).abs() < 1e-9, "it follows the pointer however it is turned");
    let change = desk.layouts.save().unwrap();
    assert_eq!(change.input["drawings"][0]["position"], json!({ "x": 1.0, "y": -3.0 }));
    desk.make(change).unwrap();
    desk.until("the file is read again", |layouts| layouts.shown().is_some_and(|shown| shown.is_ok_and(|layout| layout.drawings[0].position.x == 1.0)));
    assert_eq!(desk.drawing().strength, 0.4);
    // Undo takes the last of them back.
    let undo = desk.layouts.step(true).unwrap();
    desk.make(undo).unwrap();
    desk.until("undone", |layouts| layouts.shown().is_some_and(|shown| shown.is_ok_and(|layout| layout.drawings[0].position.x == 0.0)));
    assert_eq!(desk.drawing().strength, 0.4);
}

#[test]
fn the_layout_itself_is_put_where_it_belongs_under_the_model() {
    let mut desk = Desk::new("putting");
    desk.add(&dxf("hall_r2018.dxf"));
    desk.layouts.move_on_canvas(Some(Moving::Layout));
    desk.layouts.move_by(Point { x: -10.0004, y: 2.0 });
    assert_eq!(desk.layouts.model_use().unwrap().position.x, -10.0004, "it shows where it is dragged");
    let put = desk.layouts.save_model().unwrap();
    assert_eq!(put.position.x, -10.0);
    desk.workspace.use_layout(Some(&put), false).unwrap();
    desk.layouts.model_put();
    desk.until("saved", |layouts| layouts.model_use().is_some_and(|use_| use_.position.x == -10.0));
    assert_eq!(desk.file("line.json")["layout"]["position"]["x"], -10.0);
}

#[test]
fn another_layout_shows_alone_until_the_model_is_put_in_it() {
    let mut desk = Desk::new("alone");
    desk.add(&dxf("hall_r2018.dxf"));
    desk.layouts.naming = Some(Naming { copy_of: Some("hall_r2018".to_string()), typed: "Hall_R2018".to_string() });
    assert!(desk.layouts.naming_problem().unwrap().contains("already"), "names know no capitals");
    desk.layouts.naming.as_mut().unwrap().typed = "hall 7".to_string();
    let copy = desk.layouts.name_it().unwrap();
    desk.make(copy).unwrap();
    assert_eq!(desk.layouts.alone(), Some("hall 7"), "a copy shows at once");
    desk.until("both are read", |layouts| layouts.on_canvas().len() == 2);
    let shows: Vec<(String, bool)> = desk.layouts.on_canvas().into_iter().map(|drawing| (drawing.layout, drawing.shows)).collect();
    assert_eq!(shows, [("hall 7".to_string(), true), ("hall_r2018".to_string(), false)], "the model's waits behind it");
    desk.workspace.use_layout(Some(&LayoutUse::new("hall 7")), false).unwrap();
    desk.until("the model stands in it", |layouts| layouts.model_use().is_some_and(|use_| use_.name == "hall 7"));
    desk.layouts.show_alone(Some("hall 7"));
    assert_eq!(desk.layouts.alone(), None, "the model's own shows under it");
    // The list says who stands where, and one in use isn't deleted.
    desk.until("the list", |layouts| layouts.row("hall 7").is_some_and(|row| row.used_by == ["line.json"]));
    let delete = desk.layouts.delete("hall 7");
    assert!(desk.make(delete).unwrap_err().to_string().contains("line.json"));
    let delete = desk.layouts.delete("hall_r2018");
    desk.make(delete).unwrap();
    desk.until("it is gone", |layouts| layouts.listed().is_some_and(|listed| listed.unwrap().rows.len() == 1));
}

#[test]
fn a_file_of_the_same_name_asks_whether_to_replace_the_one_there() {
    let mut desk = Desk::new("same");
    desk.add(&dxf("hall_r2018.dxf"));
    desk.until("the list", |layouts| layouts.listed().is_some_and(|listed| !listed.unwrap().files.is_empty()));
    let change = {
        desk.layouts.edit("hall_r2018.dxf", |drawing| drawing.strength = 0.5);
        desk.layouts.save().unwrap()
    };
    desk.make(change).unwrap();
    let newer = desk.folder.join("Hall_R2018.dxf");
    std::fs::copy(dxf("hall_r12.dxf"), &newer).unwrap();
    assert_eq!(desk.choose(&newer), Step::SameName);
    desk.layouts.adding.as_mut().unwrap().replace = true;
    // The new one, of a format without units, says nothing of its unit.
    assert_eq!(desk.layouts.adding_step(), Some(Step::Unit));
    let adding = desk.layouts.adding.as_mut().unwrap();
    (adding.unit, adding.confirmed) = (Some(LengthUnit::Millimetre), true);
    assert_eq!(desk.layouts.adding_step(), Some(Step::Add));
    let change = desk.layouts.add(false).unwrap();
    assert!(change.input["drawings"][0].get("layers_off").is_none(), "it keeps how it is set");
    desk.make(change).unwrap();
    desk.until("the new one shows", |layouts| layouts.on_canvas().iter().any(|drawing| drawing.ready.contents.unit.is_none()));
    assert_eq!(desk.drawing().strength, 0.5);
}

#[test]
fn a_file_that_is_no_drawing_is_refused_in_words() {
    let mut desk = Desk::new("refused");
    let bad = desk.folder.join("bad.dxf");
    std::fs::write(&bad, "no drawing").unwrap();
    assert_eq!(desk.choose(&bad), Step::Choose);
    assert!(desk.layouts.adding.as_ref().unwrap().refused.as_ref().unwrap().starts_with("bad.dxf can't be shown: it isn't a DXF"));
    assert_eq!(desk.choose(&desk.folder.join("gone.dxf")), Step::Choose);
    assert!(desk.layouts.adding.as_ref().unwrap().refused.as_ref().unwrap().contains("there is no such file"));
    assert_eq!(desk.choose(&desk.folder.join("hall.dwg")), Step::Choose);
    assert!(desk.layouts.adding.as_ref().unwrap().refused.as_ref().unwrap().contains("not DWG"));
}

#[test]
fn a_change_beside_the_window_shows_and_a_dxf_saved_again_in_cad_too() {
    let mut desk = Desk::new("beside");
    desk.add(&dxf("hall_r2018.dxf"));
    let path = desk.folder.join("models/layouts/hall_r2018.json");
    let mut layout = desk.file("layouts/hall_r2018.json");
    layout["drawings"][0]["strength"] = json!("30%");
    std::fs::write(&path, layout.to_string()).unwrap();
    desk.until("the change by hand", |layouts| layouts.on_canvas().first().is_some_and(|drawing| drawing.strength == 0.3));
    // The canvas goes on showing the file as it was until the new one is read.
    let number = desk.layouts.on_canvas()[0].ready.number;
    assert!(desk.layouts.take_read_anew() && !desk.layouts.take_read_anew(), "the Validate window looks again, once");
    std::fs::copy(dxf("hall_r2000.dxf"), desk.folder.join("models/layouts/drawings/hall_r2018.dxf")).unwrap();
    desk.until("the new file", |layouts| layouts.on_canvas()[0].ready.number != number);
    assert!(desk.layouts.take_read_anew());
    // Broken by hand, it says so, and is mended by itself.
    std::fs::write(desk.folder.join("models/layouts/drawings/hall_r2018.dxf"), "oops").unwrap();
    desk.until("broken", |layouts| matches!(layouts.standing("hall_r2018.dxf"), Some(Standing::Failed(_))));
    assert!(desk.layouts.on_canvas().is_empty());
    std::fs::copy(dxf("hall_r2000.dxf"), desk.folder.join("models/layouts/drawings/hall_r2018.dxf")).unwrap();
    desk.until("mended", |layouts| !layouts.on_canvas().is_empty());
    // A layout that is no layout any more is said, not drawn.
    std::fs::write(&path, "{").unwrap();
    desk.until("the layout is broken", |layouts| layouts.shown().is_some_and(|shown| shown.is_err()));
    assert!(desk.layouts.on_canvas().is_empty());
}

#[test]
fn sizes_are_told_with_the_digits_that_matter() {
    for (size, words) in [([76.34, 57.21], "76.3 \u{d7} 57.2 m"), ([7.634, 5.7], "7.63 \u{d7} 5.70 m"), ([0.0763, 0.05], "76.3 \u{d7} 50.0 mm"), ([76_340.0, 57_200.0], "76.3 \u{d7} 57.2 km"), ([1234.5, 900.0], "1234 \u{d7} 900 m")] {
        assert_eq!(size_words(size), words);
    }
}
