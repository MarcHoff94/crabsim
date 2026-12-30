//! What the window says of a newer crabsim (ADR 0049, spec issue 478, F12), over the start screen,
//! under the top bar and in Settings. What it knows of one is in `crate::updates`.

use super::{c32, notice, pal, spinner, Ui};
use crate::project_file::bytes_words;
use crate::updates::{Note, Updates, Version};
use std::sync::Arc;
use std::time::SystemTime;

/// What the user asked about a newer crabsim.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ask {
    Look,
    ByItself(bool),
    Download,
    Cancel,
    Install,
    PutAway,
}

pub(super) fn does(ui: &mut Ui, asked: Ask) {
    let waker = ui.waker.clone().unwrap_or_else(|| Arc::new(|| {}));
    let kept = match asked {
        Ask::Look => {
            ui.updates.look(SystemTime::now(), &waker);
            Ok(())
        }
        Ask::ByItself(on) => ui.updates.set_by_itself(on),
        Ask::Download => {
            ui.updates.download(&waker);
            Ok(())
        }
        Ask::Cancel => {
            ui.updates.cancel();
            Ok(())
        }
        Ask::Install => {
            let file = ui.workspace.crabsim_file().map(std::path::Path::to_path_buf);
            // It closes as if the user had closed it, asking about what isn't saved.
            if ui.updates.install(file) {
                ui.closing = true;
                waker();
            }
            Ok(())
        }
        Ask::PutAway => ui.updates.put_away(),
    };
    if let Err(why) = kept {
        ui.build_error = Some(format!("The setting for updates couldn't be kept: {why}"));
    }
}

/// Follows what is known of newer ones, at the beginning of a frame.
pub(super) fn follow(ui: &mut Ui) {
    if let Some(waker) = &ui.waker {
        ui.updates.follow(SystemTime::now(), waker);
    }
}

/// Whether there is something to say without being asked.
pub(super) fn any(updates: &Updates) -> bool {
    updates.note_unasked().is_some()
}

/// The note under the top bar and over the start screen.
pub(super) fn strip(panel: &mut egui::Ui, updates: &Updates) -> Option<Ask> {
    let note = updates.note_unasked()?;
    let mut asked = None;
    notice(panel, pal().notices.claim, |row| {
        row.horizontal_wrapped(|row| {
            if matches!(note, Note::Downloading(_)) {
                spinner(row);
            }
            row.colored_label(c32(pal().notice_text), words(&note));
            asked = answers(row, &note, updates, true);
        });
    });
    asked
}

/// The Settings panel's Updates section.
pub(super) fn section(panel: &mut egui::Ui, updates: &Updates) -> Option<Ask> {
    let mut asked = None;
    panel.add_space(10.0);
    panel.label(egui::RichText::new("Updates").strong());
    panel.label(format!("This is crabsim {}.", Version::own()));
    if !updates.looks() {
        panel.weak("It was built from its source, so it doesn't look for a newer one.");
        return None;
    }
    let mut on = updates.by_itself();
    let hint = "Once a day crabsim asks GitHub, where it is published, for the newest version. It sends nothing about you or your files, and downloads nothing until you say so.";
    if panel.checkbox(&mut on, "Look for a newer crabsim").on_hover_text(hint).changed() {
        asked = Some(Ask::ByItself(on));
    }
    if let Some(note) = updates.note() {
        panel.horizontal_wrapped(|row| {
            row.label(words(&note));
            asked = asked.or(answers(row, &note, updates, false));
        });
        return asked;
    }
    panel.horizontal_wrapped(|row| {
        if row.add_enabled(!updates.looking(), egui::Button::new("Look now")).clicked() {
            asked = Some(Ask::Look);
        }
        match updates.looked() {
            _ if updates.looking() => {
                spinner(row);
            }
            Some(Ok(())) => {
                row.weak("There is no newer one.");
            }
            Some(Err(why)) => {
                row.colored_label(c32(pal().problem), why);
            }
            None => {}
        }
    });
    asked
}

fn words(note: &Note) -> String {
    match note {
        Note::There { version, .. } => format!("crabsim {version} is there. You have {}.", Version::own()),
        Note::Downloading(progress) => progress.clone(),
        Note::Downloaded { version } => format!("crabsim {version} is downloaded. crabsim closes to install it."),
        Note::Failed { why, .. } => why.clone(),
    }
}

/// The buttons beside the words. `by_itself` when nobody asked, so that it can be put away.
fn answers(row: &mut egui::Ui, note: &Note, updates: &Updates, by_itself: bool) -> Option<Ask> {
    let mut asked = None;
    match note {
        Note::There { bytes: Some(bytes), .. } => {
            if row.button(format!("Download ({})", bytes_words(*bytes))).on_hover_text("From GitHub. Nothing is installed yet").clicked() {
                asked = Some(Ask::Download);
            }
        }
        Note::There { bytes: None, .. } => {}
        Note::Downloading(_) => {
            if row.button("Cancel").clicked() {
                asked = Some(Ask::Cancel);
            }
        }
        Note::Downloaded { .. } => {
            if row.button("Close and install").on_hover_text("Asks about what isn't saved, then starts the installer").clicked() {
                asked = Some(Ask::Install);
            }
        }
        Note::Failed { .. } => {
            if row.button("Try again").clicked() {
                asked = Some(Ask::Download);
            }
        }
    }
    if let Some(newer) = updates.newer() {
        row.hyperlink_to("What's new", &newer.page).on_hover_text(&newer.page);
    }
    if by_itself && !matches!(note, Note::Downloading(_)) && row.button("Not now").on_hover_text("Settings still has it").clicked() {
        asked = Some(Ask::PutAway);
    }
    asked
}
