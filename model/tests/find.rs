//! Finding and sorting the rows of a model's tables (ADR 0047, spec issue 447 F3) by conditions
//! written as text.

use crabsim_model::{load, load_with_libraries_what_can_be_read, LibraryPlaces, Model, OpenTable, OwnValue};
use rand::{rngs::StdRng, Rng, SeedableRng};
use serde_json::{json, Value};

/// A table of orders, one with awkward headings, and a list.
fn shop() -> Value {
    json!({
        "format_version": 5,
        "enums": { "Status": ["open", "begun", "done"] },
        "classes": [{ "name": "Frame", "parent": "MU" }, { "name": "Big frame", "parent": "Frame" }, { "name": "Door", "parent": "MU" }],
        "instances": [
            { "name": "Orders", "class": "Table", "attributes": {
                "columns": [
                    { "name": "Order", "type": "Int" }, { "name": "Status", "type": "Status" }, { "name": "Due", "type": "Time" }, { "name": "Product", "type": "Class<MU>" }, { "name": "For", "type": "Object" },
                    { "name": "Customer", "type": "String" }, { "name": "Weight", "type": "Float" }, { "name": "Rush", "type": "Bool" }, { "name": "Scrap", "type": "Share" }, { "name": "Length", "type": "Length" }, { "name": "Steps", "type": "List<Time>" }
                ],
                "rows": [
                    [7, "done", "7h", "Frame", "Press", "Miller", 1.5, true, "5%", 2, ["1s"]],
                    [3, "open", "9h", "Door", "Orders", "Nuts and bolts", -3, false, "2.5%", 0.6, []],
                    [5, "open", "7:59:59", "Big frame", null, "miller", 20, true, null, 1, null],
                    [1, "begun", null, "Frame", "Press", null, null, null, "10%", null, null]
                ] } },
            { "name": "Odd", "class": "Table", "attributes": {
                "columns": [{ "name": "Load", "type": "Int" }, { "name": "Load and unload", "type": "Int" }, { "name": "is empty", "type": "Int" }, { "name": "a = b", "type": "Int" }, { "name": "Load descending", "type": "Int" }],
                "rows": [[1, 5, 1, null, 2], [2, 6, null, 9, 1]] } },
            { "name": "Pauses", "class": "List", "attributes": { "value_type": "Time", "rows": ["30s", null, "2min", "10s"] } },
            { "name": "Press", "class": "Station" }
        ],
        "connections": []
    })
}

fn model(file: &Value) -> Model {
    load(&file.to_string()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// The rows of `table` that match, counted from 1.
fn found(table: &str, condition: &str) -> Result<Vec<usize>, String> {
    let model = model(&shop());
    let table = model.open_table(table).unwrap();
    model.rows_where(&table, condition).map(|rows| rows.into_iter().map(|row| row + 1).collect())
}

#[test]
fn a_condition_finds_the_rows_that_match() {
    for (condition, rows) in [
        ("Status = open and Due < 8:00:00", vec![3]),
        ("Status=open", vec![2, 3]),
        ("Status != open", vec![1, 4]),
        // An enum by the order of its words.
        ("Status >= begun", vec![1, 4]),
        ("Status < done", vec![2, 3, 4]),
        ("Order = 7 or Order = 1", vec![1, 4]),
        ("Status = open or Status = done and Order > 100", vec![2, 3]),
        ("Status = open AND Order <= 3 OR Rush = true", vec![1, 2, 3]),
        // An empty cell matches nothing but that it is empty.
        ("Due is empty", vec![4]),
        ("Due > 0s", vec![1, 2, 3]),
        ("Customer != Miller", vec![2, 3]),
        ("Steps is empty", vec![3, 4]),
        ("Due is empty or Due > 8h", vec![2, 4]),
        // A class is itself alone.
        ("Product = Frame", vec![1, 4]),
        ("Product != Frame", vec![2, 3]),
        ("For = Press", vec![1, 4]),
        ("For != Pauses", vec![1, 2, 4]),
        ("Customer = \"Nuts and bolts\"", vec![2]),
        ("Customer = 'Nuts and bolts' or Customer = miller", vec![2, 3]),
        ("Customer contains iller", vec![1, 3]),
        ("Customer contains 'and b'", vec![2]),
        ("Customer < N", vec![1, 3]),
        ("Customer = nobody", vec![]),
        ("Weight >= 1.5", vec![1, 3]),
        ("Weight = -3", vec![2]),
        ("Scrap > 3%", vec![1, 4]),
        ("Length >= 100 cm", vec![1, 3]),
        ("#1 = 5", vec![3]),
        ("#1 = 5 or #2 = done", vec![1, 3]),
        ("  Order   =   5  ", vec![3]),
        ("\"Order\" = \"5\"", vec![3]),
    ] {
        assert_eq!(found("Orders", condition), Ok(rows), "{condition}");
    }
}

#[test]
fn a_heading_may_hold_the_words_and_signs_of_a_condition() {
    for (condition, rows) in [
        ("Load and unload = 5", vec![1]),
        ("Load = 1 and Load and unload = 5", vec![1]),
        ("Load = 1 and Load = 2", vec![]),
        ("is empty = 1", vec![1]),
        ("is empty is empty", vec![2]),
        ("a = b is empty or a = b > 8", vec![1, 2]),
        ("Load descending = 1", vec![2]),
    ] {
        assert_eq!(found("Odd", condition), Ok(rows), "{condition}");
    }
}

#[test]
fn a_lists_condition_names_no_column() {
    for (condition, rows) in [("= 30s", vec![1]), (">= 30s", vec![1, 3]), ("> 10s and < 1min", vec![1]), ("is empty or 'x'", vec![]), ("is empty or = 10s", vec![2, 4]), ("!= \"30s\"", vec![3, 4])] {
        let found = found("Pauses", condition);
        if condition.contains('x') {
            assert!(found.unwrap_err().starts_with("`'x'` begins with no comparison: a condition on a list"));
        } else {
            assert_eq!(found, Ok(rows), "{condition}");
        }
    }
    let why = found("Pauses", "contains 3").unwrap_err();
    assert_eq!(why, "column \"value\" holds Time, and only a String contains a text");
}

/// What would match nothing, or something else than was meant, is refused and says how to write it.
#[test]
fn a_mistake_in_a_condition_is_never_taken_for_no_match() {
    for (condition, says) in [
        ("", "a condition is written `Status = open and Due < 8:00:00`"),
        ("Statsu = open", "there is no column `Statsu`: did you mean `Status`?"),
        ("Status = open and Deu < 8h", "there is no column `Deu`: did you mean `Due`?"),
        ("Customer = Nuts and bolts", "`bolts` has no comparison"),
        ("Customer = Nuts and Bolts and Order = 3", "`Bolts and Order`"),
        ("Status = opne", "column `Status`: \"opne\" is not a Status (open, begun or done): did you mean `open`?"),
        ("Product = Frme", "column `Product`: there is no class `Frme`: did you mean `Frame`?"),
        ("Product = Press", "column `Product`: "),
        ("For = Pres", "column `For`: there is no object `Pres`: did you mean `Press`?"),
        ("Due < soon", "column `Due`: \"soon\" is not a Time"),
        ("Order = 1.5", "column `Order`: \"1.5\" is not an Int"),
        ("Scrap > 0.9", "column `Scrap`: \"0.9\" is not a Share"),
        ("Rush = yes", "column `Rush`: \"yes\" is not a Bool"),
        ("Product < Frame", "column \"Product\" holds Class<MU>, which isn't more or less than another"),
        ("Order contains 3", "column \"Order\" holds Int, and only a String contains a text"),
        ("Steps = 1s", "column \"Steps\" holds List<Time>"),
        ("Status is open", "a comparison comes after `Status`"),
        ("Due is not empty", "a comparison comes after `Due`"),
        ("Due is not empty and Order = 3", "a comparison comes after `Due`"),
        ("Status", "a comparison comes after `Status`"),
        ("Status open", "`Status open` has no comparison"),
        ("Customer =", "`Customer` is compared with nothing: an empty cell is found by `is empty`"),
        ("Customer = ''", "`Customer` is compared with nothing"),
        ("Customer = and Order = 3", "`Customer` is compared with nothing"),
        ("Customer == Miller", "`= Miller` begins with a second comparison"),
        ("Customer = Miller && Order = 7", "joined by `and` and `or`, not `&&`"),
        ("Customer = 'Miller", "no quote closes the one before `Miller`"),
        ("Customer = 'Miller' Order = 7", "`Order` follows the value \"Miller\""),
        ("(Order = 7 or Order = 3) and Rush = true", "a condition has no brackets"),
        ("Due is empty Order = 3", "`Order` follows `is empty`"),
        ("Order = 7 and", "no comparison follows `and`"),
        ("#12 = 3", "there is no column `#12`: it has 11"),
    ] {
        let why = found("Orders", condition).expect_err(condition);
        assert!(why.contains(says), "{condition}: {why}");
    }
}

/// The places, counted from 1, that sorting by these gives.
fn sorted(table: &str, by: &[&str]) -> Result<Vec<usize>, String> {
    let model = model(&shop());
    let table = model.open_table(table).unwrap();
    model.rows_in_order(&table, by).map(|rows| rows.into_iter().map(|row| row + 1).collect())
}

#[test]
fn rows_are_put_in_order_by_one_or_more_columns() {
    for (by, rows) in [
        (vec!["Order"], vec![4, 2, 3, 1]),
        (vec!["Order descending"], vec![1, 3, 2, 4]),
        (vec!["Order Ascending"], vec![4, 2, 3, 1]),
        // An empty cell comes last either way.
        (vec!["Due"], vec![1, 3, 2, 4]),
        (vec!["Due descending"], vec![2, 3, 1, 4]),
        (vec!["Status"], vec![2, 3, 4, 1]),
        (vec!["Status", "Due"], vec![3, 2, 4, 1]),
        (vec!["#2", "#3 descending"], vec![2, 3, 4, 1]),
        (vec!["Product"], vec![3, 2, 1, 4]),
        (vec!["For"], vec![2, 1, 4, 3]),
        (vec!["Customer"], vec![1, 3, 2, 4]),
        (vec!["Scrap descending"], vec![4, 1, 2, 3]),
    ] {
        assert_eq!(sorted("Orders", &by), Ok(rows), "{by:?}");
    }
    assert_eq!(sorted("Odd", &["Load descending"]), Ok(vec![2, 1]), "a heading that ends so is the column");
    assert_eq!(sorted("Odd", &["Load descending descending"]), Ok(vec![1, 2]));
    for (by, rows) in [(vec![], vec![4, 1, 3, 2]), (vec!["ascending"], vec![4, 1, 3, 2]), (vec!["descending"], vec![3, 1, 4, 2])] {
        assert_eq!(sorted("Pauses", &by), Ok(rows), "{by:?}");
    }
    for (table, by, says) in [
        ("Orders", vec![], "there is no column to sort by"),
        ("Orders", vec!["Deu"], "there is no column `Deu`: did you mean `Due`?"),
        ("Orders", vec!["Due", "Due descending"], "column `Due` is named twice"),
        ("Orders", vec!["Steps"], "which has no order"),
        ("Pauses", vec!["Time"], "sorted by `ascending` or `descending`, not `Time`"),
    ] {
        let why = sorted(table, &by).unwrap_err();
        assert!(why.contains(says), "{by:?}: {why}");
    }
}

#[test]
fn a_file_with_problems_is_searched_as_far_as_its_cells_are_read() {
    let mut file = shop();
    let rows = &mut file["instances"][0]["attributes"]["rows"];
    rows[1][4] = json!("Gone");
    rows[2][2] = json!("soon");
    let (model, problems) = load_with_libraries_what_can_be_read(&file.to_string(), &LibraryPlaces::new(std::path::Path::new(".")));
    assert_eq!(problems.len(), 2, "{problems:#?}");
    let table = model.open_table("Orders").unwrap();
    assert_eq!(model.rows_where(&table, "For = Gone"), Ok(vec![1]), "a name of nothing is what a cell holds");
    assert_eq!(model.rows_where(&table, "Order = 5"), Ok(vec![2]), "another column doesn't matter");
    let why = model.rows_where(&table, "Due is empty").unwrap_err();
    assert!(why.starts_with("row 3, column `Due`: \"soon\" is not a Time"), "{why}");
}

/// Conditions of any shape on a table of any values, against a plain loop over the cells.
#[test]
fn a_condition_finds_what_a_plain_loop_does() {
    const WORDS: [&str; 3] = ["open", "begun", "done"];
    const TEXTS: [&str; 5] = ["Miller", "miller", "Nuts and bolts", "it's", "a \"b\" or = c"];
    let mut random = StdRng::seed_from_u64(447);
    let mut file = shop();
    let any = |random: &mut StdRng, column: usize| match column {
        0 => json!(random.random_range(0..6)),
        1 => json!(WORDS[random.random_range(0..3)]),
        2 => json!(random.random_range(0..6)),
        _ => json!(TEXTS[random.random_range(0..5)]),
    };
    let headings = ["Order", "Status", "Due", "Customer"];
    let rows: Vec<Vec<Value>> = (0..150).map(|row| (0..4).map(|column| match (column, random.random_range(0..5)) { (0, _) => json!(row % 6), (_, 0) => Value::Null, _ => any(&mut random, column) }).collect()).collect();
    file["instances"][0]["attributes"] = json!({ "row_index": "none", "rows": rows, "columns": [{ "name": "Order", "type": "Int" }, { "name": "Status", "type": "Status" }, { "name": "Due", "type": "Time" }, { "name": "Customer", "type": "String" }] });
    let model = model(&file);
    let table = model.open_table("Orders").unwrap();
    for _ in 0..3_000 {
        let (mut groups, mut text) = (vec![Vec::new()], String::new());
        for at in 0..random.random_range(1..6) {
            if at > 0 {
                let or = random.random();
                text += if or { " or " } else { " and " };
                if or {
                    groups.push(Vec::new());
                }
            }
            let column = random.random_range(0..4);
            let with = any(&mut random, column);
            let sign = if random.random_range(0..6) == 0 { "is empty" } else { ["=", "!=", "<", "<=", ">", ">="][random.random_range(0..if column == 3 { 2 } else { 6 })] };
            text += &format!("{} {sign}", headings[column]);
            if sign != "is empty" {
                let written = with.as_str().map_or_else(|| with.to_string(), |text| format!("'{}'", text.replace('\'', "''")));
                text += &format!(" {written}");
            }
            groups.last_mut().unwrap().push((column, sign, with));
        }
        let holds = |row: &Vec<Value>, (column, sign, with): &(usize, &str, Value)| {
            let cell = &row[*column];
            if cell.is_null() || *sign == "is empty" {
                return cell.is_null() && *sign == "is empty";
            }
            let place = |value: &Value| value.as_f64().or_else(|| WORDS.iter().position(|word| value == word).map(|at| at as f64));
            match *sign {
                "=" => cell == with,
                "!=" => cell != with,
                "<" => place(cell) < place(with),
                "<=" => place(cell) <= place(with),
                ">" => place(cell) > place(with),
                _ => place(cell) >= place(with),
            }
        };
        let expected: Vec<usize> = (0..rows.len()).filter(|&row| groups.iter().any(|group| group.iter().all(|test| holds(&rows[row], test)))).collect();
        assert_eq!(model.rows_where(&table, &text), Ok(expected), "{text}");
    }
}

/// How long a search and a sort of 100,000 rows take: `cargo test --release -p crabsim-model --test
/// find -- --ignored --nocapture`.
#[test]
#[ignore = "measures, in release"]
fn how_long_a_long_table_takes() {
    let mut random = StdRng::seed_from_u64(447);
    let mut file = shop();
    let rows: Vec<Value> = (0..100_000).map(|row| json!([row, (["open", "begun", "done"][random.random_range(0..3)]), random.random_range(0..1_000_000), format!("Customer {}", random.random_range(0..50_000))])).collect();
    file["instances"][0]["attributes"] = json!({ "rows": rows, "columns": [{ "name": "Order", "type": "Int" }, { "name": "Status", "type": "Status" }, { "name": "Due", "type": "Time" }, { "name": "Customer", "type": "String" }] });
    let model = model(&file);
    let table: OpenTable = model.open_table("Orders").unwrap();
    assert!(matches!(table.rows[0], Some(OwnValue::List(_))));
    let best = |work: &dyn Fn() -> usize| (0..5).map(|_| { let from = std::time::Instant::now(); (work(), from.elapsed()) }).min_by_key(|(_, took)| *took).unwrap();
    for condition in ["Order = 99999", "Status = open and Due < 8:00:00", "Customer = Customer 77", "Customer contains 77"] {
        let (count, took) = best(&|| model.rows_where(&table, condition).unwrap().len());
        println!("{condition}: {count} rows, {took:?}");
    }
    for by in ["Due", "Status descending", "Customer"] {
        let (_, took) = best(&|| model.rows_in_order(&table, &[by]).unwrap().len());
        println!("by {by}: {took:?}");
    }
}
