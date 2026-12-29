//! How a run's tables stand in the CSV files code reads and writes (ADR 0047): `crabsim::CsvForm` for
//! a model's tables, in the same form as `rows_of_csv` and `csv_of_rows` give a user and an agent.
//!
//! Code waits for its file, so this goes from the file's text to the run's numbers and back without a
//! value of the model's for each cell between them.

use crate::tables::{from_text, read_cells};
use crate::types::share_written;
use crate::{Columns, Instance, Model, OwnValue};
use crabsim::attributes::Texts;
use crabsim::tables::{Contents, EMPTY};
use crabsim::time::format_time_exact;
use crabsim::{ClassTree, CsvForm, SetTo, SimTime, TableId, Type};
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::{Arc, OnceLock};

/// The columns of a built model's tables, and the names their cells are written with.
pub(crate) struct CodeFilesForm {
    columns: HashMap<TableId, Columns>,
    /// Only what names mean: the model's objects, classes and enums.
    names: Model,
    classes: Arc<ClassTree>,
    /// Objects and classes by their names, once a file with some is read.
    objects: OnceLock<HashMap<String, u32>>,
    class_ids: OnceLock<HashMap<String, u32>>,
}

impl CodeFilesForm {
    pub fn new(model: &Model, tables: Vec<(TableId, Columns)>, classes: Arc<ClassTree>) -> CodeFilesForm {
        let instances = model.instances.iter().map(|instance| Instance { name: instance.name.clone(), class: instance.class.clone(), stream: None, position: None, attributes: Default::default() });
        let names = Model { classes: model.classes.clone(), enums: model.enums.clone(), instances: instances.collect(), ..Model::default() };
        CodeFilesForm { columns: tables.into_iter().collect(), names, classes, objects: OnceLock::new(), class_ids: OnceLock::new() }
    }

    fn columns(&self, table: TableId) -> &Columns {
        self.columns.get(&table).expect("every table of the model has its columns here")
    }

    fn objects(&self) -> &HashMap<String, u32> {
        self.objects.get_or_init(|| self.names.instances.iter().map(|instance| instance.name.clone()).zip(0..).collect())
    }

    fn class_ids(&self) -> &HashMap<String, u32> {
        self.class_ids.get_or_init(|| self.classes.names.iter().cloned().zip(0..).collect())
    }
}

/// How a column's texts become a run's numbers.
enum Reads<'f> {
    Values(&'f Type),
    Objects { of: Option<u32> },
    Classes { of: Option<u32> },
    Words(HashMap<&'f str, Arc<str>>),
    Texts,
}

impl CsvForm for CodeFilesForm {
    fn rows(&self, table: TableId, bytes: &[u8]) -> Result<Vec<SetTo>, String> {
        let columns = self.columns(table);
        let class = |name: &Option<String>| name.as_ref().and_then(|name| self.class_ids().get(name).copied());
        let reads: Vec<Reads<'_>> = columns
            .columns
            .iter()
            .map(|column| match &column.kind {
                Type::Object(of) => Reads::Objects { of: class(of) },
                Type::Class(of) => Reads::Classes { of: class(of) },
                Type::Enum(name) => Reads::Words(self.names.enum_named(name).iter().flat_map(|found| &found.words).map(|word| (word.as_str(), Arc::from(word.as_str()))).collect()),
                Type::String => Reads::Texts,
                kind => Reads::Values(kind),
            })
            .collect();
        let read = |place: usize, text: &str, decimal_comma: bool| {
            let text = text.trim();
            if text.is_empty() {
                return Ok(SetTo::Number(EMPTY));
            }
            let named = |id: Option<u32>, fits: &dyn Fn(u32) -> bool| id.filter(|&id| fits(id)).map(|id| SetTo::Number(f64::from(id)));
            let cell = match &reads[place] {
                Reads::Values(kind) => from_text(text, kind, decimal_comma).ok().flatten().map(|value| SetTo::Number(number(&value))),
                Reads::Objects { of } => named(self.objects().get(text).copied(), &|object| of.is_none_or(|of| self.classes.is_a(self.classes.objects[object as usize], of))),
                Reads::Classes { of } => named(self.class_ids().get(text).copied(), &|class| of.is_none_or(|of| self.classes.is_a(class, of))),
                Reads::Words(words) => words.get(text).cloned().map(SetTo::Text),
                Reads::Texts => Some(SetTo::Text(text.into())),
            };
            cell.ok_or_else(|| {
                let kind = &columns.columns[place].kind;
                self.names.unfit_value(&OwnValue::Text(text.to_string()), kind).unwrap_or_else(|| crate::types::not_a(kind, &text.into()))
            })
        };
        read_cells(bytes, columns, read).map_err(|problems| match &problems[..] {
            [one] => one.clone(),
            [first, more @ ..] => format!("{first} (and {} more wrong in it)", more.len()),
            [] => unreachable!("a refusal has a problem"),
        })
    }

    fn text(&self, table: TableId, rows: &Contents, texts: Option<&Texts>) -> Result<String, String> {
        let columns = self.columns(table);
        // The headings, or why a file can't have them.
        let mut text = crate::csv_of_rows(&[], columns, ',')?;
        let list = columns.is_list();
        let cells: Vec<(&Type, &[f64])> = columns.columns.iter().zip(0..).map(|(column, place)| (&column.kind, rows.column(place))).collect();
        text.reserve(rows.rows() as usize * cells.len() * 8);
        for row in 0..rows.rows() as usize {
            if cells.iter().all(|(_, cells)| cells[row].is_nan()) {
                return Err(format!("row {} is empty, which a CSV file can't hold", row + 1));
            }
            for (place, &(kind, cells)) in cells.iter().enumerate() {
                if place > 0 {
                    text.push(',');
                }
                let value = cells[row];
                if value.is_nan() {
                    continue;
                }
                let name = match kind {
                    Type::Object(_) => Some(self.names.instances[value as usize].name.as_str()),
                    Type::Class(_) => self.classes.name(value as u32),
                    Type::String | Type::Enum(_) => texts.and_then(|texts| texts.text(value)),
                    _ => None,
                };
                let Some(name) = name else {
                    push_number(&mut text, kind, value);
                    continue;
                };
                if name.is_empty() || name.trim() != name {
                    let of = if list { String::new() } else { format!(", column `{}`", columns.columns[place].heading.text()) };
                    return Err(format!("row {}{of}: a CSV file can't hold an empty text or spaces around one", row + 1));
                }
                crate::csv::push_cell(&mut text, name);
            }
            text.push_str("\r\n");
        }
        Ok(text)
    }
}

/// A value that is no name as a run holds it.
fn number(value: &OwnValue) -> f64 {
    match value {
        OwnValue::Number(value) | OwnValue::Share(value) => *value,
        OwnValue::Bool(value) => f64::from(u8::from(*value)),
        OwnValue::Time(time) => time.as_millis() as f64,
        OwnValue::Text(_) | OwnValue::List(_) => unreachable!("a name's number is its place"),
    }
}

/// Writes a run's number as a file has it, which [`number`] of `from_text` is again.
fn push_number(text: &mut String, kind: &Type, value: f64) {
    match kind {
        Type::Bool => text.push_str(if value == 0.0 { "false" } else { "true" }),
        Type::Time => text.push_str(&format_time_exact(SimTime::from_millis(value as u64))),
        Type::Share => text.push_str(&share_written(value)),
        // Whole numbers are written faster than others.
        _ if value.fract() == 0.0 && value.abs() < 9e15 => write!(text, "{}", value as i64).expect("a text takes any more"),
        _ => write!(text, "{value}").expect("a text takes any more"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{csv_of_rows, rows_of_csv};
    use rand::{rngs::StdRng, Rng, SeedableRng};
    use serde_json::{json, Value};

    const NAMES: [&str; 11] = ["Order", "Weight", "Rush", "Due", "Length", "Speed", "Scrap", "Turn", "Customer", "Status", "Product"];

    /// A model with a table of a column of each type and these rows, one headed by an object, and a
    /// list, in an attribute and in cells.
    fn model(rows: &[Vec<Value>], waits: &[Value]) -> Model {
        let kinds = ["Int", "Float", "Bool", "Time", "Length", "Speed", "Share", "Angle", "String", "Status", "Class<Part>"];
        let mut columns: Vec<Value> = NAMES.iter().zip(kinds).map(|(name, kind)| json!({ "name": name, "type": kind })).collect();
        columns.push(json!({ "object": "Press, big", "type": "Object<Station>" }));
        let file = json!({
            "format_version": 5,
            "enums": { "Status": ["open", "in work", "a \"b\""] },
            "classes": [
                { "name": "Part", "parent": "MU" }, { "name": "Parts/Frame", "parent": "Part" }, { "name": "Welder", "parent": "Station", "attributes": { "own_attributes": { "waits": { "type": "List<Time>", "default": waits } } } }
            ],
            "instances": [
                { "name": "Out", "class": "Drain" }, { "name": "Press, big", "class": "Station" }, { "name": "Weld", "class": "Welder" },
                { "name": "Orders", "class": "Table", "attributes": { "row_index": "none", "columns": columns, "rows": rows } },
                { "name": "Plans", "class": "Table", "attributes": { "columns": [{ "name": "Plan", "type": "Int" }, { "name": "Steps", "type": "Table", "columns": [{ "name": "At", "type": "Object" }] }], "rows": [[1, [["Weld"]]]] } }
            ],
            "connections": []
        });
        crate::load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
    }

    fn built(model: &Model) -> (crabsim::ModelDescription, CodeFilesForm) {
        let (description, ids) = crate::build::build_with_ids(model);
        (description, CodeFilesForm::new(model, ids.tables, ids.classes))
    }

    fn id(description: &crabsim::ModelDescription, name: &str) -> TableId {
        description.tables().iter().position(|table| table.name == name).unwrap_or_else(|| panic!("no table {name}")) as TableId
    }

    /// The rows as the run holds them, a text by itself.
    fn cells(rows: &Contents, texts: &Texts) -> Vec<SetTo> {
        let cell = |column: u32, row: u32| match (&rows.shape().columns()[column as usize].ty, rows.cell(column, row)) {
            (_, None) => SetTo::Number(-1e300),
            (Type::String | Type::Enum(_), Some(value)) => SetTo::Text(texts.text(value).unwrap().into()),
            (_, Some(value)) => SetTo::Number(value),
        };
        (0..rows.rows()).flat_map(|row| (0..rows.columns()).map(move |column| cell(column, row))).collect()
    }

    /// The same, an empty cell being equal to another.
    fn read(cells: Vec<SetTo>) -> Vec<SetTo> {
        cells.into_iter().map(|cell| if matches!(cell, SetTo::Number(value) if value.is_nan()) { SetTo::Number(-1e300) } else { cell }).collect()
    }

    /// Whatever a table holds is written for code as it is for a user, and read back as it was.
    #[test]
    fn codes_files_have_the_form_a_users_have() {
        let mut random = StdRng::seed_from_u64(447);
        for _ in 0..200 {
            let mut rows: Vec<Vec<Value>> = Vec::new();
            for _ in 0..random.random_range(0..12) {
                let decimal = random.random_range(-100_000..100_000) as f64 / 1000.0;
                let pick = |random: &mut StdRng, among: &[&str]| json!(among[random.random_range(0..among.len())]);
                let mut row = vec![
                    json!(random.random_range(-5..9_000_000_000_i64)),
                    json!([decimal, 1e-7, 1e21, 0.1 + 0.2, 0.0][random.random_range(0..5)]),
                    json!(random.random::<bool>()),
                    json!(format!("{}s", random.random_range(0..900_000_000_u64) as f64 / 1000.0)),
                    json!(decimal.abs()),
                    json!(0.5),
                    json!(format!("{}%", decimal.abs())),
                    json!(decimal),
                    pick(&mut random, &["Miller", "a, b", "x;y", "two\nlines", "\"", "47,5", "\u{feff}x", "Ä"]),
                    pick(&mut random, &["open", "in work", "a \"b\""]),
                    pick(&mut random, &["Part", "Parts/Frame"]),
                    pick(&mut random, &["Press, big", "Weld"]),
                ];
                let filled = random.random_range(0..row.len());
                for (at, cell) in row.iter_mut().enumerate().filter(|(at, _)| *at != filled) {
                    if random.random_range(0..4) == at % 4 {
                        *cell = Value::Null;
                    }
                }
                rows.push(row);
            }
            let model = model(&rows, &[json!("10s"), json!("1.5s")]);
            let (description, form) = built(&model);
            let mut texts = Texts::default();
            let all = ["Miller", "a, b", "x;y", "two\nlines", "\"", "47,5", "\u{feff}x", "Ä", "open", "in work", "a \"b\""].map(String::from);
            // The run's texts are the model's, in its own order.
            for text in model.attribute_table().texts.iter().chain(&all) {
                texts.value(text).unwrap();
            }
            for (name, opened) in [("Orders", "Orders"), ("Weld.waits", "Weld.waits"), ("Plans[Steps, #1]", "Plans[Steps, #1]")] {
                let table = id(&description, name);
                let (contents, own) = (&description.tables()[table as usize].rows, model.open_table(opened).unwrap());
                let text = form.text(table, contents, Some(&texts)).unwrap();
                assert_eq!(text, csv_of_rows(&own.rows, &own.columns, ',').unwrap());
                assert_eq!(form.rows(table, text.as_bytes()).map(read), Ok(cells(contents, &texts)), "{text}");
                // As a German Excel writes one, with its decimal commas.
                let german = csv_of_rows(&own.rows, &own.columns, ';').unwrap();
                assert_eq!(form.rows(table, german.as_bytes()).map(read), Ok(cells(contents, &texts)), "{german}");
            }
        }
    }

    #[test]
    fn a_file_that_is_wrong_is_told_of_by_its_line() {
        let model = model(&[], &[]);
        let (description, form) = built(&model);
        let orders = id(&description, "Orders");
        let headings = "Order,Weight,Rush,Due,Length,Speed,Scrap,Turn,Customer,Status,Product,\"Press, big\"\n";
        for (rows, says) in [
            ("1\ntwo\n", ", line 3, column `Order`: \"two\" is not an Int"),
            ("1.5\n", ", line 2, column `Order`: \"1.5\" is not an Int"),
            ("1,,,soon\n", ", line 2, column `Due`: \"soon\" is not a Time"),
            ("1,,,,,,,,,opne\n", ", line 2, column `Status`: \"opne\" is not a Status (open, in work or a \"b\"): did you mean `open`?"),
            ("1,,,,,,,,,,Parts/Frmae\n", ", line 2, column `Product`: there is no class `Parts/Frmae`: did you mean `Parts/Frame`?"),
            ("1,,,,,,,,,,Station\n", ", line 2, column `Product`: `Station` is not `Part` or a class derived from it"),
            ("1,,,,,,,,,,,Wedl\n", ", line 2, column `Press, big`: there is no object `Wedl`: did you mean `Weld`?"),
            ("1,,,,,,,,,,,Out\n", ", line 2, column `Press, big`: `Out` is of class `Drain`, not an Object<Station>"),
            ("1,47,5\nx\ny\n", " (and 2 more wrong in it)"),
            ("1,\"x\n", " has a quote on line 2 that no other closes"),
        ] {
            let text = format!("{headings}{rows}");
            let why = form.rows(orders, text.as_bytes()).unwrap_err();
            assert!(if says.starts_with(" (") { why.ends_with(says) } else { why.starts_with(says) }, "{rows:?}: {why}");
        }
        assert!(form.rows(orders, b"Order\n1\n").unwrap_err().contains("no column is headed `Weight`"));
        let plans = id(&description, "Plans");
        assert!(form.rows(plans, b"Plan,Steps\n").unwrap_err().contains("tables or lists"));
        assert!(form.text(plans, &description.tables()[plans as usize].rows, None).unwrap_err().contains("tables or lists"));
    }

    #[test]
    fn rows_a_file_cant_hold_are_refused_by_their_place() {
        let mut empty = vec![Value::Null; 12];
        let first = |value: i64, customer: &str| {
            let mut row = vec![Value::Null; 12];
            (row[0], row[8]) = (json!(value), json!(customer));
            row
        };
        empty[0] = Value::Null;
        for (rows, says) in [(vec![first(1, "x"), empty], "row 2 is empty, which a CSV file can't hold"), (vec![first(1, " x")], "row 1, column `Customer`: a CSV file can't hold an empty text or spaces around one")] {
            let model = model(&rows, &[]);
            let (description, form) = built(&model);
            let orders = id(&description, "Orders");
            let texts = Texts::new(&model.attribute_table().texts);
            assert_eq!(form.text(orders, &description.tables()[orders as usize].rows, Some(&texts)).unwrap_err(), says);
            let own = model.open_table("Orders").unwrap();
            assert_eq!(csv_of_rows(&own.rows, &own.columns, ',').unwrap_err(), says);
        }
    }

    /// `cargo test --release -p crabsim-model how_long_codes_files_take -- --ignored --nocapture`.
    #[test]
    #[ignore = "measures, in release"]
    fn how_long_codes_files_take() {
        let file = json!({ "format_version": 5, "enums": { "Status": ["open", "done"] }, "instances": [{ "name": "Orders", "class": "Table", "attributes": {
            "columns": [{ "name": "Order", "type": "Int" }, { "name": "Due", "type": "Time" }, { "name": "Weight", "type": "Float" }, { "name": "Status", "type": "Status" }],
            "rows": (0..100_000).map(|row| json!([row, format!("{}s", row * 7), f64::from(row) / 8.0, if row % 3 == 0 { "open" } else { "done" }])).collect::<Vec<_>>()
        } }], "connections": [] });
        let model = crate::load(&file.to_string()).unwrap();
        let (description, form) = built(&model);
        let (contents, own) = (&description.tables()[0].rows, model.open_table("Orders").unwrap());
        let texts = Texts::new(&model.attribute_table().texts);
        let best = |what: &str, work: &dyn Fn() -> usize| {
            let took = (0..7).map(|_| { let from = std::time::Instant::now(); std::hint::black_box(work()); from.elapsed() }).min().unwrap();
            println!("{what}: {took:?}");
        };
        let text = form.text(0, contents, Some(&texts)).unwrap();
        println!("100,000 rows of 4 columns, {} KB", text.len() / 1000);
        best("read for code", &|| form.rows(0, text.as_bytes()).unwrap().len());
        best("read for a user", &|| rows_of_csv(text.as_bytes(), &own.columns).unwrap().len());
        best("written for code", &|| form.text(0, contents, Some(&texts)).unwrap().len());
        best("written for a user", &|| csv_of_rows(&own.rows, &own.columns, ',').unwrap().len());
        best("the names, for a model of one object", &|| built(&model).1.columns.len());
    }
}
