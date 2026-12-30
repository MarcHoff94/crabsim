//! Libraries that lie in library folders, in the window (ADR 0049, spec issue 478, F10): the offer
//! of a newer version, the folders in Settings, the lock, and the dialogs listing, fetching,
//! importing and exporting libraries. What it says is worked out in `crate::library_folders` and
//! `crate::shared_libraries`. A folder may lie on a drive that doesn't answer, so nothing here looks
//! into one while the window draws.

use super::{answers, ask_to_use, c32, choose_clashes, file_windows, notice, open_folder, pal, prose_in, save_change, spinner, status_act, Building, LibraryDialog, StatusAction, Ui, RESET_FIRST};
use crate::libraries::newest;
use crate::library_folders::{change_list, lock_words, names, own_name_for, put_words, there, unreachable_words, Offered, There};
use crate::shared_libraries::{clashes_answered, export, import, Clash, ImportOutcome, Installed, Offer};
use crate::status::capitalised;
use crabsim_catalogue::{Catalogue, FolderLibrary, LibraryFoldersOutput, LibraryLock};
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// What the user asked about libraries and their folders.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Another library folder, to put this library in if one is given.
    AddFolder(Option<String>),
    RemoveFolder(String),
    OpenFolder(String),
    /// Looks for newer versions.
    Check,
    /// Asks whether the model moves from one version of a library to a newer one.
    Upgrade(String, u32, u32),
    /// Doesn't offer this version of a library any more, or offers it again.
    Skip(String, u32, bool),
    NotNow,
    /// Asks which folder a library goes in.
    Put(String),
    Lock(String),
    /// Asks whether to unlock a library.
    Unlock(String),
}

/// A dialog about a library's folder or its lock.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Dialog {
    /// Whether to put a library in a folder, and in which of them.
    Put { library: String, chosen: usize },
    /// Whether to unlock a library, and what was to be published to it.
    Unlock { library: String, then: Option<Publishes> },
    /// A library is locked: what was to be published to it can be a library of the user's own.
    Locked { library: String, why: String, name: String, taken: BTreeSet<String>, refused: Option<String>, publishes: Publishes },
}

/// What was to be published to a library that is locked.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Publishes {
    /// The model's draft, by the user.
    Draft,
    /// What a request asks for, by accepting it with this.
    Request(Box<StatusAction>),
}

// ---------- Behind the window ----------

/// Reads the list of folders, and looks in them for newer versions of the libraries the project
/// uses.
pub(super) fn check(ui: &mut Ui) {
    if !ui.workspace.has_folder() {
        return;
    }
    let Some(cancelled) = ui.library_folders.begin() else { return };
    // The list is known at once, however long a folder on it takes.
    file_windows::beside_project(ui, |catalogue| names(&catalogue), |ui, folders| ui.library_folders.folders = Some(folders.unwrap_or_else(|| Err(BROKE_OFF.to_string()))));
    let look = move |catalogue: Arc<Catalogue>| {
        let check = catalogue.library_check();
        // A folder may take its time, and a file closed meanwhile isn't held open for it.
        drop(catalogue);
        check.and_then(|check| check.run(&|| cancelled.load(Ordering::Relaxed))).map_err(|error| error.message)
    };
    file_windows::beside_project(ui, look, |ui, came| {
        let again = ui.library_folders.came(came.unwrap_or_else(|| Err(BROKE_OFF.to_string())));
        // It may have installed newer versions, which the tree marks.
        ui.tree.newest_read = None;
        if again {
            check(ui);
        }
    });
}

const BROKE_OFF: &str = "looking for them broke off, by an error in crabsim";

/// Reads the newest version installed of each library the model names, for the tree's badges: the
/// catalogue reads the whole model for it, 50 ms for 2,080 objects.
pub(super) fn read_newest(ui: &mut Ui) {
    let Some(path) = ui.workspace.opened().map(str::to_string).filter(|_| !ui.tree.newest_reading) else { return };
    ui.tree.newest_read = Some(std::time::Instant::now());
    let named: Vec<String> = ui.workspace.model().libraries.iter().map(|(library, _)| library.clone()).collect();
    if named.is_empty() {
        return ui.tree.newest.clear();
    }
    ui.tree.newest_reading = true;
    let of = path.clone();
    file_windows::beside_project(ui, move |catalogue| newest(&catalogue, &path, &named), move |ui, newest| {
        ui.tree.newest_reading = false;
        if ui.workspace.opened() == Some(of.as_str()) {
            ui.tree.newest = newest.unwrap_or_default();
        } else {
            ui.tree.newest_read = None;
        }
    });
}

/// Looks into the folders for the dialog that lists what lies there.
fn look_inside(ui: &mut Ui) {
    if !ui.library_folders.looks() {
        return;
    }
    let look = |catalogue: Arc<Catalogue>| {
        let read = catalogue.call("get_library_folders", json!({})).map_err(|error| error.message)?;
        serde_json::from_value::<LibraryFoldersOutput>(read).map(|read| read.folders).map_err(|error| error.to_string())
    };
    file_windows::beside_project(ui, look, |ui, came| {
        if ui.library_folders.looked(came.unwrap_or_else(|| Err(BROKE_OFF.to_string()))) {
            look_inside(ui);
        }
    });
}

/// Follows the project: looks for newer versions as it opens and when the model names another
/// library, and asks again about a draft that couldn't be published as someone was faster.
pub(super) fn follow(ctx: &egui::Context, ui: &mut Ui) {
    if !ui.workspace.has_folder() {
        return;
    }
    let named = ui.workspace.opened().is_some().then(|| ui.workspace.model().libraries.iter().map(|(library, _)| library.as_str()));
    if ui.library_folders.due(named.into_iter().flatten()) {
        check(ui);
    }
    if ui.library_folders.publish_after.is_some()
        && ui.library_folders.checking_for().is_none()
        && !super::a_dialog_is_open(ctx, ui)
        && let Some(library) = ui.library_folders.publish_after.take()
    {
        publish(ui, library, true);
    }
}

// ---------- What the user asks ----------

/// Does what was asked. What writes to a folder is one thing at a time.
pub(super) fn does(ui: &mut Ui, asked: Ask) {
    let writes = matches!(asked, Ask::AddFolder(_) | Ask::RemoveFolder(_) | Ask::Put(_) | Ask::Lock(_) | Ask::Unlock(_));
    if writes && !file_windows::is_free(ui) {
        return;
    }
    match asked {
        Ask::AddFolder(put) => {
            ui.library_dialog = None;
            file_windows::ask_library_folder(ui, put);
        }
        Ask::RemoveFolder(folder) => {
            let taken = folder.clone();
            file_windows::away_on(ui, format!("Taking {folder} off the list"), move |catalogue| change_list(catalogue, "remove_library_folder", &folder), move |ui, _, list| match list {
                Ok(list) => {
                    ui.library_folders.folders = Some(Ok(list));
                    ui.key_note = Some(format!("{taken} is off the list. The folder and the libraries in it stay as they are"));
                    check(ui);
                }
                Err(why) => ui.build_error = Some(why),
            });
        }
        Ask::OpenFolder(folder) => open_folder(ui, &folder),
        Ask::Check => check(ui),
        Ask::Upgrade(library, from, to) => ask_to_use(ui, library, Some(from), to),
        Ask::Skip(library, version, skip) => {
            let input = json!({ "library": library, "version": version, "skip": skip });
            let skips = move |workspace: &mut crate::workspace::Workspace| {
                let catalogue = workspace.catalogue().ok_or("no project is open")?;
                catalogue.call("skip_library_version", input).map_err(|error| capitalised(&error.message))
            };
            save_change(ui, "Skipping a library's version", false, skips, move |ui, done| match done {
                Ok(_) => {
                    ui.library_folders.skip(&library, skip);
                    ui.key_note = Some(if skip { format!("{library} v{version} isn't offered in this project any more. A right-click on {library} in the Libraries panel offers it again") } else { format!("{library} v{version} is offered again") });
                }
                Err(why) => ui.build_error = Some(why),
            });
        }
        Ask::NotNow => ui.library_folders.put_off = true,
        Ask::Put(library) => ui.library_dialog = Some(LibraryDialog::Folders(Dialog::Put { library, chosen: 0 })),
        Ask::Lock(library) => lock(ui, library, true, |_| ()),
        Ask::Unlock(library) => ui.library_dialog = Some(LibraryDialog::Folders(Dialog::Unlock { library, then: None })),
    }
}

/// Adds the folder the user chose to the list, and goes on to put `put` in it.
pub(super) fn add_folder(ui: &mut Ui, folder: String, put: Option<String>, refused: impl FnOnce(&mut Ui, String, Option<String>) + Send + 'static) {
    let added = folder.clone();
    file_windows::away_on(ui, format!("Adding {folder}"), move |catalogue| change_list(catalogue, "add_library_folder", &folder), move |ui, _, list| match list {
        Ok(list) => {
            let chosen = list.iter().position(|folder| *folder == added).unwrap_or(0);
            ui.library_folders.folders = Some(Ok(list));
            check(ui);
            match put {
                Some(library) => ui.library_dialog = Some(LibraryDialog::Folders(Dialog::Put { library, chosen })),
                None => ui.key_note = Some(format!("{added} is a library folder now, for every project on this computer")),
            }
        }
        Err(why) => refused(ui, why, put),
    });
}

/// Locks or unlocks a library where it lies, and does `then` once it is.
fn lock(ui: &mut Ui, library: String, locks: bool, then: impl FnOnce(&mut Ui) + Send + 'static) {
    let input = json!({ "library": library, "locked": locks });
    let doing = format!("{} {library}", if locks { "Locking" } else { "Unlocking" });
    file_windows::away_on(ui, doing, move |catalogue| catalogue.call("lock_library", input), move |ui, _, done| match done {
        Ok(done) => {
            let mark: Option<LibraryLock> = serde_json::from_value(done["locked"].clone()).unwrap_or_default();
            let place = done["folder"].as_str().unwrap_or_default();
            ui.key_note = Some(match &mark {
                Some(mark) => format!("{library} in {place} is {}. Nothing is published to it until someone unlocks it", lock_words(mark)),
                None => format!("{library} in {place} is unlocked"),
            });
            ui.library_folders.locked(&library, mark);
            check(ui);
            list_again(ui);
            then(ui);
        }
        Err(error) => file_windows::refused(ui, &format!("{library} isn't {}", if locks { "locked" } else { "unlocked" }), capitalised(&error.message)),
    });
}

/// Asks whether to publish the model's draft of `library`, or says who locked it. `meanwhile` when
/// someone else published the version it was to be.
pub(super) fn publish(ui: &mut Ui, library: String, meanwhile: bool) {
    if let Some(lock) = ui.library_folders.lock(&library) {
        let why = format!("It is {}.", lock_words(lock));
        return locked(ui, library, &why, Publishes::Draft);
    }
    let version = ui.workspace.next_version(&library);
    let overtaken = ui.workspace.overtaken(&library);
    ui.library_dialog = Some(LibraryDialog::Publish { library, version, overtaken, meanwhile });
}

/// Says that `library` is locked, `why` naming who did that, and offers a library of the user's
/// own instead.
pub(super) fn locked(ui: &mut Ui, library: String, why: &str, publishes: Publishes) {
    let known = ui.library_folders.lock(&library).map(|lock| format!("It is {}.", lock_words(lock)));
    if known.is_none() {
        // Locked since the last look, which the tree shows from now on.
        check(ui);
    }
    let taken = ui.workspace.library_names();
    let name = own_name_for(&library, &taken);
    // The rest of the refusal is what the dialog offers.
    let why = known.unwrap_or_else(|| capitalised(why.split(". Nothing is published").next().unwrap_or(why)));
    ui.library_dialog = Some(LibraryDialog::Folders(Dialog::Locked { library, why, name, taken, refused: None, publishes }));
}

/// Why `library`'s draft wasn't published as `name`, in the dialog that asked for the name.
pub(super) fn own_refused(ui: &mut Ui, library: String, name: String, why: String, publishes: Publishes) {
    locked(ui, library, "Someone locked it", publishes);
    if let Some(LibraryDialog::Folders(Dialog::Locked { name: field, refused, .. })) = &mut ui.library_dialog {
        *field = name;
        *refused = Some(capitalised(&why));
    }
}

/// Someone else published the version the model's draft of `library` was to be: asks once more as
/// soon as crabsim has theirs.
pub(super) fn published_meanwhile(ui: &mut Ui, library: String) {
    ui.library_folders.publish_after = Some(library);
    check(ui);
}

/// Opens the list of libraries, `note` saying what was done last, and looks into the folders.
pub(super) fn list(ui: &mut Ui, note: Option<String>) {
    ui.library_dialog = Some(LibraryDialog::installed(&ui.workspace, note));
    look_inside(ui);
}

/// Reads the list again where it is open.
fn list_again(ui: &mut Ui) {
    if matches!(ui.library_dialog, Some(LibraryDialog::Installed { .. })) {
        list(ui, None);
    }
}

// ---------- In the panels ----------

/// The word under the bar that a library the model uses has a newer version.
pub(super) struct Newer {
    offer: Offered,
    /// How many more have one.
    more: usize,
}

impl Newer {
    pub(super) fn of(ui: &Ui) -> Option<Newer> {
        ui.workspace.opened()?;
        if ui.workspace.looking().is_some() {
            return None;
        }
        let model = ui.workspace.model();
        let mut offers = ui.library_folders.offers(|library| model.library_version(library), &ui.workspace.drafts());
        let more = offers.len().checked_sub(1)?;
        Some(Newer { offer: offers.swap_remove(0), more })
    }

    pub(super) fn show(&self, panel: &mut egui::Ui, building: bool) -> Option<Ask> {
        let Offered { library, from, to } = &self.offer;
        let mut asked = None;
        notice(panel, pal().notices.changed, |row| {
            row.horizontal_wrapped(|row| {
                let more = match self.more {
                    0 => String::new(),
                    1 => " 1 more library has a newer version.".to_string(),
                    more => format!(" {more} more libraries have newer versions."),
                };
                row.colored_label(c32(pal().notice_text), format!("{library} v{to} is out, and this model uses v{from}.{more}"));
                let upgrade = row.add_enabled(building, egui::Button::new("Upgrade\u{2026}")).on_disabled_hover_text(RESET_FIRST);
                if upgrade.on_hover_text("Use the newer version in this model. It asks first").clicked() {
                    asked = Some(Ask::Upgrade(library.clone(), *from, *to));
                }
                if row.button("Skip this version").on_hover_text("Don't offer it in this project any more, until a later one comes").clicked() {
                    asked = Some(Ask::Skip(library.clone(), *to, true));
                }
                if row.button("Not now").on_hover_text("The Libraries panel has it").clicked() {
                    asked = Some(Ask::NotNow);
                }
            });
        });
        asked
    }
}

/// How long something goes on before the window says so.
const SAID_AFTER: Duration = Duration::from_millis(250);

/// Says `words` beside a spinner once it went on `since` long enough to be noticed.
fn goes_on(panel: &mut egui::Ui, since: Duration, words: &str) {
    match SAID_AFTER.checked_sub(since).filter(|left| !left.is_zero()) {
        Some(left) => panel.ctx().request_repaint_after(left),
        None => {
            spinner(panel);
            panel.weak(words);
        }
    }
}

/// What stands under the Libraries panel's tree once there are library folders: looking for newer
/// versions, and what the user should know of the folders.
pub(super) fn foot(panel: &mut egui::Ui, ui: &Ui) -> Option<Ask> {
    let folders = &ui.library_folders;
    let mut asked = None;
    if !folders.names().is_empty() {
        panel.add_space(4.0);
        panel.horizontal(|row| {
            let checking = folders.checking_for();
            let look = row.add_enabled(checking.is_none(), egui::Button::new("Look for newer versions"));
            if look.on_hover_text("In the library folders. crabsim also looks by itself as the project opens").clicked() {
                asked = Some(Ask::Check);
            }
            if let Some(since) = checking {
                goes_on(row, since, "Looking\u{2026}");
            }
        });
    }
    let opened = ui.workspace.opened().is_some();
    for note in folders.notes(|library| opened && ui.workspace.model().library_version(library).is_some()) {
        panel.add_space(4.0);
        prose_in(panel, &note, c32(pal().muted));
    }
    asked
}

/// Settings' section on library folders.
pub(super) fn section(panel: &mut egui::Ui, ui: &Ui) -> Option<Ask> {
    let mut asked = None;
    panel.add_space(10.0);
    panel.label(egui::RichText::new("Library folders").strong());
    panel.label(egui::RichText::new("Folders you share libraries in, such as on a network drive or synchronised to a team site. crabsim looks there for newer versions as a project opens. The same for every project.").weak());
    if !ui.workspace.has_folder() {
        panel.weak("Open a project to see them.");
        return None;
    }
    if let Some(Err(why)) = &ui.library_folders.folders {
        prose_in(panel, why, c32(pal().problem));
    }
    for folder in ui.library_folders.names() {
        panel.horizontal(|row| {
            row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
                if row.add(egui::Button::new("\u{d7}").frame(false)).on_hover_text("Take it off this list. The folder and the libraries in it stay as they are").clicked() {
                    asked = Some(Ask::RemoveFolder(folder.clone()));
                }
                row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                    if row.add(egui::Button::selectable(false, folder.as_str()).truncate()).on_hover_text(format!("Open {folder}")).clicked() {
                        asked = Some(Ask::OpenFolder(folder.clone()));
                    }
                });
            });
        });
        if let Some(why) = ui.library_folders.unreachable(folder) {
            prose_in(panel, &format!("It can't be reached: {why}."), c32(pal().note));
        }
    }
    if panel.button("Add a folder\u{2026}").on_hover_text("crabsim writes nothing into it until you put a library there").clicked() {
        asked = Some(Ask::AddFolder(None));
    }
    asked
}

// ---------- The dialogs ----------

const DIALOG_WIDTH: f32 = 460.0;

/// Draws a dialog about a folder or a lock, and does what it is answered except changing the model.
/// Returns the change confirmed in it.
pub(super) fn dialog(ctx: &egui::Context, ui: &mut Ui, dialog: Dialog) -> Option<Building> {
    match dialog {
        Dialog::Put { library, chosen } => {
            put_dialog(ctx, ui, library, chosen);
            None
        }
        Dialog::Unlock { library, then } => {
            let who = ui.library_folders.lock(&library).map_or_else(|| "It is locked.".to_string(), |lock| format!("It is {}.", lock_words(lock)));
            let answer = super::library_question(ctx, &format!("Unlock {library}?"), "Unlock", |modal| {
                prose_in(modal, &format!("{who} Whoever did that may be working on it, so ask first. Once it is unlocked, everyone who can write there can publish to it."), c32(pal().text));
            });
            match answer {
                None => ui.library_dialog = Some(LibraryDialog::Folders(Dialog::Unlock { library, then })),
                Some(true) if file_windows::is_free(ui) => {
                    let unlocked = library.clone();
                    lock(ui, library, false, move |ui| match then {
                        Some(Publishes::Draft) => publish(ui, unlocked, false),
                        Some(Publishes::Request(action)) => status_act(ui, *action, true, false),
                        None => {}
                    });
                }
                Some(_) => {}
            }
            None
        }
        Dialog::Locked { library, why, name, taken, refused, publishes } => locked_dialog(ctx, ui, (library, why), (name, taken, refused), publishes),
    }
}

fn put_dialog(ctx: &egui::Context, ui: &mut Ui, library: String, mut chosen: usize) {
    let folders = ui.library_folders.names().to_vec();
    chosen = chosen.min(folders.len().saturating_sub(1));
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("put in a folder")).show(ctx, |modal| {
        modal.set_width(DIALOG_WIDTH);
        modal.heading(format!("Put {library} in a library folder"));
        let labels: &[&str] = match folders.as_slice() {
            [] => {
                prose_in(modal, "A library folder is one you share, such as on a network drive or synchronised to a team site. There is none on this computer yet.", c32(pal().text));
                &["Add a folder\u{2026}", "Cancel"]
            }
            [only] => {
                prose_in(modal, &format!("Every version of it goes to {only}."), c32(pal().text));
                &["Put it there", "Add a folder\u{2026}", "Cancel"]
            }
            several => {
                modal.label("Every version of it goes to:");
                for (place, folder) in several.iter().enumerate() {
                    if modal.radio(chosen == place, folder).clicked() {
                        chosen = place;
                    }
                }
                &["Put it there", "Add a folder\u{2026}", "Cancel"]
            }
        };
        let faint = modal.visuals().weak_text_color();
        prose_in(modal, "Everyone who has that folder is then offered its newer versions, and each version you publish goes there too.", faint);
        modal.add_space(8.0);
        answer = answers(modal, labels).map(|answer| labels[answer]);
    });
    if modal.should_close() && answer.is_none() {
        answer = Some("Cancel");
    }
    match answer {
        None => ui.library_dialog = Some(LibraryDialog::Folders(Dialog::Put { library, chosen })),
        Some("Cancel") => {}
        Some("Put it there") if !file_windows::is_free(ui) => {}
        Some("Put it there") => {
            let folder = folders[chosen].clone();
            let (input, doing) = (json!({ "library": library, "folder": folder }), format!("Putting {library} in {folder}"));
            file_windows::away_on(ui, doing, move |catalogue| catalogue.call("put_in_library_folder", input), move |ui, _, done| match done {
                Ok(put) => {
                    ui.key_note = Some(put_words(&put));
                    check(ui);
                }
                Err(error) => file_windows::refused(ui, &format!("{library} isn't put there"), capitalised(&error.message)),
            });
        }
        Some(_) => does(ui, Ask::AddFolder(Some(library))),
    }
}

type OwnName = (String, BTreeSet<String>, Option<String>);

fn locked_dialog(ctx: &egui::Context, ui: &mut Ui, (library, why): (String, String), (mut name, taken, refused): OwnName, publishes: Publishes) -> Option<Building> {
    enum Answer {
        Own,
        Unlock,
        Cancel,
    }
    let before = name.clone();
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("library locked")).show(ctx, |modal| {
        modal.set_width(DIALOG_WIDTH);
        modal.heading(format!("{library} is locked"));
        prose_in(modal, &format!("{why} Nothing is published to it until someone unlocks it."), c32(pal().text));
        modal.add_space(4.0);
        prose_in(modal, &format!("You can publish the draft as a library of your own instead. This model then uses that, and {library} stays as it is."), c32(pal().text));
        modal.add_space(4.0);
        let label = modal.label("Its name");
        let field = modal.add(egui::TextEdit::singleline(&mut name).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY)).labelled_by(label.id);
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if !entered && modal.memory(|memory| memory.focused().is_none()) {
            field.request_focus();
        }
        let wrong = match name.trim() {
            "" => Some("Give it a name".to_string()),
            typed if !crabsim_model::is_library_name(typed) => Some("A library's name is lowercase letters, digits and _, beginning with a letter".to_string()),
            typed if taken.contains(typed) => Some(format!("There is a library called {typed} already")),
            _ => None,
        };
        modal.scope(|words| {
            // Room for a line, so the buttons stay where they are while a name is typed.
            words.set_min_height(words.text_style_height(&egui::TextStyle::Body) + 4.0);
            if let Some(said) = wrong.as_ref().or(refused.as_ref().filter(|_| name == before)) {
                prose_in(words, said, c32(pal().problem));
            }
        });
        modal.add_space(8.0);
        modal.horizontal(|row| {
            let own = row.add_enabled(wrong.is_none(), egui::Button::new("Publish as my own library")).on_disabled_hover_text("Give it a name first");
            if (own.clicked() || entered) && wrong.is_none() {
                answer = Some(Answer::Own);
            }
            if row.button("Unlock\u{2026}").on_hover_text("Anyone who can write to its folder can. It asks first").clicked() {
                answer = Some(Answer::Unlock);
            }
            if row.button("Cancel").clicked() {
                answer = Some(Answer::Cancel);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(Answer::Cancel);
    }
    match (answer, publishes) {
        (None, publishes) => {
            let refused = refused.filter(|_| name == before);
            ui.library_dialog = Some(LibraryDialog::Folders(Dialog::Locked { library, why, name, taken, refused, publishes }));
        }
        (Some(Answer::Cancel), _) => {}
        (Some(Answer::Unlock), publishes) => ui.library_dialog = Some(LibraryDialog::Folders(Dialog::Unlock { library, then: Some(publishes) })),
        (Some(Answer::Own), Publishes::Draft) => return Some(Building::PublishOwn { library, name: name.trim().to_string() }),
        (Some(Answer::Own), Publishes::Request(mut action)) => {
            if let StatusAction::Answer { with, .. } = &mut *action {
                with.publish_as = Some(name.trim().to_string());
            }
            status_act(ui, *action, true, false);
        }
    }
    None
}

/// What the list of libraries asks for.
enum FromList {
    Close,
    Import,
    Use(String, Option<u32>, u32),
    Export(String, u32),
    Delete(String, u32),
    /// Installs a library lying in a folder, for the open model to use if it can.
    Fetch { library: String, version: u32, file: String, uses: bool },
    Folders(Ask),
}

/// Every library installed in crabsim or copied into the project, with its versions: the open
/// model uses one from here, and one is exported, deleted or imported. Under them what lies in the
/// library folders and isn't installed.
pub(super) fn installed_dialog(ctx: &egui::Context, ui: &mut Ui, listed: Result<Vec<Installed>, String>, note: Option<String>) {
    let mut asked = None;
    let modal = egui::Modal::new(egui::Id::new("installed libraries")).show(ctx, |modal| {
        modal.set_width(540.0);
        modal.heading("Libraries");
        if let Some(note) = &note {
            prose_in(modal, note, c32(pal().note));
        }
        let waiting = ui.files.doing();
        modal.add_enabled_ui(waiting.is_none(), |modal| {
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.6).show(modal, |modal| {
                match &listed {
                    Err(why) => {
                        prose_in(modal, why, c32(pal().problem));
                    }
                    Ok(list) if list.is_empty() => {
                        modal.weak("None is installed yet. Import one from a .crablib file, or publish the code of a model: the arrow beside its module in the Libraries panel, or an agent can propose it.");
                    }
                    Ok(list) => list.iter().for_each(|library| installed_rows(modal, ui, library, &mut asked)),
                }
                in_folders(modal, ui, listed.as_deref().unwrap_or_default(), &mut asked);
            });
        });
        modal.add_space(8.0);
        modal.horizontal(|row| {
            row.add_enabled_ui(waiting.is_none(), |row| {
                if row.button("Import\u{2026}").on_hover_text("Install the libraries of a .crablib file or a folder").clicked() {
                    asked = Some(FromList::Import);
                }
                if row.button("Add a library folder\u{2026}").on_hover_text("A folder you share libraries in. Settings lists yours").clicked() {
                    asked = Some(FromList::Folders(Ask::AddFolder(None)));
                }
            });
            if row.button("Close").clicked() {
                asked = Some(FromList::Close);
            }
            if let Some((doing, since)) = waiting {
                goes_on(row, since, &format!("{doing}\u{2026}"));
            }
        });
    });
    if modal.should_close() && asked.is_none() {
        asked = Some(FromList::Close);
    }
    match asked {
        None => ui.library_dialog = Some(LibraryDialog::Installed { list: listed, note }),
        Some(FromList::Close) => {}
        Some(FromList::Import) => {
            let offered = ui.workspace.crablib_files();
            let file = offered.first().cloned().unwrap_or_default();
            ui.library_dialog = Some(LibraryDialog::Import { file, offered, clashes: Vec::new(), refused: None });
        }
        Some(FromList::Use(library, from, to)) => ask_to_use(ui, library, from, to),
        Some(FromList::Export(library, version)) => {
            let file = ui.workspace.export_file(&library, version);
            ui.library_dialog = Some(LibraryDialog::Export { library, version, file, refused: None, from_list: true });
        }
        Some(FromList::Delete(library, version)) => ui.library_dialog = Some(LibraryDialog::Delete { library, version }),
        Some(FromList::Folders(asked)) => {
            // Locking comes back to the list, which it changes.
            if matches!(asked, Ask::Lock(_)) {
                ui.library_dialog = Some(LibraryDialog::Installed { list: listed, note: None });
            }
            does(ui, asked);
        }
        Some(FromList::Fetch { library, version, file, uses }) => {
            ui.library_dialog = Some(LibraryDialog::Installed { list: listed, note: None });
            fetch(ui, (library, version), file, uses);
        }
    }
}

/// One installed library in the list: what it is, what is done with all of it, and its versions.
fn installed_rows(modal: &mut egui::Ui, ui: &Ui, library: &Installed, asked: &mut Option<FromList>) {
    let (opened, building) = (ui.workspace.opened().is_some(), ui.view.reloads_now());
    let name = &library.library;
    modal.add_space(6.0);
    modal.horizontal(|row| {
        row.strong(name);
        let lock = ui.library_folders.lock(name);
        if let Some(lock) = lock {
            row.weak(lock_words(lock));
        }
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |right| {
            right.menu_button("More  \u{25be}", |menu| {
                let entries = [
                    ("Put in a library folder\u{2026}", PUT, Ask::Put(name.clone())),
                    match lock {
                        Some(_) => ("Unlock\u{2026}", UNLOCK, Ask::Unlock(name.clone())),
                        None => ("Lock", LOCK, Ask::Lock(name.clone())),
                    },
                ];
                for (words, hint, ask) in entries {
                    if menu.button(words).on_hover_text(hint).clicked() {
                        *asked = Some(FromList::Folders(ask));
                    }
                }
            });
        });
    });
    if !library.description.is_empty() {
        let faint = modal.visuals().weak_text_color();
        prose_in(modal, &library.description, faint);
    }
    for &version in &library.versions {
        modal.push_id((name, version), |modal| {
            modal.horizontal(|row| {
                row.add_space(12.0);
                row.label(format!("v{version}"));
                let mut offered = |words: String, from: Option<u32>| {
                    if row.add_enabled(building, egui::Button::new(words)).on_disabled_hover_text(RESET_FIRST).clicked() {
                        *asked = Some(FromList::Use(name.clone(), from, version));
                    }
                };
                match library.offer(version) {
                    _ if !opened => {}
                    Offer::Add => offered("Add to this model".to_string(), None),
                    Offer::Upgrade(from) => offered(format!("Upgrade from v{from}"), Some(from)),
                    Offer::InUse => {
                        row.weak("used by this model");
                    }
                    Offer::Older(used) => {
                        row.weak("older").on_hover_text(format!("This model uses v{used}, and a model only moves to later versions. Undo takes an upgrade back"));
                    }
                }
                row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |right| {
                    if right.button("Delete\u{2026}").on_hover_text("Delete this version from crabsim. It asks first").clicked() {
                        *asked = Some(FromList::Delete(name.clone(), version));
                    }
                    if right.button("Export\u{2026}").on_hover_text("Write it, and what it builds on, as one file for another crabsim").clicked() {
                        *asked = Some(FromList::Export(name.clone(), version));
                    }
                });
            });
        });
    }
}

/// What putting a library in a folder does, for its hover.
pub(super) const PUT: &str = "Share it with everyone who has that folder, where its next versions go too. It asks first";

/// What locking a library does, for its hover.
pub(super) const LOCK: &str = "Keep crabsim from publishing to it, saying who locked it. Anyone who can write to its folder can unlock it";

/// What unlocking a library does, for its hover.
pub(super) const UNLOCK: &str = "Let crabsim publish to it again. It asks first";

/// What lies in the library folders and isn't installed, by folder.
fn in_folders(modal: &mut egui::Ui, ui: &Ui, installed: &[Installed], asked: &mut Option<FromList>) {
    let folders = &ui.library_folders;
    let faint = modal.visuals().weak_text_color();
    let heading = |modal: &mut egui::Ui, folder: &str| {
        modal.add_space(10.0);
        modal.separator();
        prose_in(modal, &format!("In {folder}"), faint);
    };
    let shared = match &folders.inside {
        // Before the first look only their names are known.
        None => {
            for folder in folders.names() {
                heading(modal, folder);
            }
            if !folders.names().is_empty() {
                modal.horizontal(|row| goes_on(row, folders.looking_for().unwrap_or(SAID_AFTER), "Looking\u{2026}"));
            }
            return;
        }
        Some(Err(why)) => {
            modal.add_space(10.0);
            prose_in(modal, why, c32(pal().problem));
            return;
        }
        Some(Ok(shared)) => shared,
    };
    for folder in shared.iter().filter(|folder| !folder.own) {
        heading(modal, &folder.folder);
        if let Some(why) = &folder.problem {
            prose_in(modal, &unreachable_words("It", why), c32(pal().note));
            continue;
        }
        if folder.libraries.is_empty() {
            modal.weak("Nothing yet. An installed library's More menu puts it there.");
            continue;
        }
        let has = |library: &str, version: u32| installed.iter().any(|installed| installed.library == library && installed.versions.contains(&version));
        let mut here = 0;
        for library in &folder.libraries {
            match there(library, has) {
                There::Installed => here += 1,
                stands => modal.push_id((&folder.folder, &library.library), |modal| lying_row(modal, ui, library, stands, installed, asked)).inner,
            }
        }
        if here > 0 {
            let others = if here < folder.libraries.len() { " more" } else { "" };
            modal.weak(format!("{here}{others} librar{} installed already.", if here == 1 { "y here is" } else { "ies here are" }));
        }
    }
}

/// A library lying in a folder that isn't installed as it is there.
fn lying_row(modal: &mut egui::Ui, ui: &Ui, library: &FolderLibrary, stands: There, installed: &[Installed], asked: &mut Option<FromList>) {
    let name = &library.library;
    let faint = modal.visuals().weak_text_color();
    modal.horizontal(|row| {
        row.strong(name);
        if let Some(version) = library.versions.last() {
            row.label(format!("v{version}"));
        }
        if let Some(lock) = &library.locked {
            row.weak(lock_words(lock));
        }
        if let (There::New, Some(version), Some(file)) = (stands, library.versions.last(), &library.file) {
            // One the model uses is upgraded in its own row, once this one is installed.
            let used = installed.iter().any(|installed| installed.library == *name && installed.used.is_some());
            let uses = ui.workspace.opened().is_some() && !used && ui.view.reloads_now();
            let hint = if uses { "Install it and use it in this model" } else { "Install it in crabsim, for every project" };
            row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |right| {
                if right.button(if uses { "Add to this model" } else { "Install" }).on_hover_text(hint).clicked() {
                    *asked = Some(FromList::Fetch { library: name.clone(), version: *version, file: file.clone(), uses });
                }
            });
        }
    });
    if let Some(description) = &library.description {
        prose_in(modal, description, faint);
    }
    match stands {
        There::Another => {
            prose_in(modal, &format!("Another library called {name} is installed here. The two share only the name, and crabsim can't have both."), c32(pal().note));
        }
        There::Unread => {
            let why = library.problem.as_deref().unwrap_or("it holds no version");
            prose_in(modal, &format!("It can't be used: {why}."), c32(pal().note));
        }
        There::New | There::Installed => {}
    }
}

/// Installs a library from the folder it lies in, and goes on to use it.
fn fetch(ui: &mut Ui, (library, version): (String, u32), file: String, uses: bool) {
    if !file_windows::is_free(ui) {
        return;
    }
    let from = file.clone();
    file_windows::away_on(ui, format!("Installing {library} v{version}"), move |catalogue| import(catalogue, &file, &[]), move |ui, _, done| {
        ui.tree.newest_read = None;
        let listed = matches!(ui.library_dialog, Some(LibraryDialog::Installed { .. }));
        match done {
            Ok(ImportOutcome::Imported(_)) if uses && listed => ask_to_use(ui, library, None, version),
            // The list was closed meanwhile.
            Ok(ImportOutcome::Imported(done)) if !listed => ui.key_note = Some(done),
            Ok(ImportOutcome::Imported(done)) => list(ui, Some(done)),
            Ok(ImportOutcome::Clashes(clashes)) if listed => ui.library_dialog = Some(LibraryDialog::Import { file: from, offered: Vec::new(), clashes, refused: None }),
            Ok(ImportOutcome::Clashes(_)) => ui.build_error = Some(format!("{library} v{version} isn't installed: other files are installed as a version it brings. Add library\u{2026} asks which to keep")),
            Err(why) if listed => list(ui, Some(format!("{library} v{version} isn't installed: {why}"))),
            Err(why) => ui.build_error = Some(format!("{library} v{version} isn't installed: {why}")),
        }
    });
}

/// Asks which file to import, and what to do with each version installed already with other files:
/// nothing is imported until every one is answered.
pub(super) fn import_dialog(ctx: &egui::Context, ui: &mut Ui, mut file: String, offered: Vec<String>, mut clashes: Vec<Clash>, refused: Option<String>) {
    let mut answer = None;
    let waiting = ui.files.doing();
    let before = file.clone();
    let modal = egui::Modal::new(egui::Id::new("import library")).show(ctx, |modal| {
        modal.set_max_width(480.0);
        modal.heading("Import libraries");
        modal.label("A .crablib file, or a folder one was unpacked to: its path, or its name when it is in the project's folder.");
        for name in &offered {
            if modal.selectable_label(file == *name, name).clicked() {
                file.clone_from(name);
            }
        }
        let field = modal.add(egui::TextEdit::singleline(&mut file).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if let Some(why) = &refused {
            prose_in(modal, why, c32(pal().problem));
        }
        if file == before {
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.5).show(modal, |modal| choose_clashes(modal, &mut clashes));
        }
        modal.add_space(8.0);
        modal.horizontal(|row| {
            let ready = waiting.is_none() && !file.trim().is_empty() && clashes_answered(&clashes).is_some();
            if row.add_enabled(ready, egui::Button::new("Import")).on_disabled_hover_text("Give the file and choose above first").clicked() || (entered && ready) {
                answer = Some(true);
            }
            if row.button("Cancel").clicked() {
                answer = Some(false);
            }
            if let Some((doing, since)) = waiting {
                goes_on(row, since, &format!("{doing}\u{2026}"));
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    if file != before {
        // Its clashes were another file's.
        clashes.clear();
    }
    let answers = clashes_answered(&clashes).unwrap_or_default();
    match answer {
        Some(false) => return list(ui, None),
        Some(true) if file_windows::is_free(ui) => {
            let from = file.clone();
            file_windows::away_on(ui, format!("Importing {}", from.trim()), move |catalogue| import(catalogue, &from, &answers), |ui, _, done| imported(ui, done));
        }
        _ => {}
    }
    ui.library_dialog = Some(LibraryDialog::Import { refused: refused.filter(|_| file == before && answer.is_none()), file, offered, clashes });
}

/// What came of an import, in the dialog that asked for it.
fn imported(ui: &mut Ui, done: Result<ImportOutcome, String>) {
    ui.tree.newest_read = None;
    match (&mut ui.library_dialog, done) {
        (Some(LibraryDialog::Import { .. }), Ok(ImportOutcome::Imported(done))) => list(ui, Some(done)),
        (Some(LibraryDialog::Import { clashes, .. }), Ok(ImportOutcome::Clashes(found))) => *clashes = found,
        (Some(LibraryDialog::Import { refused, .. }), Err(why)) => *refused = Some(why),
        // The dialog was closed meanwhile.
        (_, Ok(ImportOutcome::Imported(done))) => ui.key_note = Some(done),
        (_, Ok(ImportOutcome::Clashes(_))) => ui.build_error = Some("Nothing was imported: other files are installed as a version the file brings. Import it again to choose which to keep".to_string()),
        (_, Err(why)) => ui.build_error = Some(format!("Nothing was imported: {why}")),
    }
}

/// Asks where to write a version, saying when a file is there already.
pub(super) fn export_dialog(ctx: &egui::Context, ui: &mut Ui, (library, version): (String, u32), mut file: String, refused: Option<String>, from_list: bool) {
    let mut answer = None;
    let waiting = ui.files.doing();
    // Looked up behind the window, as it may be named on a drive that doesn't answer.
    let known = file_there(ui, &file);
    let there = known == Some(true);
    let modal = egui::Modal::new(egui::Id::new("export library")).show(ctx, |modal| {
        modal.set_max_width(480.0);
        modal.heading(format!("Export {library} v{version}"));
        modal.label("It is written as one file, with every library it builds on, for another crabsim to import.");
        let field = modal.add(egui::TextEdit::singleline(&mut file).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY));
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        if there {
            prose_in(modal, "There is a file of this name already: exporting replaces it.", c32(pal().note));
        }
        if let Some(why) = &refused {
            prose_in(modal, why, c32(pal().problem));
        }
        modal.add_space(8.0);
        modal.horizontal(|row| {
            let ready = waiting.is_none() && known.is_some() && !file.trim().is_empty();
            if row.add_enabled(ready, egui::Button::new(if there { "Replace" } else { "Export" })).clicked() || (entered && ready) {
                answer = Some(true);
            }
            if row.button("Cancel").clicked() {
                answer = Some(false);
            }
            if let Some((doing, since)) = waiting {
                goes_on(row, since, &format!("{doing}\u{2026}"));
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    match answer {
        Some(false) if from_list => return list(ui, None),
        Some(false) => return,
        Some(true) if file_windows::is_free(ui) => {
            let (exports, to) = (library.clone(), file.clone());
            file_windows::away_on(ui, format!("Writing {library} v{version}"), move |catalogue| export(catalogue, &exports, version, &to), move |ui, _, done| {
                // The file is there now.
                ui.library_folders.file_there = None;
                match (&mut ui.library_dialog, done) {
                    (Some(LibraryDialog::Export { from_list: true, .. }), Ok(done)) => list(ui, Some(done)),
                    (Some(LibraryDialog::Export { refused, .. }), Err(why)) => *refused = Some(why),
                    (_, Err(why)) => ui.build_error = Some(format!("Nothing was exported: {why}")),
                    (dialog, Ok(done)) => {
                        if matches!(dialog, Some(LibraryDialog::Export { .. })) {
                            *dialog = None;
                        }
                        ui.key_note = Some(done);
                    }
                }
            });
        }
        _ => {}
    }
    ui.library_dialog = Some(LibraryDialog::Export { library, version, file, refused: refused.filter(|_| answer.is_none()), from_list });
}

/// Whether there is a file called `file`, once that is known.
fn file_there(ui: &mut Ui, file: &str) -> Option<bool> {
    if let Some((of, there)) = &ui.library_folders.file_there
        && of == file
    {
        return *there;
    }
    // One look at a time: what is typed meanwhile is looked for after it.
    if matches!(ui.library_folders.file_there, Some((_, None))) {
        return None;
    }
    let path = ui.workspace.library_file(file)?;
    ui.library_folders.file_there = Some((file.to_string(), None));
    let of = file.to_string();
    file_windows::beside_project(ui, move |_| path.is_file(), move |ui, there| ui.library_folders.file_there = Some((of, there.or(Some(false)))));
    None
}
