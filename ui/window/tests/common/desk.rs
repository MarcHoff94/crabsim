//! The window's part of the Layout panel without a window: a models folder with one model, the
//! workspace and the panel's state, a frame at a time.

#![allow(dead_code)]

use crabsim_catalogue::{Settings, Source};
use crabsim_model::{Drawing, LayoutUse};
use crabsim_window::layouts::{read, Answered, LayoutChange, Layouts, Step};
use crabsim_window::workspace::{Came, Refusal, Workspace};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const MODEL: &str = r#"{ "format_version": 5, "instances": [
    { "name": "Source", "class": "Source", "position": { "x": 5, "y": 5 }, "exits": ["Drain"] },
    { "name": "Drain", "class": "Drain", "position": { "x": 15, "y": 5 } }
] }"#;

/// The window's part of the panel, without a window.
pub struct Desk {
    pub folder: PathBuf,
    pub workspace: Workspace,
    pub layouts: Layouts,
    pub longest: Duration,
}

impl Desk {
    pub fn new(name: &str) -> Desk {
        Desk::of(name, MODEL)
    }

    pub fn of(name: &str, model: &str) -> Desk {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-desk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("models")).unwrap();
        std::fs::write(folder.join("models/line.json"), model).unwrap();
        let mut settings = Settings::new(folder.join("models"), Source::Ui);
        settings.home = Some(folder.join("home"));
        let mut workspace = Workspace::open_with(settings);
        workspace.open_model("line.json");
        // Written by hand here, so taken as it is first, as the window offers.
        workspace.adopt().unwrap();
        Desk { folder, workspace, layouts: Layouts::default(), longest: Duration::ZERO }
    }

    /// One frame of the window with the panel open.
    pub fn frame(&mut self) {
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
    pub fn until(&mut self, what: &str, mut done: impl FnMut(&mut Layouts) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(&mut self.layouts) {
            assert!(Instant::now() < deadline, "timed out: {what}");
            self.frame();
        }
    }

    /// Makes a change as the window does, and what follows from it.
    pub fn make(&mut self, change: LayoutChange) -> Result<(), Refusal> {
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
    pub fn choose(&mut self, path: &std::path::Path) -> Step {
        self.until("the list", |layouts| layouts.listed().is_some());
        self.layouts.begin_adding();
        self.layouts.choose_path(&format!("\"{}\"", path.display()));
        self.until("reading", |layouts| !matches!(layouts.adding_step(), Some(Step::Reading(_))));
        self.layouts.adding_step().unwrap()
    }

    pub fn add(&mut self, path: &std::path::Path) {
        assert_eq!(self.choose(path), Step::Add);
        let connect = self.layouts.model_use().is_none();
        let change = self.layouts.add(connect).unwrap();
        self.make(change).unwrap();
        self.until("it shows", |layouts| layouts.on_canvas().iter().any(|drawing| drawing.shows) && layouts.adding.is_none());
    }

    pub fn drawing(&self) -> Drawing {
        self.layouts.shown().unwrap().unwrap().drawings[0].clone()
    }

    pub fn file(&self, path: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.folder.join("models").join(path)).unwrap()).unwrap()
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}
