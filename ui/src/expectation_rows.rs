//! Drawing expectations (ADR 0045): the columns a scenario's table and a request's drafts share,
//! and the fields a row turns into, or its text. What a row says and what fields offer and write is
//! worked out in `crabsim_ui::expecting`.

use crate::pick_field::{pick_in_a_row, PickField};
use crate::{c32, focus_if_wanted, line_code, pal, prose_in, want_focus};
use bevy_egui::egui;
use crabsim::figures::{ScopeKind, Unit};
use crabsim_model::{Model, Type};
use crabsim_ui::expecting::{self, Fields, Said, Unready};
use crabsim_ui::pick::Entries;
use crabsim_ui::status::LineChecks;
use std::sync::Arc;

/// The height of a field, as high as the list beside it.
const HEIGHT: f32 = 26.0;

/// The widths of the columns: object or class, figure, expected, and the one after them, what was
/// found or what the line says now. The verdict and the rest follow as wide as they are.
#[derive(Clone, Copy)]
pub struct Columns {
    pub subject: f32,
    pub figure: f32,
    pub expected: f32,
    pub after: f32,
    /// In a tab too narrow for them beside each other, what is expected goes on a second line,
    /// this far in, and the columns' names are left out.
    pub second_line: Option<f32>,
}

impl Columns {
    /// For a table this wide, with `before` them for a triangle and `beside` for what stands after.
    pub fn of(available: f32, before: f32, beside: f32) -> Columns {
        let rest = (available - before - beside).clamp(150.0, 900.0);
        if rest < 330.0 {
            let half = (available - before).max(150.0) / 2.0 - 4.0;
            return Columns { subject: half, figure: half, expected: rest * 0.58, after: rest * 0.42, second_line: Some(before) };
        }
        Columns { subject: rest * 0.27, figure: rest * 0.28, expected: rest * 0.27, after: rest * 0.18, second_line: None }
    }

    /// A row of them, which its second line wraps to.
    pub fn row<R>(&self, ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        if self.second_line.is_some() { ui.horizontal_wrapped(add).inner } else { ui.horizontal(add).inner }
    }

    /// Goes to the second line, where there is one.
    fn wrap(&self, row: &mut egui::Ui) {
        if let Some(indent) = self.second_line {
            row.end_row();
            row.add_space(indent);
        }
    }
}

/// A column's cell: as wide as the column, its text cut short with an ellipsis where it is longer.
pub fn cell<R>(row: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let gap = row.spacing().item_spacing.x;
    row.allocate_ui_with_layout(egui::vec2(width - gap, row.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |inside| {
        inside.set_min_width(width - gap);
        inside.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        add(inside)
    })
    .inner
}

/// The columns' names over them.
pub fn heads(row: &mut egui::Ui, columns: Columns, after: &str) {
    for (words, width) in [("Object or class", columns.subject), ("Figure", columns.figure), ("Expected", columns.expected), (after, columns.after)] {
        cell(row, width, |inside| inside.weak(words));
    }
}

/// The first three columns of a line. Gives the object whose name was clicked.
pub fn said_cells(row: &mut egui::Ui, text: &str, columns: Columns, names: &[String]) -> Option<String> {
    let mut clicked = None;
    match Said::of(text) {
        Said::Columns { subject, named, figure, own, expected } => {
            cell(row, columns.subject, |inside| {
                let shown = expecting::shown(&subject);
                match named.filter(|name| names.contains(name)) {
                    Some(name) => {
                        if inside.link(shown).on_hover_text(format!("Select {name} on the canvas")).clicked() {
                            clicked = Some(name);
                        }
                    }
                    None => drop(inside.label(shown).on_hover_text(about(&subject))),
                }
            });
            cell(row, columns.figure, |inside| inside.label(expecting::measured(figure, &own)).on_hover_text(expecting::measured_meaning(figure, &own)));
            columns.wrap(row);
            cell(row, columns.expected, |inside| inside.label(egui::RichText::new(&expected).strong()).on_hover_text(text));
        }
        Said::Text(text) => {
            let width = columns.subject + columns.figure + if columns.second_line.is_none() { columns.expected } else { 0.0 };
            cell(row, width, |inside| {
                inside.style_mut().wrap_mode = None;
                clicked = line_code(inside, &text, names);
            });
            columns.wrap(row);
            if columns.second_line.is_some() {
                cell(row, columns.expected, |_| ());
            }
        }
    }
    clicked
}

/// What a line about no single object is about, for a hover.
fn about(subject: &str) -> String {
    if subject == expecting::MODEL {
        "The model as a whole: every Drain together".to_string()
    } else if let Some(class) = subject.strip_prefix("every ") {
        format!("Each object of the class {class} has to meet it")
    } else if let Some(class) = subject.strip_prefix("mean ") {
        format!("The mean of the objects of the class {class} has to meet it")
    } else {
        format!("The MU class {subject}")
    }
}

/// A line being written: its text, and the fields that write it, none while it is written as text.
pub struct Writing<'a> {
    pub text: &'a mut String,
    pub fields: &'a mut Option<Fields>,
    /// What its first field offers.
    pub subjects: Entries,
    /// Whether what it is about is settled, as in an object's window: it isn't asked for then.
    pub settled: bool,
}

/// What came of drawing a line's fields.
pub struct Written {
    /// Whether it can be saved, or why not yet.
    pub ready: Result<(), String>,
    /// Why not is said under the fields already.
    pub said: bool,
    /// Enter was pressed in a field that is typed in.
    pub entered: bool,
}

/// Where what an expectation says is entered: fields that write its line, or the line itself as
/// text, checked as it is typed. `wanted` gives its first field the keyboard, and whatever is chosen
/// in it gives it to the next one: with none, what is typed would go to the canvas as commands.
pub fn writing(ui: &mut egui::Ui, salt: &str, line: &mut Writing, model: &Model, hash: Option<&str>, checks: &mut LineChecks, wanted: bool) -> Written {
    let mut entered = false;
    let mut said = None;
    let as_text_key = format!("{salt} text");
    if let Some(fields) = line.fields {
        fields.settle(model);
        let mut as_text = false;
        ui.horizontal_wrapped(|row| {
            entered = fields_row(row, salt, fields, line.settled, &line.subjects, model, wanted);
            row.add_space(6.0);
            as_text = row.small_button("Edit as text").on_hover_text("Write the line itself, as the model file has it").clicked();
        });
        let written = fields.line();
        *line.text = written.clone().unwrap_or_default();
        said = written.err();
        if as_text {
            *line.fields = None;
            want_focus(ui.ctx(), &as_text_key);
        }
    } else {
        if wanted {
            want_focus(ui.ctx(), &as_text_key);
        }
        let field = ui.add(egui::TextEdit::singleline(line.text).id_salt((salt, "text")).font(egui::TextStyle::Monospace).hint_text("such as Press.working_share since start >= 60%").desired_width(f32::INFINITY));
        focus_if_wanted(ui, &field, &as_text_key);
        entered = enter(ui, &field);
        // An empty line has fields too, all of them empty.
        let fields = if line.text.trim().is_empty() { Ok(Fields::default()) } else { Fields::of(line.text) };
        let why_not = fields.as_ref().err().cloned().unwrap_or_default();
        let back = ui.add_enabled(fields.is_ok(), egui::Button::new("Edit in fields").small()).on_hover_text("Choose it from lists instead").on_disabled_hover_ui(|hover| drop(prose_in(hover, &why_not, hover.visuals().text_color())));
        if back.clicked()
            && let Ok(fields) = fields
        {
            want_next(ui.ctx(), salt, &fields);
            *line.fields = Some(fields);
        }
    }
    let red = c32(pal().problem);
    let missing = matches!(said, Some(Unready::Missing(_))) || (said.is_none() && line.text.trim().is_empty());
    let ready = match said {
        Some(Unready::Missing(what)) => Err(what.to_string()),
        Some(Unready::Wrong(why)) => {
            prose_in(ui, &why, red);
            Err(why)
        }
        None if line.text.trim().is_empty() => Err("Write what the model must do first".to_string()),
        None => checks.check(line.text, model, hash).inspect_err(|why| drop(prose_in(ui, why, red))),
    };
    Written { said: ready.is_err() && !missing, ready, entered }
}

/// What the greyed Add or Save beside it waits for, at the row's end, where nothing moves as it
/// comes and goes.
pub fn says_why_not(row: &mut egui::Ui, why_not: &str) {
    row.add(egui::Label::new(egui::RichText::new(why_not).weak()).wrap());
}

/// What `want_focus` calls the fields of a line.
fn key(salt: &str, field: &str) -> String {
    format!("{salt} {field}")
}

/// Gives the keyboard to the field that comes next: the first one still to be chosen, or in a line
/// that has them all its value, which is what changes most.
pub fn want_next(ctx: &egui::Context, salt: &str, fields: &Fields) {
    let next = if fields.subject.is_empty() { "subject" } else if fields.figure.is_none() { "figure" } else { "value" };
    want_focus(ctx, &key(salt, next));
}

fn enter(ui: &egui::Ui, field: &egui::Response) -> bool {
    field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
}

/// The fields in a row, each on the next line where there is no room. Gives whether Enter was
/// pressed in one that is typed in.
fn fields_row(row: &mut egui::Ui, salt: &str, fields: &mut Fields, settled: bool, subjects: &Entries, model: &Model, wanted: bool) -> bool {
    let mut entered = false;
    let (first, second, value, last) = (key(salt, "subject"), key(salt, "figure"), key(salt, "value"), key(salt, "last"));
    if wanted {
        want_next(row.ctx(), salt, fields);
    }
    if !settled {
        let shown = expecting::shown(&fields.subject);
        let field = PickField { value: &fields.subject, shown: &shown, hint: "Object or class", hover: "What it is about: an object, a class, or the model as a whole. Type to narrow the list", width: 200.0, height: HEIGHT, focus: Some(&first) };
        let picked = pick_in_a_row(row, (salt, "subject"), &field, || subjects.clone());
        if let Some(subject) = picked.value {
            fields.choose_subject(subject, model);
        }
        if picked.done {
            want_next(row.ctx(), salt, fields);
        }
    }
    let name = fields.name().unwrap_or_default().to_string();
    let own = fields.own.as_ref().map(|own| own.name.clone());
    let meaning = fields.figure.map_or_else(|| "What is measured. Type to narrow the list".to_string(), |figure| expecting::measured_meaning(figure, &own));
    let field = PickField { value: &name, shown: &name, hint: "Figure", hover: &meaning, width: 220.0, height: HEIGHT, focus: Some(&second) };
    let offered = || Arc::new(expecting::offered(&fields.subject, model));
    // Given its size, so that it goes to the next line where there is no room for it.
    let picked = row
        .allocate_ui(egui::vec2(field.width, field.height), |inside| {
            if fields.subject.is_empty() {
                inside.disable();
            }
            pick_in_a_row(inside, (salt, "figure"), &field, offered)
        })
        .inner;
    if let Some(name) = picked.value {
        fields.choose(&name, model);
    }
    if picked.done {
        want_next(row.ctx(), salt, fields);
    }
    egui::ComboBox::from_id_salt((salt, "comparison")).width(96.0).selected_text(expecting::in_words(fields.comparison)).show_ui(row, |menu| {
        for &comparison in fields.comparisons() {
            let why_not = fields.why_not(comparison);
            let choice = menu.add_enabled(why_not.is_none(), egui::Button::selectable(fields.comparison == comparison, expecting::in_words(comparison)));
            if choice.on_disabled_hover_text(why_not.unwrap_or_default()).clicked() {
                fields.comparison = comparison;
                want_next(menu.ctx(), salt, fields);
            }
        }
    });
    if fields.figure.is_some_and(|figure| figure.unit() == Unit::State) {
        let shown = if fields.value.is_empty() { "Choose a state" } else { &fields.value };
        let menu = egui::ComboBox::from_id_salt((salt, "state")).width(120.0).selected_text(shown.to_string()).show_ui(row, |menu| {
            for state in expecting::states_of(&fields.subject, model) {
                if menu.selectable_label(fields.value == state.name(), state.name()).clicked() {
                    fields.value = state.name().to_string();
                    want_next(menu.ctx(), salt, fields);
                }
            }
        });
        focus_if_wanted(row, &menu.response, &value);
    } else if let Some(kind @ (Type::Bool | Type::Enum(_))) = fields.own_kind().cloned() {
        let words = match &kind {
            Type::Enum(name) => model.enum_words(name).unwrap_or_default(),
            _ => vec!["true".to_string(), "false".to_string()],
        };
        let shown = if fields.value.is_empty() { "Choose a value" } else { &fields.value };
        let menu = egui::ComboBox::from_id_salt((salt, "word")).width(120.0).selected_text(shown.to_string()).show_ui(row, |menu| {
            for word in words {
                if menu.selectable_label(fields.value == word, &word).clicked() {
                    fields.value = word;
                    want_next(menu.ctx(), salt, fields);
                }
            }
        });
        focus_if_wanted(row, &menu.response, &value);
    } else if let Some(Type::Object(of)) = fields.own_kind().cloned() {
        let field = PickField { value: &fields.value, shown: &fields.value, hint: "Object", hover: "The object it is, or none. Type to narrow the list", width: 160.0, height: HEIGHT, focus: Some(&value) };
        let picked = pick_in_a_row(row, (salt, "object"), &field, || Arc::new(expecting::objects_of(of.as_deref(), model)));
        if let Some(object) = picked.value {
            fields.value = object;
        }
        if picked.done {
            want_next(row.ctx(), salt, fields);
        }
    } else {
        // Not an example: a grey "60" reads as a value that is set already.
        entered |= typed(row, &value, &mut fields.value, "Value", 74.0, "The value it is compared with. A number alone has the unit beside the field");
        let unit = fields.unit_beside();
        if !unit.is_empty() {
            row.weak(unit);
        }
    }
    if fields.takes_tolerance() {
        row.weak("±");
        entered |= typed(row, &key(salt, "tolerance"), &mut fields.tolerance, "none", 48.0, "How far off it may be, either way. Empty means exactly this value");
        let unit = fields.tolerance_beside();
        if !unit.is_empty() {
            row.weak(unit);
        }
    }
    if let Some(figure) = fields.figure {
        let overs = expecting::overs(&fields.subject, figure, model);
        if overs.len() > 1 {
            // A menu doesn't wrap by itself, and would widen the window it is in.
            if row.available_size_before_wrap().x < 165.0 {
                row.end_row();
            }
            egui::ComboBox::from_id_salt((salt, "over")).width(140.0).selected_text(expecting::over_in_words(fields.over)).show_ui(row, |menu| {
                for over in overs {
                    let why_not = fields.why_not_over(over);
                    let words = if over == ScopeKind::Last { "in the last \u{2026}" } else { expecting::over_in_words(over) };
                    let choice = menu.add_enabled(why_not.is_none(), egui::Button::selectable(fields.over == over, words));
                    if choice.on_disabled_hover_text(why_not.unwrap_or_default()).clicked() {
                        fields.over = over;
                        if over == ScopeKind::Last { want_focus(menu.ctx(), &last) } else { want_next(menu.ctx(), salt, fields) }
                    }
                }
            });
        } else if fields.over != ScopeKind::SinceStart {
            row.weak(expecting::over_in_words(fields.over));
        }
        if fields.over == ScopeKind::Last {
            entered |= typed(row, &last, &mut fields.last, "How long", 74.0, "How long before the run's end it begins, such as 8h or 1d");
        }
    }
    entered
}

/// A short text field of the row, which `want_focus` calls `name`. Gives whether Enter was pressed
/// in it.
fn typed(row: &mut egui::Ui, name: &str, text: &mut String, hint: &str, width: f32, hover: &str) -> bool {
    let field = row.add(egui::TextEdit::singleline(text).id_salt(name).hint_text(hint).desired_width(width).min_size(egui::vec2(0.0, HEIGHT)).vertical_align(egui::Align::Center));
    let entered = enter(row, &field);
    focus_if_wanted(row, &field, name);
    field.on_hover_text(hover);
    entered
}
