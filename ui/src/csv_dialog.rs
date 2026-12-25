//! Asks which CSV file to read into a table or write of one, and does it away from the drawing
//! thread. What the files hold and what stands in the way is `crabsim_ui::table_files`.

use crate::{built, c32, pal, prose_in, save_change, Building, Session, Ui};
use bevy_egui::egui;
use crabsim_ui::run_tables::Run;
use crabsim_ui::table_files::{CsvForm, SEPARATORS};
use crabsim_ui::tables::{Opened, Rows, TableChange};
use crabsim_ui::workspace::{Refusal, Workspace};
use std::time::Duration;

/// How many of the models folder's files show before the list scrolls, as its height.
const OFFERED_HEIGHT: f32 = 160.0;

/// What is asked now, and what a file read gives the run that goes on.
#[derive(Default)]
pub struct CsvAsk {
    asked: Option<CsvForm>,
    /// Whether its field is still to be given the keyboard.
    begins: bool,
    /// Whether the file is being read or written.
    working: bool,
    for_run: Option<(String, Rows)>,
}

impl CsvAsk {
    pub fn is_open(&self) -> bool {
        self.asked.is_some()
    }
}

/// Asks for a file to read into `table`, or with `writes` to write it to.
pub fn ask(ui: &mut Ui, table: &str, writes: bool) {
    let Ok(opened) = Opened::read(ui.workspace.latest(), table) else { return };
    ui.csv = CsvAsk { asked: Some(CsvForm::new(&ui.workspace, table, &opened, writes)), begins: true, ..CsvAsk::default() };
}

/// Reads `file` into `table`: into the model, and into the run that goes on.
pub fn read(ui: &mut Ui, table: String, file: String) {
    ui.csv.working = true;
    let of = table.clone();
    let work = move |workspace: &mut Workspace| {
        let read = workspace.read_csv(&of, &file).map_err(|why| Box::new((Refusal::Invalid(why), None)))?;
        match workspace.change_table(&read.change, false) {
            Ok(_) => Ok(read),
            Err(refusal) => Err(Box::new((refusal, Some(read.change)))),
        }
    };
    save_change(ui, &format!("Reading a file into {table}"), false, work, move |ui, done| {
        ui.csv.working = false;
        match done.map_err(|refused| *refused) {
            Ok(read) => {
                ui.csv.asked = None;
                ui.history = None;
                ui.tables.say(&table, read.said, false);
                if let TableChange::Read { rows, columns: None, .. } = read.change
                    && !ui.view.reloads_now()
                {
                    ui.workspace.given_to_run(&table);
                    ui.csv.for_run = Some((table, rows));
                }
            }
            Err((refusal, Some(change))) if !matches!(refusal, Refusal::Invalid(_)) => {
                ui.csv.asked = None;
                built(ui, Building::Table(change), Err(refusal));
            }
            Err((refusal, _)) => match &mut ui.csv.asked {
                Some(form) => form.refused = Some(format!("Nothing was read: {refusal}")),
                None => ui.tables.say(&table, format!("Nothing was read: {refusal}"), true),
            },
        }
    });
}

fn write(ui: &mut Ui, form: CsvForm) {
    ui.csv.working = true;
    let run = run_of(ui);
    let rows: Option<Rows> = run.and_then(|run| Some(run.rows(run.table(run.find(&form.table)?)?)));
    let of = form.table.clone();
    // After the changes that aren't saved yet, which belong in the file.
    let work = move |workspace: &mut Workspace| {
        let (file, said) = workspace.write_csv(&form.table, &form, rows.as_ref())?;
        let remembered = workspace.remember_csv(&form.table, &file);
        Ok::<_, String>(match remembered {
            Ok(()) => said,
            Err(why) => format!("{said}. The table doesn't remember the file: {why}"),
        })
    };
    save_change(ui, &format!("Writing {of} to a file"), false, work, move |ui, done| {
        ui.csv.working = false;
        match (done, &mut ui.csv.asked) {
            (Ok(said), _) => {
                ui.csv.asked = None;
                ui.history = None;
                ui.tables.say(&of, said, false);
            }
            (Err(why), Some(form)) => form.refused = Some(format!("Nothing was written: {why}")),
            (Err(why), None) => ui.tables.say(&of, format!("Nothing was written: {why}"), true),
        }
    });
}

/// The run that goes on, once its state is there.
fn run_of(ui: &Ui) -> Option<Run<'_>> {
    let state = ui.view.full_state().filter(|_| !ui.view.reloads_now())?;
    Some(Run { model: ui.workspace.model(), texts: ui.workspace.attribute_table(), state })
}

/// Gives the run the rows read from a file.
fn into_the_run(ui: &mut Ui, session: &Session, wall: Duration) {
    let Some((table, rows)) = ui.csv.for_run.take() else { return };
    let Some(run) = run_of(ui) else { return };
    let Some((id, edit)) = run.find(&table).and_then(|id| Some((id, run.whole(&run.table(id)?.rows, &rows)))) else { return };
    let sent = session.0.lock().expect("the session lock is never poisoned").edit_table(id, edit);
    match sent {
        Ok(()) => ui.view.table_changed(wall),
        Err(error) => ui.view.observe(&crabsim::SessionOutput::Error(error), wall),
    }
}

/// Draws the question, if one is asked.
pub fn csv_dialog(ctx: &egui::Context, ui: &mut Ui, session: &Session, wall: Duration) {
    into_the_run(ui, session, wall);
    let Some(mut form) = ui.csv.asked.take() else { return };
    let runs = run_of(ui).is_some_and(|run| run.find(&form.table).is_some());
    let opened = Opened::read(ui.workspace.latest(), &form.table).ok();
    let (list, bare) = opened.as_ref().map_or((false, false), |opened| (opened.is_list(), opened.columns.columns.is_empty()));
    let working = ui.csv.working;
    let mut answer = None;
    let modal = egui::Modal::new(egui::Id::new("file of a table")).show(ctx, |modal| {
        modal.set_max_width(480.0);
        modal.heading(if form.writes { format!("Write {} to a CSV file", form.table) } else { format!("Read a CSV file into {}", form.table) });
        modal.label(match (form.writes, runs) {
            (true, true) => "Its rows as the run has them now, for Excel or another program.",
            (true, false) => "For Excel or another program. The model keeps its own rows.",
            (false, _) if list => "One value on each line, in place of those here.",
            (false, _) if bare => "Its first line gives the columns, and the lines below it the rows.",
            (false, true) => "Its rows take the place of those here, in the run and in the model. Its first line has the columns' headings, in any order.",
            (false, false) => "Its rows take the place of those here. Its first line has the columns' headings, in any order.",
        });
        if !form.offered.is_empty() {
            modal.add_space(4.0);
            egui::ScrollArea::vertical().max_height(OFFERED_HEIGHT).show(modal, |modal| {
                for name in &form.offered {
                    if modal.selectable_label(form.file == *name, name).clicked() {
                        form.file.clone_from(name);
                    }
                }
            });
        }
        let field = modal.add(egui::TextEdit::singleline(&mut form.file).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).hint_text("a name in the models folder, or a full path"));
        if std::mem::take(&mut ui.csv.begins) {
            field.request_focus();
        }
        let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
        form.look(&ui.workspace);
        if form.writes {
            modal.horizontal(|row| {
                row.label("Cells parted by");
                for (separator, words, hint) in SEPARATORS {
                    row.radio_value(&mut form.separator, separator, words).on_hover_text(hint);
                }
            });
        }
        if form.writes && form.is_there() {
            prose_in(modal, "There is a file of this name already: writing replaces it.", c32(pal().note));
        }
        if let Some(why) = &form.refused {
            prose_in(modal, why, c32(pal().problem));
        }
        modal.add_space(8.0);
        modal.horizontal(|row| {
            let ready = form.is_ready() && !working;
            let words = match (form.writes, form.is_there()) {
                (true, true) => "Replace",
                (true, false) => "Write",
                (false, _) => "Read",
            };
            if row.add_enabled(ready, egui::Button::new(words)).clicked() || (entered && ready) {
                answer = Some(true);
            }
            if row.button("Cancel").clicked() {
                answer = Some(false);
            }
            if working {
                row.spinner();
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    match answer {
        Some(false) => {}
        None => ui.csv.asked = Some(form),
        Some(true) => {
            form.refused = None;
            ui.csv.asked = Some(form.clone());
            if form.writes { write(ui, form) } else { read(ui, form.table, form.file) }
        }
    }
}
