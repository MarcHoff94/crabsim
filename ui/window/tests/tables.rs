//! Tables and lists in the window (ADR 0044, spec issue 403, T12): what a table's window shows,
//! what typing and pasting make of its cells, the change saved to the model, the same during a run
//! and at Reset, its columns, and a process time read from one. No window, as in the other UI tests.

mod common;

use common::{FakeClock, Watched};
use crabsim_catalogue::{for_tests, Catalogue, Source};
use crabsim_model::tables::Columns;
use crabsim_model::{Origin, OwnValue, Type};
use crabsim_window::attributes::{Form, GivenBy};
use crabsim_window::run_tables::{Run, Shown};
use crabsim_window::table_columns::{types_offered, ColumnsForm};
use crabsim_window::table_files::{no_csv, CsvForm};
use crabsim_window::table_search::{Search, Which, A_FRAME};
use crabsim_window::tables::{self, carry, cells_of, copied, copy, kept_columns, made_of, paste, read, refused, shown, Cell, Edit, Go, Names, Opened, RowPlaces, Row, Seen, Selection, SortBy, TableChange};
use crabsim_window::view::ViewState;
use crabsim_window::workspace::{ModelChange, Refusal, ValueFrom, Workspace};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn station(name: &str, y: i32, attributes: Value) -> Value {
    json!({ "name": name, "class": "Line station", "position": { "x": 5, "y": y }, "attributes": attributes })
}

fn table(name: &str, class: &str, attributes: Value) -> Value {
    json!({ "name": name, "class": class, "position": { "x": 0, "y": 20 }, "attributes": attributes })
}

/// A Source, two Stations of one class and a Drain, and a table of each kind.
fn line() -> Value {
    json!({
        "format_version": 5,
        "enums": { "Shift": ["early", "late"] },
        "classes": [
            { "name": "Frame", "parent": "MU" }, { "name": "Door", "parent": "MU" }, { "name": "Left door", "parent": "Door" },
            { "name": "Line station", "parent": "Station", "attributes": { "process_time": "30s", "own_attributes": {
                "times": { "type": "Table", "columns": [{ "name": "Part", "type": "Class<MU>" }, { "name": "Time", "type": "Time" }], "row_limit": 50, "default": [["Frame", "20s"]] },
                "shift": { "type": "Shift" } } } },
            { "name": "Seat times", "parent": "Table", "attributes": { "columns": [{ "name": "Part", "type": "Class<MU>" }, { "name": "Time", "type": "Time" }], "rows": [["Frame", "45s"]] } }],
        "instances": [
            { "name": "In", "class": "Source", "position": { "x": 0, "y": 0 }, "attributes": { "interval": "10", "mu_class": "Frame" } },
            station("Weld 1", 0, json!({})), station("Weld 2", 4, json!({ "times": [["Door", "25s"]] })),
            { "name": "Out", "class": "Drain", "position": { "x": 15, "y": 0 } },
            table("Cycle times", "Table", json!({
                "columns": [{ "name": "MU class", "type": "Class<MU>" }, { "object": "Weld 1", "type": "Time" }, { "object": "Weld 2", "type": "Time" }],
                "rows": [["Frame", "50s", "45s"], ["Door", "1min", null]] })),
            table("Seats", "Seat times", json!({})),
            table("Empty", "Table", json!({})),
            table("Plans", "Table", json!({
                "columns": [{ "name": "Part", "type": "Class<MU>" }, { "name": "Steps", "type": "Table", "columns": [{ "name": "At", "type": "Object" }, { "name": "For", "type": "Time" }], "row_index": "none" }],
                "rows": [["Frame", [["Weld 1", "50s"], ["Weld 2", "65s"]]], ["Door", null]] })),
            table("Pauses", "List", json!({ "value_type": "Time", "rows": ["30s", "45s"] }))],
        "connections": [{ "from": "In", "to": "Weld 1", "exit": 1, "entrance": 1 }, { "from": "Weld 1", "to": "Out", "exit": 1, "entrance": 1 }]
    })
}

fn open_with(name: &str, model: &Value, code: Option<PathBuf>) -> (Folder, Workspace) {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let folder = Folder(std::env::temp_dir().join(format!("crabsim-ui-tables-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))));
    let _ = std::fs::remove_dir_all(&folder.0);
    std::fs::create_dir_all(&folder.0).unwrap();
    if let Some(module) = code {
        for_tests::put_in(&folder.0, &format!("code/{}", module.file_name().unwrap().to_str().unwrap()), std::fs::read(&module).unwrap());
    }
    let user = Catalogue::open(for_tests::settings(&folder.0, Source::Cli)).unwrap();
    user.call("write_model", json!({ "path": "line.json", "text": model.to_string() })).unwrap();
    let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
    assert!(workspace.open_model("line.json"));
    (folder, workspace)
}

fn open(name: &str) -> (Folder, Workspace) {
    open_with(name, &line(), None)
}

fn at(row: usize, column: usize) -> Cell {
    Cell { row, column }
}

fn opened(workspace: &Workspace, table: &str) -> Opened {
    Opened::read(workspace.latest(), table).unwrap()
}

/// Every cell as the grid shows it, a row's between bars.
fn grid(workspace: &Workspace, table: &str) -> Vec<String> {
    let opened = opened(workspace, table);
    let rows = Shown::Model(opened.rows.clone());
    (0..rows.count()).map(|row| (0..opened.columns.columns.len()).map(|column| rows.text(&opened, at(row, column))).collect::<Vec<_>>().join(" | ")).collect()
}

fn make(workspace: &mut Workspace, change: TableChange) -> Result<usize, String> {
    let missing = workspace.change_table(&change, false).map_err(|refusal| match refusal {
        Refusal::Invalid(why) => why,
        other => panic!("{other}"),
    })?;
    assert_eq!(workspace.check(), Some(ModelChange::Changed));
    workspace.apply_pending();
    Ok(missing)
}

fn edit(workspace: &mut Workspace, table: &str, edit: Edit) -> Result<usize, String> {
    make(workspace, TableChange::Rows { table: table.into(), edits: vec![edit], by_entry: None })
}

/// Types into a cell, as the grid does.
fn type_in(workspace: &mut Workspace, table: &str, cell: Cell, text: &str) -> Result<usize, String> {
    let kind = opened(workspace, table).columns.columns[cell.column].kind.clone();
    let value = read(&kind, text, &Names::new(workspace.latest()))?;
    edit(workspace, table, Edit::set(cell, value))
}

// ---------- What a table shows ----------

#[test]
fn a_table_is_read_with_where_its_columns_and_rows_come_from() {
    let (_folder, workspace) = open("read");
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 50 s | 45 s", "Door | 60 s | "]);
    assert_eq!(grid(&workspace, "Pauses"), ["30 s", "45 s"]);
    assert_eq!(grid(&workspace, "Plans"), ["Frame | 2 rows", "Door | empty"], "a table in a cell by how many rows it has");
    assert_eq!(grid(&workspace, "Plans[Steps, Frame]"), ["Weld 1 | 50 s", "Weld 2 | 65 s"]);
    let from = |table: &str| {
        let opened = opened(&workspace, table);
        (opened.columns_from, opened.rows_from, opened.class_gives)
    };
    assert_eq!(from("Cycle times"), (Some(Origin::Instance), Origin::Instance, false));
    assert_eq!(from("Seats"), (Some(Origin::Class("Seat times".into())), Origin::Class("Seat times".into()), true));
    assert_eq!(from("Empty"), (Some(Origin::BuiltIn), Origin::BuiltIn, false));
    assert_eq!(from("Weld 1.times"), (Some(Origin::Class("Line station".into())), Origin::Class("Line station".into()), true));
    assert_eq!(from("Weld 2.times"), (Some(Origin::Class("Line station".into())), Origin::Instance, true));
    assert_eq!(from("Line station.times"), (Some(Origin::Instance), Origin::Instance, false), "where it is declared nothing stands above it");
    assert_eq!(from("Plans[Steps, Frame]").0, None, "given with the column it lies in");
    assert!(Opened::read(workspace.latest(), "Weld 1").unwrap_err().contains("not a table"));
}

#[test]
fn a_cell_is_shown_typed_and_copied_by_its_type() {
    let (_folder, workspace) = open("cells");
    let names = Names::new(workspace.latest());
    let of = |kind: &str| crabsim_window::table_columns::read_type(workspace.latest(), kind).unwrap();
    for (kind, typed, is) in [
        ("Time", "47,5", "47.5 s"),
        ("Time", "50s", "50 s"),
        ("Time", "0:01:05", "65 s"),
        ("Time", "0:45:00", "00:45:00"),
        ("Float", "1,25", "1.25"),
        ("Int", "7", "7"),
        ("Class<MU>", "frame", "Frame"),
        ("Object", "weld 1", "Weld 1"),
        ("Shift", "early", "early"),
        ("Bool", "true", "true"),
        ("String", " any text ", "any text"),
    ] {
        let value = read(&of(kind), typed, &names).unwrap_or_else(|why| panic!("{kind} {typed}: {why}")).unwrap();
        assert_eq!(shown(&of(kind), &value), is, "{kind} {typed}");
        assert_eq!(read(&of(kind), &copied(&of(kind), Some(&value)), &names).unwrap(), Some(value), "copied, {kind} {typed} is read back");
    }
    assert_eq!(read(&Type::Time, "  ", &names), Ok(None), "nothing typed empties the cell");
    for (kind, typed, why) in [("Time", "soon", "soon"), ("Class<MU>", "Weld 1", "no MU class `Weld 1`"), ("Object", "Weld 9", "no object `Weld 9`"), ("Shift", "night", "night"), ("Int", "1.5", "1.5"), ("Table", "x", "open the table")] {
        assert!(read(&of(kind), typed, &names).unwrap_err().contains(why), "{kind} {typed}");
    }
    assert_eq!(names.offered(&of("Class<MU>")).iter().map(|entry| entry.value.as_str()).collect::<Vec<_>>(), ["Frame", "Door", "Left door", "MU"]);
    assert!(names.offered(&Type::Time).is_empty(), "a time is typed");
}

// ---------- Changing cells and rows ----------

#[test]
fn cells_and_rows_are_changed_in_the_model_one_step_of_undo_each() {
    let (_folder, mut workspace) = open("change");
    type_in(&mut workspace, "Cycle times", at(1, 2), "55").unwrap();
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 50 s | 45 s", "Door | 60 s | 55 s"]);
    let columns = opened(&workspace, "Cycle times").columns;
    edit(&mut workspace, "Cycle times", Edit { add: Some((1, vec![tables::row_with(&columns, 0, Some(OwnValue::Text("Left door".into())))])), ..Edit::default() }).unwrap();
    assert_eq!(grid(&workspace, "Cycle times")[1], "Left door |  | ");
    edit(&mut workspace, "Cycle times", Edit { remove: vec![0, 2], ..Edit::default() }).unwrap();
    assert_eq!(grid(&workspace, "Cycle times"), ["Left door |  | "]);
    for _ in 0..3 {
        workspace.undo(1, false).unwrap();
        workspace.check();
        workspace.apply_pending();
    }
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 50 s | 45 s", "Door | 60 s | "]);
    // In a cell of another, in a list, and in an attribute of an object's own.
    type_in(&mut workspace, "Plans[Steps, Frame]", at(1, 1), "70").unwrap();
    type_in(&mut workspace, "Pauses", at(0, 0), "31").unwrap();
    type_in(&mut workspace, "Weld 2.times", at(0, 1), "26").unwrap();
    assert_eq!(grid(&workspace, "Plans[Steps, Frame]"), ["Weld 1 | 50 s", "Weld 2 | 70 s"]);
    assert_eq!((grid(&workspace, "Pauses"), grid(&workspace, "Weld 2.times")), (vec!["31 s".into(), "45 s".into()], vec!["Door | 26 s".to_string()]));
}

#[test]
fn a_change_by_hand_cuts_the_rows_inheritance_and_restore_brings_it_back() {
    let (_folder, mut workspace) = open("inherit");
    type_in(&mut workspace, "Seats", at(0, 1), "46").unwrap();
    assert_eq!(opened(&workspace, "Seats").rows_from, Origin::Instance);
    assert_eq!(opened(&workspace, "Seats").columns_from, Some(Origin::Class("Seat times".into())), "its columns still are its class's");
    assert_eq!(grid(&workspace, "Seat times"), ["Frame | 45 s"], "the class keeps its rows");
    workspace.restore("Seats", "rows", false).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert_eq!((grid(&workspace, "Seats"), opened(&workspace, "Seats").rows_from), (vec!["Frame | 45 s".to_string()], Origin::Class("Seat times".into())));
}

#[test]
fn an_edit_the_model_would_refuse_is_named_before() {
    let (_folder, mut workspace) = open("refused");
    let table = opened(&workspace, "Cycle times");
    let twice = Edit::set(at(1, 0), Some(OwnValue::Text("Frame".into())));
    let why = refused(&twice, &table.rows, &table.columns, None).unwrap();
    assert!(why.contains("Rows 1 and 2 would both have Frame in the column MU class"), "{why}");
    assert!(edit(&mut workspace, "Cycle times", twice).is_err(), "as the model does");
    let more = Edit { add: Some((2, vec![None, None])), ..Edit::default() };
    assert!(refused(&more, &table.rows, &table.columns, Some(3)).unwrap().contains("row limit is 3"));
    assert_eq!(refused(&more, &table.rows, &table.columns, Some(4)), None);
}

// ---------- Selecting ----------

#[test]
fn a_selection_moves_and_stretches_within_the_grid() {
    let from = Selection::at(at(1, 1));
    assert_eq!(from.moved(Go::Down, 3, 3, false), Selection::at(at(2, 1)));
    assert_eq!(from.moved(Go::Bottom, 3, 3, false).moved(Go::Down, 3, 3, false), Selection::at(at(2, 1)), "no further than the last row");
    let stretched = from.moved(Go::RowEnd, 5, 4, true).moved(Go::PageUp(20), 5, 4, true);
    assert_eq!((stretched.rows(), stretched.columns()), (0..=1, 1..=3));
    assert!(stretched.holds(at(0, 3)) && !stretched.holds(at(2, 2)) && !stretched.is_one());
    assert_eq!(stretched.within(1, 2), Some(Selection { from: at(0, 1), to: at(0, 1) }), "in a grid become smaller");
    assert_eq!(stretched.within(0, 2), None);
}

#[test]
fn rows_lie_under_what_is_unfolded_above_them() {
    let places = RowPlaces { height: 20.0, under: [(2, 100.0)].into() };
    assert_eq!((places.top(2), places.top(3), places.top(99_999)), (40.0, 160.0, 99_999.0 * 20.0 + 100.0));
    for row in [0, 1, 2, 3, 4, 99_999] {
        assert_eq!(places.row_at(places.top(row) + 1.0), row);
    }
    assert_eq!(places.row_at(150.0), 2, "what is unfolded belongs to its row");
}

// ---------- Copying and pasting ----------

#[test]
fn a_copy_pasted_elsewhere_gives_the_same_cells() {
    let (_folder, workspace) = open("copy");
    let table = opened(&workspace, "Cycle times");
    let whole = Selection { from: at(0, 0), to: at(1, 2) };
    let text = copy(&table.rows, &table.columns, whole);
    assert_eq!(text, "Frame\t00:00:50\t00:00:45\nDoor\t00:01:00\t\n");
    let names = Names::new(workspace.latest());
    let pasted = paste(&[], &table.columns, Selection::at(at(0, 0)), &cells_of(&text), &names).unwrap();
    assert_eq!(pasted.edit.made(&[], Some(3)), table.rows);
    assert_eq!(pasted.filled, Some(whole));
}

#[test]
fn a_spreadsheets_cells_are_read_with_quotes_and_line_breaks() {
    assert_eq!(cells_of("a\tb\r\nc\t\r\n"), [vec!["a", "b"], vec!["c", ""]]);
    assert_eq!(cells_of("\"two\nlines\"\t\"say \"\"so\"\"\"\tend"), [["two\nlines", "say \"so\"", "end"]]);
    assert_eq!(cells_of("\"open\t1"), [["\"open", "1"]], "a quote nothing closes is a character");
    assert_eq!(cells_of("\u{fc}\t\"\u{e4}\"\t\u{20ac}"), [["\u{fc}", "\u{e4}", "\u{20ac}"]]);
    // As many as a long table has, in the time of a frame or two.
    let long = "\"a\"\t\"b\"\n".repeat(100_000);
    let from = Instant::now();
    assert_eq!(cells_of(&long).len(), 100_000);
    if !cfg!(debug_assertions) {
        assert!(from.elapsed().as_millis() < 200, "{:?}", from.elapsed());
    }
}

#[test]
fn a_paste_fills_cells_and_adds_rows_or_goes_by_the_headings() {
    let (_folder, mut workspace) = open("paste");
    let table = opened(&workspace, "Cycle times");
    let names = Names::new(workspace.latest());
    let pasted = |selection: Selection, text: &str| paste(&table.rows, &table.columns, selection, &cells_of(text), &names);
    let made = |text: &str, selection: Selection| {
        let pasted = pasted(selection, text).unwrap();
        let rows = pasted.edit.made(&table.rows, Some(3));
        let shown_rows = Shown::Model(rows.clone());
        ((0..rows.len()).map(|row| (0..3).map(|column| shown_rows.text(&table, at(row, column))).collect::<Vec<_>>().join(" | ")).collect::<Vec<_>>(), pasted.said)
    };
    // A paste of one column too many is refused whole.
    assert!(pasted(Selection::at(at(0, 1)), "70\t71\t72").unwrap_err().contains("3 columns wide, and there are 2"));
    let below = made("80\t81\n82\t83\n84\t85", Selection::at(at(1, 1)));
    assert_eq!(below.0, ["Frame | 50 s | 45 s", "Door | 80 s | 81 s", " | 82 s | 83 s", " | 84 s | 85 s"]);
    assert_eq!(below.1.as_deref(), Some("Added 2 rows"));
    let over = Selection { from: at(0, 1), to: at(1, 2) };
    assert_eq!(made("9", over).0, ["Frame | 9 s | 9 s", "Door | 9 s | 9 s"], "one value over several cells fills them");
    // Headings say which column is which, and the entries which row.
    let by_heading = made("Weld 2\tMU class\n61\tDoor\n62\tLeft door", Selection::at(at(0, 0)));
    assert_eq!(by_heading.0, ["Frame | 50 s | 45 s", "Door | 60 s | 61 s", "Left door |  | 62 s"]);
    assert_eq!(by_heading.1.as_deref(), Some("Changed 1 row by their entries and added 1"));
    let wrong = pasted(Selection::at(at(0, 0)), "Frame\tsoon\nWindow\t5").unwrap_err();
    assert!(wrong.starts_with("Nothing was pasted.") && wrong.contains("ine 1, Weld 1") && wrong.contains("ine 2, MU class"), "{wrong}");
    // Saved as one change.
    let edit_made = pasted(Selection::at(at(1, 1)), "80\t81\n82\t83").unwrap().edit;
    edit(&mut workspace, "Cycle times", edit_made).unwrap();
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 50 s | 45 s", "Door | 80 s | 81 s", " | 82 s | 83 s"]);
    workspace.undo(1, false).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 50 s | 45 s", "Door | 60 s | "]);
}

/// User story 6: cycle times copied from a spreadsheet become a table a class's Stations read.
#[test]
fn a_paste_into_an_empty_table_makes_its_columns() {
    let (_folder, mut workspace) = open("make");
    let made = made_of(&cells_of("\tWeld 1\tWeld 2\tNote\nFrame\t0:00:50\t47,5\tslow\nDoor\t0:01:00\t\t\n"), &Names::new(workspace.latest())).unwrap();
    let columns: Vec<(&str, &str, String)> = made.columns.columns.iter().map(|column| (column.heading.key(), column.heading.text(), column.kind.to_string())).collect();
    let is = |key: &'static str, text: &'static str, kind: &str| (key, text, kind.to_string());
    assert_eq!(columns, [is("name", "MU class", "Class<MU>"), is("object", "Weld 1", "Time"), is("object", "Weld 2", "Time"), is("name", "Note", "String")]);
    make(&mut workspace, TableChange::Columns { table: "Empty".into(), from: vec![None; 4], columns: made.columns, rows: Some(made.rows) }).unwrap();
    assert_eq!(grid(&workspace, "Empty"), ["Frame | 50 s | 47.5 s | slow", "Door | 60 s |  | "]);
    workspace.set_class_attribute("Line station", "process_time", json!({ "table": "Empty[this, mu.class]", "default": "30s" }), false).unwrap();
    workspace.check();
    assert!(workspace.apply_pending().is_empty() && workspace.flaws().is_none());
    // Twice the same entry finds no row.
    let twice = made_of(&cells_of("Order\tDue\n7\t10:00\n7\t11:00"), &Names::new(workspace.latest())).unwrap();
    assert_eq!(twice.columns.index(), None);
    assert!(twice.said.contains("found by their number only"), "{}", twice.said);
    assert!(made_of(&cells_of("A\tA\n1\t2"), &Names::new(workspace.latest())).unwrap_err().contains("two columns are headed `A`"));
}

// ---------- Columns ----------

#[test]
fn columns_are_changed_in_a_form_and_the_cells_go_along() {
    let (_folder, mut workspace) = open("columns");
    let table = opened(&workspace, "Cycle times");
    let mut form = ColumnsForm::of(&table.columns);
    form.add();
    form.rows[3].heading = "Note".into();
    form.rows[3].kind = "String".into();
    form.shift(2, false);
    form.remove(2);
    let names = Names::new(workspace.latest());
    let columns = form.columns(&names).unwrap();
    assert_eq!(columns.columns.iter().map(|column| (column.heading.key(), column.heading.text())).collect::<Vec<_>>(), [("name", "MU class"), ("object", "Weld 2"), ("name", "Note")]);
    assert_eq!(form.from(), [Some(0), Some(2), None]);
    let carried = carry(&table.rows, &table.columns, &columns, &form.from(), &names);
    assert_eq!(carried.emptied, 0);
    make(&mut workspace, TableChange::Columns { table: "Cycle times".into(), columns, from: form.from(), rows: Some(carried.rows.into()) }).unwrap();
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 45 s | ", "Door |  | "]);
}

#[test]
fn a_column_of_another_type_says_how_many_cells_it_would_empty() {
    let (_folder, workspace) = open("emptied");
    let table = opened(&workspace, "Cycle times");
    let names = Names::new(workspace.latest());
    let of = |kind: &str| {
        let mut form = ColumnsForm::of(&table.columns);
        form.rows[1].kind = kind.into();
        carry(&table.rows, &table.columns, &form.columns(&names).unwrap(), &form.from(), &names)
    };
    assert_eq!((of("String").emptied, of("Object").emptied), (0, 2));
    let list = opened(&workspace, "Pauses");
    assert_eq!(tables::values_as(&list.rows, &Type::Time, &Type::Object(None), &names).1, 2);
}

#[test]
fn a_list_is_given_another_type_in_the_same_form() {
    let (_folder, mut workspace) = open("list-type");
    let list = opened(&workspace, "Pauses");
    let mut form = ColumnsForm::of(&list.columns);
    form.rows[0].kind = "String".into();
    let (kind, rows) = {
        let names = Names::new(workspace.latest());
        let kind = form.columns(&names).unwrap().columns[0].kind.clone();
        let rows = tables::values_as(&list.rows, &Type::Time, &kind, &names).0;
        (kind, rows)
    };
    make(&mut workspace, TableChange::ValueType { table: "Pauses".into(), kind, rows: Some(rows) }).unwrap();
    assert_eq!(grid(&workspace, "Pauses"), ["00:00:30", "00:00:45"]);
}

#[test]
fn a_form_of_columns_names_what_is_missing() {
    let (_folder, workspace) = open("form");
    let names = Names::new(workspace.latest());
    let mut form = ColumnsForm::of(&Columns::default());
    form.add();
    assert!(form.columns(&names).unwrap_err().contains("Column 1 has no heading"));
    form.rows[0].heading = "Part".into();
    form.add();
    form.rows[1].heading = "Part".into();
    assert!(form.columns(&names).unwrap_err().contains("Two columns are headed `Part`"));
    form.rows[1].heading = "Steps".into();
    form.rows[1].kind = "Table".into();
    form.rows[1].inner.add();
    assert!(form.columns(&names).unwrap_err().starts_with("In Steps: Column 1"));
    form.rows[1].inner.rows[0].heading = "At".into();
    form.index = None;
    let columns = form.columns(&names).unwrap();
    assert_eq!((columns.index(), columns.inside(1).unwrap().columns.len()), (None, 1));
    let types: Vec<String> = types_offered(workspace.latest(), true).iter().map(|entry| entry.value.clone()).collect();
    for kind in ["Time", "Class<MU>", "Table", "List<Time>", "Shift", "Object<Line station>"] {
        assert!(types.iter().any(|offered| offered == kind), "{kind} in {types:?}");
    }
    assert!(!types.iter().any(|offered| offered.contains("Seat times")), "a cell holds no placed table");
    let kept = kept_columns(&opened(&workspace, "Cycle times").columns, &opened(&workspace, "Seats").columns);
    assert_eq!(kept.len(), 2);
}

/// The columns of a table in an attribute are declared on its class: objects with rows of their own
/// keep them.
#[test]
fn the_columns_of_an_attribute_are_changed_where_it_is_declared() {
    let (_folder, mut workspace) = open("declared");
    let table = opened(&workspace, "Line station.times");
    let mut form = ColumnsForm::of(&table.columns);
    form.rows[1].heading = "Cycle".into();
    form.shift(1, false);
    form.add();
    form.rows[2].heading = "Note".into();
    form.rows[2].kind = "String".into();
    let (columns, rows) = {
        let names = Names::new(workspace.latest());
        let columns = form.columns(&names).unwrap();
        let rows = carry(&table.rows, &table.columns, &columns, &form.from(), &names).rows;
        (columns, rows)
    };
    let change = |table: &str| TableChange::Columns { table: table.into(), columns: columns.clone(), from: form.from(), rows: Some(rows.clone().into()) };
    assert!(make(&mut workspace, change("Weld 2.times")).unwrap_err().contains("where it is declared"));
    make(&mut workspace, change("Line station.times")).unwrap();
    assert!(workspace.flaws().is_none());
    assert_eq!(grid(&workspace, "Weld 1.times"), ["20 s | Frame | "]);
    assert_eq!(grid(&workspace, "Weld 2.times"), ["25 s | Door | "], "an object's own rows go along");
    let declared = workspace.latest().class("Line station").unwrap().attributes.own_attributes.clone().unwrap();
    let times = declared.iter().find(|own| own.name == "times").unwrap().table.clone().unwrap();
    assert_eq!((times.row_limit, times.columns.index()), (Some(50), Some(1)), "what else it declares stays, and its rows are found as before");
    assert!(declared.iter().any(|own| own.name == "shift"));
}

#[test]
fn an_attribute_of_type_table_or_list_is_declared_in_a_classs_window() {
    let (_folder, mut workspace) = open("declare");
    let own = |workspace: &Workspace| workspace.class_attributes("Line station").unwrap().into_iter().find(|view| view.attribute == "own_attributes").unwrap();
    let value = own(&workspace).value;
    let mut form = Form::for_attribute("own_attributes", value.as_ref(), &[], &workspace.names_of_class("Line station"));
    assert!(form.matches(value.as_ref()), "as read there is nothing to apply");
    let rows = form.entries.as_mut().unwrap();
    assert_eq!((rows.table(0).as_deref(), rows.table(1)), (Some("1 row"), None), "the one that is a table opens");
    rows.add();
    let kinds: Vec<&str> = rows.rows[2][1].offers.iter().map(|entry| entry.value.as_str()).collect();
    assert!(kinds.contains(&"Table") && kinds.contains(&"List<Time>"), "{kinds:?}");
    rows.rows[2][0].text = "pauses".into();
    rows.rows[2][1].text = "List<Time>".into();
    rows.follow(2);
    assert_eq!(rows.table(2), None, "not saved yet");
    rows.rows[0][0].text = "cycle_times".into();
    assert!(!form.unfinished());
    let declared = form.value().unwrap();
    assert_eq!(declared["pauses"], json!({ "type": "List<Time>" }));
    assert_eq!(declared["cycle_times"], value.unwrap()["times"], "renamed with its columns, its limit and its rows");
    // An MU has no table.
    let of_mu = Form::for_attribute("own_attributes", None, &[], &workspace.names_of_class("Frame"));
    let mut of_mu = of_mu.entries.unwrap();
    of_mu.add();
    assert!(of_mu.rows[0][1].offers.iter().all(|entry| entry.value != "Table"));
    workspace.set_class_attribute("Line station", "own_attributes", json!({ "shift": { "type": "Shift" }, "times": declared["cycle_times"], "pauses": declared["pauses"] }), false).unwrap();
    workspace.check();
    workspace.apply_pending();
    let values = workspace.attributes("Weld 1").unwrap();
    let pauses = values.iter().find(|view| view.attribute == "pauses").unwrap();
    assert_eq!(pauses.from, ValueFrom::Class("Line station".into()));
    assert_eq!(Form::for_attribute("pauses", pauses.value.as_ref(), &[], &workspace.names_of_instance("Weld 1")).table(), Some(true));
}

// ---------- A process time from a table ----------

fn time_form(workspace: &Workspace, object: &str) -> Form {
    let value = workspace.attributes(object).unwrap().into_iter().find(|view| view.attribute == "process_time").unwrap().value;
    Form::for_attribute("process_time", value.as_ref(), &[], &workspace.names_of_instance(object))
}

fn values(entries: &crabsim_window::pick::Entries) -> Vec<&str> {
    entries.iter().map(|entry| entry.value.as_str()).collect()
}

#[test]
fn a_process_time_is_given_by_a_cell_of_a_table() {
    let (_folder, mut workspace) = open("lookup");
    let mut form = time_form(&workspace, "Weld 1");
    assert_eq!(GivenBy::of(&form.label.ways), [GivenBy::Value, GivenBy::Lines, GivenBy::Table, GivenBy::Function]);
    form.give_by(GivenBy::Table);
    assert!(form.unfinished() && form.value().unwrap_err().contains("choose the table"));
    let lookup = form.time_table.as_mut().unwrap();
    assert_eq!(values(&lookup.tables_offered()), ["Cycle times", "Seats", "Plans", "Pauses", "this.times"], "those that hold times");
    lookup.choose("Cycle times");
    assert_eq!(lookup.written(), "Cycle times[this, mu.class]", "this object's column and the MU's row stand out");
    assert_eq!(values(&lookup.columns_offered(0)), ["this", "Weld 1", "Weld 2"]);
    assert_eq!(values(&lookup.rows_offered(0)), ["mu.class", "Frame", "Door"]);
    let value = form.value().unwrap();
    assert_eq!(value, json!({ "table": "Cycle times[this, mu.class]", "default": "00:00:30" }));
    assert_eq!(crabsim_window::attributes::summary(&value), "from Cycle times[this, mu.class]; else its own 00:00:30");
    // The way left comes back as it was.
    form.give_by(GivenBy::Value);
    assert!(form.value().unwrap().is_string());
    form.give_by(GivenBy::Table);
    assert_eq!(form.value().unwrap(), value);
    workspace.set_attribute("Weld 1", "process_time", value.clone(), false).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert!(workspace.flaws().is_none());
    let read = time_form(&workspace, "Weld 1");
    assert_eq!((read.given_by(), read.matches(Some(&value))), (GivenBy::Table, true));
}

#[test]
fn a_lookup_goes_down_into_the_table_in_a_cell() {
    let (_folder, workspace) = open("lookup-nested");
    let mut form = time_form(&workspace, "Weld 1");
    form.give_by(GivenBy::Table);
    let lookup = form.time_table.as_mut().unwrap();
    lookup.choose("Plans");
    assert_eq!(lookup.cells.len(), 2, "a cell of the table in the cell");
    assert_eq!(values(&lookup.columns_offered(1)), ["For"]);
    assert!(lookup.unfinished(), "its row is a place, which nothing suggests");
    lookup.cells[1].row = "#2".into();
    assert_eq!(lookup.text().unwrap(), "Plans[Steps, mu.class][For, #2]");
    lookup.choose("Pauses");
    assert!(lookup.is_list(0));
    assert_eq!(values(&lookup.rows_offered(0)), ["#1", "#2"]);
    lookup.cells[0].row = "#1".into();
    assert_eq!(lookup.text().unwrap(), "Pauses[#1]");
    lookup.choose("this.times");
    assert_eq!(lookup.text().unwrap(), "this.times[Time, mu.class]");
    // One a list doesn't offer, as an agent wrote it, stays as it is.
    let kept = crabsim_window::table_lookup::LookupForm::read("Weld 2.times[Time, mu.class]", lookup.offers().clone());
    assert_eq!((kept.text().unwrap().as_str(), kept.unfinished()), ("Weld 2.times[Time, mu.class]", false));
    assert_eq!(kept.tables_offered()[0].value, "Weld 2.times");
}

/// A cell a process time needs can't be emptied by hand, and the refusal names the Station rather
/// than a place in the file.
#[test]
fn a_cell_a_station_needs_stays() {
    let (_folder, mut workspace) = open("needed");
    workspace.set_attribute("Weld 1", "process_time", json!({ "table": "Cycle times[this, mu.class]", "default": "30s" }), false).unwrap();
    workspace.check();
    workspace.apply_pending();
    let why = workspace.change_table(&TableChange::Rows { table: "Cycle times".into(), edits: vec![Edit::set(at(0, 1), None)], by_entry: None }, false).unwrap_err().to_string();
    assert_eq!(why, "it would give the model a problem.\nWeld 1, process_time: for an MU of class `Frame`: the cell `Cycle times[this, mu.class]` is empty");
}

// ---------- During a run ----------

/// The test module's `orders` takes a table's first row away and appends one, for each MU leaving.
fn line_with_code(keeps: bool) -> (Folder, Workspace) {
    let module = crabsim_code::testing::repository().join("code-host/tests/modules/tables");
    let mut model = line();
    let instances = model["instances"].as_array_mut().unwrap();
    instances[1]["attributes"] = json!({ "process_time": "1s", "on_exit": { "code": { "function": "tables.orders", "with": { "orders": "Orders" } } } });
    instances.push(table("Orders", "Table", json!({ "reset_to_default": !keeps, "columns": [{ "name": "Order", "type": "Int" }, { "name": "Pieces", "type": "Int" }, { "name": "Kind", "type": "String" }], "rows": [[1, 5, "a"], [2, 6, "b"], [3, 7, "c"]] })));
    open_with("run", &model, Some(crabsim_code::testing::build(&module, "tables")))
}

fn run(workspace: &Workspace, secs: u64) -> Watched {
    let clock = FakeClock::default();
    let mut watched = Watched { session: workspace.session(clock.clone()), clock, view: ViewState::new(workspace.description()) };
    watched.session.start().unwrap();
    watched.at(secs);
    watched.session.halt().unwrap();
    watched.details();
    watched
}

/// A table's rows in the run, as the grid shows them.
fn grid_in(workspace: &Workspace, watched: &Watched, name: &str) -> Vec<String> {
    let opened = Opened::read(workspace.model(), name).unwrap();
    let run = Run { model: workspace.model(), texts: workspace.attribute_table(), state: watched.view.full_state().unwrap() };
    let contents = run.table(run.find(name).unwrap()).unwrap().rows.clone();
    let rows = Shown::Run(run, contents);
    (0..rows.count()).map(|row| (0..opened.columns.columns.len()).map(|column| rows.text(&opened, at(row, column))).collect::<Vec<_>>().join(" | ")).collect()
}

#[test]
fn a_table_shows_its_rows_as_the_run_has_them() {
    let (_folder, workspace) = line_with_code(true);
    assert!(workspace.flaws().is_none(), "{:?}", workspace.flaws().map(|flaws| flaws.issues.iter().map(|issue| issue.words()).collect::<Vec<_>>()));
    let watched = run(&workspace, 12);
    assert_eq!(grid_in(&workspace, &watched, "Orders"), ["2 | 6 | b", "3 | 7 | c", "4 | 7 | new"], "one MU left");
    for same in ["Cycle times", "Pauses", "Plans", "Weld 1.times", "Weld 2.times", "Plans[Steps, Frame]"] {
        assert_eq!(grid_in(&workspace, &watched, same), grid(&workspace, same), "{same}");
    }
}

/// A change by hand during a run is made in it and in the model, there on the same row though code
/// moved it.
#[test]
fn a_change_by_hand_in_a_run_goes_to_the_same_row_of_the_model() {
    let (_folder, mut workspace) = line_with_code(false);
    let mut watched = run(&workspace, 12);
    let change = |row: usize, value: f64| Edit::set(at(row, 1), Some(OwnValue::Number(value)));
    let mut missing = Vec::new();
    for (row, value) in [(1, 70.0), (2, 71.0)] {
        let edit = change(row, value);
        let (id, sent, entry) = {
            let run = Run { model: workspace.model(), texts: workspace.attribute_table(), state: watched.view.full_state().unwrap() };
            let id = run.find("Orders").unwrap();
            let contents = &run.table(id).unwrap().rows;
            (id, run.edits(contents, &edit), run.cell(contents, at(row, 0)))
        };
        for sent in sent {
            watched.session.edit_table(id, sent).unwrap();
        }
        let seen = Seen { count: 3, entries: [(row, entry)].into() };
        missing.push(workspace.change_table(&TableChange::Rows { table: "Orders".into(), edits: vec![edit], by_entry: Some(seen) }, false).unwrap());
    }
    watched.details();
    assert_eq!(grid_in(&workspace, &watched, "Orders"), ["2 | 6 | b", "3 | 70 | c", "4 | 71 | new"]);
    assert_eq!(missing, [0, 1], "the model has no order 4, which code made");
    workspace.check();
    // The run has it too, so there is nothing that only Reset would bring.
    assert!(workspace.pending_runs_differently());
    workspace.given_to_run("Orders");
    assert!(!workspace.pending_runs_differently());
    workspace.remember_csv("Orders", "orders.csv").unwrap();
    workspace.check();
    assert!(!workspace.pending_runs_differently(), "nor is the file it remembers");
    workspace.apply_pending();
    assert_eq!(grid(&workspace, "Orders"), ["1 | 5 | a", "2 | 6 | b", "3 | 70 | c"]);
}

/// What code did to a table that keeps its changes is saved at Reset, and nothing of another.
#[test]
fn reset_gives_the_model_what_a_table_keeps() {
    for keeps in [true, false] {
        let (_folder, mut workspace) = line_with_code(keeps);
        let watched = run(&workspace, 22);
        watched.session.reset().unwrap();
        watched.session.request_state().unwrap();
        watched.session.sync().unwrap();
        let state = watched.session.outputs().try_iter().filter_map(|output| match output {
            crabsim::SessionOutput::State(state) if !state.initialised => Some(state),
            _ => None,
        });
        let state = state.last().unwrap();
        let kept: Vec<(String, std::sync::Arc<[Row]>)> = {
            let run = Run { model: workspace.model(), texts: workspace.attribute_table(), state: &state };
            run.to_save(workspace.latest())
        };
        assert_eq!(kept.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), if keeps { vec!["Orders"] } else { vec![] });
        if keeps {
            make(&mut workspace, TableChange::Keep { tables: kept }).unwrap();
            assert_eq!(grid(&workspace, "Orders"), ["3 | 7 | c", "4 | 7 | new", "5 | 7 | new"], "two MUs left");
            workspace.undo(1, false).unwrap();
            workspace.check();
            workspace.apply_pending();
        }
        assert_eq!(grid(&workspace, "Orders")[0], "1 | 5 | a");
    }
}

// ---------- Beside its window ----------

#[test]
fn a_table_has_no_figures_and_is_no_subject_of_an_expectation() {
    let (_folder, workspace) = open("subjects");
    let model = workspace.model();
    let counts = vec![("Line station".to_string(), 2), ("Seat times".to_string(), 1), ("Table".to_string(), 3)];
    let offered = crabsim_window::expecting::subjects(model, &counts);
    for name in ["Cycle times", "Seats", "Pauses", "Seat times", "every Table"] {
        assert!(offered.iter().all(|entry| !entry.value.contains(name)), "{name}");
    }
    assert!(offered.iter().any(|entry| entry.value == "Weld 1"));
    for name in ["Table", "List"] {
        assert!(!crabsim_window::help::about(name).is_empty(), "{name}");
    }
    let view = ViewState::new(workspace.description());
    let place = model.instances.iter().position(|instance| instance.name == "Pauses").unwrap() as u32;
    assert!(view.is_table(place) && !view.is_table(1));
    assert_eq!(crabsim_window::groups::value_words("own_attributes", &json!({ "times": { "type": "Table", "default": [["Frame", "20s"]] }, "pauses": { "type": "List<Time>" } })), "times Table 1 row, pauses List<Time>");
    for (value, words) in [(json!([["Frame", "20s"], ["Door", null]]), "2 rows"), (json!(["20s"]), "1 value"), (json!([]), "empty")] {
        assert_eq!(crabsim_window::groups::value_words("times", &value), words);
    }
}

/// The time each thing takes on a table of 100,000 rows in a model of 3,000 objects: what is done on
/// the drawing thread stays within a frame or two, and the rest is made beside it.
/// `cargo test -p crabsim-window --profile ui --test tables -- --nocapture long_table` prints them.
#[test]
fn a_long_table_keeps_the_window_smooth() {
    const ROWS: usize = 100_000;
    let mut model = line();
    let instances = model["instances"].as_array_mut().unwrap();
    instances.extend((0..3_000).map(|at| json!({ "name": format!("Press {at}"), "class": "Station", "position": { "x": at * 3, "y": 60 } })));
    let rows: Vec<Value> = (0..ROWS).map(|row| json!([row, if row % 3 == 0 { "Door" } else { "Frame" }, "50s", format!("note {}", row * 7919 % 1000)])).collect();
    instances.push(table("Long", "Table", json!({ "columns": [{ "name": "Order", "type": "Int" }, { "name": "Part", "type": "Class<MU>" }, { "name": "Time", "type": "Time" }, { "name": "Note", "type": "String" }], "rows": rows })));
    let (_folder, mut workspace) = open_with("long", &model, None);
    let least = |what: &mut dyn FnMut()| {
        (0..3)
            .map(|_| {
                let from = Instant::now();
                what();
                from.elapsed().as_secs_f64() * 1e3
            })
            .fold(f64::MAX, f64::min)
    };
    let mut table = None;
    let open = least(&mut || table = Some(opened(&workspace, "Long")));
    let table = table.unwrap();
    let rows = Shown::Model(table.rows.clone());
    let frame = least(&mut || {
        for row in ROWS - 40..ROWS {
            for column in 0..4 {
                std::hint::black_box(rows.text(&table, at(row, column)));
            }
        }
    });
    let typed = Edit::set(at(500, 2), Some(OwnValue::Time(crabsim::SimTime::from_secs(9))));
    let cell = least(&mut || assert_eq!(refused(&typed, &table.rows, &table.columns, None), None));
    let entry = Edit::set(at(500, 0), Some(OwnValue::Number(1e9)));
    let index = least(&mut || assert_eq!(refused(&entry, &table.rows, &table.columns, None), None));
    let optimistic = least(&mut || drop(typed.made(&table.rows, Some(4))));
    let copied = least(&mut || drop(copy(&table.rows, &table.columns, Selection { from: at(0, 0), to: at(ROWS - 1, 3) })));
    let text = copy(&table.rows, &table.columns, Selection { from: at(0, 0), to: at(ROWS - 1, 3) });
    let names_new = least(&mut || drop(Names::new(workspace.latest()).offered(&Type::Object(None))));
    let pasted = least(&mut || drop(paste(&[], &table.columns, Selection::at(at(0, 0)), &cells_of(&text), &Names::new(workspace.latest())).unwrap()));
    let window = least(&mut || drop(workspace.attributes("Long").unwrap()));
    let forms = least(&mut || drop(workspace.names_of_instance("Weld 1")));
    // A search looks for some milliseconds a frame: how long until all is looked through, and the
    // longest frame meanwhile. `s` is in every time, `zzz` nowhere.
    let mut searched = Vec::new();
    let watched = run(&workspace, 1);
    let in_run = Run { model: workspace.model(), texts: workspace.attribute_table(), state: watched.view.full_state().unwrap() };
    let as_run = Shown::Run(in_run, in_run.table(in_run.find("Long").unwrap()).unwrap().rows.clone());
    for (text, rows) in [("s", &rows), ("99999", &rows), ("zzz", &rows), ("zzz in the run", &as_run)] {
        let mut search = Search::new(at(0, 0));
        search.text = text.into();
        search.typed();
        let (mut frames, mut longest, begun) = (0, 0.0f64, Instant::now());
        while frames == 0 || search.is_looking() {
            let from = Instant::now();
            search.go_on(&table, rows, A_FRAME);
            longest = longest.max(from.elapsed().as_secs_f64() * 1e3);
            frames += 1;
        }
        searched.push((text, frames, longest, begun.elapsed().as_secs_f64() * 1e3));
        println!("{text:?} found in {frames} frames of at most {longest:.1} ms, {:.0} ms in all, {}", begun.elapsed().as_secs_f64() * 1e3, search.words(None));
    }
    for (what, column) in [("a number", 0), ("a class", 1), ("a text", 3)] {
        let by = SortBy { column, descending: true };
        let mut sorted = None;
        let beside = least(&mut || sorted = tables::sorted(workspace.latest(), "Long", &table.rows, by).unwrap());
        let showing = sorted.map_or(0.0, |sorted| least(&mut || drop(sorted.made(&table.rows, Some(4)))));
        println!("sorted by {what} away from the drawing thread {beside:.0} ms, shown {showing:.1} ms");
        assert!(cfg!(debug_assertions) || showing < 30.0, "the drawing thread waits");
    }
    if !cfg!(debug_assertions) {
        // Generous for a busy machine: what counts is that a frame never looks through it all.
        assert!(searched.iter().all(|(_, _, longest, _)| *longest < 16.0), "the drawing thread waits: {searched:?}");
    }
    let saved = Instant::now();
    edit(&mut workspace, "Long", typed.clone()).unwrap();
    let saved = saved.elapsed().as_secs_f64() * 1e3;
    println!("opening it {open:.1} ms, a frame of 40 rows {frame:.2} ms, a cell checked {cell:.2} ms and shown {optimistic:.1} ms, an entry of the row index checked {index:.0} ms, all of it copied {copied:.0} ms and pasted {pasted:.0} ms, a cell saved away from the drawing thread {saved:.0} ms; the names of objects {names_new:.1} ms, a Station's fields {forms:.1} ms, the attributes of its window {window:.1} ms");
    if !cfg!(debug_assertions) {
        assert!(open < 30.0 && frame < 2.0 && cell < 2.0 && optimistic < 30.0 && names_new < 10.0, "the drawing thread waits");
    }
}

// ---------- Finding and sorting ----------

/// Looks for `text` from `from` on in as many frames as it takes, and gives the cell it went to.
fn found(search: &mut Search, table: &Opened, rows: &Shown, text: &str) -> Option<Cell> {
    search.text = text.into();
    search.typed();
    went(search, table, rows)
}

fn went(search: &mut Search, table: &Opened, rows: &Shown) -> Option<Cell> {
    let mut went = None;
    for _ in 0..1_000_000 {
        went = search.go_on(table, rows, Duration::ZERO).or(went);
        if !search.is_looking() {
            return went;
        }
    }
    panic!("it never ends");
}

/// A search finds what the cells show, whatever their type, in any case, and goes round.
#[test]
fn a_search_goes_through_what_the_cells_show() {
    let (_folder, workspace) = open("search");
    let table = opened(&workspace, "Cycle times");
    let rows = Shown::Model(table.rows.clone());
    let mut search = Search::new(at(0, 0));
    assert_eq!((found(&mut search, &table, &rows, "5"), search.words(Some(at(0, 1))).as_str()), (Some(at(0, 1)), "1 of 2"), "{:?}", grid(&workspace, "Cycle times"));
    assert!(search.marks("45 s") && !search.marks("60 s"));
    let next = |search: &mut Search, which| {
        search.ask(which);
        went(search, &table, &rows).unwrap()
    };
    assert_eq!(next(&mut search, Which::After(at(0, 1))), at(0, 2));
    assert_eq!(search.words(Some(at(0, 2))), "2 of 2");
    assert_eq!(next(&mut search, Which::After(at(0, 2))), at(0, 1), "round to the first");
    assert_eq!(next(&mut search, Which::Before(at(0, 1))), at(0, 2), "and back to the last");
    assert_eq!(search.words(Some(at(1, 0))), "2 found", "on no match");
    assert_eq!(found(&mut search, &table, &rows, "dOOr"), Some(at(1, 0)));
    // From where it began, not from where the last letter led.
    assert_eq!(found(&mut search, &table, &rows, "s"), Some(at(0, 1)));
    assert_eq!((found(&mut search, &table, &rows, "nowhere"), search.words(None).as_str(), search.found_nothing()), (None, "Not found", true));
    assert_eq!((found(&mut search, &table, &rows, "  "), search.words(None).as_str()), (None, ""));
    assert!(!search.marks("a b"));

    // A list, a table in a cell by what the cell says, and letters beyond ASCII.
    let list = opened(&workspace, "Pauses");
    assert_eq!(found(&mut Search::new(at(1, 0)), &list, &Shown::Model(list.rows.clone()), "s"), Some(at(1, 0)));
    let plans = opened(&workspace, "Plans");
    let plans_rows = Shown::Model(plans.rows.clone());
    let says = plans_rows.text(&plans, at(0, 1));
    assert_eq!(found(&mut Search::new(at(0, 0)), &plans, &plans_rows, &says), Some(at(0, 1)));
    assert!({ let mut search = Search::new(at(0, 0)); search.text = "GRÖSSE".into(); search.typed(); search.marks("Größe, Grösse") });
}

/// Rows that change under a search are looked through anew, and a run's as the run has them.
#[test]
fn a_search_follows_the_rows() {
    let (_folder, workspace) = line_with_code(true);
    let table = opened(&workspace, "Orders");
    let rows = Shown::Model(table.rows.clone());
    let mut search = Search::new(at(0, 0));
    assert_eq!(found(&mut search, &table, &rows, "new"), None);
    let watched = run(&workspace, 12);
    let in_run = Run { model: workspace.model(), texts: workspace.attribute_table(), state: watched.view.full_state().unwrap() };
    let contents = in_run.table(in_run.find("Orders").unwrap()).unwrap().rows.clone();
    let shown = Shown::Run(in_run, contents);
    assert_eq!(went(&mut search, &table, &shown), None, "nobody asked to go anywhere");
    assert_eq!(search.words(None), "1 found");
    search.ask(Which::After(at(0, 0)));
    assert_eq!(went(&mut search, &table, &shown), Some(at(2, 2)));
}

fn sort(workspace: &mut Workspace, table: &str, column: usize, descending: bool) -> bool {
    let now = opened(workspace, table);
    let Some(sorted) = tables::sorted(workspace.latest(), table, &now.rows, SortBy { column, descending }).unwrap() else { return false };
    let shown = sorted.made(&now.rows, (!now.is_list()).then_some(now.columns.columns.len()));
    edit(workspace, table, sorted).unwrap();
    assert_eq!(opened(workspace, table).rows, shown, "what showed at once is what was saved");
    true
}

/// Sorting puts the model's rows in another order, one step of undo, whatever the table is.
#[test]
fn rows_are_sorted_in_the_model_by_a_column() {
    let (_folder, mut workspace) = open("sort");
    assert!(sort(&mut workspace, "Cycle times", 0, false));
    assert_eq!(grid(&workspace, "Cycle times"), ["Door | 60 s | ", "Frame | 50 s | 45 s"]);
    assert!(!sort(&mut workspace, "Cycle times", 0, false), "they are in that order");
    assert!(sort(&mut workspace, "Cycle times", 2, true));
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 50 s | 45 s", "Door | 60 s | "], "an empty cell stays last");
    workspace.undo(1, false).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert_eq!(grid(&workspace, "Cycle times")[0], "Door | 60 s | ", "one step of undo");

    assert!(sort(&mut workspace, "Pauses", 0, true));
    assert_eq!(grid(&workspace, "Pauses"), ["45 s", "30 s"]);
    assert!(sort(&mut workspace, "Plans[Steps, Frame]", 1, true), "one in a cell");
    assert_eq!(grid(&workspace, "Plans[Steps, Frame]"), ["Weld 2 | 65 s", "Weld 1 | 50 s"]);
    let nested = opened(&workspace, "Plans");
    assert!(tables::sorted(workspace.latest(), "Plans", &nested.rows, SortBy { column: 1, descending: false }).is_err(), "tables have no order");
}

/// Rows that someone changed between a click and its saving are sorted as they are then.
#[test]
fn rows_changed_meanwhile_are_sorted_as_they_are() {
    let (_folder, mut workspace) = open("sort-late");
    let before = opened(&workspace, "Cycle times");
    let sorted = tables::sorted(workspace.latest(), "Cycle times", &before.rows, SortBy { column: 1, descending: true }).unwrap().unwrap();
    type_in(&mut workspace, "Cycle times", at(0, 1), "90").unwrap();
    // The order asked for is the one there is by now.
    let hash = workspace.file_hash().map(str::to_owned);
    assert_eq!(workspace.change_table(&TableChange::Rows { table: "Cycle times".into(), edits: vec![sorted], by_entry: None }, false).map_err(|error| error.to_string()), Ok(0));
    assert_eq!(workspace.file_hash().map(str::to_owned), hash);
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 90 s | 45 s", "Door | 60 s | "]);
}

// ---------- CSV files ----------

/// The file `table` would be written to or read from by the form as the window opens it.
fn csv_form(workspace: &Workspace, table: &str, writes: bool) -> CsvForm {
    CsvForm::new(workspace, table, &opened(workspace, table), writes)
}

/// Written and read back, each only when asked, a table has the rows it had, and remembers the file.
#[test]
fn a_table_is_written_to_a_csv_file_and_read_back() {
    let (folder, mut workspace) = open("csv");
    let mut form = csv_form(&workspace, "Cycle times", true);
    assert_eq!((form.file.as_str(), form.separator, form.is_there()), ("Cycle times.csv", ',', false), "named after the table");
    form.file = "times".into();
    form.separator = ';';
    form.look(&workspace);
    let (file, said) = workspace.write_csv("Cycle times", &form, None).unwrap();
    assert_eq!((file.as_str(), said.as_str()), ("times.csv", "Wrote 2 rows to times.csv"));
    workspace.remember_csv("Cycle times", &file).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert_eq!(opened(&workspace, "Cycle times").file.as_deref(), Some("times.csv"));
    let text = std::fs::read_to_string(folder.0.join("times.csv")).unwrap();
    assert!(text.trim_start_matches('\u{feff}').starts_with("MU class;Weld 1;Weld 2"), "{text}");
    // Asked again it begins from that file, and says it would be replaced.
    let again = csv_form(&workspace, "Cycle times", true);
    assert_eq!((again.file.as_str(), again.separator, again.is_there()), ("times.csv", ';', true));
    assert_eq!(csv_form(&workspace, "Cycle times", false).file, "times.csv");
    // One that came meanwhile isn't replaced unasked.
    std::fs::write(folder.0.join("new.csv"), "x").unwrap();
    form.file = "new.csv".into();
    assert!(workspace.write_csv("Cycle times", &form, None).unwrap_err().contains("There is a new.csv by now"));
    // Changed in Excel, its headings in another order.
    std::fs::write(folder.0.join("times.csv"), "Weld 2;MU class;Weld 1\n47,5;Frame;0:00:52\n;Left door;60\n").unwrap();
    let before = grid(&workspace, "Cycle times");
    assert_eq!(grid(&workspace, "Cycle times"), before, "nothing reads it by itself");
    let read = workspace.read_csv("Cycle times", "times.csv").unwrap();
    assert_eq!(read.said, "Read 2 rows from times.csv");
    make(&mut workspace, read.change).unwrap();
    assert_eq!(grid(&workspace, "Cycle times"), ["Frame | 52 s | 47.5 s", "Left door | 60 s | "]);
    workspace.undo(1, false).unwrap();
    workspace.check();
    workspace.apply_pending();
    assert_eq!(grid(&workspace, "Cycle times"), before, "one step of undo");
}

#[test]
fn a_file_with_problems_changes_nothing_and_names_its_lines() {
    let (folder, mut workspace) = open("csv-wrong");
    let read = |file: &str, text: &str| {
        std::fs::write(folder.0.join(file), text).unwrap();
        workspace.read_csv("Cycle times", file).unwrap_err()
    };
    let wrong = read("wrong.csv", "MU class,Weld 1,Weld 2\nFrame,soon,5\nDoor,1,later\n");
    assert!(wrong.starts_with("wrong.csv, line 2") && wrong.contains("\nwrong.csv, line 3"), "{wrong}");
    let many = read("many.csv", &format!("MU class,Weld 1,Weld 2\n{}", "Frame,soon,5\n".repeat(9)));
    assert!(many.lines().count() == 6 && many.contains("\nand "), "{many}");
    assert!(workspace.read_csv("Cycle times", "none").unwrap_err().starts_with("There is no none.csv."));
    // What the model doesn't have is a problem of the model's, which refuses it.
    std::fs::write(folder.0.join("class.csv"), "MU class,Weld 1,Weld 2\nWindow,1,2\n").unwrap();
    let read = workspace.read_csv("Cycle times", "class.csv").unwrap();
    assert!(workspace.change_table(&read.change, false).unwrap_err().to_string().contains("Window"));
    // A table with tables in its cells has no CSV file.
    assert!(no_csv(&opened(&workspace, "Plans")).is_some() && no_csv(&opened(&workspace, "Pauses")).is_none());
}

/// A table without columns has them made of the file, as of a paste.
#[test]
fn a_csv_file_makes_the_columns_of_an_empty_table() {
    let (folder, mut workspace) = open("csv-makes");
    std::fs::write(folder.0.join("orders.csv"), "Number;Part;Due\n1;Frame;0:45:00\n2;Door;0:50:00\n").unwrap();
    assert_eq!(csv_form(&workspace, "Empty", false).file, "orders.csv", "the one there is");
    let read = workspace.read_csv("Empty", "orders.csv").unwrap();
    assert!(read.said.starts_with("Made 3 columns and 2 rows"), "{}", read.said);
    make(&mut workspace, read.change).unwrap();
    assert_eq!(grid(&workspace, "Empty"), ["1 | Frame | 00:45:00", "2 | Door | 00:50:00"]);
    let table = opened(&workspace, "Empty");
    assert_eq!((table.file.as_deref(), table.columns.columns[1].kind.to_string().as_str()), (Some("orders.csv"), "Class<MU>"));
}

/// An object that has its class's rows gets its own with the file, and one that is an attribute has
/// nowhere to remember it.
#[test]
fn a_csv_file_is_read_into_an_inherited_table_and_into_an_attribute() {
    let (folder, mut workspace) = open("csv-inherits");
    std::fs::write(folder.0.join("seats.csv"), "Part,Time\nDoor,30\n").unwrap();
    for (table, file) in [("Seats", Some("seats.csv")), ("Weld 1.times", None), ("Seat times", Some("seats.csv"))] {
        let read = workspace.read_csv(table, "seats.csv").unwrap();
        make(&mut workspace, read.change).unwrap();
        assert_eq!((grid(&workspace, table), opened(&workspace, table).file.as_deref()), (vec!["Door | 30 s".to_string()], file), "{table}");
    }
    let form = csv_form(&workspace, "Weld 1.times", true);
    workspace.write_csv("Weld 1.times", &form, None).unwrap();
    workspace.remember_csv("Weld 1.times", "x.csv").unwrap();
    assert_eq!(std::fs::read_to_string(folder.0.join("Weld 1.times.csv")).unwrap().lines().count(), 2);
    // Values of a list stand under no heading.
    let list = csv_form(&workspace, "Pauses", true);
    workspace.write_csv("Pauses", &list, None).unwrap();
    assert_eq!(std::fs::read_to_string(folder.0.join("Pauses.csv")).unwrap().lines().count(), 2);
    assert_eq!(workspace.read_csv("Pauses", "Pauses").unwrap().said, "Read 2 values from Pauses.csv");
}

/// During a run the run's rows are written, and a file read goes into the run as well.
#[test]
fn a_csv_file_is_written_of_a_run_and_read_into_it() {
    let (folder, workspace) = line_with_code(true);
    let mut watched = run(&workspace, 12);
    let in_run = |watched: &Watched, work: &dyn Fn(&Run, u32) -> Option<crabsim::tables::TableEdit>| {
        let run = Run { model: workspace.model(), texts: workspace.attribute_table(), state: watched.view.full_state().unwrap() };
        let id = run.find("Orders").unwrap();
        (id, work(&run, id))
    };
    let form = csv_form(&workspace, "Orders", true);
    in_run(&watched, &|run, id| {
        workspace.write_csv("Orders", &form, Some(&run.rows(run.table(id)?))).unwrap();
        None
    });
    let text = std::fs::read_to_string(folder.0.join("Orders.csv")).unwrap();
    assert_eq!(text.lines().skip(1).collect::<Vec<_>>(), ["2,6,b", "3,7,c", "4,7,new"], "one MU left");
    std::fs::write(folder.0.join("Orders.csv"), "Order,Pieces,Kind\n8,1,x\n9,,y\n").unwrap();
    let TableChange::Read { rows, .. } = workspace.read_csv("Orders", "Orders.csv").unwrap().change else { panic!("a file read") };
    let (id, edit) = in_run(&watched, &|run, id| Some(run.whole(&run.table(id)?.rows, &rows)));
    watched.session.edit_table(id, edit.unwrap()).unwrap();
    watched.details();
    assert_eq!(grid_in(&workspace, &watched, "Orders"), ["8 | 1 | x", "9 |  | y"]);
}
