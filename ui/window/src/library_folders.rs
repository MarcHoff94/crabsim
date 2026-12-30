//! Library folders as the window shows them (ADR 0049, spec issue 478, F10): what the check for
//! newer versions found, which of it is offered to the open model, who locked a library, and which
//! folders can't be reached, in words. Plain Rust with no egui types; `window/library_windows.rs`
//! draws it and asks the catalogue, always away from the drawing thread, since a folder on a drive
//! that doesn't answer is waited for 10 seconds.

use crabsim_catalogue::{Catalogue, CheckLibrariesOutput, CheckedLibrary, FolderLibrary, Kin, LibraryFolderView, LibraryLock};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the window knows of the library folders and of the libraries the project uses.
#[derive(Default)]
pub struct LibraryFolders {
    /// What the last check found, or why it couldn't be made.
    checked: Option<Result<CheckLibrariesOutput, String>>,
    checking: Option<Checking>,
    /// Asked for once more while one was under way.
    again: bool,
    /// The user put off looking at what is offered, until the project is opened again.
    pub put_off: bool,
    /// The user's library folders, in their order. None until they are read.
    pub folders: Option<Result<Vec<String>, String>>,
    /// What lies in them and in crabsim, for the dialog that lists it, as last looked at.
    pub inside: Option<Result<Vec<LibraryFolderView>, String>>,
    /// Since when they are being looked into, and whether to look once more after that.
    looking: Option<Instant>,
    look_again: bool,
    /// The libraries the open model named when they were last looked for.
    named: BTreeSet<String>,
    /// The file an export goes to, and whether it is there, once that is known.
    pub file_there: Option<(String, Option<bool>)>,
    /// The library whose draft is to be published once more after the check, since someone
    /// published it meanwhile.
    pub publish_after: Option<String>,
}

struct Checking {
    cancelled: Arc<AtomicBool>,
    since: Instant,
}

impl Drop for LibraryFolders {
    /// The project closes, or the window: what the check would still find is of no use.
    fn drop(&mut self) {
        if let Some(checking) = &self.checking {
            checking.cancelled.store(true, Ordering::Relaxed);
        }
    }
}

/// A newer version of a library, for the open model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    pub library: String,
    /// The version the model uses.
    pub from: u32,
    pub to: u32,
}

impl LibraryFolders {
    /// Whether a check is due: none was made of this project yet, or the open model names a library,
    /// of those `named`, that it didn't when the last was.
    pub fn due<'a>(&mut self, named: impl Iterator<Item = &'a str>) -> bool {
        let new: Vec<String> = named.filter(|library| !self.named.contains(*library)).map(str::to_string).collect();
        let due = !new.is_empty() || self.checked.is_none() && self.checking.is_none();
        self.named.extend(new);
        due
    }

    /// Begins a check, giving what cancels it. None while one is under way, after which another is
    /// made.
    pub fn begin(&mut self) -> Option<Arc<AtomicBool>> {
        if self.checking.is_some() {
            self.again = true;
            return None;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.checking = Some(Checking { cancelled: cancelled.clone(), since: Instant::now() });
        Some(cancelled)
    }

    /// Takes in what a check found. Whether another was asked for meanwhile.
    pub fn came(&mut self, checked: Result<CheckLibrariesOutput, String>) -> bool {
        self.checking = None;
        self.checked = Some(checked);
        std::mem::take(&mut self.again)
    }

    /// How long the check under way has been going on.
    pub fn checking_for(&self) -> Option<Duration> {
        self.checking.as_ref().map(|checking| checking.since.elapsed())
    }

    /// Begins a look into the folders, unless one is under way, after which another is made.
    pub fn looks(&mut self) -> bool {
        self.look_again = self.looking.is_some();
        self.looking.get_or_insert_with(Instant::now);
        !self.look_again
    }

    /// Takes in what lies in the folders. Whether to look once more.
    pub fn looked(&mut self, inside: Result<Vec<LibraryFolderView>, String>) -> bool {
        self.looking = None;
        self.inside = Some(inside);
        std::mem::take(&mut self.look_again)
    }

    /// How long the look into the folders has been going on.
    pub fn looking_for(&self) -> Option<Duration> {
        self.looking.map(|since| since.elapsed())
    }

    fn found(&self) -> Option<&CheckLibrariesOutput> {
        self.checked.as_ref()?.as_ref().ok()
    }

    /// What the check says of `library`.
    pub fn library(&self, library: &str) -> Option<&CheckedLibrary> {
        self.found()?.libraries.iter().find(|checked| checked.library == library)
    }

    /// Who locked `library`, as last seen.
    pub fn lock(&self, library: &str) -> Option<&LibraryLock> {
        let used = self.library(library).and_then(|checked| checked.locked.as_ref());
        let listed = || self.inside.as_ref()?.as_ref().ok()?.iter().flat_map(|folder| &folder.libraries).find(|there| there.library == library && there.compared != Some(Kin::Another))?.locked.as_ref();
        used.or_else(listed)
    }

    /// The library folder `library` lies in, where its next version goes.
    pub fn lies_in(&self, library: &str) -> Option<&str> {
        self.library(library)?.folder.as_deref()
    }

    /// The newer versions to offer the open model: `used` gives the version it names of a library,
    /// and none is offered in the place of one of its `drafts`, which it would leave behind.
    pub fn offers(&self, used: impl Fn(&str) -> Option<u32>, drafts: &BTreeSet<String>) -> Vec<Offered> {
        if self.put_off {
            return Vec::new();
        }
        let offered = |checked: &CheckedLibrary| {
            let (from, to) = (used(&checked.library)?, checked.update?);
            (from < to && !checked.skipped && !drafts.contains(&checked.library)).then(|| Offered { library: checked.library.clone(), from, to })
        };
        self.found().into_iter().flat_map(|found| &found.libraries).filter_map(offered).collect()
    }

    /// The version of `library` that is there but not offered, as the user skipped it.
    pub fn skipped(&self, library: &str) -> Option<u32> {
        self.library(library).filter(|checked| checked.skipped)?.update
    }

    /// Skips the version of `library` found, or offers it again.
    pub fn skip(&mut self, library: &str, skip: bool) {
        self.change(library, |checked| checked.skipped = skip);
    }

    /// `library` was locked or unlocked, here.
    pub fn locked(&mut self, library: &str, lock: Option<LibraryLock>) {
        self.change(library, |checked| checked.locked.clone_from(&lock));
        for there in self.inside.iter_mut().flatten().flatten().flat_map(|folder| &mut folder.libraries).filter(|there| there.library == library && there.compared != Some(Kin::Another)) {
            // The mark is in one place, which looking again tells.
            if there.locked.is_some() || lock.is_none() {
                there.locked.clone_from(&lock);
            }
        }
    }

    fn change(&mut self, library: &str, change: impl FnOnce(&mut CheckedLibrary)) {
        if let Some(checked) = self.checked.iter_mut().flatten().flat_map(|found| &mut found.libraries).find(|checked| checked.library == library) {
            change(checked);
        }
    }

    /// The user's library folders, none while they aren't read or can't be.
    pub fn names(&self) -> &[String] {
        self.folders.as_ref().and_then(|folders| folders.as_deref().ok()).unwrap_or_default()
    }

    /// Why `folder` can't be reached, if it couldn't when last looked at.
    pub fn unreachable(&self, folder: &str) -> Option<&str> {
        let checked = self.found().and_then(|found| found.folders.iter().find(|there| there.folder == folder)).map(|there| there.problem.as_str());
        let listed = || self.inside.as_ref()?.as_ref().ok()?.iter().find(|there| there.folder == folder)?.problem.as_deref();
        checked.or_else(listed)
    }

    /// What the user should know of the folders and of the libraries the open model uses, for the
    /// Libraries panel: folders that can't be reached, versions that can't be used, and other
    /// libraries of the same name.
    pub fn notes(&self, used: impl Fn(&str) -> bool) -> Vec<String> {
        let mut notes = Vec::new();
        if let Some(Err(why)) = &self.checked {
            notes.push(format!("Newer versions can't be looked for: {why}"));
        }
        notes.extend(self.names().iter().filter_map(|folder| Some(unreachable_words(folder, self.unreachable(folder)?))));
        for checked in self.found().into_iter().flat_map(|found| &found.libraries).filter(|checked| used(&checked.library)) {
            let library = &checked.library;
            if let Some(problem) = &checked.problem {
                notes.push(format!("{library}: {problem}."));
            }
            notes.extend(checked.others.iter().map(|other| {
                let place = other.folder.as_deref().map_or_else(|| "is installed in crabsim".to_string(), |folder| format!("lies in {folder}"));
                match other.certain {
                    true => format!("Another library called {library} {place}. The two share only the name, so its versions aren't offered here."),
                    false => format!("A library called {library} {place}, and nothing tells whether it is the one used here, so its versions aren't offered."),
                }
            }));
        }
        notes
    }
}

/// Why `folder` gives nothing now, without the number the system adds to its reason.
pub fn unreachable_words(folder: &str, why: &str) -> String {
    let why = why.split(" (os error").next().unwrap_or(why);
    format!("{folder} can't be reached: {}.", why.trim_end_matches('.'))
}

/// Who locked a library, such as "locked by anna on PC-7, 2026-12-30".
pub fn lock_words(lock: &LibraryLock) -> String {
    let day = lock.at.get(..10).map_or_else(String::new, |day| format!(", {day}"));
    format!("locked by {} on {}{day}", lock.user, lock.computer)
}

/// A name to begin with for a library of one's own made from `library`, that none of `taken` has.
pub fn own_name_for(library: &str, taken: &BTreeSet<String>) -> String {
    let first = format!("my_{library}");
    if !taken.contains(&first) {
        return first;
    }
    (2..).map(|number| format!("{first}_{number}")).find(|name| !taken.contains(name)).expect("a number is free")
}

/// What can be done with a library lying in a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum There {
    /// Its newest version is installed here, so the list above has it.
    Installed,
    /// It can be fetched from the folder.
    New,
    /// It shares only the name with the one here, so crabsim can't have both.
    Another,
    /// Its file can't be read.
    Unread,
}

/// How a library in a folder stands to those `installed` here, each a name and a version.
pub fn there(library: &FolderLibrary, installed: impl Fn(&str, u32) -> bool) -> There {
    match (&library.problem, library.compared, library.versions.last()) {
        (Some(_), ..) | (.., None) => There::Unread,
        (_, Some(Kin::Another), _) => There::Another,
        (.., Some(newest)) if installed(&library.library, *newest) => There::Installed,
        _ => There::New,
    }
}

/// What was put into a library folder, from `put_in_library_folder`'s answer.
pub fn put_words(put: &Value) -> String {
    let (library, folder) = (put["library"].as_str().unwrap_or_default(), put["folder"].as_str().unwrap_or_default());
    let versions: Vec<String> = put["versions"].as_array().into_iter().flatten().map(|version| format!("v{version}")).collect();
    match versions.as_slice() {
        [] => format!("{library} lies in {folder} already, and each version you publish goes there too"),
        [one] => format!("{library} {one} lies in {folder} now, and each version you publish goes there too"),
        [most @ .., last] => format!("{library} {} and {last} lie in {folder} now, and each version you publish goes there too", most.join(", ")),
    }
}

/// The user's library folders by name, without looking into them.
pub fn names(catalogue: &Catalogue) -> Result<Vec<String>, String> {
    let read = catalogue.call("get_library_folders", json!({ "look": false })).map_err(|error| error.message)?;
    Ok(listed(&read["folders"], |folder| (folder["own"] != true).then(|| folder["folder"].as_str()).flatten()))
}

/// Puts `folder` on the user's list, or takes it off, giving the list after.
pub fn change_list(catalogue: &Catalogue, operation: &str, folder: &str) -> Result<Vec<String>, String> {
    let read = catalogue.call(operation, json!({ "folder": folder })).map_err(|error| crate::status::capitalised(&error.message))?;
    Ok(listed(&read["folders"], Value::as_str))
}

fn listed<'a>(folders: &'a Value, name: impl Fn(&'a Value) -> Option<&'a str>) -> Vec<String> {
    folders.as_array().into_iter().flatten().filter_map(name).map(str::to_string).collect()
}
