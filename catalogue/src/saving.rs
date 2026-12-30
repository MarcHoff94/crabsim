//! Saving the files that have an undo history: model files, a model's library drafts, layouts and
//! a model's own code (ADR 0048, spec issue 475).
//!
//! What one step changes is saved through one [`Files`], every file of it or none: in the crabsim
//! file (ADR 0049) it is one transaction with its history. `finish` saves it, and until then nobody
//! else sees anything of it.

use crate::contents::Contents;
use crate::crabsim_file::{CrabsimFile, Step};
use crate::error::OperationError;
use crate::Catalogue;
use std::io::{Error, ErrorKind};
use std::path::Path;

/// The files of one step, taken back unless `keep` says that the step is done: when one can't be
/// saved, or when this is dropped.
pub(crate) struct Files<'a> {
    catalogue: &'a Catalogue,
    file: &'a CrabsimFile,
    /// The step all of it is part of.
    step: Step<'a>,
    /// `keep` was said, but the step isn't saved yet.
    kept: bool,
    /// What a refusal says didn't happen: `Nothing was changed`.
    word: &'static str,
}

/// The text of the file called `key`, `None` if there is none, or it isn't text.
pub(crate) fn read(project: &crate::Project, key: &str) -> Result<Option<String>, OperationError> {
    match project.tree().read_text(key) {
        Ok(text) => Ok(Some(text)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory | ErrorKind::InvalidData) => Ok(None),
        Err(error) => Err(OperationError::run_error(format!("`{key}` can't be read: {error}. Nothing was changed"))),
    }
}

impl<'a> Files<'a> {
    /// The files of a step made while the edit state is held, which lets one save at a time: got
    /// from `Editing::files`.
    pub(crate) fn open(catalogue: &'a Catalogue) -> Files<'a> {
        let file = catalogue.project().file();
        Files { catalogue, file, step: file.step(), kept: false, word: "changed" }
    }

    /// Has a refusal say that nothing was `word`, such as `undone`.
    pub(crate) fn wording(&mut self, word: &'static str) {
        self.word = word;
    }

    /// Saves the file called `key`, its path in the project, as `text`. If it can't be, the whole
    /// step is taken back.
    pub(crate) fn write(&mut self, key: &str, text: &str) -> Result<(), OperationError> {
        self.save(key, |file, key| file.put(key, text.as_bytes(), false))
    }

    /// Saves a file called `key` that isn't there yet, refused if one is.
    pub(crate) fn create(&mut self, key: &str, text: &str) -> Result<(), OperationError> {
        self.save(key, |file, key| file.put(key, text.as_bytes(), true))
    }

    /// Puts what the file `from` on the disk holds in the place of the one called `key`, as `write`
    /// saves a text.
    pub(crate) fn place(&mut self, key: &str, from: &Path) -> Result<(), OperationError> {
        self.save(key, |file, key| file.put(key, &std::fs::read(from)?, false))
    }

    /// Removes the file called `key`, if it is there, as `write` saves one.
    pub(crate) fn remove(&mut self, key: &str) -> Result<(), OperationError> {
        if !self.catalogue.project().tree().has_file(&self.catalogue.project().key(key)?) {
            return Ok(());
        }
        self.save(key, CrabsimFile::remove)
    }

    /// Makes the folder called `key`, which isn't there, hold what `contents` gives. If it can't be
    /// made, the whole step is taken back.
    pub(crate) fn make_folder(&mut self, key: &str, contents: impl FnOnce() -> std::io::Result<Contents>) -> Result<(), OperationError> {
        self.save(key, |file, key| file.put_folder(key, &contents()?))
    }

    /// Makes the library draft called `key` as `make_folder` a folder, also where the folder is
    /// there with the drafts of models in a folder called as this one.
    pub(crate) fn make_draft(&mut self, key: &str, contents: impl FnOnce() -> std::io::Result<Contents>) -> Result<(), OperationError> {
        self.make_folder(key, || Ok(crate::library_drafts::own_contents(contents()?)))
    }

    /// Moves the library draft called `key` from one path in the project to another. If it can't
    /// be, the whole step is taken back, saying that the draft can't be `what`, such as `removed`.
    pub(crate) fn move_draft(&mut self, key: &str, (from, to): (&str, &str), what: &str) -> Result<(), OperationError> {
        let own = crate::library_drafts::own_files(&self.catalogue.project().tree().folder(from));
        let moves: Vec<(String, String)> = own.into_iter().map(|file| (format!("{from}/{file}"), format!("{to}/{file}"))).collect();
        self.change(key, what, |file| file.move_files(&moves))
    }

    fn save(&mut self, key: &str, work: impl FnOnce(&CrabsimFile, &str) -> std::io::Result<()>) -> Result<(), OperationError> {
        let key = self.catalogue.project().key(key)?;
        self.change(&key, "written", |file| work(file, &key))
    }

    /// Does `work` on the crabsim file, or takes the whole step back, saying that `key` can't be
    /// `what`.
    fn change(&mut self, key: &str, what: &str, work: impl FnOnce(&CrabsimFile) -> std::io::Result<()>) -> Result<(), OperationError> {
        #[cfg(test)]
        let done = tests::refuse().and_then(|()| work(self.file));
        #[cfg(not(test))]
        let done = work(self.file);
        done.map_err(|error: Error| {
            if error.kind() == ErrorKind::AlreadyExists {
                self.back();
                return OperationError::new(crate::error::ErrorKind::AlreadyExists, format!("`{key}` already exists: choose another path, or delete it first"));
            }
            self.put_back(OperationError::run_error(format!("`{key}` can't be {what}: {error}")))
        })
    }

    /// The step is done: it is saved by `finish`, with the history written until then, or when this
    /// is dropped.
    pub(crate) fn keep(&mut self) {
        self.kept = true;
    }

    /// Saves the step kept, or takes all of it back, saying why.
    pub(crate) fn finish(&mut self) -> Result<(), OperationError> {
        if !std::mem::take(&mut self.kept) {
            return Ok(());
        }
        self.step.save().map_err(|error| self.put_back(error))
    }

    /// Takes everything back, for a step that can't be done for `error`, which then says so.
    pub(crate) fn put_back(&mut self, mut error: OperationError) -> OperationError {
        self.back();
        error.message = format!("{}. Nothing was {}", error.message, self.word);
        error
    }

    fn back(&mut self) {
        self.kept = false;
        self.step.take_back();
    }
}

impl Drop for Files<'_> {
    fn drop(&mut self) {
        if let Err(error) = self.finish() {
            log::error!("a step couldn't be saved: {error}");
        }
        self.back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, Source};
    use serde_json::{json, Value};
    use std::collections::BTreeMap;

    thread_local! {
        /// Which of the files saved next is refused, counted from 1.
        static REFUSED: Cell<usize> = const { Cell::new(0) };
    }

    /// Refuses a file as a full disk would, once, when its turn has come.
    pub(super) fn refuse() -> std::io::Result<()> {
        let turn = REFUSED.get();
        REFUSED.set(turn.saturating_sub(1));
        if turn == 1 { Err(Error::other("the disk is full")) } else { Ok(()) }
    }

    struct Place {
        root: PathBuf,
        user: Catalogue,
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl Place {
        /// A models folder or a crabsim file with `line.json`, which uses the library conveyors
        /// installed in a crabsim home of its own.
        fn new(name: &str, in_file: bool) -> Place {
            let root = std::env::temp_dir().join(format!("crabsim-saving-{name}-{in_file}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let version = root.join("home/libraries/conveyors/v1");
            std::fs::create_dir_all(&version).unwrap();
            std::fs::create_dir_all(root.join("models")).unwrap();
            let library = json!({ "format_version": 1, "name": "conveyors", "version": 1, "classes": [{ "name": "Belt", "parent": "Station" }] });
            std::fs::write(version.join("library.json"), library.to_string()).unwrap();
            let project = root.join(if in_file { "models/line.crabsim" } else { "models" });
            if in_file {
                crate::make_file(&project).unwrap();
            }
            let mut settings = Settings::new(project, Source::Cli);
            settings.home = Some(root.join("home"));
            let place = Place { user: Catalogue::open(settings).unwrap(), root };
            let line = json!({ "format_version": 3, "libraries": { "conveyors": 1 }, "instances": [{ "name": "Work", "class": "conveyors/Belt", "position": { "x": 0, "y": 0 } }] });
            place.ok("write_model", json!({ "path": "line.json", "text": line.to_string() }));
            place
        }

        fn ok(&self, operation: &str, input: Value) -> Value {
            self.user.call(operation, input).unwrap_or_else(|error| panic!("{operation}: {error}"))
        }

        /// Every file of the project, but crabsim's own.
        fn files(&self) -> BTreeMap<String, String> {
            let tree = self.user.project().tree();
            let files = crate::contents::files_of(tree).into_iter().filter(|file| !file.starts_with(".crabsim/"));
            files.map(|file| (file.clone(), tree.read_text(&file).unwrap())).collect()
        }

        fn history(&self) -> Value {
            self.ok("get_history", json!({ "path": "line.json" }))
        }

        fn being_saved(&self) -> usize {
            // A crabsim file has nothing beside it.
            std::fs::read_dir(self.root.join("models/.crabsim").join(SAVING_FOLDER)).map_or(0, Iterator::count)
        }

        /// Calls `operation` with its first file refused, then its second and so on, each time
        /// leaving everything as it was, until it saves them all, which are `files`.
        /// In a crabsim file making or moving a draft is refused in its turn too.
        fn refused_at_each(&self, operation: &str, input: Value, files: usize, nothing: &str) {
            let (before, history) = (self.files(), self.history());
            for turn in 1..=files {
                REFUSED.set(turn);
                let Err(error) = self.user.call(operation, input.clone()) else { panic!("{operation} saves fewer files than {files}") };
                assert!(error.message.ends_with(&format!(": the disk is full. {nothing}")) && error.message.contains("can't be "), "{operation}: {}", error.message);
                assert_eq!(self.files(), before, "{operation}, file {turn}");
                assert_eq!(self.history(), history, "{operation}, file {turn}");
                assert_eq!(self.being_saved(), 0, "{operation}, file {turn}");
            }
            REFUSED.set(files + 1);
            self.ok(operation, input);
            assert_eq!(REFUSED.replace(0), 1, "{operation} saves more files than {files}");
            assert_ne!(self.files(), before);
            assert_eq!(self.being_saved(), 0);
        }
    }

    #[test]
    fn a_step_saves_every_file_or_none() {
        every_file_or_none(false);
    }

    #[test]
    fn a_step_in_a_crabsim_file_saves_every_file_or_none() {
        every_file_or_none(true);
    }

    fn every_file_or_none(in_file: bool) {
        let place = Place::new("rollback", in_file);
        let moved = usize::from(in_file);
        let nothing = "Nothing was changed";
        // The draft's library file, its moves and the model, and in a crabsim file the draft made.
        let rename = json!({ "path": "line.json", "library": "conveyors", "name": "Belt", "to": "Band" });
        place.refused_at_each("rename_class", rename, 3 + moved, nothing);
        let draft = "libraries/conveyors/drafts/line/library.json";
        assert!(place.files().contains_key(draft));
        // Undone and redone, the draft still there.
        place.refused_at_each("undo_model", json!({ "path": "line.json" }), 3, "Nothing was undone");
        place.refused_at_each("redo_model", json!({ "path": "line.json" }), 3, "Nothing was redone");
        // The first file of a draft's code: its manifest, a lib.rs to start from, the library's
        // list of modules and the file itself.
        let code = json!({ "path": "line.json", "library": "conveyors", "module": "conveyors", "file": "src/sorting.rs", "text": "// sorts" });
        place.refused_at_each("write_code", code, 4, nothing);
        // The model alone, whose draft is set aside before it, and comes back.
        place.refused_at_each("discard_library_draft", json!({ "path": "line.json", "library": "conveyors" }), 1 + moved, nothing);
        assert!(!place.files().contains_key(draft));
        place.refused_at_each("undo_model", json!({ "path": "line.json" }), 3 + moved, "Nothing was undone");
        place.refused_at_each("copy_model", json!({ "from": "line.json", "to": "copies/line.json" }), 1 + moved, nothing);
        place.refused_at_each("delete_model", json!({ "path": "copies/line.json" }), 1 + moved, nothing);
        place.refused_at_each("set_layout", json!({ "path": "layouts/hall.json", "description": "Hall 3" }), 1, nothing);
    }

    #[test]
    fn what_a_stopped_save_left_goes_with_the_next() {
        let place = Place::new("left", false);
        let saving = place.root.join("models/.crabsim").join(SAVING_FOLDER);
        std::fs::create_dir_all(&saving).unwrap();
        std::fs::write(saving.join("1.new"), "{\"format_ver").unwrap();
        assert_eq!(place.being_saved(), 1);
        place.ok("move_instances", json!({ "path": "line.json", "moves": [{ "name": "Work", "position": { "x": 5, "y": 0 } }] }));
        assert_eq!(place.being_saved(), 0);
    }

    /// A measurement, printed: `cargo test --release -p crabsim-catalogue --lib -- --ignored --nocapture how_long`.
    /// The save alone, its history with it, without reading or checking the model.
    #[test]
    #[ignore = "a measurement, printed: run it on demand in release"]
    fn how_long_a_save_takes() {
        let demo: Value = serde_json::from_str(include_str!("../../models/demo.json")).unwrap();
        for copies in [1, 429, 640] {
            for in_file in [false, true] {
                let place = Place::new(&format!("speed-{copies}"), in_file);
                let mut model = demo.clone();
                for list in ["instances", "connections"] {
                    let one = demo[list].as_array().unwrap();
                    let all = (0..copies).flat_map(|copy| {
                        one.iter().cloned().map(move |mut entry| {
                            for name in ["name", "from", "to"] {
                                if let Some(value) = entry.get(name).and_then(Value::as_str) {
                                    entry[name] = json!(format!("Copy {copy}: {value}"));
                                }
                            }
                            if let Some(stream) = entry["stream"].as_u64() {
                                entry["stream"] = json!(stream + 100 * copy);
                            }
                            entry
                        })
                    });
                    model[list] = all.collect();
                }
                place.ok("write_model", json!({ "path": "large.json", "text": model.to_string() }));
                let text = place.files()["large.json"].clone();
                let mut times = Vec::new();
                for n in 0..40 {
                    let after = text.replacen("{", &format!("{{\n  \"description\": \"{n}\","), 1);
                    let mut opened = crate::step::open(&place.user, "large.json", crate::checks::Purpose::Step, Default::default()).unwrap();
                    let start = std::time::Instant::now();
                    assert_eq!(opened.save(&after, (crate::history::Kind::Change, n.to_string()), &[]).unwrap(), None);
                    times.push(start.elapsed());
                }
                times.sort();
                let start = std::time::Instant::now();
                place.ok("undo_model", json!({ "path": "large.json" }));
                let undo = start.elapsed();
                let project = if in_file { "models/line.crabsim" } else { "models" };
                let start = std::time::Instant::now();
                let mut settings = Settings::new(place.root.join(project), Source::Cli);
                settings.home = Some(place.root.join("home"));
                let again = Catalogue::open(settings).unwrap();
                let open = start.elapsed();
                again.project().tree().read_text("large.json").unwrap();
                let read = start.elapsed() - open;
                println!("{} kB in a {}: a save {:.1?}, 95% {:.1?}, longest {:.1?}; an undo {undo:.1?}; opening {open:.1?}, then reading it {read:.1?}", text.len() / 1000, if in_file { "file" } else { "folder" }, times[20], times[38], times[39]);
            }
        }
    }

    /// A measurement, printed as the one above: what the user's saves cost with "Save
    /// automatically" off, in a project of many models with a full history each.
    #[test]
    #[ignore = "a measurement, printed: run it on demand in release"]
    fn how_long_the_first_unsaved_change_takes() {
        let place = Place::new("speed-by-hand", true);
        let model = include_str!("../../models/demo.json");
        let catalogue = |source| {
            let mut settings = Settings::new(place.root.join("models/line.crabsim"), source);
            settings.home = Some(place.root.join("home"));
            Catalogue::open(settings).unwrap()
        };
        let window = catalogue(Source::Ui);
        let ok = |name: &str, input: Value| window.call(name, input).unwrap();
        for n in 0..100 {
            ok("write_model", json!({ "path": format!("model-{n}.json"), "text": model }));
        }
        let change = |model: usize, n: usize| {
            let start = std::time::Instant::now();
            ok("set_model_description", json!({ "path": format!("model-{model}.json"), "description": format!("{model}, {n}") }));
            start.elapsed()
        };
        for model in 0..100 {
            for n in 0..200 {
                change(model, n);
            }
        }
        let mut automatic: Vec<_> = (0..20).map(|n| change(n, 1_000)).collect();
        ok("set_saving", json!({ "automatic": false }));
        let (mut first, mut next, mut saves, mut discards) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for n in 0..20 {
            first.push(change(n, 2_000));
            next.push(change(n, 3_000));
            let start = std::time::Instant::now();
            if n % 2 == 0 {
                ok("save_project", json!({}));
                saves.push(start.elapsed());
            } else {
                ok("discard_unsaved", json!({}));
                discards.push(start.elapsed());
            }
        }
        for (what, times) in [("a change, saved at once", &mut automatic), ("the first unsaved change", &mut first), ("the next", &mut next), ("Save", &mut saves), ("Don't save", &mut discards)] {
            times.sort();
            println!("100 models of 200 changes each: {what} {:.1?}, longest {:.1?}", times[times.len() / 2], times[times.len() - 1]);
        }
    }

    /// A measurement, printed as the ones above: what a crabsim file adds each time code reads a CSV
    /// file, whose content it keeps, after looking whether the user was asked about its code.
    #[test]
    #[ignore = "a measurement, printed: run it on demand in release"]
    fn how_long_keeping_a_csv_file_takes() {
        let place = Place::new("speed-csv", true);
        let file = place.user.project().file().unwrap();
        for module in 0..10u32 {
            let code: Vec<u8> = (0..500_000u32).map(|n| (n.wrapping_mul(2_654_435_761 + module) >> 24) as u8).collect();
            file.put(&format!("code/module-{module}.wasm"), &code, false).unwrap();
        }
        for at in ["first", "next"] {
            let start = std::time::Instant::now();
            assert!(crate::unseen::code_is_seen(file));
            println!("10 modules, 5 MB: looked whether they were seen, {at} {:.1?}", start.elapsed());
        }
        for rows in [100_000u32, 1_000_000, 10_000_000] {
            let text = |of: u32| (0..rows).map(|n| format!("Frame {},{}\n", n % 7, n.wrapping_mul(of) % 1_000)).collect::<String>().into_bytes();
            let (one, another) = (text(7919), text(104_729));
            for (what, bytes) in [("new", &one), ("the same", &one), ("changed", &another)] {
                let start = std::time::Instant::now();
                file.keep_csv("orders.csv", bytes).unwrap();
                println!("{:.1} MB of CSV, {what}: {:.1?}", bytes.len() as f64 / 1e6, start.elapsed());
            }
        }
    }
}
