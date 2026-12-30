//! The project's crabsim file in the window (ADR 0049, spec issue 478, F8): the start screen,
//! opening and making files, saving, the copies, what takes the room, and what a file from someone
//! else asks for. What it says of a file is worked out in `crate::project_file`. Everything that
//! reads or writes a whole file runs on a thread of its own (`away`), the window drawing meanwhile.

use super::{a_dialog_is_open, after_saving, answers, c32, logo_texture, notice, open_folder, pal, plural, prose, prose_in, replace_session, save_change, spinner, theme, theme_in_use, Logo, Session, Ui};
use crate::palette::OfFile;
use crate::project_file::{self, already_there, bytes_words, name_of, plain, with_ending, CantOpen, Opened, Pick, PickKind, Project, Recent, Saving, Size, Unseen};
use crate::workspace::{list_models, stamps_of, Workspace};
use crabsim_catalogue::{Catalogue, ErrorKind, FromFolder, Unsaved};
use crabsim_model::Stamp;
use serde_json::json;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// Asks the user for a place with the operating system's own dialog, waiting for the answer.
pub type Picker = Arc<dyn Fn(&Pick) -> Option<PathBuf> + Send + Sync>;

/// Opens a crabsim file in another window, in a program of its own.
pub type Another = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// What a thread behind the window answers, done in a frame.
type Came = Box<dyn FnOnce(&mut Ui, &Session) + Send>;

/// How often what waits to be saved is read again while the file goes on changing.
const SAVING_READ: Duration = Duration::from_millis(300);

/// What the window keeps about crabsim files beyond the one open.
pub struct Files {
    /// crabsim's folder for the user.
    pub home: PathBuf,
    /// The user's Documents, where a file dialog begins the first time.
    pub documents: Option<PathBuf>,
    /// The models folder an earlier crabsim made in Documents, if it is there.
    pub old_folder: Option<PathBuf>,
    /// None where the operating system has no dialog: the window asks for a path then.
    pub picker: Option<Picker>,
    pub another: Option<Another>,
    /// The crabsim file that came with the program, which the demo is a copy of. None for one built
    /// from its source, whose demo is the model alone.
    pub example: Option<PathBuf>,
    recent: Vec<Recent>,
    came: Arc<Mutex<Vec<Came>>>,
    /// What is being done to a file, in words, one thing at a time.
    doing: Option<(String, Instant)>,
    dialog: Option<Dialog>,
    /// Counts the projects opened, so an answer about an earlier one is told apart.
    project: u64,
    saving: Saving,
    /// The file as it was when `saving` was last read, when that was, and whether it is being read.
    saving_of: [Option<Stamp>; 2],
    saving_read: Option<Instant>,
    saving_reading: bool,
    unseen: Unseen,
    /// The user put off looking at it.
    unseen_later: bool,
    /// The user took away the word on the kept CSV files a run read, of these.
    kept_told: Vec<String>,
    /// Where other programs ask this window to come to the front, and how that file was.
    forward: Option<(PathBuf, Option<Stamp>)>,
    /// The window may close though something waits to be saved: the user was asked.
    pub(super) close_answered: bool,
}

/// Where a place asked for goes.
#[derive(Debug, Clone, PartialEq)]
enum Target {
    New,
    Open,
    SaveCopy,
    WorkOnCopy,
    /// A copy to share, with these runs.
    Share(Vec<String>),
    Folder,
    /// A crabsim file of these models of a folder.
    FromFolder { folder: PathBuf, models: Vec<String> },
    ReadableFolder,
    /// Another library folder, to put this library in if one is given.
    LibraryFolder(Option<String>),
    /// Where a safety copy goes, of this file.
    Rescue { copy: PathBuf, of: PathBuf },
}

#[derive(Debug, Clone, PartialEq)]
enum Dialog {
    /// A path typed, where there is no system dialog.
    Path { target: Target, pick: Pick, typed: String },
    /// Something done or refused, with what may be tried again and a folder to open.
    Said { heading: String, words: String, refused: bool, again: Option<Target>, folder: Option<PathBuf> },
    CantOpen(CantOpen),
    LeftUnsaved(Unsaved),
    Closing(Unsaved),
    /// What takes the room, for sharing a copy or making the file smaller. None while it is read.
    Share { size: Option<Size>, ticked: Vec<bool> },
    Size { size: Option<Size>, old: bool, history: bool },
    Readable(Option<Readable>),
    /// Files with other content lie in the folder chosen.
    InTheWay { folder: PathBuf, why: String },
    FromFolder { folder: PathBuf, models: Vec<(String, bool)> },
    Made { made: FromFolder, folder: PathBuf, copied: Option<Result<usize, String>> },
    Unseen,
}

/// The folder each save is written to as plain files.
#[derive(Debug, Clone, PartialEq, Default)]
struct Readable {
    folder: Option<String>,
    files: u64,
    problem: Option<String>,
}

/// What the user asked about crabsim files.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    New,
    Demo,
    Open,
    /// This file, from the list or dropped on the window.
    OpenFile(PathBuf),
    Forget(PathBuf),
    /// A crabsim file of a models folder, this one if given.
    FromFolder(Option<PathBuf>),
    Save,
    Automatically(bool),
    SaveCopy,
    WorkOnCopy,
    Share,
    Size,
    Readable,
    Unseen,
}

impl From<OfFile> for Ask {
    fn from(what: OfFile) -> Ask {
        match what {
            OfFile::New => Ask::New,
            OfFile::Open => Ask::Open,
            OfFile::FromFolder => Ask::FromFolder(None),
            OfFile::Save => Ask::Save,
            OfFile::SaveCopy => Ask::SaveCopy,
            OfFile::Share => Ask::Share,
            OfFile::Size => Ask::Size,
            OfFile::Readable => Ask::Readable,
        }
    }
}

impl Files {
    pub(super) fn new(remembered: Option<&Path>) -> Files {
        Files {
            home: crabsim_catalogue::default_home(),
            documents: None,
            old_folder: None,
            picker: None,
            another: None,
            example: None,
            recent: remembered.map(project_file::recent).unwrap_or_default(),
            came: Arc::default(),
            doing: None,
            dialog: None,
            project: 0,
            saving: Saving::default(),
            saving_of: [None; 2],
            saving_read: None,
            saving_reading: false,
            unseen: Unseen::default(),
            unseen_later: false,
            kept_told: Vec::new(),
            forward: None,
            close_answered: false,
        }
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// Whether something is being done to a file, which closing the window waits for.
    pub(super) fn busy(&self) -> bool {
        self.doing.is_some()
    }

    /// What is being done to a file, and how long it has been.
    pub(super) fn doing(&self) -> Option<(String, Duration)> {
        self.doing.as_ref().map(|(doing, since)| (doing.clone(), since.elapsed()))
    }

    /// What waits to be saved, as last read.
    pub(super) fn unsaved(&self) -> Option<&Unsaved> {
        self.saving.unsaved.as_ref()
    }

    /// The file whose change asks this window to come to the front.
    pub(super) fn watched(&self) -> Option<PathBuf> {
        self.forward.as_ref().map(|(path, _)| path.clone())
    }

    /// As it is for another project.
    fn another_project(&mut self) {
        self.project += 1;
        self.saving = Saving::default();
        self.saving_of = [None; 2];
        self.saving_read = None;
        self.saving_reading = false;
        self.unseen = Unseen::default();
        self.unseen_later = false;
        self.kept_told.clear();
        self.forward = None;
        self.close_answered = false;
    }
}

// ---------- Beside the drawing thread ----------

/// Does `work` on a thread of its own, and `then` with what came of it in a frame after.
fn beside<T: Send + 'static>(ui: &mut Ui, work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Ui, &Session, Option<T>) + Send + 'static) {
    let (inbox, waker) = (ui.files.came.clone(), ui.waker.clone());
    let work = move || {
        // Nothing comes of work that broke off.
        let came = std::panic::catch_unwind(AssertUnwindSafe(work)).ok();
        inbox.lock().unwrap_or_else(PoisonError::into_inner).push(Box::new(move |ui: &mut Ui, session: &Session| then(ui, session, came)));
        if let Some(waker) = waker {
            waker();
        }
    };
    if let Err(error) = std::thread::Builder::new().name("a file behind the window".into()).spawn(work) {
        ui.files.doing = None;
        ui.build_error = Some(format!("crabsim couldn't start working on the file: {error}"));
    }
}

/// As `beside`, for what is said to be going on in the words `doing`: one thing at a time.
fn away<T: Send + 'static>(ui: &mut Ui, doing: String, work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Ui, &Session, T) + Send + 'static) {
    ui.files.doing = Some((doing.clone(), Instant::now()));
    beside(ui, work, move |ui, session, came| {
        ui.files.doing = None;
        match came {
            Some(came) => then(ui, session, came),
            None => said(ui, "That broke off", format!("{doing} broke off, by an error in crabsim. Look whether it happened before you try again."), true, None),
        }
    });
}

/// As `beside`, for work on the project's catalogue that belongs to this project alone: nothing
/// comes of it once another is open.
pub(super) fn beside_project<T: Send + 'static>(ui: &mut Ui, work: impl FnOnce(Arc<Catalogue>) -> T + Send + 'static, then: impl FnOnce(&mut Ui, Option<T>) + Send + 'static) {
    let Some(catalogue) = ui.workspace.shared_catalogue() else { return };
    let project = ui.files.project;
    beside(ui, move || work(catalogue), move |ui, _, came| {
        if ui.files.project == project {
            then(ui, came);
        }
    });
}

/// As `away`, for work on the project's catalogue.
pub(super) fn away_on<T: Send + 'static>(ui: &mut Ui, doing: String, work: impl FnOnce(&Catalogue) -> T + Send + 'static, then: impl FnOnce(&mut Ui, &Session, T) + Send + 'static) {
    let Some(catalogue) = ui.workspace.shared_catalogue() else { return };
    away(ui, doing, move || work(&catalogue), then);
}

/// Takes in what came from the threads, at the beginning of a frame.
pub(super) fn came(ui: &mut Ui, session: &Session) {
    let came = std::mem::take(&mut *ui.files.came.lock().unwrap_or_else(PoisonError::into_inner));
    for then in came {
        then(ui, session);
    }
}

/// Follows the file open: what waits to be saved, and whether another program asks this window to
/// come to the front. Reads only a few files' stamps here.
pub(super) fn follow(ctx: &egui::Context, ui: &mut Ui) {
    if let Some((path, known)) = &mut ui.files.forward {
        let stamp = crate::workspace::on_disk_stamp(path);
        if stamp != *known {
            *known = stamp;
            ui.main_wanted = true;
        }
    }
    let Some(file) = ui.workspace.crabsim_file() else { return };
    if ui.files.saving_reading || ui.workspace.looking().is_some() {
        return;
    }
    let stamps = stamps_of(file);
    if stamps == ui.files.saving_of && ui.files.saving_read.is_some() {
        return;
    }
    if let Some(left) = ui.files.saving_read.and_then(|read| SAVING_READ.checked_sub(read.elapsed())) {
        ctx.request_repaint_after(left);
        return;
    }
    read_saving(ui, stamps);
}

fn read_saving(ui: &mut Ui, stamps: [Option<Stamp>; 2]) {
    let Some(catalogue) = ui.workspace.shared_catalogue() else { return };
    ui.files.saving_reading = true;
    ui.files.saving_of = stamps;
    let project = ui.files.project;
    beside(ui, move || (Saving::read(&catalogue), catalogue.take_readable_folder_problem()), move |ui, _, came| {
        if ui.files.project != project {
            return;
        }
        ui.files.saving_reading = false;
        ui.files.saving_read = Some(Instant::now());
        let Some((saving, problem)) = came else { return };
        if let Ok(saving) = saving {
            ui.files.saving = saving;
        }
        if let Some(problem) = problem {
            ui.build_error = Some(problem);
        }
    });
}

/// Reads what waits to be saved again, whatever the file's stamps say.
fn saving_changed(ui: &mut Ui) {
    ui.files.saving_read = None;
}

// ---------- Opening ----------

/// Where a file dialog begins.
fn begins_in(ui: &Ui) -> Option<PathBuf> {
    let open = ui.workspace.crabsim_file().map(Path::to_path_buf).or_else(|| Some(ui.files.recent.first()?.file.clone()));
    open.and_then(|file| Some(file.parent()?.to_path_buf())).or_else(|| ui.files.documents.clone())
}

fn pick_for(ui: &Ui, target: &Target) -> Pick {
    let here = ui.workspace.crabsim_file().map(name_of).unwrap_or_default();
    let (kind, title, name) = match target {
        Target::New => (PickKind::Save, "New crabsim file".to_string(), "New line".to_string()),
        Target::Open => (PickKind::Open, "Open a crabsim file".to_string(), String::new()),
        Target::SaveCopy => (PickKind::Save, "Save a copy".to_string(), format!("{here} copy")),
        Target::WorkOnCopy => (PickKind::Save, "Work on a copy".to_string(), format!("{here} copy")),
        Target::Share(_) => (PickKind::Save, "Share a copy".to_string(), format!("{here} to share")),
        Target::Folder => (PickKind::Folder, "Open a models folder".to_string(), String::new()),
        Target::FromFolder { folder, .. } => (PickKind::Save, "Where the crabsim file goes".to_string(), name_of(folder)),
        Target::ReadableFolder => (PickKind::Folder, "The folder for the readable files".to_string(), String::new()),
        Target::LibraryFolder(_) => (PickKind::Folder, "A folder to share libraries in".to_string(), String::new()),
        Target::Rescue { of, .. } => (PickKind::Save, "Where the rescued file goes".to_string(), format!("{} rescued", name_of(of))),
    };
    let folder = match target {
        // Beside the folder, not in it, since the CSV files it needs lie beside the file.
        Target::FromFolder { folder, .. } => folder.parent().map(Path::to_path_buf),
        Target::Rescue { of, .. } => of.parent().map(Path::to_path_buf),
        _ => begins_in(ui),
    };
    Pick { kind, title, folder, name }
}

/// Asks the user for a place, and goes on with it.
fn ask_place(ui: &mut Ui, target: Target) {
    let pick = pick_for(ui, &target);
    let Some(picker) = ui.files.picker.clone() else {
        let begun = pick.folder.clone().map(|folder| match pick.kind {
            PickKind::Save => folder.join(&pick.name).with_added_extension(crabsim_catalogue::FILE_EXTENSION),
            // Ending in a separator, so that a name can be typed on.
            PickKind::Open | PickKind::Folder => folder.join(""),
        });
        ui.files.dialog = Some(Dialog::Path { target, pick, typed: begun.map(|path| plain(&path)).unwrap_or_default() });
        return;
    };
    away(ui, "Choosing a place".to_string(), move || picker(&pick), move |ui, session, chosen| {
        if let Some(path) = chosen {
            chose(ui, session, target, path);
        }
    });
}

/// Goes on with the place the user chose for `target`.
fn chose(ui: &mut Ui, _session: &Session, target: Target, path: PathBuf) {
    let home = ui.files.home.clone();
    match target {
        // A name may be typed without its ending.
        Target::Open if !path.is_file() => open(ui, with_ending(&path)),
        Target::Open => open(ui, path),
        Target::New => make(ui, with_ending(&path), false),
        Target::Rescue { copy, of } => {
            let to = with_ending(&path);
            let made = to.clone();
            away(ui, format!("Copying {}", name_of(&of)), move || project_file::copy_file(&copy, &to), move |ui, _, done| match done {
                Ok(()) => open(ui, made),
                Err(why) => said(ui, "The copy couldn't be made", why, true, None),
            });
        }
        Target::SaveCopy | Target::WorkOnCopy => {
            let (to, works) = (with_ending(&path), target == Target::WorkOnCopy);
            let input = json!({ "to": to.to_string_lossy() });
            away_on(ui, format!("Writing {}", name_of(&to)), move |catalogue| catalogue.call("save_copy", input), move |ui, _, done| match done {
                Ok(_) if works => open_here(ui, to),
                Ok(copied) => {
                    let bytes = bytes_words(copied["bytes"].as_u64().unwrap_or_default());
                    let words = format!("{} holds everything as it is now, with the results and the undo history ({bytes}). You go on working on {}.", name_of(&to), ui.workspace.crabsim_file().map(name_of).unwrap_or_default());
                    let folder = to.parent().map(Path::to_path_buf);
                    ui.files.dialog = Some(Dialog::Said { heading: "The copy is written".to_string(), words, refused: false, again: None, folder });
                }
                Err(error) => cant_write(ui, &error, &to, target),
            });
        }
        Target::Share(ref runs) => {
            let to = with_ending(&path);
            let input = json!({ "to": to.to_string_lossy(), "runs": runs });
            away_on(ui, format!("Writing {}", name_of(&to)), move |catalogue| catalogue.call("share_copy", input), move |ui, _, done| match done {
                Ok(shared) => {
                    let runs = shared["runs"].as_array().map_or(0, Vec::len);
                    let results = if runs == 0 { "no results".to_string() } else { format!("the results of {runs} run{}", plural(runs)) };
                    let words = format!("{} is ready to be sent: {}, with {results} and without the undo history.", name_of(&to), bytes_words(shared["bytes"].as_u64().unwrap_or_default()));
                    let folder = to.parent().map(Path::to_path_buf);
                    ui.files.dialog = Some(Dialog::Said { heading: "The copy to share is written".to_string(), words, refused: false, again: None, folder });
                }
                Err(error) => cant_write(ui, &error, &to, target),
            });
        }
        Target::Folder => list_folder(ui, path),
        Target::FromFolder { ref folder, ref models } => {
            let to = with_ending(&path);
            let (from, chosen, at) = (folder.clone(), models.clone(), to.clone());
            let folder = folder.clone();
            away(ui, format!("Making {} of the folder", name_of(&to)), move || crabsim_catalogue::make_file_from_folder(&from, Some(&chosen), &at, &home), move |ui, _, made| match made {
                Ok(made) => ui.files.dialog = Some(Dialog::Made { made, folder, copied: None }),
                Err(error) => cant_write(ui, &error, &to, target),
            });
        }
        Target::ReadableFolder => write_readable(ui, path, false),
        Target::LibraryFolder(put) => super::library_windows::add_folder(ui, plain(&path), put, |ui, why, put| said(ui, "The folder isn't added", why, true, Some(Target::LibraryFolder(put)))),
    }
}

/// Says why a file couldn't be written at `to`, and offers to choose another place.
fn cant_write(ui: &mut Ui, error: &crabsim_catalogue::OperationError, to: &Path, target: Target) {
    let there = error.kind == ErrorKind::AlreadyExists;
    let words = if there { already_there(to) } else { crate::status::capitalised(&error.message) };
    said(ui, "Nothing was written", words, true, Some(target));
}

fn said(ui: &mut Ui, heading: &str, words: String, refused: bool, again: Option<Target>) {
    ui.files.dialog = Some(Dialog::Said { heading: heading.to_string(), words, refused, again, folder: None });
}

/// Makes a new file and opens it.
fn make(ui: &mut Ui, file: PathBuf, demo: bool) {
    let (home, at) = (ui.files.home.clone(), file.clone());
    let example = ui.files.example.clone().filter(|_| demo);
    let makes = move || match example {
        Some(example) => project_file::copy_file(&example, &at),
        None => project_file::make(&at, demo, &home),
    };
    away(ui, format!("Making {}", name_of(&file)), makes, move |ui, _, made| match made {
        Ok(()) => open(ui, file),
        Err(why) => said(ui, "Nothing was made", why, true, (!demo).then_some(Target::New)),
    });
}

/// Opens a crabsim file: here while no project is, and otherwise in another window, or in the one
/// that has it already.
fn open(ui: &mut Ui, file: PathBuf) {
    if !ui.workspace.has_folder() {
        return open_here(ui, file);
    }
    if ui.workspace.crabsim_file().is_some_and(|open| open == file || std::fs::canonicalize(&file).is_ok_and(|file| file == open)) {
        ui.key_note = Some(format!("{} is open here", name_of(&file)));
        return;
    }
    let (home, another) = (ui.files.home.clone(), ui.files.another.clone());
    away(
        ui,
        format!("Opening {} in another window", name_of(&file)),
        move || {
            if project_file::bring_forward(&file, &home) {
                return Ok(());
            }
            another.ok_or("this crabsim can't open another window")?(&file)
        },
        |ui, _, done| {
            if let Err(why) = done {
                said(ui, "The file couldn't be opened", crate::status::capitalised(&why), true, None);
            }
        },
    );
}

/// Opens a crabsim file in this window, in place of what is open.
fn open_here(ui: &mut Ui, file: PathBuf) {
    let home = ui.files.home.clone();
    let model = ui.files.recent.iter().find(|recent| recent.file == file).and_then(|recent| recent.model.clone());
    // A copy to work on opens at the model that was looked at.
    let model = model.or_else(|| ui.workspace.opened().map(str::to_string));
    let at = file.clone();
    away(ui, format!("Opening {}", name_of(&file)), move || project_file::open(&at, model.as_deref(), &home), move |ui, session, opened| match opened {
        Opened::Here(project) => replace(ui, session, *project),
        Opened::InAnotherWindow => {
            let words = format!("{} is open in another crabsim window, which was asked to come to the front.", name_of(&file));
            said(ui, "It is open already", words, false, None);
        }
        Opened::Refused(why) => ui.files.dialog = Some(Dialog::CantOpen(why)),
    });
}

/// Puts another project into the window.
fn replace(ui: &mut Ui, session: &Session, project: Project) {
    let Project { mut workspace, saving, unseen } = project;
    ui.workspace.hand_over_to(&mut workspace);
    let looking = workspace.looking().is_some();
    let (mut next, fresh) = Ui::open(workspace, ui.remembered_file.clone());
    next.waker = ui.waker.clone();
    next.clock = ui.clock;
    next.layouts.go_on_from(&ui.layouts);
    std::mem::swap(&mut next.files, &mut ui.files);
    std::mem::swap(&mut next.updates, &mut ui.updates);
    next.files.another_project();
    next.files.forward = project_file::asked_forward_at(&next.workspace).map(|path| (path.clone(), crate::workspace::on_disk_stamp(&path)));
    if let Some(unsaved) = saving.unsaved.clone().filter(|_| !looking) {
        next.files.dialog = Some(Dialog::LeftUnsaved(unsaved));
    }
    next.files.saving = saving;
    next.files.unseen = unseen;
    *session.0.lock().unwrap_or_else(PoisonError::into_inner) = fresh.0.into_inner().unwrap_or_else(PoisonError::into_inner);
    let before = std::mem::replace(ui, next);
    // Closing a project waits for its threads.
    let _ = std::thread::Builder::new().name("closing a project".into()).spawn(move || drop(before));
    let wall = ui.clock.elapsed();
    replace_session(ui, session, true, wall);
    remember(ui);
}

/// Has the file open come first in the list, with the model open in it.
pub(super) fn remember(ui: &mut Ui) {
    let (Some(file), Some(remembered)) = (ui.workspace.crabsim_file(), &ui.remembered_file) else { return };
    match project_file::opened(remembered, file, ui.workspace.opened()) {
        Ok(recent) => ui.files.recent = recent,
        Err(why) => ui.build_error = Some(format!("The file couldn't be kept in the list of recent ones: {why}")),
    }
}

/// The project the window was opened on, by the program itself.
pub(super) fn began(ui: &mut Ui) {
    if ui.workspace.crabsim_file().is_some() {
        ui.files.forward = project_file::asked_forward_at(&ui.workspace).map(|path| (path.clone(), crate::workspace::on_disk_stamp(&path)));
    }
}

fn list_folder(ui: &mut Ui, folder: PathBuf) {
    let at = folder.clone();
    away(ui, format!("Reading {}", name_of(&folder)), move || crabsim_catalogue::models_in_folder(&at), move |ui, _, found| match found {
        Ok(models) if models.is_empty() => said(ui, "There are no models there", format!("{} holds no crabsim models.", plain(&folder)), true, Some(Target::Folder)),
        Ok(models) => ui.files.dialog = Some(Dialog::FromFolder { folder, models: models.into_iter().map(|model| (model, true)).collect() }),
        Err(error) => said(ui, "The folder can't be read", crate::status::capitalised(&error.message), true, Some(Target::Folder)),
    });
}

// ---------- Saving ----------

/// Saves what waits, after every change asked for before.
fn save(ui: &mut Ui, then: impl FnOnce(&mut Ui) + Send + 'static) {
    let saves = |workspace: &mut Workspace| -> Result<Option<Unsaved>, String> {
        let catalogue = workspace.catalogue().ok_or("no project is open")?;
        catalogue.call("save_project", json!({})).map(|done| serde_json::from_value(done["saved"].clone()).unwrap_or_default()).map_err(|error| crate::status::capitalised(&error.message))
    };
    save_change(ui, "Saving", false, saves, move |ui, saved| {
        saving_changed(ui);
        match saved {
            Ok(saved) => {
                ui.files.saving.unsaved = None;
                ui.key_note = Some(saved.map_or_else(|| "Everything is saved already".to_string(), |saved| format!("Saved {}", saved.count())));
                then(ui);
            }
            Err(why) => ui.build_error = Some(why),
        }
    });
}

/// Goes back to the last save, after every change asked for before.
fn discard(ui: &mut Ui, then: impl FnOnce(&mut Ui) + Send + 'static) {
    ui.files.doing = Some(("Throwing away what wasn't saved".to_string(), Instant::now()));
    let discards = |workspace: &mut Workspace| {
        let catalogue = workspace.catalogue().ok_or("no project is open")?;
        catalogue.call("discard_unsaved", json!({})).map_err(|error| crate::status::capitalised(&error.message))?;
        list_models(catalogue)
    };
    save_change(ui, "Throwing away what wasn't saved", false, discards, move |ui, discarded| {
        ui.files.doing = None;
        saving_changed(ui);
        match discarded {
            Ok(models) => {
                ui.files.saving.unsaved = None;
                ui.workspace.models_listed(Ok(models));
                (ui.history, ui.runs_read, ui.status) = (None, None, None);
                then(ui);
            }
            Err(why) => said(ui, "Nothing was thrown away", why, true, None),
        }
    });
}

/// Whether the window may close as far as its file goes. Asks what happens to what waits to be
/// saved, once.
pub(super) fn may_close(ui: &mut Ui) -> bool {
    if ui.files.busy() {
        return false;
    }
    if ui.files.close_answered || ui.workspace.crabsim_file().is_none() || ui.workspace.looking().is_some() {
        return true;
    }
    // Read here, as what was read last may be a moment old: a few milliseconds.
    let unsaved = ui.workspace.catalogue().and_then(|catalogue| Saving::read(catalogue).ok()).and_then(|saving| saving.unsaved);
    let Some(unsaved) = unsaved else { return true };
    ui.files.dialog = Some(Dialog::Closing(unsaved));
    ui.closing = false;
    false
}

fn close(ui: &mut Ui) {
    ui.files.close_answered = true;
    ui.closing = true;
    if let Some(waker) = &ui.waker {
        waker();
    }
}

// ---------- What the user asks ----------

/// Asks for a folder to share libraries in, and goes on to put `put` in it.
pub(super) fn ask_library_folder(ui: &mut Ui, put: Option<String>) {
    ask_place(ui, Target::LibraryFolder(put));
}

/// Says in a dialog why something wasn't done.
pub(super) fn refused(ui: &mut Ui, heading: &str, why: String) {
    said(ui, heading, why, true, None);
}

/// Whether nothing is being done that the next thing has to wait for, saying so otherwise.
pub(super) fn is_free(ui: &mut Ui) -> bool {
    if let Some((doing, _)) = &ui.files.doing {
        ui.key_note = Some(format!("{doing}: wait until that is done"));
        return false;
    }
    true
}

/// Does what was asked about files. One thing at a time: while one goes on the next is refused.
pub(super) fn does(ui: &mut Ui, asked: Ask) {
    if !matches!(asked, Ask::Save | Ask::Forget(_) | Ask::Unseen) && !is_free(ui) {
        return;
    }
    if matches!(asked, Ask::SaveCopy | Ask::WorkOnCopy | Ask::Share | Ask::Size | Ask::Readable) && ui.workspace.crabsim_file().is_none() {
        ui.key_note = Some("Only a crabsim file has that: make one of this folder in the File menu".to_string());
        return;
    }
    match asked {
        Ask::New => ask_place(ui, Target::New),
        Ask::Open => ask_place(ui, Target::Open),
        Ask::OpenFile(file) => open(ui, file),
        Ask::Demo => {
            let Some(folder) = ui.files.documents.clone().or_else(|| begins_in(ui)) else { return ask_place(ui, Target::New) };
            let file = folder.join("crabsim demo.crabsim");
            if file.exists() { open(ui, file) } else { make(ui, file, true) }
        }
        Ask::Forget(file) => {
            if let Some(remembered) = &ui.remembered_file {
                match project_file::forget(remembered, &file) {
                    Ok(recent) => ui.files.recent = recent,
                    Err(why) => ui.build_error = Some(why),
                }
            }
        }
        Ask::FromFolder(None) => ask_place(ui, Target::Folder),
        Ask::FromFolder(Some(folder)) => list_folder(ui, folder),
        Ask::Save => {
            if ui.workspace.crabsim_file().is_none() {
                ui.key_note = Some("Everything is saved already".to_string());
            } else if ui.workspace.looking().is_some() {
                ui.key_note = Some("This file is only open to look at: work on a copy to change it".to_string());
            } else {
                save(ui, |_| ());
            }
        }
        Ask::Automatically(on) => {
            let sets = move |workspace: &mut Workspace| {
                let catalogue = workspace.catalogue().ok_or("no project is open")?;
                catalogue.call("set_saving", json!({ "automatic": on })).map_err(|error| crate::status::capitalised(&error.message))
            };
            save_change(ui, "The setting for saving", false, sets, move |ui, set| {
                saving_changed(ui);
                match set {
                    Ok(_) => {
                        ui.files.saving.automatic = on;
                        ui.key_note = Some(if on { "crabsim saves every change by itself, in every file" } else { "Nothing is saved until you say so (Ctrl S), in every file" }.to_string());
                    }
                    Err(why) => ui.build_error = Some(why),
                }
            });
        }
        Ask::SaveCopy => after_saving(ui, |ui| ask_place(ui, Target::SaveCopy)),
        Ask::WorkOnCopy => ask_place(ui, Target::WorkOnCopy),
        Ask::Share => after_saving(ui, |ui| {
            ui.files.dialog = Some(Dialog::Share { size: None, ticked: Vec::new() });
            read_size(ui);
        }),
        Ask::Size => after_saving(ui, |ui| {
            ui.files.dialog = Some(Dialog::Size { size: None, old: false, history: false });
            read_size(ui);
        }),
        Ask::Readable => {
            ui.files.dialog = Some(Dialog::Readable(None));
            away_on(ui, "Reading the setting".to_string(), |catalogue| catalogue.call("get_readable_folder", json!({})), |ui, _, now| took_readable(ui, now));
        }
        Ask::Unseen => ui.files.dialog = Some(Dialog::Unseen),
    }
}

/// Reads what takes the room, for the dialog that waits for it.
fn read_size(ui: &mut Ui) {
    away_on(ui, "Measuring the file".to_string(), Size::read, |ui, _, read| match (read, &mut ui.files.dialog) {
        (Ok(read), Some(Dialog::Share { size, ticked })) => {
            *ticked = read.ended().map(|run| run.latest_check).collect();
            *size = Some(read);
        }
        (Ok(read), Some(Dialog::Size { size, .. })) => *size = Some(read),
        (Err(why), Some(Dialog::Share { .. } | Dialog::Size { .. })) => said(ui, "The file can't be measured", why, true, None),
        // Closed meanwhile.
        _ => {}
    });
}

fn readable(now: &serde_json::Value) -> Readable {
    let text = |key: &str| now[key].as_str().map(str::to_string);
    Readable { folder: text("folder"), files: now["files"].as_u64().unwrap_or_default(), problem: text("problem") }
}

fn took_readable(ui: &mut Ui, now: Result<serde_json::Value, crabsim_catalogue::OperationError>) {
    match now {
        Ok(now) => ui.files.dialog = Some(Dialog::Readable(Some(readable(&now)))),
        Err(error) => said(ui, "The readable folder can't be used", crate::status::capitalised(&error.message), true, Some(Target::ReadableFolder)),
    }
}

/// Has each save written to `folder` too, over what lies there only if `over`.
fn write_readable(ui: &mut Ui, folder: PathBuf, over: bool) {
    let input = json!({ "folder": folder.to_string_lossy(), "replace": over });
    away_on(ui, format!("Writing the files to {}", name_of(&folder)), move |catalogue| catalogue.call("set_readable_folder", input), move |ui, _, now| match now {
        Err(error) if error.kind == ErrorKind::AlreadyExists => {
            // Its last words are for an agent.
            let why = error.message.split(": choose an empty folder").next().unwrap_or_default().to_string();
            ui.files.dialog = Some(Dialog::InTheWay { folder, why });
        }
        now => took_readable(ui, now),
    });
}

fn make_smaller(ui: &mut Ui, runs: Vec<String>, history: bool) {
    let input = json!({ "runs": runs, "history": history });
    away_on(ui, "Making the file smaller".to_string(), move |catalogue| catalogue.call("make_smaller", input), |ui, _, done| {
        (ui.history, ui.runs_read) = (None, None);
        match done {
            Ok(done) => {
                let bytes = |key: &str| bytes_words(done[key].as_u64().unwrap_or_default());
                said(ui, "The file is smaller", format!("It took {} and takes {} now.", bytes("bytes_before"), bytes("bytes")), false, None);
            }
            Err(error) => said(ui, "Nothing was deleted", crate::status::capitalised(&error.message), true, None),
        }
    });
}

/// Says yes to these texts and, by its hash, the code.
fn allow(ui: &mut Ui, texts: Vec<String>, code: Option<String>) {
    let for_agents = !texts.is_empty();
    away_on(ui, "Allowing it".to_string(), move |catalogue| (Unseen::allow(catalogue, &texts, code.as_deref()), Unseen::read(catalogue)), move |ui, _, (allowed, now)| {
        ui.files.unseen = now.unwrap_or_default();
        if ui.files.unseen.is_empty() {
            ui.files.dialog = None;
        }
        match allowed {
            Err(why) => said(ui, "Nothing was allowed", why, true, None),
            // An agent gets them as its conversation starts.
            Ok(_) if for_agents && ui.workspace.chat().is_some() => {
                let new = ui.workspace.chat().is_some_and(|chat| chat.conversation().can_switch()) && ui.workspace.new_conversation().is_ok();
                ui.key_note = Some(if new { "Allowed. The chat began a new conversation, in which the agent has them" } else { "Allowed. The agent gets them with the next new conversation" }.to_string());
            }
            Ok(_) => ui.key_note = Some("Allowed".to_string()),
        }
    });
}

// ---------- The start screen ----------

/// The keys that work everywhere but in a dialog.
pub(super) fn keys(ctx: &egui::Context) -> Option<Ask> {
    let pressed = |key| ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, key));
    [(egui::Key::S, Ask::Save), (egui::Key::O, Ask::Open), (egui::Key::N, Ask::New)].into_iter().find_map(|(key, ask)| pressed(key).then_some(ask))
}

const START_WIDTH: f32 = 560.0;

/// The window while no project is open: what can be opened, and what is being opened.
pub(super) fn start_screen(ctx: &egui::Context, root: &mut egui::Ui, ui: &mut Ui) {
    let mut asked = if a_dialog_is_open(ctx, ui) { None } else { keys(ctx).filter(|ask| *ask != Ask::Save) };
    egui::CentralPanel::default().frame(egui::Frame::new().fill(c32(pal().window))).show(root, |panel| {
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(panel, |all| {
            all.vertical_centered(|all| {
                all.add_space((all.ctx().content_rect().height() * 0.12).min(120.0));
                let (wordmark, aspect) = logo_texture(ctx, theme_in_use(), Logo::Bar);
                all.add(egui::Image::new(&wordmark).fit_to_exact_size(egui::vec2(44.0 * aspect, 44.0)).alt_text("crabsim"));
                all.add_space(24.0);
                all.allocate_ui_with_layout(egui::vec2(START_WIDTH, 0.0), egui::Layout::top_down(egui::Align::Min), |column| {
                    column.set_width(START_WIDTH);
                    start_column(column, ui, &mut asked);
                });
                all.add_space(24.0);
            });
        });
    });
    if let Some(asked) = asked {
        does(ui, asked);
    }
}

fn start_column(column: &mut egui::Ui, ui: &Ui, asked: &mut Option<Ask>) {
    if let Some(banner) = ui.workspace.banner() {
        prose_in(column, banner, c32(pal().problem));
        column.add_space(12.0);
    }
    if let Some(error) = ui.view.error() {
        prose_in(column, error, c32(pal().problem));
        column.add_space(12.0);
    }
    let doing = ui.files.doing.as_ref().map(|(doing, _)| doing.clone());
    column.add_enabled_ui(doing.is_none(), |column| {
        column.horizontal(|row| {
            let width = (START_WIDTH - 2.0 * row.spacing().item_spacing.x) / 3.0;
            let large = |words: &str| egui::Button::new(egui::RichText::new(words).strong()).min_size(egui::vec2(width, 40.0));
            if row.add(large("New\u{2026}")).on_hover_text("Make a crabsim file for a new project (Ctrl N)").clicked() {
                *asked = Some(Ask::New);
            }
            if row.add(large("Open\u{2026}")).on_hover_text("Open a crabsim file (Ctrl O)").clicked() {
                *asked = Some(Ask::Open);
            }
            if row.add(large("Open a models folder\u{2026}")).on_hover_text("Make a crabsim file of the models in a folder, which stays as it is").clicked() {
                *asked = Some(Ask::FromFolder(None));
            }
        });
    });
    column.add_space(6.0);
    // The same room whether something is going on or not, so nothing jumps.
    column.allocate_ui(egui::vec2(START_WIDTH, 28.0), |line| {
        line.set_min_height(28.0);
        if let Some(doing) = &doing {
            line.horizontal(|row| {
                spinner(row);
                row.label(format!("{doing}\u{2026}"));
            });
        }
    });
    column.add_space(6.0);
    column.separator();
    column.add_space(6.0);
    if ui.files.recent.is_empty() {
        column.label(egui::RichText::new("New to crabsim?").strong());
        prose(column, "Open the demo, a small line that is ready to run. It is saved as crabsim demo in your Documents.");
        if column.add_enabled(doing.is_none(), egui::Button::new("Open the demo")).clicked() {
            *asked = Some(Ask::Demo);
        }
    } else {
        column.label(egui::RichText::new("Opened before").strong());
        for recent in &ui.files.recent {
            if let Some(ask) = recent_row(column, recent, doing.is_none()) {
                *asked = Some(ask);
            }
        }
    }
    if let Some(folder) = &ui.files.old_folder {
        column.add_space(14.0);
        column.label(egui::RichText::new("Your models folder").strong());
        prose(column, &format!("Your models are in the folder {}. crabsim keeps a project in one file now: make one of them. The folder stays as it is.", plain(folder)));
        if column.add_enabled(doing.is_none(), egui::Button::new("Make a crabsim file of it\u{2026}")).clicked() {
            *asked = Some(Ask::FromFolder(Some(folder.clone())));
        }
    }
}

/// A file opened before: its name, where it is, and taking it off the list.
fn recent_row(column: &mut egui::Ui, recent: &Recent, enabled: bool) -> Option<Ask> {
    let mut asked = None;
    column.horizontal(|row| {
        let width = row.available_width() - 34.0;
        let (rect, response) = row.allocate_exact_size(egui::vec2(width, 44.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
        let name = name_of(&recent.file);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &name));
        let palette = pal();
        if enabled && response.hovered() {
            row.painter().rect_filled(rect, 4.0, c32(palette.hover));
        }
        let ink = |colour| if enabled { c32(colour) } else { c32(palette.muted) };
        let (left, font) = (rect.left() + 10.0, egui::FontId::proportional(theme::TEXT_SIZE));
        let line = |text: &str, colour| {
            let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font.clone(), colour);
            job.wrap = egui::text::TextWrapping::truncate_at_width(width - 20.0);
            row.painter().layout_job(job)
        };
        let folder = recent.file.parent().map(plain).unwrap_or_default();
        let (first, second) = (line(&name, ink(palette.text)), line(&folder, c32(palette.muted)));
        row.painter().galley(egui::pos2(left, rect.top() + 3.0), first, ink(palette.text));
        row.painter().galley(egui::pos2(left, rect.top() + 23.0), second, c32(palette.muted));
        if response.on_hover_text(plain(&recent.file)).clicked() {
            asked = Some(Ask::OpenFile(recent.file.clone()));
        }
        if row.add(egui::Button::new("\u{d7}").frame(false)).on_hover_text("Take it off this list. The file stays where it is").clicked() {
            asked = Some(Ask::Forget(recent.file.clone()));
        }
    });
    asked
}

// ---------- The bar and the notices ----------

/// The File menu in the top bar, and Save while something waits.
pub(super) fn menu(row: &mut egui::Ui, files: &Files, workspace: &Workspace, asked: &mut Option<Ask>) {
    let file = workspace.crabsim_file();
    let looking = workspace.looking().is_some();
    let button = row.add(egui::Button::new("File  \u{25be}").min_size(egui::vec2(0.0, 30.0)));
    let button = button.on_hover_text(file.map_or_else(|| "New, open and more".to_string(), plain));
    egui::Popup::menu(&button).show(|list| {
        list.set_min_width(260.0);
        let mut entry = |list: &mut egui::Ui, words: &str, key: &str, hint: &str, enabled: bool, ask: Ask| {
            let entry = list.add_enabled(enabled, egui::Button::new(words).shortcut_text(key));
            if entry.on_hover_text(hint).clicked() {
                *asked = Some(ask);
            }
        };
        entry(list, "New\u{2026}", "Ctrl N", "A new crabsim file, in a window of its own", true, Ask::New);
        entry(list, "Open\u{2026}", "Ctrl O", "Another crabsim file, in a window of its own", true, Ask::Open);
        let others: Vec<&Recent> = files.recent.iter().filter(|recent| Some(recent.file.as_path()) != file).collect();
        if !others.is_empty() {
            list.menu_button("Open recent", |list| {
                for recent in others {
                    entry(list, &name_of(&recent.file), "", &plain(&recent.file), true, Ask::OpenFile(recent.file.clone()));
                }
            });
        }
        entry(list, "Open a models folder\u{2026}", "", "Make a crabsim file of the models in a folder, which stays as it is", true, Ask::FromFolder(None));
        list.separator();
        if file.is_none() {
            let folder = workspace.models_folder().map(Path::to_path_buf);
            entry(list, "Make a crabsim file of this folder\u{2026}", "", "The models, their results and their history in one file. The folder stays as it is", folder.is_some(), Ask::FromFolder(folder));
            return;
        }
        let waits = files.saving.unsaved.is_some();
        entry(list, "Save", "Ctrl S", "Everything that waits to be saved", waits && !looking, Ask::Save);
        let mut automatically = files.saving.automatic;
        let hint = "On, every change is saved as it is made. Off, changes and runs wait until you save, and closing the file asks. It counts for every crabsim file";
        if list.add_enabled(!looking, egui::Checkbox::new(&mut automatically, "Save automatically")).on_hover_text(hint).changed() {
            entry_asked(list, asked, Ask::Automatically(automatically));
        }
        let mut entry = |list: &mut egui::Ui, words: &str, hint: &str, enabled: bool, ask: Ask| {
            if list.add_enabled(enabled, egui::Button::new(words)).on_hover_text(hint).clicked() {
                *asked = Some(ask);
            }
        };
        if looking {
            entry(list, "Work on a copy\u{2026}", "A file of your own, which this window goes on with", true, Ask::WorkOnCopy);
        } else {
            entry(list, "Save a copy\u{2026}", "The whole file under another name. You go on working on this one", true, Ask::SaveCopy);
        }
        entry(list, "Share a copy\u{2026}", "For someone else: without the undo history, with the results you pick", true, Ask::Share);
        list.separator();
        entry(list, "Size\u{2026}", "What takes the room in the file, and giving some back", true, Ask::Size);
        entry(list, "Readable folder\u{2026}", "Have each save written to a folder as plain files too, such as for Git", !looking, Ask::Readable);
        if !files.unseen.is_empty() {
            entry(list, "What this file brings\u{2026}", &format!("It brings {} that you haven't allowed yet", files.unseen.words()), true, Ask::Unseen);
        }
    });
    if let Some(unsaved) = files.saving.unsaved.as_ref().filter(|_| !looking) {
        let save = egui::Button::new(egui::RichText::new("Save").strong().color(c32(pal().note))).min_size(egui::vec2(0.0, 30.0));
        if row.add(save).on_hover_text(format!("Not saved yet: {} (Ctrl S)", unsaved.count())).clicked() {
            *asked = Some(Ask::Save);
        }
    }
}

fn entry_asked(list: &egui::Ui, asked: &mut Option<Ask>, ask: Ask) {
    *asked = Some(ask);
    list.close();
}

/// A word under the bar about the file: that it is only looked at, what goes on with it, what it
/// asks for.
pub(super) struct Notices {
    looking: Option<String>,
    doing: Option<String>,
    unseen: Option<String>,
    kept: Vec<String>,
}

/// How long something goes on before the window says so.
const SAID_AFTER: Duration = Duration::from_millis(250);

impl Notices {
    pub(super) fn of(ctx: &egui::Context, ui: &Ui) -> Notices {
        let looking = ui.workspace.looking().map(|looking| format!("You only look at {}: {looking}. Runs work here, but aren't kept, and nothing can be changed.", ui.workspace.crabsim_file().map(name_of).unwrap_or_default()));
        let doing = ui.files.doing.as_ref().filter(|_| !waits_in_a_dialog(ui)).and_then(|(doing, since)| {
            let Some(left) = SAID_AFTER.checked_sub(since.elapsed()).filter(|left| !left.is_zero()) else { return Some(format!("{doing}\u{2026}")) };
            ctx.request_repaint_after(left);
            None
        });
        let unseen = (!ui.files.unseen.is_empty() && !ui.files.unseen_later).then(|| ui.files.unseen.words());
        let kept = ui.workspace.kept_read();
        let kept = if kept == ui.files.kept_told { Vec::new() } else { kept };
        Notices { looking, doing, unseen, kept }
    }

    pub(super) fn any(&self) -> bool {
        self.looking.is_some() || self.doing.is_some() || self.unseen.is_some() || !self.kept.is_empty()
    }

    /// Draws them, and answers what was asked.
    pub(super) fn show(&self, panel: &mut egui::Ui, files: &mut Files) -> Option<Ask> {
        let mut asked = None;
        let words = |row: &mut egui::Ui, words: &str| row.colored_label(c32(pal().notice_text), words);
        if let Some(looking) = &self.looking {
            notice(panel, pal().notices.folder, |row| {
                row.horizontal_wrapped(|row| {
                    words(row, looking);
                    if row.button("Work on a copy\u{2026}").on_hover_text("A file of your own, which this window goes on with").clicked() {
                        asked = Some(Ask::WorkOnCopy);
                    }
                });
            });
        }
        if let Some(unseen) = &self.unseen {
            notice(panel, pal().notices.rust, |row| {
                row.horizontal_wrapped(|row| {
                    words(row, &format!("This file brings {unseen}, and may come from someone else. Nothing of it is used before you allow it."));
                    if row.button("Look at it\u{2026}").clicked() {
                        asked = Some(Ask::Unseen);
                    }
                    if row.button("Not now").on_hover_text("The File menu has it").clicked() {
                        files.unseen_later = true;
                    }
                });
            });
        }
        if !self.kept.is_empty() {
            notice(panel, pal().notices.changed, |row| {
                row.horizontal_wrapped(|row| {
                    let (what, why) = (self.kept.join(", "), if files.unseen.code.is_some() { "since you haven't allowed its code to use the files beside it" } else { "since it isn't beside this file" });
                    words(row, &format!("The run read {what} as this crabsim file kept it, {why}."));
                    if row.button("Hide").clicked() {
                        files.kept_told.clone_from(&self.kept);
                    }
                });
            });
        }
        if let Some(doing) = &self.doing {
            notice(panel, pal().notices.changed, |row| {
                row.horizontal(|row| {
                    spinner(row);
                    words(row, doing);
                });
            });
        }
        asked
    }
}

/// Whether the open dialog says itself what goes on.
fn waits_in_a_dialog(ui: &Ui) -> bool {
    matches!(ui.library_dialog, Some(super::LibraryDialog::Installed { .. } | super::LibraryDialog::Import { .. } | super::LibraryDialog::Export { .. })) || matches!(ui.files.dialog, Some(Dialog::Share { size: None, .. } | Dialog::Size { size: None, .. } | Dialog::Readable(None)))
}

// ---------- The dialogs ----------

const DIALOG_WIDTH: f32 = 480.0;

/// What a dialog asks for once it closes.
enum Then {
    Nothing,
    Place(Target),
    Chose(Target, PathBuf),
    Open(PathBuf),
    Folder(PathBuf),
    Keep,
    Discard,
    SaveAndClose,
    DiscardAndClose,
    SaveFirst,
    Smaller { runs: Vec<String>, history: bool },
    ReadableOff,
    WriteOver(PathBuf),
    CopyCsv,
    Allow { texts: Vec<String>, code: Option<String> },
}

/// Draws the open dialog about files, and does what it is answered.
pub(super) fn dialogs(ctx: &egui::Context, ui: &mut Ui, session: &Session) {
    let Some(mut dialog) = ui.files.dialog.take() else { return };
    let mut then = None;
    let waiting = ui.files.busy();
    // The Unseen dialog is wider, for the texts in it.
    let width = if matches!(dialog, Dialog::Unseen) { (ctx.content_rect().width() - 80.0).min(760.0) } else { DIALOG_WIDTH };
    let modal = egui::Modal::new(egui::Id::new("crabsim file")).show(ctx, |modal| {
        modal.set_width(width);
        draw(modal, &mut dialog, &*ui, waiting, &mut then);
    });
    let closes = modal.should_close();
    match then {
        None if closes => {}
        None => ui.files.dialog = Some(dialog),
        Some(then) => act(ui, session, then, dialog),
    }
}

/// Does what a dialog was answered, which is closed but for those that go on.
fn act(ui: &mut Ui, session: &Session, then: Then, dialog: Dialog) {
    match then {
        Then::Nothing => {}
        Then::Place(target) => ask_place(ui, target),
        Then::Chose(target, path) => chose(ui, session, target, path),
        Then::Open(file) => open(ui, file),
        Then::Folder(folder) => open_folder(ui, &folder.to_string_lossy()),
        Then::Keep => save(ui, |_| ()),
        Then::Discard => discard(ui, |ui| {
            // What the canvas shows was thrown away with it, such as a model that was new.
            if ui.workspace.opened().is_some_and(|open| !ui.workspace.models().iter().any(|entry| entry.path == open)) {
                ui.opens_next = ui.workspace.models().first().map(|entry| entry.path.clone());
            }
        }),
        Then::SaveAndClose => save(ui, close),
        Then::DiscardAndClose => discard(ui, close),
        Then::SaveFirst => {
            ui.files.dialog = Some(dialog);
            save(ui, |ui| {
                if let Some(Dialog::Size { size, .. }) = &mut ui.files.dialog {
                    *size = None;
                    read_size(ui);
                }
            });
        }
        Then::Smaller { runs, history } => make_smaller(ui, runs, history),
        Then::ReadableOff => away_on(ui, "Turning it off".to_string(), |catalogue| catalogue.call("set_readable_folder", json!({})), |ui, _, now| took_readable(ui, now)),
        Then::WriteOver(folder) => write_readable(ui, folder, true),
        Then::CopyCsv => {
            let Dialog::Made { made, folder, .. } = dialog else { return };
            let (from, files, to) = (folder.clone(), made.csv_files.clone(), made.file.parent().map(Path::to_path_buf).unwrap_or_default());
            away(ui, "Copying the CSV files".to_string(), move || project_file::copy_beside(&from, &files, &to), move |ui, _, copied| {
                ui.files.dialog = Some(Dialog::Made { made, folder, copied: Some(copied) });
            });
        }
        Then::Allow { texts, code } => {
            ui.files.dialog = Some(dialog);
            allow(ui, texts, code);
        }
    }
}

fn draw(modal: &mut egui::Ui, dialog: &mut Dialog, ui: &Ui, waiting: bool, then: &mut Option<Then>) {
    match dialog {
        Dialog::Path { target, pick, typed } => path_dialog(modal, target, pick, typed, then),
        Dialog::Said { heading, words, refused, again, folder } => {
            modal.heading(heading.as_str());
            prose_in(modal, words, c32(if *refused { pal().problem } else { pal().text }));
            modal.add_space(8.0);
            let answered = match (&again, &folder) {
                (Some(_), _) => answers(modal, &["Choose another place\u{2026}", "Cancel"]),
                (None, Some(_)) => answers(modal, &["OK", "Open its folder"]),
                (None, None) => answers(modal, &["OK"]),
            };
            *then = answered.map(|answer| match (answer, again.take(), folder.take()) {
                (0, Some(target), _) => Then::Place(target),
                (1, None, Some(folder)) => Then::Folder(folder),
                _ => Then::Nothing,
            });
        }
        Dialog::CantOpen(why) => cant_open(modal, why, then),
        Dialog::LeftUnsaved(unsaved) => {
            modal.heading("Keep what was never saved?");
            prose(modal, &format!("This file holds {} that nobody saved, from when crabsim ended without asking or the file was copied while someone worked on it.", unsaved.count()));
            modal.add_space(8.0);
            *then = answers(modal, &["Keep", "Throw away"]).map(|answer| if answer == 0 { Then::Keep } else { Then::Discard });
        }
        Dialog::Closing(unsaved) => {
            modal.heading(format!("Save {} before closing?", ui.workspace.crabsim_file().map(name_of).unwrap_or_default()));
            prose(modal, &format!("Not saved yet: {}. \u{201c}Don't save\u{201d} throws that away.", unsaved.count()));
            modal.add_space(8.0);
            *then = answers(modal, &["Save", "Don't save", "Cancel"]).map(|answer| match answer {
                0 => Then::SaveAndClose,
                1 => Then::DiscardAndClose,
                _ => Then::Nothing,
            });
        }
        Dialog::Share { size, ticked } => share_dialog(modal, size.as_ref(), ticked, then),
        Dialog::Size { size, old, history } => size_dialog(modal, size.as_ref(), (old, history), ui, waiting, then),
        Dialog::Readable(now) => readable_dialog(modal, now.as_ref(), then),
        Dialog::InTheWay { folder, why } => {
            modal.heading("Write over what is there?");
            prose(modal, &format!("{why}. Each save would write over it."));
            modal.add_space(8.0);
            *then = answers(modal, &["Choose another folder\u{2026}", "Write over it", "Cancel"]).map(|answer| match answer {
                0 => Then::Place(Target::ReadableFolder),
                1 => Then::WriteOver(folder.clone()),
                _ => Then::Nothing,
            });
        }
        Dialog::FromFolder { folder, models } => folder_dialog(modal, folder, models, then),
        Dialog::Made { made, copied, .. } => made_dialog(modal, made, copied.as_ref(), waiting, then),
        Dialog::Unseen => unseen_dialog(modal, &ui.files.unseen, waiting, then),
    }
}

fn path_dialog(modal: &mut egui::Ui, target: &Target, pick: &Pick, typed: &mut String, then: &mut Option<Then>) {
    modal.heading(pick.title.as_str());
    modal.label(match pick.kind {
        PickKind::Folder => "The folder's path.",
        PickKind::Open => "The file's path, ending in .crabsim.",
        PickKind::Save => "The new file's path. It ends in .crabsim.",
    });
    let field = modal.add(egui::TextEdit::singleline(typed).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
    let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
    if !entered && modal.memory(|memory| memory.focused().is_none()) {
        field.request_focus();
    }
    modal.add_space(8.0);
    let path = project_file::typed_path(typed);
    let yes = match pick.kind {
        PickKind::Save => "Write it",
        PickKind::Open | PickKind::Folder => "Open",
    };
    modal.horizontal(|row| {
        if (row.add_enabled(path.is_some(), egui::Button::new(yes)).clicked() || entered)
            && let Some(path) = path
        {
            *then = Some(Then::Chose(target.clone(), path));
        }
        if row.button("Cancel").clicked() {
            *then = Some(Then::Nothing);
        }
    });
}

fn cant_open(modal: &mut egui::Ui, why: &CantOpen, then: &mut Option<Then>) {
    modal.heading(format!("{} can't be opened", name_of(&why.file)));
    prose_in(modal, &why.why, c32(pal().problem));
    if let Some(newer) = &why.newer {
        modal.horizontal_wrapped(|row| {
            row.label("Get the newer crabsim from");
            row.hyperlink(newer);
        });
    }
    if !why.copies.is_empty() {
        modal.add_space(6.0);
        prose(modal, "crabsim kept copies of its models, code, libraries and layouts, without the results. Choose one to save it as a new file and open that:");
        let now = SystemTime::now();
        for copy in &why.copies {
            if modal.button(format!("The copy from {}", project_file::ago(copy.made, now))).clicked() {
                *then = Some(Then::Place(Target::Rescue { copy: copy.path.clone(), of: why.file.clone() }));
            }
        }
    }
    modal.add_space(8.0);
    if modal.button("Close").clicked() {
        *then = Some(Then::Nothing);
    }
}

fn measuring(modal: &mut egui::Ui, then: &mut Option<Then>) {
    modal.horizontal(|row| {
        spinner(row);
        row.label("Measuring the file\u{2026}");
    });
    modal.add_space(8.0);
    if modal.button("Cancel").clicked() {
        *then = Some(Then::Nothing);
    }
}

fn share_dialog(modal: &mut egui::Ui, size: Option<&Size>, ticked: &mut [bool], then: &mut Option<Then>) {
    modal.heading("Share a copy");
    prose(modal, "A file for someone else, with the models and everything they need. It leaves out the undo history. This file stays as it is.");
    modal.add_space(4.0);
    let Some(size) = size else { return measuring(modal, then) };
    if !ticked.is_empty() {
        modal.horizontal(|row| {
            row.label(egui::RichText::new("Results to send along").strong());
            if row.small_button("All").clicked() {
                ticked.fill(true);
            }
            if row.small_button("None").clicked() {
                ticked.fill(false);
            }
        });
        egui::ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show(modal, |list| {
            for (run, ticked) in size.ended().zip(ticked.iter_mut()) {
                list.horizontal(|row| {
                    let latest = if run.latest_check { ", latest check" } else { "" };
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                        row.add_space(10.0);
                        row.weak(bytes_words(run.bytes));
                        row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                            let words = egui::RichText::new(format!("{}  {}{latest}", run.run, run.about));
                            row.add(egui::Checkbox::new(ticked, words));
                        });
                    });
                });
            }
        });
    }
    if !size.readable_code.is_empty() {
        modal.add_space(4.0);
        prose_in(modal, &format!("Whoever gets it can read the source of this code: {}.", size.readable_code.join(", ")), c32(pal().note));
    }
    modal.add_space(4.0);
    modal.label(format!("The copy takes about {}.", bytes_words(size.shared(ticked))));
    modal.add_space(8.0);
    modal.horizontal(|row| {
        if row.add(egui::Button::new("Choose where it goes\u{2026}").selected(true)).clicked() {
            let runs = size.ended().zip(ticked.iter()).filter(|(_, ticked)| **ticked).map(|(run, _)| run.run.clone()).collect();
            *then = Some(Then::Place(Target::Share(runs)));
        }
        if row.button("Cancel").clicked() {
            *then = Some(Then::Nothing);
        }
    });
}

fn size_dialog(modal: &mut egui::Ui, size: Option<&Size>, (old, history): (&mut bool, &mut bool), ui: &Ui, waiting: bool, then: &mut Option<Then>) {
    modal.heading("Size");
    let Some(size) = size else { return measuring(modal, then) };
    modal.label(format!("{} takes {}.", ui.workspace.crabsim_file().map(name_of).unwrap_or_default(), bytes_words(size.bytes)));
    modal.add_space(4.0);
    let largest = size.parts.iter().map(|(.., bytes)| *bytes).max().unwrap_or(1).max(1);
    egui::Grid::new("parts of the file").num_columns(3).spacing(egui::vec2(12.0, 6.0)).show(modal, |grid| {
        for (name, what, bytes) in &size.parts {
            grid.label(*name).on_hover_text(*what);
            let (rect, bar) = grid.allocate_exact_size(egui::vec2(220.0, 12.0), egui::Sense::hover());
            bar.on_hover_text(*what);
            grid.painter().rect_filled(rect, 2.0, c32(pal().window));
            let share = (*bytes as f32 / largest as f32).max(0.01);
            grid.painter().rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * share, rect.height())), 2.0, c32(pal().accent));
            grid.label(bytes_words(*bytes));
            grid.end_row();
        }
    });
    if ui.workspace.looking().is_some() {
        modal.add_space(8.0);
        if modal.button("Close").clicked() {
            *then = Some(Then::Nothing);
        }
        return;
    }
    modal.add_space(8.0);
    modal.label(egui::RichText::new("Make it smaller").strong());
    let runs: Vec<_> = size.old().collect();
    let their_bytes: u64 = runs.iter().map(|run| run.bytes).sum();
    let unsaved = ui.files.unsaved();
    modal.add_enabled_ui(unsaved.is_none(), |modal| {
        let words = match runs.len() {
            0 => "No old runs to delete".to_string(),
            count => format!("Delete {count} old run{} ({})", plural(count), bytes_words(their_bytes)),
        };
        let names = runs.iter().map(|run| format!("{}  {}", run.run, run.about)).collect::<Vec<_>>().join("\n");
        let hint = if names.is_empty() { "Old are runs that nobody named and that are no scenario's latest check".to_string() } else { format!("Runs that nobody named and that are no scenario's latest check:\n{names}") };
        modal.add_enabled(!runs.is_empty(), egui::Checkbox::new(old, words)).on_hover_text(hint);
        modal.add_enabled(size.history > 0, egui::Checkbox::new(history, format!("Delete the undo history ({})", bytes_words(size.history)))).on_hover_text("No change made until now can be undone any more");
    });
    let deletes = *old || *history;
    if let Some(unsaved) = unsaved {
        prose_in(modal, &format!("Not saved yet: {}. Save that first.", unsaved.count()), c32(pal().note));
    } else if deletes {
        prose_in(modal, "What is deleted is gone for good.", c32(pal().note));
    }
    modal.add_space(8.0);
    modal.horizontal(|row| {
        if unsaved.is_some() {
            if row.add_enabled(!waiting, egui::Button::new("Save")).clicked() {
                *then = Some(Then::SaveFirst);
            }
        } else {
            let words = if deletes { "Delete and make smaller" } else { "Make smaller" };
            if row.add_enabled(!waiting && (deletes || size.free > 0), egui::Button::new(words)).on_disabled_hover_text("Tick what may be deleted first").clicked() {
                let runs = if *old { runs.iter().map(|run| run.run.clone()).collect() } else { Vec::new() };
                *then = Some(Then::Smaller { runs, history: *history });
            }
        }
        if row.button("Close").clicked() {
            *then = Some(Then::Nothing);
        }
    });
}

fn readable_dialog(modal: &mut egui::Ui, now: Option<&Readable>, then: &mut Option<Then>) {
    modal.heading("Readable folder");
    prose(modal, "Each save can write the models, code, libraries and layouts to a folder as plain files too, so that Git shows what changed. Results and history stay out of it. crabsim writes over those files and never reads them back.");
    let Some(now) = now else {
        modal.horizontal(|row| {
            spinner(row);
        });
        return;
    };
    modal.add_space(4.0);
    match &now.folder {
        None => modal.label("It is off for this file."),
        Some(folder) => prose(modal, &format!("Each save is written to `{folder}`, {} file{} so far.", now.files, plural(now.files as usize))),
    };
    if let Some(problem) = &now.problem {
        prose_in(modal, &format!("The last save isn't all there: {problem}"), c32(pal().problem));
    }
    modal.add_space(8.0);
    modal.horizontal(|row| {
        let words = if now.folder.is_some() { "Choose another folder\u{2026}" } else { "Choose a folder\u{2026}" };
        if row.button(words).clicked() {
            *then = Some(Then::Place(Target::ReadableFolder));
        }
        if let Some(folder) = &now.folder {
            if row.button("Open it").clicked() {
                *then = Some(Then::Folder(folder.into()));
            }
            if row.button("Turn it off").on_hover_text("What is there stays there").clicked() {
                *then = Some(Then::ReadableOff);
            }
        }
        if row.button("Close").clicked() {
            *then = Some(Then::Nothing);
        }
    });
}

fn folder_dialog(modal: &mut egui::Ui, folder: &Path, models: &mut [(String, bool)], then: &mut Option<Then>) {
    modal.heading("Make a crabsim file of a folder");
    prose(modal, &format!("Tick the models to take from {}. Their code, libraries, layouts, results and history come along. The folder stays as it is.", plain(folder)));
    modal.horizontal(|row| {
        if row.small_button("All").clicked() {
            models.iter_mut().for_each(|(_, ticked)| *ticked = true);
        }
        if row.small_button("None").clicked() {
            models.iter_mut().for_each(|(_, ticked)| *ticked = false);
        }
    });
    egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(modal, |list| {
        for (model, ticked) in models.iter_mut() {
            list.checkbox(ticked, model.as_str());
        }
    });
    modal.add_space(8.0);
    let chosen: Vec<String> = models.iter().filter(|(_, ticked)| *ticked).map(|(model, _)| model.clone()).collect();
    modal.horizontal(|row| {
        let button = row.add_enabled(!chosen.is_empty(), egui::Button::new("Choose where it goes\u{2026}").selected(!chosen.is_empty()));
        if button.on_disabled_hover_text("Tick a model first").clicked() {
            *then = Some(Then::Place(Target::FromFolder { folder: folder.to_path_buf(), models: chosen }));
        }
        if row.button("Cancel").clicked() {
            *then = Some(Then::Nothing);
        }
    });
}

/// How many files a list names before it only counts them.
const NAMED: usize = 8;

fn made_dialog(modal: &mut egui::Ui, made: &FromFolder, copied: Option<&Result<usize, String>>, waiting: bool, then: &mut Option<Then>) {
    let list = |files: &[String]| {
        let named = files.iter().take(NAMED).cloned().collect::<Vec<_>>().join(", ");
        if files.len() > NAMED { format!("{named} and {} more", files.len() - NAMED) } else { named }
    };
    modal.heading(format!("{} is made", name_of(&made.file)));
    let (models, runs) = (made.models.len(), made.runs);
    prose(modal, &format!("It holds {models} model{} and {runs} run{}, and takes {}. The folder is as it was.", plural(models), plural(runs), bytes_words(made.bytes)));
    if !made.csv_files.is_empty() {
        modal.add_space(4.0);
        prose(modal, &format!("Tables and code read CSV files from beside the crabsim file. These lie in the folder: {}.", list(&made.csv_files)));
        match copied {
            None => {
                if modal.add_enabled(!waiting, egui::Button::new("Copy them beside the file")).on_hover_text("Files that are there already stay as they are").clicked() {
                    *then = Some(Then::CopyCsv);
                }
            }
            Some(Ok(copied)) => drop(modal.colored_label(c32(pal().met), format!("{copied} copied beside it."))),
            Some(Err(why)) => drop(prose_in(modal, why, c32(pal().problem))),
        }
    }
    if !made.left.is_empty() {
        modal.add_space(4.0);
        prose(modal, &format!("Not a project's, so left in the folder alone: {}.", list(&made.left)));
    }
    for note in &made.notes {
        prose_in(modal, note, c32(pal().note));
    }
    modal.add_space(8.0);
    modal.horizontal(|row| {
        if row.add_enabled(!waiting, egui::Button::new("Open it").selected(true)).clicked() {
            *then = Some(Then::Open(made.file.clone()));
        }
        if row.button("Close").clicked() {
            *then = Some(Then::Nothing);
        }
    });
}

fn unseen_dialog(modal: &mut egui::Ui, unseen: &Unseen, waiting: bool, then: &mut Option<Then>) {
    modal.heading("What this file brings");
    prose(modal, "It may come from someone else. Agents in crabsim's chat would follow these texts as they follow yours, so read them first. This computer remembers what you allow, and asks again about what changes.");
    modal.add_space(4.0);
    let height = modal.ctx().content_rect().height() * 0.55;
    egui::ScrollArea::vertical().max_height(height).auto_shrink([false, true]).show(modal, |list| {
        for text in &unseen.texts {
            egui::Frame::group(list.style()).show(list, |card| {
                card.set_width(card.available_width());
                card.horizontal(|row| {
                    row.label(egui::RichText::new(&text.title).strong());
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                        if row.add_enabled(!waiting, egui::Button::new("Allow")).clicked() {
                            *then = Some(Then::Allow { texts: vec![text.hash.clone()], code: None });
                        }
                    });
                });
                if let Some(description) = &text.description {
                    prose(card, description);
                }
                for program in &text.starts {
                    prose_in(card, &format!("It starts this program on your computer: `{program}`"), c32(pal().problem));
                }
                for (file, says) in &text.files {
                    egui::CollapsingHeader::new(file).id_salt((&text.hash, file)).default_open(text.files.len() == 1).show(card, |inside| {
                        inside.add(egui::Label::new(egui::RichText::new(says).monospace()).wrap());
                    });
                }
            });
        }
        if let Some(code) = &unseen.code {
            egui::Frame::group(list.style()).show(list, |card| {
                card.set_width(card.available_width());
                card.horizontal(|row| {
                    row.label(egui::RichText::new("Code that uses CSV files").strong());
                    row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                        if row.add_enabled(!waiting, egui::Button::new("Allow")).clicked() {
                            *then = Some(Then::Allow { texts: Vec::new(), code: Some(code.hash.clone()) });
                        }
                    });
                });
                prose(card, &format!("Its runs would read and write CSV files in `{}` and the folders in it. Until you allow that they read what the crabsim file kept of them and write none. The code is in: {}.", code.folder, code.files.join(", ")));
            });
        }
    });
    modal.add_space(8.0);
    modal.horizontal(|row| {
        let count = unseen.texts.len() + usize::from(unseen.code.is_some());
        if count > 1 && row.add_enabled(!waiting, egui::Button::new("Allow all")).clicked() {
            let texts = unseen.texts.iter().map(|text| text.hash.clone()).collect();
            *then = Some(Then::Allow { texts, code: unseen.code.as_ref().map(|code| code.hash.clone()) });
        }
        if row.button("Close").clicked() {
            *then = Some(Then::Nothing);
        }
    });
}
