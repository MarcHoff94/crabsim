//! Drawing a table or list (ADR 0044, spec issue 403, T12): its grid of cells, only the rows in
//! view, in the window of the object or class it is, unfolded under the row it lies in, or in a
//! window of its own, and the form its columns are changed in. What a cell shows and takes, what a
//! paste does and what a change is are worked out in `crate::tables`, `crate::run_tables`
//! and `crate::table_columns`.

use crate::window::pick_field::{pick_field, pick_in_a_row, PickField};
use crate::window::{above_the_bar, built, c32, canvas_with_bar, own_name, pal, prose_in, save_change, show_class, step_history, Building, Session, Ui, RESET_FIRST};
use crabsim::TableId;
use crabsim_model::tables::Columns;
use crabsim_model::{Attribute, Model, Origin, OwnValue, Type};
use crate::orders::{self, InScenarios, Orders, Progress};
use crate::pick::Entries;
use crate::run_tables::{inner, Run, Shown};
use crate::table_columns::{types_offered, ColumnsForm};
use crate::table_files::no_csv;
use crate::table_search::{Search, Which, A_FRAME};
use crate::tables::{self, cells_of, copy, count_words, made_of, name_inside, paste, read, refused, row_with, typed_as, Cell, Edit, Go, MadeOf, Names, Opened, Row, RowPlaces, Rows, Seen, Selection, SortBy, TableChange};
use crate::view::ViewState;
use crate::workspace::{Refusal, Workspace};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How high a row and the headings are, and how wide a column is at least and at most.
const ROW: f32 = 22.0;
const HEAD: f32 = 24.0;
const LEAST: f32 = 64.0;
const MOST: f32 = 300.0;

/// How wide a table's window opens.
pub const WIDTH: f32 = 440.0;

/// How many of its first rows a column's width is worked out from, before any scrolled to.
const MEASURED: usize = 60;

/// How many rows of a table unfolded under its row show before it scrolls.
const UNFOLDED: usize = 8;

/// How high a grid is before it scrolls, in a window that isn't stretched.
const ROOM: f32 = 420.0;

/// What the user asked for about a table, by its name.
#[derive(Debug, Clone)]
pub enum Ask {
    /// Its rows changed by hand, in the run's table too where it was one's.
    Edit { table: String, edit: Edit, run: Option<(TableId, Seen)> },
    /// Its rows in the order of a column.
    Sort { table: String, by: SortBy },
    /// Columns and rows made of a paste.
    Make { table: String, made: MadeOf },
    /// Other columns, emptying what doesn't fit them only when `sure`.
    Columns { table: String, columns: Columns, from: Vec<Option<usize>>, sure: bool },
    ValueType { table: String, kind: Type, sure: bool },
    /// The rows, columns or type of its class again.
    Restore { table: String, attribute: Attribute },
    /// Which CSV file to read into it, or with `writes` to write it to.
    Csv { table: String, writes: bool },
    /// The CSV file it remembers, read again.
    ReadAgain { table: String, file: String },
    /// A window of its own.
    Open(String),
    /// The window of an object of the model, such as a Source working off the orders.
    OpenObject(String),
    OpenClass(String),
    Step { redo: bool },
}

/// A cell being typed into.
#[derive(Debug, Clone)]
struct Typing {
    at: Cell,
    text: String,
    /// What it offers, for a cell that is picked rather than typed.
    offered: Option<Entries>,
    /// Whether the field has the keyboard, or waits a frame for the key that began it to pass.
    has_keyboard: bool,
    waits: bool,
}

/// The form of its columns, or of a list's type.
#[derive(Debug, Clone, Default)]
struct Changing {
    form: ColumnsForm,
    /// What stands in its way, or how many cells would be emptied, asked once.
    wrong: Option<String>,
    empties: Option<usize>,
    types: Entries,
    /// For an order list, the attributes a column can give the MUs of each order.
    gives: Vec<(String, Type)>,
}

/// The search open over a grid.
struct Finding {
    search: Search,
    /// Whether its field is to take the keyboard, with what is typed in it selected.
    wants_keyboard: bool,
    /// The cell it selected last: any other the user did, and the search goes on from there.
    went: Option<Cell>,
}

/// What a table's grid keeps between frames.
#[derive(Default)]
struct TableView {
    /// What it was read from: the model's version, and whether a run goes on.
    read_at: Option<(u64, bool)>,
    opened: Option<Result<Opened, String>>,
    /// The run's table it is.
    in_run: Option<TableId>,
    /// Changes by hand that aren't saved yet, and the rows with them.
    unsaved: Vec<Edit>,
    rows: RowsShown,
    /// Those that no save has begun with yet.
    waiting: Arc<Mutex<Vec<Edit>>>,
    /// Cells changed in the run whose state isn't there yet, and the rows they were changed in.
    ahead: HashMap<Cell, String>,
    ahead_of: usize,
    selection: Option<Selection>,
    typing: Option<Typing>,
    /// What came of the last thing done, and whether it was refused.
    said: Option<(String, bool)>,
    finding: Option<Finding>,
    unfolded: BTreeSet<Cell>,
    changing: Option<Changing>,
    widths: Vec<f32>,
    /// Whether the cell selected is to come into view, and whether the grid is to take the keyboard.
    follow: bool,
    wants_keyboard: bool,
}

/// The rows a view shows of the model's, none read yet to begin with.
struct RowsShown(Rows);

impl Default for RowsShown {
    fn default() -> RowsShown {
        RowsShown([].into())
    }
}

/// A table in a window of its own.
struct Floating {
    id: u64,
    table: String,
}

/// What the grids drawn keep, by their tables' names, and the windows of tables that are attributes
/// or lie in cells.
#[derive(Default)]
pub struct TableViews {
    views: HashMap<String, TableView>,
    windows: Vec<Floating>,
    counted: u64,
    raise: Option<u64>,
    /// The grid that had the keyboard last.
    keyboard: Option<egui::Id>,
    /// Who works off the order lists in scenarios, with the hash of the file it was read from.
    pub in_scenarios: (Option<String>, InScenarios),
}

impl TableViews {
    /// Whether an order list is shown, or was.
    pub fn show_orders(&self) -> bool {
        self.views.values().any(|view| matches!(&view.opened, Some(Ok(opened)) if opened.orders.is_some()))
    }

    /// Another model's tables are other tables.
    pub fn another_model(&mut self) {
        *self = TableViews { counted: self.counted, ..TableViews::default() };
    }

    /// The windows of their own, in the order they were opened.
    pub fn windows(&self) -> impl Iterator<Item = (u64, &str)> {
        self.windows.iter().map(|window| (window.id, window.table.as_str()))
    }

    pub fn open(&mut self, table: &str) {
        let known = self.windows.iter().find(|window| window.table == table).map(|window| window.id);
        let id = known.unwrap_or_else(|| {
            self.counted += 1;
            self.windows.push(Floating { id: self.counted, table: table.to_string() });
            self.counted
        });
        self.raise = Some(id);
        self.views.entry(table.to_string()).or_default().opens();
    }

    pub fn close(&mut self, id: u64) {
        self.windows.retain(|window| window.id != id);
    }

    /// Lets the grid of `table` take the keyboard when it is next drawn, as when its window opens.
    pub fn give_keyboard(&mut self, table: &str) {
        self.views.entry(table.to_string()).or_default().opens();
    }

    /// Whether a grid has the keyboard, so that Delete empties its cells rather than removing what is
    /// selected on the canvas.
    pub fn has_keyboard(&self, ctx: &egui::Context) -> bool {
        self.keyboard.is_some() && ctx.memory(|memory| memory.focused()) == self.keyboard
    }

    pub fn say(&mut self, table: &str, words: String, refused: bool) {
        if let Some(view) = self.views.get_mut(table) {
            view.said = Some((words, refused));
        }
    }
}

/// What tables are read from: the model, and the run of it that goes on.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    workspace: &'a Workspace,
    run: Option<Run<'a>>,
    running: bool,
    version: u64,
}

impl<'a> Source<'a> {
    pub fn new(workspace: &'a Workspace, view: &'a ViewState, generation: u64) -> Source<'a> {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::hash::DefaultHasher::new();
        (generation, workspace.file_hash()).hash(&mut hasher);
        let running = !view.reloads_now();
        let state = view.full_state().filter(|_| running);
        Source { workspace, run: state.map(|state| Run { model: workspace.model(), texts: workspace.attribute_table(), state }), running, version: hasher.finish() }
    }

    fn model(&self, in_run: bool) -> &'a Model {
        if in_run { self.workspace.model() } else { self.workspace.latest() }
    }
}

impl TableView {
    /// Its window opens: the keyboard goes to it, and what was said in it before is over.
    fn opens(&mut self) {
        self.wants_keyboard = true;
        self.said = None;
        self.finding = None;
    }

    /// Opens the search, or gives its field the keyboard again.
    fn finds(&mut self) {
        let from = self.selection.map(|selection| selection.to);
        let finding = self.finding.get_or_insert_with(|| Finding { search: Search::new(from.unwrap_or_default()), wants_keyboard: true, went: from });
        finding.wants_keyboard = true;
    }

    /// Reads the table again where the model or the run isn't the one it was read from.
    fn read(&mut self, name: &str, source: &Source) {
        // Until the first state of a run is there, it is read again each frame.
        let now = (source.version, source.running && source.run.is_some());
        if self.read_at == Some(now) {
            return;
        }
        self.read_at = Some(now);
        let in_run = source.run.and_then(|run| run.find(name));
        // What was said of the model's rows is over as a run begins, and of a run's with the run.
        if self.in_run.is_some() != in_run.is_some() {
            self.said = None;
        }
        self.in_run = in_run;
        self.take(Opened::read(source.model(self.in_run.is_some()), name));
    }

    /// Takes a table read anew, the changes that aren't saved yet on top of it.
    fn take(&mut self, opened: Result<Opened, String>) {
        let columns = |opened: &Option<Result<Opened, String>>| opened.as_ref().and_then(|opened| Some(opened.as_ref().ok()?.columns.clone()));
        let before = columns(&self.opened);
        self.opened = Some(opened);
        if columns(&self.opened) != before {
            self.widths.clear();
            self.unfolded.clear();
            self.typing = None;
        }
        self.apply_unsaved();
    }

    fn apply_unsaved(&mut self) {
        let Some(Ok(opened)) = &self.opened else { return };
        let width = (!opened.is_list()).then_some(opened.columns.columns.len());
        self.rows = RowsShown(self.unsaved.iter().fold(opened.rows.clone(), |rows, edit| edit.made(&rows, width)));
    }

    fn shown<'s>(&self, source: &Source<'s>) -> Shown<'s> {
        match (source.run, self.in_run) {
            (Some(run), Some(id)) => match run.table(id) {
                Some(table) => Shown::Run(run, table.rows.clone()),
                None => Shown::Model(self.rows.0.clone()),
            },
            _ => Shown::Model(self.rows.0.clone()),
        }
    }
}

/// Why a table's rows can't be changed now, if they can't.
type Locked<'a> = Option<&'a str>;

/// Draws the table called `name` with where its columns and rows come from, for the window of the
/// object or class it is, or one of its own. `locked` says why nothing of it can be changed.
pub fn section(ui: &mut egui::Ui, views: &mut TableViews, source: &Source, name: &str, locked: Locked, room: f32) -> Vec<Ask> {
    let mut asked = Vec::new();
    let mut view = views.views.remove(name).unwrap_or_default();
    view.read(name, source);
    // What is drawn of it stays the same while the view it is of changes.
    let opened = view.opened.clone();
    match opened {
        Some(Ok(opened)) => {
            where_from(ui, &mut view, source, name, &opened, locked, &mut asked);
            let shown = view.shown(source);
            let names = Names::new(source.model(view.in_run.is_some()));
            let what = Drawn { name, opened: &opened, shown: &shown, names: &names, locked, source, in_run: view.in_run };
            if let Some(orders) = &opened.orders {
                worked_off(ui, &mut view, &what, orders, &views.in_scenarios.1, &mut asked);
            }
            if opened.columns.columns.is_empty() {
                no_columns(ui, views, &mut view, &what, &mut asked);
            } else {
                toolbar(ui, &mut view, &what, &mut asked);
                search_bar(ui, &mut view, &what);
                grid(ui, views, &mut view, &what, room, &mut asked);
            }
            said(ui, &view);
        }
        Some(Err(why)) => {
            prose_in(ui, &why, c32(pal().problem));
        }
        None => {}
    }
    views.views.insert(name.to_string(), view);
    asked
}

/// The most Sources working off an order list that are named over it.
const SOURCES: usize = 5;

/// Which Sources work off an order list, each a link to its window, and during a run the order each
/// is at, a click on which selects it.
fn worked_off(ui: &mut egui::Ui, view: &mut TableView, what: &Drawn, orders: &Orders, in_scenarios: &InScenarios, asked: &mut Vec<Ask>) {
    if orders.of_class {
        return;
    }
    let mut source_link = |row: &mut egui::Ui, source: &str| {
        if row.link(source).on_hover_text("Open its window").clicked() {
            asked.push(Ask::OpenObject(source.to_string()));
        }
    };
    if let (Shown::Run(run, _), Some(id)) = (what.shown, what.in_run) {
        let (shown, more) = Progress::of_list(run, id, SOURCES);
        for progress in &shown {
            ui.horizontal_wrapped(|row| {
                source_link(row, &progress.source);
                row.label("is at");
                match progress.row {
                    Some(at) => {
                        if row.link(&progress.at).on_hover_text("Show this order in the rows below").clicked() {
                            view.selection = Some(Selection::at(Cell { row: at as usize, column: 0 }));
                            view.follow = true;
                        }
                    }
                    None => drop(row.label(&progress.at)),
                }
                if let Some(waits) = &progress.waits {
                    row.label(egui::RichText::new(waits).color(c32(pal().note)));
                }
            });
        }
        if more > 0 {
            ui.label(egui::RichText::new(format!("and {more} more Sources, whose rows are marked below")).weak());
        }
        if !shown.is_empty() {
            return;
        }
    }
    let mut by = |ui: &mut egui::Ui, words: &str, sources: &[String]| {
        ui.horizontal_wrapped(|row| {
            row.label(words);
            for source in sources.iter().take(SOURCES) {
                source_link(row, source);
            }
            if sources.len() > SOURCES {
                row.label(format!("and {} more", sources.len() - SOURCES));
            }
            if sources.len() > 1 {
                row.label(egui::RichText::new("Each makes every order").weak());
            }
        });
    };
    // The run plays a scenario that gives Sources other lists than the model.
    if let Some(playing) = what.source.workspace.playing()
        && let Some(sources) = in_scenarios.in_one(&playing.name, what.name)
    {
        match sources {
            [] => drop(ui.label(format!("In \"{}\" no Source works it off", playing.name))),
            sources => by(ui, &format!("In \"{}\" worked off by", playing.name), sources),
        }
        return;
    }
    let others: Vec<(&str, &[String])> = in_scenarios.others(what.name).take(SOURCES).collect();
    if !orders.sources.is_empty() {
        by(ui, "Worked off by", &orders.sources);
    } else if others.iter().all(|(_, sources)| sources.is_empty()) {
        ui.horizontal_wrapped(|row| {
            row.label("No Source works it off yet: choose it in a Source's");
            row.label(egui::RichText::new("orders").strong());
        });
    }
    for (scenario, sources) in others {
        match sources {
            [] => drop(ui.label(format!("In \"{scenario}\" no Source works it off"))),
            sources => by(ui, &format!("In \"{scenario}\" worked off by"), sources),
        }
    }
}

/// Whether the grid takes the keyboard now, once the click that opened its window has ended: a click
/// ending elsewhere takes the keyboard away again.
fn takes_keyboard(ui: &egui::Ui, view: &mut TableView) -> bool {
    if !view.wants_keyboard || ui.input(|input| input.pointer.any_down() || input.pointer.any_released()) {
        return false;
    }
    view.wants_keyboard = false;
    true
}

fn said(ui: &mut egui::Ui, view: &TableView) {
    if let Some((words, refused)) = &view.said {
        prose_in(ui, words, c32(if *refused { pal().problem } else { pal().muted }));
    }
}

/// Where its columns and rows come from, with what brings back its class's, and the form of
/// its columns.
fn where_from(ui: &mut egui::Ui, view: &mut TableView, source: &Source, name: &str, opened: &Opened, locked: Locked, asked: &mut Vec<Ask>) {
    let from = |ui: &mut egui::Ui, what: &str, origin: &Origin, asked: &mut Vec<Ask>| match origin {
        Origin::Instance => {
            ui.label(format!("{what} set here"));
        }
        Origin::Class(class) => {
            ui.label(format!("{what} from class"));
            if ui.link(own_name(class)).on_hover_text(class).clicked() {
                asked.push(Ask::OpenClass(class.clone()));
            }
        }
        Origin::BuiltIn => {}
    };
    // Its class's again, where it has a class that could have some.
    let restores = |ui: &mut egui::Ui, hint: &str| ui.add_enabled(locked.is_none(), egui::Button::new("Restore").small()).on_hover_text(hint).on_disabled_hover_text(locked.unwrap_or_default()).clicked();
    // Restore brings back only what a class of the user's own could give.
    let of_class = !opened.is_own() && !opened.nested;
    if let Some(origin) = &opened.columns_from {
        ui.horizontal_wrapped(|row| {
            let what = if opened.is_list() { "Type" } else { "Columns" };
            from(row, what, origin, asked);
            if opened.orders.is_some() && *origin == Origin::BuiltIn {
                row.label("Columns every order list has");
            }
            if opened.columns_above && of_class && *origin == Origin::Instance && restores(row, if opened.class_gives { "Take its class's again. Cells that don't fit them would be a problem" } else { "Take the columns every order list has again" }) {
                asked.push(Ask::Restore { table: name.to_string(), attribute: if opened.is_list() { Attribute::ValueType } else { Attribute::Columns } });
            }
            // An own attribute's columns are given where it is declared.
            if of_class || (opened.is_own() && !opened.nested && *origin == Origin::Instance) {
                let words = if opened.is_list() { "Change its type" } else { "Change columns" };
                let can = locked.is_none() && !source.running;
                let button = row.add_enabled(can, egui::Button::new(words).small().selected(view.changing.is_some())).on_disabled_hover_text(locked.unwrap_or(RESET_FIRST));
                if button.clicked() {
                    view.changing = if view.changing.is_some() { None } else { Some(changing(source, opened)) };
                }
            }
        });
    }
    ui.horizontal_wrapped(|row| {
        // One in a cell has its rows with the cell.
        if !opened.nested {
            if opened.rows_from == Origin::BuiltIn && opened.rows.is_empty() {
                row.label("No rows yet");
            } else {
                from(row, "Rows", &opened.rows_from, asked);
            }
            if opened.class_gives && opened.rows_from == Origin::Instance && restores(row, "Take its class's rows again. Undo brings back these") {
                asked.push(Ask::Restore { table: name.to_string(), attribute: Attribute::Rows });
            }
        }
        csv_buttons(row, name, opened, locked, source.running, asked);
    });
    if let Some(why) = locked {
        ui.label(egui::RichText::new(why).weak());
    }
    if let Some(changing) = &mut view.changing {
        let done = columns_form(ui, changing, source, name, opened, asked);
        if done {
            view.changing = None;
        }
    }
}

fn changing(source: &Source, opened: &Opened) -> Changing {
    let gives = opened.orders.as_ref().map(|orders| orders::attributes_to_give(source.workspace.latest(), orders)).unwrap_or_default();
    Changing { gives, form: ColumnsForm::of(&opened.columns), types: types_offered(source.workspace.latest(), !opened.is_list()), ..Changing::default() }
}

/// The form of a table's columns, or of a list's type. Says when it is done with.
fn columns_form(ui: &mut egui::Ui, changing: &mut Changing, source: &Source, name: &str, opened: &Opened, asked: &mut Vec<Ask>) -> bool {
    let mut done = false;
    let before = changing.form.clone();
    egui::Frame::group(ui.style()).show(ui, |ui| {
        let list = opened.is_list();
        column_rows(ui, &mut changing.form, &changing.types, list, 0);
        if opened.orders.is_some() {
            columns_for_mus(ui, changing);
        }
        if changing.form != before {
            (changing.wrong, changing.empties) = (None, None);
        }
        if let Some(why) = &changing.wrong {
            prose_in(ui, why, c32(pal().problem));
        }
        if let Some(count) = changing.empties {
            prose_in(ui, &format!("{count} cell{} can't be read as the new type and would be emptied.", if count == 1 { "" } else { "s" }), c32(pal().note));
        }
        ui.horizontal(|row| {
            let words = if changing.empties.is_some() { "Apply and empty them" } else { "Apply" };
            if row.add_enabled(changing.form != ColumnsForm::of(&opened.columns), egui::Button::new(words)).clicked() {
                let names = Names::new(source.workspace.latest());
                match changing.form.columns(&names) {
                    Ok(columns) if list => asked.push(Ask::ValueType { table: name.to_string(), kind: columns.columns[0].kind.clone(), sure: changing.empties.is_some() }),
                    Ok(columns) => asked.push(Ask::Columns { table: name.to_string(), columns, from: changing.form.from(), sure: changing.empties.is_some() }),
                    Err(why) => changing.wrong = Some(why),
                }
            }
            done = row.button("Cancel").clicked();
        });
    });
    done
}

/// The attributes of the MUs an order list has no column for yet, a click on which adds one.
fn columns_for_mus(ui: &mut egui::Ui, changing: &mut Changing) {
    let Changing { form, gives, .. } = changing;
    prose_in(ui, "A column headed by an attribute of the MUs gives its value to every MU of the order.", c32(pal().muted));
    let missing: Vec<&(String, Type)> = gives.iter().filter(|(name, _)| !form.rows.iter().any(|row| row.heading.trim() == name)).collect();
    if missing.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|row| {
        for (name, kind) in missing {
            if row.small_button(format!("+ {name}")).on_hover_text(format!("A column for {name}, {}", crabsim_model::types::with_article(kind))).clicked() {
                form.add_called(name, kind);
            }
        }
    });
}

fn column_rows(ui: &mut egui::Ui, form: &mut ColumnsForm, types: &Entries, list: bool, depth: usize) {
    let (mut gone, mut moved) = (None, None);
    let count = form.rows.len();
    for (place, column) in form.rows.iter_mut().enumerate() {
        ui.push_id(("column", depth, place), |ui| {
            ui.horizontal(|row| {
                row.add_space(depth as f32 * 18.0);
                if list {
                    row.label("Each value is of type");
                } else {
                    row.add(egui::TextEdit::singleline(&mut column.heading).desired_width(150.0).hint_text("heading")).on_hover_text("A name, or an object or class of the model, which `this` and `mu.class` then find the column by");
                }
                let kind = PickField { value: &column.kind, shown: &column.kind, hint: "type", hover: "What its cells hold", width: 150.0, height: 0.0, focus: None };
                if let Some(picked) = pick_field(row, "type", &kind, || types.clone()) {
                    column.kind = picked;
                }
                if !list {
                    let mut small = |words: &str, on: bool, hint: &str| row.add_enabled(on, egui::Button::new(words).small()).on_hover_text(hint).clicked();
                    if small("\u{2191}", place > 0, "Move it one to the left") {
                        moved = Some((place, false));
                    }
                    if small("\u{2193}", place + 1 < count, "Move it one to the right") {
                        moved = Some((place, true));
                    }
                    if small("\u{d7}", true, "Take the column out, with its cells") {
                        gone = Some(place);
                    }
                    let finds = form.index == Some(place);
                    if row.radio(finds, "finds rows").on_hover_text("The column whose entries a row is found by, each once").clicked() {
                        form.index = if finds { None } else { Some(place) };
                    }
                }
            });
            if !list && column.kind == "Table" {
                column_rows(ui, &mut column.inner, types, false, depth + 1);
            }
        });
    }
    if let Some((place, down)) = moved {
        form.shift(place, down);
    }
    if let Some(place) = gone {
        form.remove(place);
    }
    if !list {
        ui.horizontal(|row| {
            row.add_space(depth as f32 * 18.0);
            if row.small_button("+ column").clicked() {
                form.add();
            }
            if form.index.is_none() && !form.rows.is_empty() {
                row.label(egui::RichText::new("Rows are found by their number only").weak());
            }
        });
    }
}

/// A table as it is drawn.
struct Drawn<'d, 's> {
    name: &'d str,
    opened: &'d Opened,
    shown: &'d Shown<'s>,
    names: &'d Names<'d>,
    /// Why its rows can't be changed now.
    locked: Locked<'d>,
    source: &'d Source<'s>,
    in_run: Option<TableId>,
}

impl Drawn<'_, '_> {
    fn edit(&self, edit: Edit) -> Ask {
        let run = self.in_run.map(|id| {
            let index = self.opened.columns.index().filter(|_| !self.opened.is_list());
            let entry = |row: usize| Some((row, self.shown.value(self.opened, Cell { row, column: index? })));
            (id, Seen { count: self.shown.count(), entries: edit.touched().filter_map(entry).collect() })
        });
        Ask::Edit { table: self.name.to_string(), edit, run }
    }

    /// A row to put in before the place `before`, with nothing in it but the cell at `column`. One of
    /// an order list is an order at once, with the product of the row above it.
    fn new_row(&self, before: usize, column: usize, value: Row) -> Row {
        let row = row_with(&self.opened.columns, column, value);
        let Some(orders) = &self.opened.orders else { return row };
        let above = before.checked_sub(1).map(|row| row_with(&self.opened.columns, orders.product, self.shown.value(self.opened, Cell { row, column: orders.product })));
        orders.new_row(row, above.as_ref())
    }

    /// Asks for `edit`, or says why it can't be: two rows with one entry, too many rows, an order
    /// without its product or count.
    fn change(&self, view: &mut TableView, edit: Edit, asked: &mut Vec<Ask>) -> bool {
        if edit.is_empty() {
            return false;
        }
        if let Some(why) = self.opened.orders.as_ref().and_then(|orders| orders.refused(&edit, self.shown.count())) {
            view.said = Some((why, true));
            return false;
        }
        let limit = row_limit(self.names.model(), self.opened);
        let rows = || self.shown.rows();
        if let Some(why) = refused(&edit, &rows(), &self.opened.columns, limit) {
            view.said = Some((why, true));
            return false;
        }
        view.said = None;
        if !edit.only_sets() && !edit.remove.is_empty() {
            view.unfolded.clear();
        }
        asked.push(self.edit(edit));
        true
    }
}

/// The most rows a table may have, where it says so.
fn row_limit(model: &Model, opened: &Opened) -> Option<u64> {
    if opened.nested {
        return None;
    }
    let resolved = if opened.instance { model.resolve(model.instances.iter().position(|instance| instance.name == opened.owner)?) } else { model.resolve_class(&opened.owner) }?;
    if opened.is_own() { resolved.own(&opened.attribute)?.table.as_ref()?.row_limit } else { resolved.attributes.row_limit }
}

/// What an event pastes: Ctrl+V comes as text typed while Ctrl is held, where AltGr, which Windows
/// says as Ctrl and Alt, types.
fn pasted(event: &egui::Event, held: egui::Modifiers) -> Option<&str> {
    match event {
        egui::Event::Paste(text) => Some(text),
        egui::Event::Text(text) if held.command && !held.alt || text.contains(['\t', '\n']) => Some(text),
        _ => None,
    }
}

/// A table without columns: what to do, taking a paste.
fn no_columns(ui: &mut egui::Ui, views: &mut TableViews, view: &mut TableView, what: &Drawn, asked: &mut Vec<Ask>) {
    let words = "Copy cells in Excel, headings included, and paste them here with Ctrl+V. Or add columns with Change columns.";
    let shown = egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_width(ui.available_width().min(460.0));
        ui.add_space(18.0);
        ui.vertical_centered(|ui| ui.label(egui::RichText::new(words).weak()));
        ui.add_space(18.0);
    });
    let id = ui.make_persistent_id(("table grid", what.name));
    let zone = ui.interact(shown.response.rect, id, egui::Sense::click());
    if zone.clicked() || takes_keyboard(ui, view) {
        zone.request_focus();
    }
    if !zone.has_focus() {
        return;
    }
    views.keyboard = Some(id);
    ui.painter().rect_stroke(shown.response.rect, 4.0, egui::Stroke::new(1.5, c32(pal().accent)), egui::StrokeKind::Inside);
    let pasted_now = ui.input(|input| input.events.iter().find_map(|event| pasted(event, input.modifiers).map(str::to_string)));
    if let Some(text) = pasted_now {
        view.said = match (what.locked, what.source.running) {
            (Some(why), _) => Some((why.to_string(), true)),
            (None, true) => Some((RESET_FIRST.to_string(), true)),
            (None, false) => match made_of(&cells_of(&text), what.names) {
                Ok(made) => {
                    let said = made.said.clone();
                    asked.push(Ask::Make { table: what.name.to_string(), made });
                    Some((said, false))
                }
                Err(why) => Some((why, true)),
            },
        };
    }
}

/// The buttons over a grid: how many rows it has, and rows put in and taken out.
fn toolbar(ui: &mut egui::Ui, view: &mut TableView, what: &Drawn, asked: &mut Vec<Ask>) {
    let (rows, list) = (what.shown.count(), what.opened.is_list());
    ui.horizontal(|row| {
        row.label(egui::RichText::new(count_words(rows, list)).weak());
        let chosen = view.selection.map(|selection| *selection.rows().start()..(*selection.rows().end() + 1).min(rows)).filter(|chosen| !chosen.is_empty());
        let many = chosen.as_ref().map_or(1, std::iter::ExactSizeIterator::len);
        let one = if list { "value" } else { "row" };
        let why = what.locked.unwrap_or("Select a cell first");
        let insert_why = if what.in_run.is_some() { "A run takes new rows at the end only" } else { why };
        let insert = row.add_enabled(what.locked.is_none() && chosen.is_some() && what.in_run.is_none(), egui::Button::new(format!("Insert {one}")).small());
        if insert.on_hover_text(if what.opened.orders.is_some() { "One more order above the one selected, of the product above it".to_string() } else { format!("An empty {one} above the one selected") }).on_disabled_hover_text(insert_why).clicked() {
            insert_row(view, what, asked);
        }
        let words = if many > 1 { format!("Remove {many} {one}s") } else { format!("Remove {one}") };
        if row.add_enabled(what.locked.is_none() && chosen.is_some(), egui::Button::new(words).small()).on_disabled_hover_text(why).clicked() {
            remove_rows(view, what, asked);
        }
        if row.add(egui::Button::new("Find").small().selected(view.finding.is_some())).on_hover_text("Find a text in the cells (Ctrl+F)").clicked() {
            view.finds();
        }
        if what.in_run.is_some() {
            row.label(egui::RichText::new("As the run has it now").weak()).on_hover_text("What you change stays after Reset. What code changed goes, unless the table keeps it");
        }
    });
}

/// The field that finds a text in what the cells show, over the grid: which match is selected and of
/// how many, Enter and Shift+Enter for the next and the one before, Escape to close it.
fn search_bar(ui: &mut egui::Ui, view: &mut TableView, what: &Drawn) {
    let (grid, id) = (ui.make_persistent_id(("table grid", what.name)), ui.make_persistent_id(("table search", what.name)));
    // Ctrl+F of the grid or the field, or with the keyboard nowhere of the window in front.
    let here = ui.memory(|memory| match memory.focused() {
        Some(focused) => focused == grid || focused == id,
        None => memory.top_modal_layer().is_none() && memory.areas().top_layer_id(egui::Order::Middle) == Some(ui.layer_id()),
    });
    if here && view.typing.is_none() && ui.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
        view.finds();
    }
    let Some(finding) = &mut view.finding else { return };
    let selected = view.selection.map(|selection| selection.to);
    if selected != finding.went {
        finding.search.from = selected.unwrap_or_default();
        finding.went = selected;
    }
    let mut closes = false;
    ui.horizontal(|row| {
        let all = std::mem::take(&mut finding.wants_keyboard);
        if all {
            row.memory_mut(|memory| memory.request_focus(id));
        }
        let field = egui::TextEdit::singleline(&mut finding.search.text).id(id).hint_text("Find in the cells").desired_width(190.0).return_key(None);
        let mut field = field.show(row);
        if all {
            let end = egui::text::CCursor::new(finding.search.text.chars().count());
            field.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
            field.state.store(row.ctx(), id);
        }
        finding.search.typed();
        closes = field.response.lost_focus() && row.input(|input| input.key_pressed(egui::Key::Escape));
        let (enter, shift) = row.input(|input| (input.key_pressed(egui::Key::Enter), input.modifiers.shift));
        let enter = enter && field.response.has_focus();
        let from = selected.unwrap_or(finding.search.from);
        let mut goes = enter.then_some(if shift { Which::Before(from) } else { Which::After(from) });
        // The place of what is said stays the same, or the buttons would move under the pointer.
        let said = row.allocate_exact_size(egui::vec2(104.0, row.spacing().interact_size.y), egui::Sense::hover()).0;
        for (words, hint, which) in [("\u{2191}", "The match before (Shift+Enter)", Which::Before(from)), ("\u{2193}", "The next match (Enter)", Which::After(from))] {
            if row.small_button(words).on_hover_text(hint).clicked() {
                goes = Some(which);
                finding.wants_keyboard = true;
            }
        }
        closes |= row.small_button("\u{d7}").on_hover_text("Close the search (Esc)").clicked();
        if let Some(which) = goes {
            // Typing on goes on from here.
            finding.search.from = from;
            finding.search.ask(which);
        }
        if let Some(cell) = finding.search.go_on(what.opened, what.shown, A_FRAME) {
            finding.went = Some(cell);
            view.selection = Some(Selection::at(cell));
            view.follow = true;
        }
        if finding.search.is_looking() || finding.wants_keyboard {
            row.ctx().request_repaint();
        }
        let colour = if finding.search.found_nothing() { pal().problem } else { pal().muted };
        let words = finding.search.words(view.selection.map(|selection| selection.to));
        row.painter().text(said.left_center(), egui::Align2::LEFT_CENTER, words, egui::TextStyle::Body.resolve(row.style()), c32(colour));
    });
    if closes {
        view.finding = None;
        // Back to the cells, at the match, which this Escape would leave again.
        ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        view.wants_keyboard = true;
        ui.ctx().request_repaint();
    }
}

/// The buttons that read a CSV file into a table and write one of it. crabsim does neither on its own.
fn csv_buttons(row: &mut egui::Ui, name: &str, opened: &Opened, locked: Locked, running: bool, asked: &mut Vec<Ask>) {
    let (bare, no_csv) = (opened.columns.columns.is_empty(), no_csv(opened));
    let why = no_csv.or(locked).or((bare && running).then_some(RESET_FIRST));
    let mut button = |words: &str, hint: &str, why: Option<&str>| {
        let button = row.add_enabled(why.is_none(), egui::Button::new(words).small());
        button.on_hover_text(hint).on_disabled_hover_text(why.unwrap_or_default()).clicked()
    };
    let table = || name.to_string();
    if let Some(file) = &opened.file {
        let short = file.rsplit(['/', '\\']).next().unwrap_or(file);
        if button(&format!("Read {short}"), &format!("Reads {file} again, whose rows take the place of these. Undo brings these back"), why) {
            asked.push(Ask::ReadAgain { table: table(), file: file.clone() });
        }
    }
    let words = if opened.file.is_some() { "Read another\u{2026}" } else { "Read a CSV file\u{2026}" };
    if button(words, "Its rows take the place of these. Undo brings these back", why) {
        asked.push(Ask::Csv { table: table(), writes: false });
    }
    let words = if opened.file.is_some() { "Write\u{2026}" } else { "Write a CSV file\u{2026}" };
    if !bare && button(words, "A CSV file of the rows as they are here, for Excel or another program", no_csv) {
        asked.push(Ask::Csv { table: table(), writes: true });
    }
}

fn insert_row(view: &mut TableView, what: &Drawn, asked: &mut Vec<Ask>) {
    let Some(selection) = view.selection else { return };
    let before = *selection.rows().start();
    let edit = Edit { add: Some((before, vec![what.new_row(before, 0, None)])), ..Edit::default() };
    view.unfolded.clear();
    what.change(view, edit, asked);
}

fn remove_rows(view: &mut TableView, what: &Drawn, asked: &mut Vec<Ask>) {
    let Some(selection) = view.selection else { return };
    let remove: Vec<usize> = selection.rows().take_while(|&row| row < what.shown.count()).collect();
    if what.change(view, Edit { remove, ..Edit::default() }, asked) {
        view.selection = Some(Selection::at(Cell { row: *selection.rows().start(), column: *selection.columns().start() }));
    }
}

/// A key's way out of the field of a cell. Tab leaves it as Enter does, which egui would otherwise
/// answer by giving the keyboard to whatever is drawn next.
pub(crate) fn way_out(ui: &egui::Ui) -> Option<Go> {
    ui.input_mut(|input| {
        let back = input.modifiers.shift;
        for event in &mut input.events {
            if let egui::Event::Key { key: key @ egui::Key::Tab, pressed: true, .. } = event {
                *key = egui::Key::Enter;
                return Some(if back { Go::Left } else { Go::Right });
            }
        }
        if input.key_pressed(egui::Key::Enter) {
            Some(if back { Go::Up } else { Go::Down })
        } else {
            None
        }
    })
}

/// How far a column's cells reach, as far as they were looked at.
fn widths(ui: &egui::Ui, view: &mut TableView, what: &Drawn) {
    let columns = &what.opened.columns.columns;
    if view.widths.len() == columns.len() {
        return;
    }
    let looked_at = what.shown.count().min(MEASURED);
    view.widths = (0..columns.len())
        .map(|column| {
            let heading = text_width(ui, heading_words(what.opened, column), egui::TextStyle::Body) + text_width(ui, &type_words(&columns[column].kind), egui::TextStyle::Small) + 26.0;
            let cells = (0..looked_at).map(|row| text_width(ui, &what.shown.text(what.opened, Cell { row, column }), egui::TextStyle::Body) + 16.0);
            cells.fold(heading.max(LEAST), f32::max).min(MOST)
        })
        .collect();
}

fn text_width(ui: &egui::Ui, text: &str, style: egui::TextStyle) -> f32 {
    ui.painter().layout_no_wrap(text.chars().take(60).collect(), style.resolve(ui.style()), egui::Color32::WHITE).size().x
}

/// What stands over a column, a list's values having no heading of their own.
fn heading_words(opened: &Opened, column: usize) -> &str {
    if opened.is_list() { "Value" } else { opened.columns.columns[column].heading.text() }
}

/// A column's type as its heading shows it, a class or an object by its own name.
fn type_words(kind: &Type) -> String {
    match kind {
        Type::Object(Some(of)) | Type::Class(Some(of)) => own_name(of).to_string(),
        kind => kind.to_string(),
    }
}

fn is_nested(kind: &Type) -> bool {
    matches!(kind, Type::Table | Type::List(_))
}

fn is_picked(kind: &Type) -> bool {
    matches!(kind, Type::Object(_) | Type::Class(_) | Type::Enum(_) | Type::Bool)
}

/// How high what is unfolded in a cell stands under its row.
fn unfolded_height(rows: usize, locked: bool) -> f32 {
    let lines = (rows + usize::from(!locked)).clamp(1, UNFOLDED);
    // The headings, the lines, and room for a bar to scroll by.
    HEAD + lines as f32 * ROW + 22.0
}

/// The grid of a table's cells, drawing only the rows in view.
fn grid(ui: &mut egui::Ui, views: &mut TableViews, view: &mut TableView, what: &Drawn, room: f32, asked: &mut Vec<Ask>) {
    let (opened, shown) = (what.opened, what.shown);
    let columns = opened.columns.columns.len();
    let rows = shown.count();
    let lines = rows + usize::from(what.locked.is_none());
    widths(ui, view, what);
    view.selection = view.selection.and_then(|selection| selection.within(lines, columns));
    if let Shown::Run(_, contents) = shown
        && view.ahead_of != Arc::as_ptr(contents) as usize
    {
        view.ahead.clear();
    }
    let nested_rows = |at: Cell| match shown {
        Shown::Model(rows) => match tables::cell(rows, opened.is_list(), at) {
            Some(OwnValue::List(inside)) => inside.len(),
            _ => 0,
        },
        Shown::Run(run, contents) => inner(contents, at.column, at.row).and_then(|id| run.table(id)).map_or(0, |table| table.rows.rows() as usize),
    };
    let mut places = RowPlaces { height: f64::from(ROW), ..RowPlaces::default() };
    for &at in view.unfolded.iter().filter(|at| at.row < rows) {
        *places.under.entry(at.row).or_default() += f64::from(unfolded_height(nested_rows(at), what.locked.is_some()));
    }
    // The orders Sources are at.
    let at_work = match (shown, what.in_run) {
        (Shown::Run(run, _), Some(id)) if opened.orders.is_some() => orders::rows_at(run, id),
        _ => HashSet::new(),
    };
    let id = ui.make_persistent_id(("table grid", what.name));
    // An order list's has room for the mark of the rows Sources are at.
    let gutter = 18.0 + 7.5 * rows.max(1).ilog10() as f32 + if opened.orders.is_some() { 14.0 } else { 7.5 };
    let width = gutter + view.widths.iter().sum::<f32>();
    // With room for the bar it is scrolled sideways by, which would cover the last row.
    let bar = if width > ui.available_width() { 12.0 } else { 0.0 };
    let height = f64::from(HEAD) + places.top(lines) + bar;
    let area = egui::ScrollArea::both().id_salt(("table cells", what.name)).max_height(room).auto_shrink([true, true]);
    area.show_viewport(ui, |ui, viewport| {
        ui.set_min_size(egui::vec2(width, height as f32));
        // The rows are placed from what is in view, since a place far down is past what an `f32` holds.
        let corner = ui.min_rect().min + viewport.min.to_vec2();
        let seen = egui::Rect::from_min_size(corner, viewport.size());
        let from_top = f64::from(viewport.min.y);
        let line_y = |line: usize| corner.y + HEAD + (places.top(line) - from_top) as f32;
        let left = corner.x - viewport.min.x + gutter;
        let column_x = |view: &TableView, column: usize| left + view.widths[..column].iter().sum::<f32>();
        let cell_rect = |view: &TableView, at: Cell| egui::Rect::from_min_size(egui::pos2(column_x(view, at.column), line_y(at.row)), egui::vec2(view.widths[at.column], ROW));
        let body = egui::Rect::from_min_max(egui::pos2(seen.left(), seen.top() + HEAD), seen.max);
        let response = ui.interact(body, id, egui::Sense::click_and_drag());
        if takes_keyboard(ui, view) {
            response.request_focus();
            view.selection.get_or_insert(Selection::at(Cell { row: 0, column: 0 }));
        }
        // The cell under the pointer, and whether it is on the rows' numbers.
        let under = |view: &TableView, at: egui::Pos2| {
            let y = from_top + f64::from(at.y - corner.y - HEAD);
            let row = places.row_at(y).min(lines.checked_sub(1)?);
            let in_row = y < places.top(row) + f64::from(ROW);
            let x = at.x - left;
            let mut right = 0.0;
            let column = view.widths.iter().position(|width| {
                right += width;
                x < right
            });
            Some((Cell { row, column: column.unwrap_or(columns - 1) }, x < 0.0, in_row))
        };
        pointer(ui, view, what, &response, &under, &cell_rect, asked);
        let has_keyboard = response.has_focus();
        if has_keyboard {
            views.keyboard = Some(id);
        }
        if has_keyboard && view.typing.is_none() {
            keys(ui, view, what, id, lines, ((body.height() / ROW) as usize).max(1), asked);
        }
        // The rows in view, and the text of their cells.
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(body));
        let (text, muted, line_colour) = (c32(pal().text), c32(pal().muted), c32(pal().line));
        let (body_font, small_font) = (egui::TextStyle::Body.resolve(ui.style()), egui::TextStyle::Small.resolve(ui.style()));
        let mut row = places.row_at(from_top);
        let mut blocks = Vec::new();
        while row < lines && line_y(row) < body.bottom() {
            let y = line_y(row);
            let line = egui::Rect::from_min_size(egui::pos2(left - gutter, y), egui::vec2(width, ROW));
            if at_work.contains(&row) {
                painter.rect_filled(line, 0.0, c32(pal().accent).gamma_multiply(0.12));
                painter.text(egui::pos2(left - gutter + 3.0, line.center().y), egui::Align2::LEFT_CENTER, "\u{25b8}", body_font.clone(), c32(pal().accent));
            }
            if row < rows {
                painter.text(egui::pos2(left - 8.0, line.center().y), egui::Align2::RIGHT_CENTER, row + 1, small_font.clone(), muted);
            } else {
                painter.text(egui::pos2(left + 8.0, line.center().y), egui::Align2::LEFT_CENTER, if opened.is_list() { "+ value" } else { "+ row" }, body_font.clone(), muted);
            }
            for column in 0..columns {
                let at = Cell { row, column };
                let rect = cell_rect(view, at);
                if rect.right() < seen.left() || rect.left() > seen.right() {
                    continue;
                }
                if view.selection.is_some_and(|selection| selection.holds(at)) {
                    painter.rect_filled(rect, 0.0, c32(pal().selection).gamma_multiply(if has_keyboard || view.typing.is_some() { 0.55 } else { 0.3 }));
                }
                if row < rows {
                    let words = view.ahead.get(&at).cloned().unwrap_or_else(|| shown.text(opened, at));
                    let kind = &opened.columns.columns[column].kind;
                    if view.finding.as_ref().is_some_and(|finding| finding.search.marks(&words)) {
                        let current = view.selection.is_some_and(|selection| selection.to == at);
                        painter.rect_filled(rect.shrink(1.0), 2.0, c32(pal().note).gamma_multiply(if current { 0.5 } else { 0.25 }));
                    }
                    let (words, colour) = if is_nested(kind) { (format!("{} {words}", if view.unfolded.contains(&at) { "\u{25be}" } else { "\u{25b8}" }), if words == "empty" { muted } else { text }) } else { (words, text) };
                    if !words.is_empty() {
                        let drawn = painter.with_clip_rect(painter.clip_rect().intersect(rect.shrink2(egui::vec2(4.0, 0.0)))).text(egui::pos2(rect.left() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, words, body_font.clone(), colour);
                        // A cell scrolled to that is wider than those before it widens its column.
                        let wanted = (drawn.width() + 16.0).min(MOST);
                        if wanted > view.widths[column] + 0.5 {
                            view.widths[column] = wanted;
                            ui.ctx().request_repaint();
                        }
                    }
                }
                painter.vline(rect.right(), rect.y_range(), egui::Stroke::new(1.0, line_colour));
            }
            painter.hline(line.x_range(), line.bottom(), egui::Stroke::new(1.0, line_colour));
            if let Some(selection) = view.selection.filter(|selection| selection.to.row == row) {
                painter.rect_stroke(cell_rect(view, selection.to), 0.0, egui::Stroke::new(1.5, c32(pal().accent)), egui::StrokeKind::Inside);
            }
            let mut y = line.bottom();
            for &at in view.unfolded.range(Cell { row, column: 0 }..Cell { row: row + 1, column: 0 }) {
                let height = unfolded_height(nested_rows(at), what.locked.is_some());
                blocks.push((at, egui::Rect::from_min_size(egui::pos2(left + 18.0, y + 2.0), egui::vec2((seen.right() - left - 24.0).max(200.0), height - 4.0))));
                y += height;
            }
            row += 1;
        }
        headings(ui, view, what, seen, left, asked);
        for (at, rect) in blocks {
            // Ctrl+F in a table under its row finds in the one it lies in, which has the field.
            if nested(ui, views, what, at, rect, body, asked) {
                view.finds();
                ui.ctx().request_repaint();
            }
        }
        if let Some(typing) = view.typing.take() {
            let rect = cell_rect(view, typing.at);
            field(ui, view, what, typing, (rect, id, lines), asked);
        }
        if std::mem::take(&mut view.follow)
            && let Some(selection) = view.selection
        {
            // Not under the headings, which stay in place.
            let rect = cell_rect(view, selection.to);
            ui.scroll_to_rect(egui::Rect::from_min_max(rect.min - egui::vec2(0.0, HEAD), rect.max), None);
        }
    });
}

/// The headings over the cells, which stay in view: each with its type, and the column rows are found
/// by marked. A click on one offers to sort the rows by it.
fn headings(ui: &mut egui::Ui, view: &mut TableView, what: &Drawn, seen: egui::Rect, left: f32, asked: &mut Vec<Ask>) {
    let head = egui::Rect::from_min_size(seen.min, egui::vec2(seen.width(), HEAD));
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(head));
    painter.rect_filled(head, 0.0, c32(pal().raised));
    painter.hline(head.x_range(), head.bottom(), egui::Stroke::new(1.0, c32(pal().outline)));
    let mut x = left;
    let index = what.opened.columns.index().filter(|_| !what.opened.is_list());
    for (place, column) in what.opened.columns.columns.iter().enumerate() {
        let rect = egui::Rect::from_min_size(egui::pos2(x, head.top()), egui::vec2(view.widths[place], HEAD));
        x = rect.right();
        let its = painter.with_clip_rect(painter.clip_rect().intersect(rect));
        let heading = heading_words(what.opened, place);
        let words = its.text(egui::pos2(rect.left() + 8.0, rect.center().y), egui::Align2::LEFT_CENTER, heading, egui::TextStyle::Body.resolve(ui.style()), c32(pal().text));
        its.text(egui::pos2(words.right() + 6.0, rect.center().y + 1.0), egui::Align2::LEFT_CENTER, type_words(&column.kind), egui::TextStyle::Small.resolve(ui.style()), c32(pal().muted));
        if index == Some(place) {
            its.hline(rect.x_range(), rect.bottom() - 1.0, egui::Stroke::new(2.0, c32(pal().accent)));
        }
        painter.vline(rect.right(), rect.y_range(), egui::Stroke::new(1.0, c32(pal().line)));
        let id = ui.id().with(("table heading", what.name, place));
        let response = ui.interact(rect.intersect(head), id, egui::Sense::CLICK).on_hover_cursor(egui::CursorIcon::PointingHand);
        if response.hovered() || egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response)) {
            let mark = egui::Rect::from_min_max(egui::pos2(rect.right() - 18.0, rect.top()), egui::pos2(rect.right() - 1.0, rect.bottom() - 2.0));
            its.rect_filled(mark, 0.0, c32(pal().raised));
            its.text(mark.center(), egui::Align2::CENTER_CENTER, "\u{25be}", egui::TextStyle::Body.resolve(ui.style()), c32(pal().text));
        }
        // The right button opens it too, as a cell's menu.
        let opens = (response.clicked() || response.secondary_clicked()).then_some(egui::SetOpenCommand::Toggle);
        egui::Popup::menu(&response).open_memory(opens).show(|menu| {
            let why = unsorted(what, &column.kind);
            for (words, descending) in [("Sort ascending", false), ("Sort descending", true)] {
                let button = menu.add_enabled(why.is_none(), egui::Button::new(words));
                if button.on_hover_text("Puts the rows in this order for good, empty cells last. Undo brings back the order they had").on_disabled_hover_text(why.unwrap_or_default()).clicked() {
                    asked.push(Ask::Sort { table: what.name.to_string(), by: SortBy { column: place, descending } });
                    // Ctrl+Z takes it back.
                    view.wants_keyboard = true;
                }
            }
        });
        response.on_hover_ui(|hover| {
            hover.label(format!("{heading}: {}", crabsim_model::types::with_article(&column.kind)));
            if index == Some(place) {
                hover.label("A row is found by its entry here");
            }
            hover.label("Click to sort the rows by it");
        });
    }
}

/// Why rows can't be sorted now by a column of this type, if so.
fn unsorted<'d>(what: &Drawn<'d, '_>, kind: &Type) -> Option<&'d str> {
    what.locked.or(what.source.running.then_some(RESET_FIRST)).or(is_nested(kind).then_some("Tables and lists in cells have no order"))
}

/// Selecting by the pointer, opening a cell by a double click, unfolding a table in one, and the
/// menu of the right button.
fn pointer(
    ui: &mut egui::Ui,
    view: &mut TableView,
    what: &Drawn,
    response: &egui::Response,
    under: &dyn Fn(&TableView, egui::Pos2) -> Option<(Cell, bool, bool)>,
    cell_rect: &dyn Fn(&TableView, Cell) -> egui::Rect,
    asked: &mut Vec<Ask>,
) {
    let columns = what.opened.columns.columns.len();
    let (pressed, right, shift) = ui.input(|input| (input.pointer.primary_pressed(), input.pointer.secondary_pressed(), input.modifiers.shift));
    if let Some(at) = response.interact_pointer_pos().or_else(|| response.hover_pos())
        && let Some((cell, number, in_row)) = under(view, at)
    {
        let kind = &what.opened.columns.columns[cell.column].kind;
        if (pressed && (response.is_pointer_button_down_on() || response.clicked()) || right && response.hovered()) && in_row {
            response.request_focus();
            let held = view.selection.is_some_and(|selection| selection.holds(cell));
            view.selection = Some(match view.selection {
                Some(selection) if shift => Selection { to: cell, ..selection },
                Some(selection) if right && held => selection,
                _ if number => Selection { from: Cell { row: cell.row, column: 0 }, to: Cell { row: cell.row, column: columns - 1 } },
                _ => Selection::at(cell),
            });
        } else if response.dragged_by(egui::PointerButton::Primary)
            && let Some(selection) = &mut view.selection
            && selection.to != cell
        {
            selection.to = if selection.columns().count() == columns && columns > 1 && number { Cell { column: columns - 1, ..cell } } else { cell };
            view.follow = true;
        }
        if response.clicked() && in_row && cell.row < what.shown.count() && is_nested(kind) && !number && at.x < cell_rect(view, cell).left() + 26.0 && !view.unfolded.remove(&cell) {
            view.unfolded.insert(cell);
        }
        if response.double_clicked() && in_row && !number {
            begin(view, what, cell, false, asked);
        }
    }
    response.context_menu(|menu| {
        let one = if what.opened.is_list() { "value" } else { "row" };
        if let Some(at) = view.selection.map(|selection| selection.to).filter(|at| at.row < what.shown.count() && is_nested(&what.opened.columns.columns[at.column].kind))
            && menu.button("Open in a window").clicked()
        {
            begin(view, what, at, false, asked);
        }
        if menu.button("Copy").clicked() {
            copy_selected(menu, view, what);
        }
        let can = what.locked.is_none();
        if menu.add_enabled(can && what.in_run.is_none(), egui::Button::new(format!("Insert {one} above"))).clicked() {
            insert_row(view, what, asked);
        }
        if menu.add_enabled(can, egui::Button::new(format!("Remove {one}"))).clicked() {
            remove_rows(view, what, asked);
        }
        if menu.add_enabled(can, egui::Button::new("Empty the cells")).clicked() {
            empty(view, what, asked);
        }
    });
}

fn copy_selected(ui: &egui::Ui, view: &TableView, what: &Drawn) {
    if let Some(selection) = view.selection {
        ui.ctx().copy_text(copy(&what.shown.rows(), &what.opened.columns, selection));
    }
}

/// Empties the cells selected.
fn empty(view: &mut TableView, what: &Drawn, asked: &mut Vec<Ask>) {
    let Some(selection) = view.selection else { return };
    let rows = selection.rows().take_while(|&row| row < what.shown.count());
    let cells = rows.flat_map(|row| selection.columns().map(move |column| Cell { row, column }));
    // In a run a table in a cell stays, whose rows are changed in it.
    let set = cells.filter(|at| what.in_run.is_none() || !is_nested(&what.opened.columns.columns[at.column].kind)).map(|at| (at, None)).collect();
    what.change(view, Edit { set, ..Edit::default() }, asked);
}

/// Opens a cell to type in, or a table in it in a window of its own. `typed` when a letter began it,
/// which the field then takes.
fn begin(view: &mut TableView, what: &Drawn, at: Cell, typed: bool, asked: &mut Vec<Ask>) {
    let kind = &what.opened.columns.columns[at.column].kind;
    if is_nested(kind) {
        if at.row < what.shown.count() {
            asked.push(Ask::Open(inside(what, at)));
        }
        return;
    }
    if let Some(why) = what.locked {
        view.said = Some((why.to_string(), true));
        return;
    }
    let value = what.shown.value(what.opened, at);
    let offered = is_picked(kind).then(|| what.names.offered(kind));
    let text = if typed { String::new() } else { typed_as(kind, value.as_ref()) };
    view.selection = Some(Selection::at(at));
    view.typing = Some(Typing { at, text, offered, has_keyboard: false, waits: !typed });
}

/// The name of the table in a cell.
fn inside(what: &Drawn, at: Cell) -> String {
    match what.shown {
        Shown::Model(rows) => name_inside(what.name, what.opened, rows, at),
        // Its row's entry is all the name needs.
        shown => {
            let index = what.opened.columns.index().filter(|_| !what.opened.is_list());
            let mut rows = vec![None; at.row];
            rows.push(index.map(|column| row_with(&what.opened.columns, column, shown.value(what.opened, Cell { row: at.row, column }))).unwrap_or_default());
            name_inside(what.name, what.opened, &rows, at)
        }
    }
}

/// What the keyboard does in a grid that has it.
fn keys(ui: &mut egui::Ui, view: &mut TableView, what: &Drawn, id: egui::Id, lines: usize, page: usize, asked: &mut Vec<Ask>) {
    let filter = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
    let columns = what.opened.columns.columns.len();
    if lines == 0 {
        return;
    }
    let (events, held) = ui.input(|input| (input.events.clone(), input.modifiers));
    for event in &events {
        let selection = *view.selection.get_or_insert(Selection::at(Cell { row: 0, column: 0 }));
        if let Some(text) = pasted(event, held) {
            match what.locked {
                Some(why) => view.said = Some((why.to_string(), true)),
                None => match paste(&what.shown.rows(), &what.opened.columns, selection, &cells_of(text), what.names) {
                    Ok(mut pasted) => {
                        if let Some(orders) = &what.opened.orders {
                            orders.fill_pasted(&mut pasted.edit, &what.shown.rows());
                        }
                        if what.change(view, pasted.edit, asked) {
                            view.selection = pasted.filled.or(view.selection);
                            view.said = pasted.said.map(|said| (said, false));
                        }
                    }
                    Err(why) => view.said = Some((why, true)),
                },
            }
            continue;
        }
        match event {
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let (ctrl, shift) = (modifiers.command, modifiers.shift);
                let go = match key {
                    egui::Key::ArrowUp if ctrl => Some(Go::Top),
                    egui::Key::ArrowDown if ctrl => Some(Go::Bottom),
                    egui::Key::ArrowUp => Some(Go::Up),
                    egui::Key::ArrowDown => Some(Go::Down),
                    egui::Key::ArrowLeft => Some(Go::Left),
                    egui::Key::ArrowRight => Some(Go::Right),
                    egui::Key::PageUp => Some(Go::PageUp(page)),
                    egui::Key::PageDown => Some(Go::PageDown(page)),
                    egui::Key::Home if ctrl => Some(Go::Top),
                    egui::Key::End if ctrl => Some(Go::Bottom),
                    egui::Key::Home => Some(Go::RowStart),
                    egui::Key::End => Some(Go::RowEnd),
                    egui::Key::Tab if shift => Some(Go::Left),
                    egui::Key::Tab => Some(Go::Right),
                    _ => None,
                };
                if let Some(go) = go {
                    view.selection = Some(selection.moved(go, lines, columns, shift && *key != egui::Key::Tab));
                    view.follow = true;
                    continue;
                }
                match key {
                    egui::Key::Enter | egui::Key::F2 => {
                        view.follow = true;
                        begin(view, what, selection.to, false, asked);
                        return;
                    }
                    egui::Key::Space if is_nested(&what.opened.columns.columns[selection.to.column].kind) && selection.to.row < what.shown.count() => {
                        if !view.unfolded.remove(&selection.to) {
                            view.unfolded.insert(selection.to);
                        }
                        return;
                    }
                    egui::Key::Delete | egui::Key::Backspace => match what.locked {
                        Some(why) => view.said = Some((why.to_string(), true)),
                        None => empty(view, what, asked),
                    },
                    egui::Key::Escape => ui.memory_mut(|memory| memory.surrender_focus(id)),
                    // Of a table under its row: the search bar has taken every other.
                    egui::Key::F if ctrl => view.finds(),
                    egui::Key::A if ctrl => view.selection = Some(Selection { from: Cell { row: 0, column: 0 }, to: Cell { row: what.shown.count().max(1) - 1, column: columns - 1 } }),
                    egui::Key::Z if ctrl => asked.push(Ask::Step { redo: shift }),
                    egui::Key::Y | egui::Key::R if ctrl => asked.push(Ask::Step { redo: true }),
                    _ => {}
                }
            }
            egui::Event::Copy => copy_selected(ui, view, what),
            egui::Event::Cut => {
                copy_selected(ui, view, what);
                match what.locked {
                    Some(why) => view.said = Some((why.to_string(), true)),
                    None => empty(view, what, asked),
                }
            }
            egui::Event::Text(text) if !text.trim().is_empty() => {
                view.follow = true;
                begin(view, what, selection.to, true, asked);
                return;
            }
            _ => {}
        }
    }
}

/// The field over the cell being typed into, and what comes of leaving it.
fn field(ui: &mut egui::Ui, view: &mut TableView, what: &Drawn, mut typing: Typing, (rect, grid, lines): (egui::Rect, egui::Id, usize), asked: &mut Vec<Ask>) {
    if std::mem::take(&mut typing.waits) {
        ui.ctx().request_repaint();
        view.typing = Some(typing);
        return;
    }
    let column = &what.opened.columns.columns[typing.at.column];
    let left = ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt(("table cell", what.name)), |ui| {
        let id = ui.make_persistent_id("cell");
        let first = !std::mem::replace(&mut typing.has_keyboard, true);
        if first {
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        if let Some(offered) = &typing.offered {
            let field = PickField { value: &typing.text, shown: &typing.text, hint: "", hover: "", width: rect.width(), height: rect.height(), focus: None };
            let go = way_out(ui);
            let picked = pick_in_a_row(ui, "cell", &field, || offered.clone());
            ui.memory_mut(|memory| memory.set_focus_lock_filter(id, egui::EventFilter { tab: true, vertical_arrows: true, horizontal_arrows: true, escape: true }));
            if let Some(value) = picked.value {
                typing.text = value;
                return Some((true, go.or(picked.done.then_some(Go::Down))));
            }
            let gone = !first && !ui.memory(|memory| memory.has_focus(id));
            return (picked.done || gone).then_some((false, go.filter(|_| picked.done || gone)));
        }
        let edit = egui::TextEdit::singleline(&mut typing.text).id(id).margin(egui::Margin::symmetric(7, 2)).desired_width(rect.width()).min_size(rect.size()).vertical_align(egui::Align::Center);
        let go = way_out(ui);
        let mut shown = edit.lock_focus(true).show(ui);
        if first && !typing.text.is_empty() && !ui.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::Text(_)))) {
            let end = egui::text::CCursor::new(typing.text.chars().count());
            shown.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
            shown.state.store(ui.ctx(), id);
        }
        let left = shown.response.lost_focus();
        left.then(|| (!ui.input(|input| input.key_pressed(egui::Key::Escape)), go))
    });
    let Some((takes, go)) = left.inner else {
        view.typing = Some(typing);
        return;
    };
    let keyboard_back = go.is_some() || !takes;
    if takes {
        let before = if typing.at.row < what.shown.count() { what.shown.value(what.opened, typing.at) } else { None };
        match read(&column.kind, &typing.text, what.names) {
            Ok(value) if value == before => view.said = None,
            Ok(value) => {
                let edit = if typing.at.row < what.shown.count() {
                    Edit::set(typing.at, value)
                } else {
                    Edit { add: Some((what.shown.count(), vec![what.new_row(what.shown.count(), typing.at.column, value)])), ..Edit::default() }
                };
                // One picked is picked again, since its list would lie over what is said.
                if !what.change(view, edit, asked) && go.is_some() && typing.offered.is_none() {
                    view.typing = Some(Typing { has_keyboard: false, waits: true, ..typing });
                    return;
                }
            }
            Err(why) => {
                view.said = Some((why, true));
                // By a key it stays open to put it right.
                if go.is_some() && typing.offered.is_none() {
                    view.typing = Some(Typing { has_keyboard: false, waits: true, ..typing });
                    return;
                }
            }
        }
    }
    if keyboard_back {
        ui.memory_mut(|memory| memory.request_focus(grid));
    }
    if let Some(go) = go {
        let columns = what.opened.columns.columns.len();
        // A row added has the one to add beneath it.
        let lines = lines + usize::from(typing.at.row + 1 == lines && takes);
        view.selection = Some(Selection::at(typing.at).moved(go, lines, columns, false));
        view.follow = true;
    }
}

/// A table unfolded under its row. Says whether the search was asked for in it.
fn nested(ui: &mut egui::Ui, views: &mut TableViews, what: &Drawn, at: Cell, rect: egui::Rect, body: egui::Rect, asked: &mut Vec<Ask>) -> bool {
    let Some(columns) = what.opened.columns.inside(at.column) else { return false };
    let name = inside(what, at);
    let in_run = match what.shown {
        Shown::Run(_, contents) => inner(contents, at.column, at.row),
        Shown::Model(_) => None,
    };
    let rows: Rows = match what.shown {
        Shown::Model(rows) => match tables::cell(rows, what.opened.is_list(), at) {
            Some(OwnValue::List(rows)) => rows.clone(),
            _ => [].into(),
        },
        Shown::Run(..) => [].into(),
    };
    let mut view = views.views.remove(&name).unwrap_or_default();
    view.in_run = in_run;
    let opened = Opened { nested: true, columns, rows: rows.clone(), orders: None, ..what.opened.clone() };
    if view.opened.as_ref().is_none_or(|known| known.as_ref().ok() != Some(&opened)) {
        view.take(Ok(opened.clone()));
        view.read_at = None;
    }
    let shown = match (what.shown, in_run.and_then(|id| what.source.run?.table(id))) {
        (Shown::Run(run, _), Some(table)) => Shown::Run(*run, table.rows.clone()),
        _ => Shown::Model(view.rows.0.clone()),
    };
    // One a run made no table for yet has nothing to change there.
    let locked = what.locked.or((matches!(what.shown, Shown::Run(..)) && in_run.is_none()).then_some(RESET_FIRST));
    let clip = ui.clip_rect().intersect(body);
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).id_salt(("unfolded", at.row, at.column)), |ui| {
        ui.set_clip_rect(clip.intersect(rect.expand(2.0)));
        ui.painter().rect_filled(rect, 3.0, c32(pal().window));
        let inner = Drawn { name: &name, opened: &opened, shown: &shown, names: what.names, locked, source: what.source, in_run };
        if opened.columns.columns.is_empty() {
            ui.label(egui::RichText::new("The tables in this column have no columns yet: Change columns gives them some.").weak());
        } else {
            grid(ui, views, &mut view, &inner, rect.height(), asked);
        }
        if let Some((words, refused)) = &view.said {
            let colour = if *refused { pal().problem } else { pal().muted };
            let galley = ui.painter().layout(words.clone(), egui::TextStyle::Small.resolve(ui.style()), c32(colour), rect.width() - 12.0);
            let at = egui::pos2(rect.left() + 6.0, rect.bottom() - galley.size().y - 3.0);
            ui.painter().rect_filled(egui::Rect::from_min_size(at, galley.size()).expand(3.0), 3.0, c32(pal().raised));
            ui.painter().galley(at, galley, c32(colour));
        }
    });
    let finds = view.finding.take().is_some();
    views.views.insert(name, view);
    finds
}

/// The id of the window of a table that is an attribute or lies in a cell.
pub fn window_id(id: u64) -> egui::Id {
    egui::Id::new(("table window", id))
}

/// Draws the windows of tables that are attributes or lie in cells, and does what was asked in them.
pub fn windows(ctx: &egui::Context, ui: &mut Ui, session: &Session, canvas: egui::Rect, wall: Duration) {
    if ui.tables.windows.is_empty() {
        return;
    }
    let with_bar = canvas_with_bar(ui);
    let raise = ui.tables.raise.take();
    let (mut asked, mut closed) = (Vec::new(), Vec::new());
    let open: Vec<(u64, String)> = ui.tables.windows().map(|(id, table)| (id, table.to_string())).collect();
    for (place, (id, table)) in open.into_iter().enumerate() {
        let locked = locked_in_library(ui, &table);
        let Ui { tables, workspace, view, model_generation, .. } = &mut *ui;
        let source = Source::new(workspace, view, *model_generation);
        let mut stays = true;
        let first = canvas.left_top() + egui::vec2(60.0 + 26.0 * (place % 8) as f32, 60.0 + 26.0 * (place % 8) as f32);
        let window = egui::Window::new(egui::RichText::new(&table).strong()).id(window_id(id)).default_pos(first).default_width(WIDTH).open(&mut stays);
        let shown = above_the_bar(ctx, window, window_id(id), with_bar).show(ctx, |window| {
            let room = window.available_height().max(ROOM.min(canvas.height() * 0.5));
            asked.extend(section(window, tables, &source, &table, locked.as_deref(), room));
        });
        if raise == Some(id)
            && let Some(shown) = &shown
        {
            ctx.move_to_top(shown.response.layer_id);
        }
        if !stays {
            closed.push(id);
        }
    }
    for id in closed {
        ui.tables.close(id);
    }
    for ask in asked {
        does(ui, session, ask, wall);
    }
}

/// Why a table of a library's class can't be changed here, where the library isn't being edited.
pub fn locked_in_library(ui: &Ui, table: &str) -> Option<String> {
    use crate::libraries::{editing, Editing};
    let model = ui.workspace.latest();
    let owner = model.open_table(table).ok().filter(|open| !open.instance)?.owner;
    let library = ui.workspace.library_at(&owner)?;
    let words = ui.workspace.library_words(&owner).unwrap_or(library.clone());
    match editing(model, &library, &ui.workspace.drafts(), &ui.tree.opened) {
        Editing::Opened | Editing::Draft => None,
        _ => Some(format!("Read-only here: its class is from the library {words}")),
    }
}

/// How high a grid may be in a window on `canvas`.
pub fn room(canvas: egui::Rect) -> f32 {
    ROOM.min(canvas.height() * 0.6).max(120.0)
}

/// Does what was asked of a table.
pub fn does(ui: &mut Ui, session: &Session, asked: Ask, wall: Duration) {
    ui.view.commanded(wall);
    match asked {
        Ask::Open(table) => ui.tables.open(&table),
        Ask::OpenObject(name) => crate::window::open_object(ui, &name),
        Ask::OpenClass(class) => show_class(ui, class),
        Ask::Csv { table, writes } => crate::window::csv_dialog::ask(ui, &table, writes),
        Ask::ReadAgain { table, file } => crate::window::csv_dialog::read(ui, table, file),
        Ask::Step { redo } => step_history(ui, redo, 1, false),
        Ask::Edit { table, edit, run: Some((id, seen)) } => edit_in_run(ui, session, table, edit, (id, seen), wall),
        Ask::Edit { table, edit, run: None } => save_edit(ui, table, edit),
        Ask::Sort { table, by } => sort(ui, table, by),
        Ask::Make { table, made } => change(ui, table.clone(), move |_| Ok(Some(TableChange::Columns { table, from: vec![None; made.columns.columns.len()], columns: made.columns, rows: Some(made.rows) }))),
        Ask::Restore { table, attribute } => restore(ui, &table, attribute),
        Ask::Columns { table, columns, from, sure } => {
            if let Some(view) = ui.tables.views.get_mut(&table) {
                view.said = None;
            }
            let of = table.clone();
            change(ui, table, move |workspace| {
                let opened = Opened::read(workspace.latest(), &of).map_err(Refusal::Invalid)?;
                if opened.rows.is_empty() {
                    return Ok(Some(TableChange::Columns { table: of, columns, from, rows: None }));
                }
                let carried = tables::carry(&opened.rows, &opened.columns, &columns, &from, &Names::new(workspace.latest()));
                if carried.emptied > 0 && !sure {
                    return Err(Refusal::Invalid(format!("{EMPTIES}{}", carried.emptied)));
                }
                Ok(Some(TableChange::Columns { table: of, columns, from, rows: Some(carried.rows.into()) }))
            });
        }
        Ask::ValueType { table, kind, sure } => {
            let of = table.clone();
            change(ui, table, move |workspace| {
                let opened = Opened::read(workspace.latest(), &of).map_err(Refusal::Invalid)?;
                if opened.rows.is_empty() {
                    return Ok(Some(TableChange::ValueType { table: of, kind, rows: None }));
                }
                let (rows, emptied) = tables::values_as(&opened.rows, &opened.columns.columns[0].kind, &kind, &Names::new(workspace.latest()));
                if emptied > 0 && !sure {
                    return Err(Refusal::Invalid(format!("{EMPTIES}{emptied}")));
                }
                Ok(Some(TableChange::ValueType { table: of, kind, rows: Some(rows) }))
            });
        }
    }
}

/// How a change that would empty cells comes back unasked, with how many.
const EMPTIES: &str = "empties ";

/// Makes the change `of` works out away from the drawing thread, which may take a long table's rows
/// through another type.
fn change(ui: &mut Ui, table: String, of: impl FnOnce(&Workspace) -> Result<Option<TableChange>, Refusal> + Send + 'static) {
    let made = move |workspace: &mut Workspace| -> Result<(), Box<(Refusal, Option<TableChange>)>> {
        let Some(change) = of(workspace).map_err(|refusal| Box::new((refusal, None)))? else { return Ok(()) };
        workspace.change_table(&change, false).map(|_| ()).map_err(|refusal| Box::new((refusal, Some(change))))
    };
    save_change(ui, &format!("Changing {table}"), false, made, move |ui, done| match done.map_err(|refused| *refused) {
        Ok(()) => {
            ui.history = None;
            if let Some(view) = ui.tables.views.get_mut(&table) {
                view.changing = None;
            }
        }
        Err((Refusal::Invalid(why), _)) => {
            let Some(view) = ui.tables.views.get_mut(&table) else { return };
            match (&mut view.changing, why.strip_prefix(EMPTIES).and_then(|count| count.parse().ok())) {
                (Some(changing), Some(count)) => (changing.empties, changing.wrong) = (Some(count), None),
                (Some(changing), None) => (changing.empties, changing.wrong) = (None, Some(why)),
                (None, _) => view.said = Some((format!("Nothing was changed: {why}"), true)),
            }
        }
        Err((refusal, Some(change))) => built(ui, Building::Table(change), Err(refusal)),
        Err((refusal, None)) => ui.tables.say(&table, refusal.to_string(), true),
    });
}

fn restore(ui: &mut Ui, table: &str, attribute: Attribute) {
    let Ok(opened) = Opened::read(ui.workspace.latest(), table) else { return };
    let attribute = if opened.is_own() { opened.attribute.clone() } else { attribute.name().to_string() };
    let owner = opened.owner;
    let building = if opened.instance { Building::RestoreAttribute { name: owner, attribute } } else { Building::RestoreClassAttribute { class: owner, attribute } };
    crate::window::build(ui, building);
}

/// Shows an edit at once and saves it behind, with those made while another is being saved together.
/// One refused takes those made on top of it along, whose rows may lie elsewhere without it.
fn save_edit(ui: &mut Ui, table: String, edit: Edit) {
    let Some(view) = ui.tables.views.get_mut(&table) else { return };
    if let Some(Ok(opened)) = &view.opened {
        let width = (!opened.is_list()).then_some(opened.columns.columns.len());
        view.rows = RowsShown(edit.made(&view.rows.0, width));
    }
    view.unsaved.push(edit.clone());
    locked(&view.waiting).push(edit);
    let waiting = view.waiting.clone();
    let of = table.clone();
    let work = move |workspace: &mut Workspace| {
        let batch = std::mem::take(&mut *locked(&waiting));
        let count = batch.len();
        if batch.is_empty() {
            return Ok(0);
        }
        let mut edits: Vec<Edit> = Vec::new();
        for edit in batch {
            if !edits.last_mut().is_some_and(|last| last.joined(&edit)) {
                edits.push(edit);
            }
        }
        let change = TableChange::Rows { table: of, edits, by_entry: None };
        workspace.change_table(&change, false).map(|_| count).map_err(|refusal| Box::new((refusal, change)))
    };
    save_change(ui, &format!("Changing {table}"), false, work, move |ui, done| {
        let Some(view) = ui.tables.views.get_mut(&table) else { return };
        match done {
            Ok(count) => {
                view.unsaved.drain(..count.min(view.unsaved.len()));
                // The model with it is taken in this frame.
                view.read_at = None;
                ui.history = None;
            }
            Err(refused) => {
                let (refusal, change) = *refused;
                view.unsaved.clear();
                locked(&view.waiting).clear();
                view.read_at = None;
                match refusal {
                    Refusal::Invalid(why) => view.said = Some((format!("Nothing was changed: {why}"), true)),
                    refusal => built(ui, Building::Table(change), Err(refusal)),
                }
            }
        }
    });
}

/// Sorts a table's rows by a column: the order is worked out away from the drawing thread, shown at
/// once and then saved as any other edit.
fn sort(ui: &mut Ui, table: String, by: SortBy) {
    let Some(rows) = ui.tables.views.get(&table).map(|view| view.rows.0.clone()) else { return };
    let (of, now) = (table.clone(), rows.clone());
    let work = move |workspace: &Workspace| tables::sorted(workspace.latest(), &of, &now, by);
    crate::window::read_behind(ui, work, move |ui, sorted| {
        if ui.view.run_in_progress() {
            return ui.tables.say(&table, RESET_FIRST.to_string(), true);
        }
        let Some(view) = ui.tables.views.get_mut(&table) else { return };
        // Changed meanwhile, such as a cell typed: the order may be another.
        if !Arc::ptr_eq(&view.rows.0, &rows) {
            return sort(ui, table, by);
        }
        let Some(Ok(opened)) = &view.opened else { return };
        let heading = if opened.is_list() { String::new() } else { format!(" by {}", heading_words(opened, by.column)) };
        let way = if by.descending { ", descending" } else { "" };
        match sorted {
            Ok(None) => view.said = Some((format!("The rows are sorted{heading}{way} already"), false)),
            Ok(Some(edit)) => {
                view.said = Some((format!("Sorted{heading}{way}. Undo brings back the order before"), false));
                view.unfolded.clear();
                view.typing = None;
                save_edit(ui, table, edit);
            }
            Err(why) => view.said = Some((format!("Nothing was sorted: {why}"), true)),
        }
    });
}

fn locked<T>(of: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Changes a table of the run by hand, and the model with it, which Reset goes back to. Rows only the
/// run has are changed in it alone.
fn edit_in_run(ui: &mut Ui, session: &Session, table: String, edit: Edit, (id, seen): (TableId, Seen), wall: Duration) {
    let Ui { tables, workspace, view, .. } = &mut *ui;
    let Some(state) = view.full_state() else { return };
    let run = Run { model: workspace.model(), texts: workspace.attribute_table(), state };
    let Some(contents) = run.table(id).map(|table| table.rows.clone()) else { return };
    let edits = run.edits(&contents, &edit);
    let keeps = tables.views.get(&table).and_then(|its| its.opened.as_ref()?.as_ref().ok()).is_some_and(|opened| !opened.reset_to_default);
    if let Some(its) = tables.views.get_mut(&table)
        && let Some(Ok(opened)) = &its.opened
    {
        its.ahead_of = Arc::as_ptr(&contents) as usize;
        for (at, value) in &edit.set {
            let kind = &opened.columns.columns[at.column].kind;
            its.ahead.insert(*at, value.as_ref().map_or_else(String::new, |value| tables::shown(kind, value)));
        }
    }
    let sent = {
        let session = session.0.lock().expect("the session lock is never poisoned");
        edits.into_iter().try_for_each(|edit| session.edit_table(id, edit))
    };
    match sent {
        Ok(()) => ui.view.table_changed(wall),
        Err(error) => ui.view.observe(&crabsim::SessionOutput::Error(error), wall),
    }
    let change = TableChange::Rows { table: table.clone(), edits: vec![edit], by_entry: Some(seen) };
    let work = move |workspace: &mut Workspace| workspace.change_table(&change, false).map_err(|refusal| Box::new((refusal, change)));
    save_change(ui, &format!("Changing {table}"), false, work, move |ui, done| match done.map_err(|refused| *refused).inspect(|_| ui.workspace.given_to_run(&table)) {
        Ok(0) => ui.history = None,
        Ok(_) if keeps => ui.tables.say(&table, "Reset saves this to the model, with what code changed: the table keeps its changes".to_string(), false),
        Ok(missing) => ui.tables.say(&table, format!("Changed for this run only: the model has no such {}, which code made", if missing == 1 { "row" } else { "rows" }), false),
        Err((Refusal::Invalid(why), _)) => ui.tables.say(&table, format!("Changed for this run only, since the model refused it: {why}"), true),
        Err((refusal, change)) => built(ui, Building::Table(change), Err(refusal)),
    });
}

/// Whether a run goes on whose code may have changed tables, so that Reset, or leaving the model,
/// has to ask it for what they keep.
pub fn may_have_changed(ui: &Ui) -> bool {
    ui.view.run_in_progress() && ui.workspace.model().has_code() && ui.workspace.model().has_tables()
}

/// Resets the run and saves what its code made of the tables that keep it, or with Keep changes of
/// every table, on a new session of the model. A scenario's run writes nothing back. Says whether
/// there was something to keep.
///
/// Waits for the run's last state on the drawing thread: what the tables hold is known only once the
/// run has stood still, and nothing may start in between.
pub fn reset_and_keep(ui: &mut Ui, session: &Session, wall: Duration) -> bool {
    let playing = ui.workspace.playing().is_some();
    // A scenario's run is reset as well, for what its code does before Reset, such as writing a file.
    let mut kept = kept_by_the_run(ui, session, wall);
    if playing {
        kept.clear();
    }
    let keeps = !kept.is_empty();
    ui.workspace.apply_pending();
    crate::window::replace_session(ui, session, false, wall);
    if keeps {
        crate::window::build(ui, Building::Table(TableChange::Keep { tables: kept }));
    }
    keeps
}

fn kept_by_the_run(ui: &mut Ui, session: &Session, wall: Duration) -> Vec<(String, Rows)> {
    let session = session.0.lock().expect("the session lock is never poisoned");
    let asked = session.set_reset_keeps_changes(ui.keep_changes).and_then(|()| session.reset()).and_then(|()| session.request_state());
    if let Err(error) = asked {
        ui.view.observe(&crabsim::SessionOutput::Error(error), wall);
        return Vec::new();
    }
    // Outputs are read until the session has nothing left to say.
    let mut last = None;
    loop {
        let synced = session.sync();
        for output in session.outputs().try_iter() {
            if let crabsim::SessionOutput::State(state) = &output
                && !state.initialised
            {
                last = Some(state.clone());
            }
            ui.view.observe(&output, wall);
        }
        if !matches!(synced, Err(crabsim::SessionError::Backlogged)) {
            break;
        }
    }
    let Some(state) = last else { return Vec::new() };
    let run = Run { model: ui.workspace.model(), texts: ui.workspace.attribute_table(), state: &state };
    run.to_save(ui.workspace.latest())
}

/// The value of an attribute of the user's own that is a table: how many rows it has, a click on
/// which opens it. One too long to be given as a value says only that.
pub fn attribute_link(ui: &mut egui::Ui, value: Option<&serde_json::Value>, list: bool) -> bool {
    let words = match value.and_then(serde_json::Value::as_array) {
        Some(rows) if rows.is_empty() => "empty".to_string(),
        Some(rows) => count_words(rows.len(), list),
        None => if list { "its values" } else { "its rows" }.to_string(),
    };
    ui.link(words).on_hover_text("Open it in a window").clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsim_catalogue::{for_tests, Catalogue};
    use serde_json::json;

    /// The window of a table with a pointer and a keyboard.
    struct Hands {
        ctx: egui::Context,
        time: f64,
        workspace: Workspace,
        view: ViewState,
        views: TableViews,
        drawn: Vec<(String, egui::Rect)>,
        asked: Vec<Ask>,
        folder: std::path::PathBuf,
    }

    impl Drop for Hands {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    impl Hands {
        fn new(name: &str) -> Hands {
            let folder = std::env::temp_dir().join(format!("crabsim-ui-table-window-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            let steps = json!([["cut", "1"], ["bend", "2"]]);
            let model = json!({ "format_version": 5, "classes": [], "connections": [], "instances": [{ "name": "Orders", "class": "Table", "position": { "x": 0, "y": 0 }, "attributes": {
                "columns": [{ "name": "Order", "type": "Int" }, { "name": "Part", "type": "String" }, { "name": "Steps", "type": "Table", "columns": [{ "name": "Step", "type": "String" }, { "name": "Count", "type": "String" }] }],
                "rows": [[3, "Door", steps], [1, "Frame", null], [2, "Left door", null]] } }] });
            let user = Catalogue::open(for_tests::settings(&folder, crabsim_catalogue::Source::Cli)).unwrap();
            user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
            let mut workspace = Workspace::open_with(for_tests::settings(&folder, crabsim_catalogue::Source::Ui));
            assert!(workspace.open_model("line.json"), "{:?}", workspace.flaws().map(|flaws| flaws.issues.iter().map(|issue| issue.words()).collect::<Vec<_>>()));
            let view = ViewState::new(workspace.description());
            let mut hands = Hands { ctx: crate::window::tests::styled(), time: 0.0, workspace, view, views: TableViews::default(), drawn: Vec::new(), asked: Vec::new(), folder };
            for _ in 0..3 {
                hands.frame(Vec::new(), egui::Modifiers::NONE);
            }
            hands
        }

        fn frame(&mut self, mut events: Vec<egui::Event>, modifiers: egui::Modifiers) {
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
            self.time += 0.02;
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))), time: Some(self.time), events, ..Default::default() };
            let Hands { ctx, workspace, view, views, asked, .. } = self;
            let source = Source::new(workspace, view, 1);
            let output = ctx.clone().run_ui(input, |root| {
                egui::Window::new("Orders").show(root.ctx(), |window| asked.extend(section(window, views, &source, "Orders", None, ROOM)));
            });
            self.drawn = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::epaint::Shape::Text(shape) => Some((shape.galley.text().to_string(), shape.galley.rect.translate(shape.pos.to_vec2()))),
                    _ => None,
                })
                .collect();
        }

        fn key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
            let press = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
            self.frame(vec![press(true), press(false)], modifiers);
            self.frame(Vec::new(), egui::Modifiers::NONE);
            self.frame(Vec::new(), egui::Modifiers::NONE);
        }

        fn types(&mut self, text: &str) {
            for letter in text.chars() {
                self.frame(vec![egui::Event::Text(letter.to_string())], egui::Modifiers::NONE);
            }
            self.frame(Vec::new(), egui::Modifiers::NONE);
        }

        fn click(&mut self, words: &str) {
            let at = self.drawn.iter().rev().find(|(drawn, _)| drawn == words).unwrap_or_else(|| panic!("no {words:?} in {:?}", self.drawn)).1.center();
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            for events in [vec![egui::Event::PointerMoved(at)], vec![], vec![button(true)], vec![button(false)], vec![], vec![]] {
                self.frame(events, egui::Modifiers::NONE);
            }
        }

        fn sees(&self, words: &str) -> bool {
            self.drawn.iter().any(|(drawn, _)| drawn == words)
        }

        fn selected(&self) -> Option<Cell> {
            self.views.views["Orders"].selection.map(|selection| selection.to)
        }

        fn finding(&self) -> bool {
            self.views.views["Orders"].finding.is_some()
        }
    }

    /// Ctrl+F, what is looked for, Enter and Shift+Enter, and Escape back to the cells, with the
    /// keyboard alone.
    #[test]
    fn a_text_is_found_with_the_keyboard_alone() {
        let mut hands = Hands::new("search");
        hands.key(egui::Key::F, egui::Modifiers::COMMAND);
        assert!(hands.finding(), "with the keyboard nowhere, in the window in front");
        hands.types("door");
        assert_eq!((hands.selected(), hands.sees("1 of 2")), (Some(Cell { row: 0, column: 1 }), true), "{:?}", hands.drawn);
        hands.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!((hands.selected(), hands.sees("2 of 2")), (Some(Cell { row: 2, column: 1 }), true));
        hands.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(hands.selected(), Some(Cell { row: 0, column: 1 }), "round to the first");
        hands.key(egui::Key::Enter, egui::Modifiers::SHIFT);
        assert_eq!(hands.selected(), Some(Cell { row: 2, column: 1 }));
        hands.key(egui::Key::Escape, egui::Modifiers::NONE);
        assert!(!hands.finding());
        // The cells have the keyboard, at the match, and Ctrl+F opens it again from there.
        hands.key(egui::Key::ArrowLeft, egui::Modifiers::NONE);
        assert_eq!(hands.selected(), Some(Cell { row: 2, column: 0 }));
        hands.key(egui::Key::F, egui::Modifiers::COMMAND);
        hands.types("frame");
        assert_eq!((hands.selected(), hands.sees("1 of 1")), (Some(Cell { row: 1, column: 1 }), true), "found before where it began");
        // Asked for again, what is typed is replaced.
        hands.key(egui::Key::F, egui::Modifiers::COMMAND);
        hands.types("9");
        assert!(hands.sees("Not found"), "{:?}", hands.drawn);
        assert!(hands.asked.is_empty(), "a search changes nothing");
    }

    /// Ctrl+F with the keyboard in a table under its row finds in the one it lies in.
    #[test]
    fn ctrl_f_in_a_table_under_its_row_finds_in_the_whole() {
        let mut hands = Hands::new("nested");
        hands.views.views.get_mut("Orders").unwrap().unfolded.insert(Cell { row: 0, column: 2 });
        hands.frame(Vec::new(), egui::Modifiers::NONE);
        hands.frame(Vec::new(), egui::Modifiers::NONE);
        hands.click("bend");
        hands.key(egui::Key::F, egui::Modifiers::COMMAND);
        assert!(hands.finding());
        hands.types("frame");
        assert_eq!(hands.selected(), Some(Cell { row: 1, column: 1 }));
    }

    /// A click on a column's heading offers both orders, and none for one of tables.
    #[test]
    fn a_columns_heading_sorts_the_rows() {
        let mut hands = Hands::new("sort");
        for (words, descending) in [("Sort ascending", false), ("Sort descending", true)] {
            hands.click("Part");
            assert!(hands.sees("Sort ascending") && hands.sees("Sort descending"), "{:?}", hands.drawn);
            hands.click(words);
            let asked = std::mem::take(&mut hands.asked);
            assert!(matches!(&asked[..], [Ask::Sort { table, by }] if table == "Orders" && *by == SortBy { column: 1, descending }), "{}", asked.len());
            assert!(!hands.sees(words), "the menu closes");
            hands.key(egui::Key::Z, egui::Modifiers::COMMAND);
            assert!(matches!(std::mem::take(&mut hands.asked)[..], [Ask::Step { redo: false }]), "the cells have the keyboard");
        }
        hands.click("Steps");
        hands.click("Sort ascending");
        assert!(hands.asked.is_empty(), "tables have no order");
    }
}
