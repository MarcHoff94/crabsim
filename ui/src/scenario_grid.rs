//! Drawing a scenario's changed values as one table (ADR 0044, spec issue 403, T17), in its block of
//! What the model must do: a line for each object or class, a column for each attribute changed, only
//! the lines in view. What a cell shows, what is typed in one and which rows of the file come of it
//! are worked out in `crabsim_ui::scenario_table`.

use crate::pick_field::{self, pick_in_a_row, OpenList, PickField};
use crate::table_window::way_out;
use crate::{c32, pal, prose_in, want_focus};
use bevy_egui::egui;
use crabsim_model::Scenario;
use crabsim_ui::pick::{Entry, Picking};
use crabsim_ui::scenario_table::{At, Change, Go, Line, LineOf, Named, Table};
use crabsim_ui::scenarios::{Facts, What};
use crabsim_ui::status::{StatusAction, StatusTab};
use crabsim_ui::tables;
use std::collections::HashMap;

/// How high a line and the headings are.
const ROW: f32 = 24.0;
const HEAD: f32 = 26.0;
/// How wide the names' column and the others are at least and at most, and the one that adds a column.
const NAMES: (f32, f32) = (150.0, 420.0);
const COLUMN: (f32, f32) = (80.0, 300.0);
const ADD: f32 = 90.0;
/// How far in a line stands under its class, and the room its triangle has.
const STEP: f32 = 18.0;
const ARROW: f32 = 18.0;
/// The room of the cross that takes a line or a column out.
const CROSS: f32 = 20.0;
/// How wide the field of a cell is at least, for what it can have to be read in it.
const FIELD: f32 = 150.0;

/// What a table's drawing keeps between frames: how wide its columns are, by their headings.
#[derive(Debug, Clone, Default)]
struct Widths(HashMap<String, f32>);

/// What is done in a table.
enum Did {
    Change(Change),
    Step { redo: bool },
}

/// The grid that had the keyboard last.
fn keyboard_id() -> egui::Id {
    egui::Id::new("scenario grid with the keyboard")
}

/// Whether a scenario's table has the keyboard, so that Delete empties its cells rather than
/// removing what is selected on the canvas.
pub fn has_keyboard(ctx: &egui::Context) -> bool {
    let grid: Option<egui::Id> = ctx.data(|data| data.get_temp(keyboard_id()));
    grid.is_some() && ctx.memory(|memory| memory.focused()) == grid
}

fn line_field(scenario: &str) -> String {
    format!("scenario line {scenario}")
}

fn column_field(scenario: &str) -> String {
    format!("scenario column {scenario}")
}

/// The objects selected on the canvas that a scenario can change something of.
fn to_take(selected: &[String], state: &StatusTab) -> Vec<Named> {
    selected.iter().filter(|object| state.facts.can_change(object)).cloned().map(Named::Object).collect()
}

/// The buttons that begin a table, or take the objects selected on the canvas into it.
pub fn buttons(row: &mut egui::Ui, scenario: &Scenario, selected: &[String], state: &mut StatusTab) {
    let name = &scenario.name;
    let shown = state.tables.get(name).is_some_and(|table| table.is_shown(scenario)) || !scenario.changes.is_empty();
    if !shown && row.button("Add a value").on_hover_text("Give objects another value in this scenario than in the model, such as a lower availability").clicked() {
        state.tables.entry(name.clone()).or_default().open = true;
        want_focus(row.ctx(), &line_field(name));
    }
    let named = to_take(selected, state);
    let words = if named.len() == 1 { "Use the selected object".to_string() } else { format!("Use the {} selected objects", named.len()) };
    if !named.is_empty() && row.button(words).on_hover_text("Adds a line for each object selected on the canvas. What you type next is for all of them").clicked() {
        let table = state.tables.entry(name.clone()).or_default();
        add_lines(table, &state.facts, named);
    }
}

/// Adds lines. The keyboard goes to the cell of the first of them, or to what is to change where the
/// table has no column yet that they have.
fn add_lines(table: &mut Table, facts: &Facts, named: Vec<Named>) {
    let no_column = !facts.whats(&named).iter().any(|what| table.columns().contains(what));
    table.add_lines(named);
    table.wants_column = no_column;
    table.wants_keyboard = !no_column;
}

/// The table of `scenario`, with what the model says about it and what takes the objects `selected`
/// on the canvas into it.
pub fn table(ui: &mut egui::Ui, scenario: &Scenario, selected: &[String], state: &mut StatusTab) -> Option<StatusAction> {
    let facts = std::mem::take(&mut state.facts);
    let mut table = state.tables.remove(&scenario.name).unwrap_or_default();
    ui.horizontal_wrapped(|row| {
        row.label("Different from the model").on_hover_text("A line for each object or class, a column for each attribute. An object's own line counts over its class's");
        row.colored_label(c32(pal().note), "changed here");
        row.weak("holds anyway");
    });
    let mut did = None;
    if table.follow(scenario, &facts) {
        if std::mem::take(&mut table.wants_column) {
            want_focus(ui.ctx(), &column_field(&scenario.name));
        }
        table.begin_added(&scenario.name, &facts);
        did = grid(ui, &scenario.name, &mut table, &facts);
        under(ui, &scenario.name, &table, &facts);
    } else {
        ui.weak("Working out what it changes");
    }
    state.tables.insert(scenario.name.clone(), table);
    state.facts = facts;
    if !to_take(selected, state).is_empty() {
        ui.horizontal_wrapped(|row| buttons(row, scenario, selected, state));
    }
    did.map(|did| match did {
        Did::Change(change) => StatusAction::ChangeTable { scenario: scenario.name.clone(), change },
        Did::Step { redo } => StatusAction::Step { redo },
    })
}

/// What stands under a table: why the last change wasn't made, and what the model says.
fn under(ui: &mut egui::Ui, scenario: &str, table: &Table, facts: &Facts) {
    if let Some(refused) = &table.refused {
        prose_in(ui, refused, c32(pal().problem));
    }
    let (said, out_of_order) = table.said(scenario, facts);
    for said in said {
        let colour = c32(if said.problem { pal().problem } else { pal().note });
        prose_in(ui, &format!("{}, {}: {}", crabsim_ui::scenario_table::lines_words(&said.lines), said.what.label(), said.words), colour);
    }
    if out_of_order {
        prose_in(ui, "The file changes a class in percent after one of its objects, which the table can't show in lines: the grey values are what holds.", c32(pal().note));
    }
}

fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter().layout_no_wrap(text.to_string(), font, egui::Color32::WHITE).size().x
}

/// The lines and columns with the cell being typed in. Gives what was done, if anything.
fn grid(ui: &mut egui::Ui, scenario: &str, table: &mut Table, facts: &Facts) -> Option<Did> {
    let id = ui.make_persistent_id(("scenario table", scenario));
    let mut widths: Widths = ui.data_mut(|data| data.get_temp(id)).unwrap_or_default();
    let columns: Vec<What> = table.columns().to_vec();
    let labels: Vec<String> = columns.iter().map(What::label).collect();
    for label in &labels {
        if !widths.0.contains_key(label) {
            widths.0.insert(label.clone(), (text_width(ui, label) + CROSS + 14.0).clamp(COLUMN.0, COLUMN.1));
        }
    }
    let names = widths.0.get("").copied().unwrap_or(NAMES.0);
    let wide: Vec<f32> = labels.iter().map(|label| widths.0[label]).collect();
    let lefts: Vec<f32> = wide.iter().scan(names, |left, wide| Some(std::mem::replace(left, *left + wide))).collect();
    let across = names + wide.iter().sum::<f32>();
    let count = table.lines().len();
    // With room for the bar it is scrolled sideways by, which would cover the last line.
    let bar = if across + ADD > ui.available_width() { 12.0 } else { 0.0 };
    let height = HEAD + (count + 1) as f32 * ROW;
    let mut change = None;
    let mut step = None;
    egui::ScrollArea::horizontal().id_salt((id, "sideways")).auto_shrink([false, true]).show(ui, |ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(across + ADD, height + bar), egui::Sense::hover());
        let rect = egui::Rect::from_min_size(rect.min, egui::vec2(across + ADD, height));
        let clip = ui.clip_rect();
        // The headings stay in sight while the lines under them do.
        let head = rect.top().max(clip.top()).min(rect.bottom() - ROW - HEAD);
        let line_y = |line: usize| rect.top() + HEAD + line as f32 * ROW;
        let body = egui::Rect::from_min_max(egui::pos2(rect.left(), rect.top() + HEAD), egui::pos2(rect.left() + across, line_y(count)));
        let response = ui.interact(body.intersect(clip), id, egui::Sense::click_and_drag());
        if table.wants_keyboard && !ui.input(|input| input.pointer.any_down() || input.pointer.any_released()) {
            table.wants_keyboard = false;
            response.request_focus();
            table.go_to_a_value(facts);
            table.follows = true;
        }
        let cell_rect = |line: usize, column: Option<usize>| {
            let (left, wide) = column.map_or((0.0, names), |column| (lefts[column], wide[column]));
            egui::Rect::from_min_size(egui::pos2(rect.left() + left, line_y(line)), egui::vec2(wide, ROW))
        };
        // The line and column at a point.
        let place_at = |at: egui::Pos2| {
            let line = ((at.y - rect.top() - HEAD) / ROW).floor();
            let column = lefts.iter().rposition(|left| at.x >= rect.left() + left);
            (line >= 0.0 && (line as usize) < count && at.y > head + HEAD).then_some((line as usize, column))
        };

        pointer(ui, table, scenario, facts, &columns, &response, &place_at);
        let focused = response.has_focus();
        if focused {
            ui.data_mut(|data| data.insert_temp(keyboard_id(), id));
            if table.typing.is_none() {
                match keys(ui, table, scenario, facts, id) {
                    Some(Did::Change(made)) => change = Some(made),
                    other => step = other,
                }
            }
        }

        // ---- The lines in view ----
        let grid_painter = ui.painter().with_clip_rect(clip);
        let seen = egui::Rect::from_min_max(egui::pos2(clip.left(), head + HEAD), clip.max);
        let painter = ui.painter().with_clip_rect(clip.intersect(seen));
        let line_stroke = egui::Stroke::new(1.0, c32(pal().line));
        let body_font = egui::TextStyle::Body.resolve(ui.style());
        let first = (((seen.top() - rect.top() - HEAD) / ROW).floor().max(0.0)) as usize;
        let mut wanted = names;
        let mut line = first;
        while line < count && line_y(line) < seen.bottom() {
            let Some(of) = table.lines().get(line).cloned() else { break };
            let whole = egui::Rect::from_min_size(egui::pos2(rect.left(), line_y(line)), egui::vec2(across, ROW));
            let chosen = of.named().is_some_and(|named| table.is_chosen(named));
            wanted = wanted.max(name_cell(ui, &painter, table, &of, cell_rect(line, None), (scenario, line), &mut change, facts));
            for (place, what) in columns.iter().enumerate() {
                let cell = cell_rect(line, Some(place));
                painter.vline(cell.left(), cell.y_range(), line_stroke);
                if of.named().is_none() || cell.left() > clip.right() || cell.right() < clip.left() {
                    continue;
                }
                let shows = table.cell(scenario, facts, line, place);
                let inside = painter.with_clip_rect(painter.clip_rect().intersect(cell.shrink2(egui::vec2(3.0, 0.0))));
                if !shows.changed.is_empty() {
                    painter.rect_filled(cell.shrink(1.0), 0.0, c32(pal().note).gamma_multiply(0.13));
                }
                if chosen && table.at.as_ref().is_some_and(|at| at.what.as_ref() == Some(what)) {
                    painter.rect_filled(cell, 0.0, c32(pal().selection).gamma_multiply(if focused || table.typing.is_some() { 0.6 } else { 0.35 }));
                }
                let mut left = cell.left() + 8.0;
                for (words, colour) in [(&shows.changed, pal().note), (&shows.holds, pal().muted)] {
                    if !words.is_empty() {
                        left = inside.text(egui::pos2(left, cell.center().y), egui::Align2::LEFT_CENTER, words, body_font.clone(), c32(colour)).right() + 8.0;
                    }
                }
                if let Some((_, problem)) = &shows.said {
                    let corner = cell.right_top() + egui::vec2(-1.0, 1.0);
                    let mark = vec![corner, corner - egui::vec2(9.0, 0.0), corner + egui::vec2(0.0, 9.0)];
                    painter.add(egui::Shape::convex_polygon(mark, c32(if *problem { pal().problem } else { pal().note }), egui::Stroke::NONE));
                }
                // A cell wider than its column widens it.
                let needs = (left - cell.left() + 2.0).clamp(COLUMN.0, COLUMN.1);
                if needs > widths.0[&labels[place]] + 0.5 {
                    widths.0.insert(labels[place].clone(), needs);
                    ui.ctx().request_repaint();
                }
            }
            painter.hline(whole.x_range(), whole.bottom(), line_stroke);
            line += 1;
        }
        if wanted > names + 0.5 {
            widths.0.insert(String::new(), wanted.min(NAMES.1));
            ui.ctx().request_repaint();
        }

        // ---- The line that adds one ----
        let add = cell_rect(count, None);
        painter.vline(add.right(), add.y_range(), line_stroke);
        let field = PickField { value: "", shown: "", hint: "+ object or class", hover: "What the scenario changes. Type to narrow the list", width: names - 8.0, height: ROW - 2.0, focus: Some(&line_field(scenario)) };
        let picked = placed(ui, add, |ui| pick_in_a_row(ui, (id, "add a line"), &field, || facts.offered()));
        if let Some(entry) = picked.value {
            add_lines(table, facts, vec![Facts::named(&entry)]);
        }

        // ---- The headings, over the lines ----
        let heading = egui::Rect::from_min_size(egui::pos2(rect.left(), head), egui::vec2(across + ADD, HEAD));
        grid_painter.rect_filled(heading, 0.0, c32(pal().raised));
        grid_painter.hline(heading.x_range(), heading.bottom(), egui::Stroke::new(1.0, c32(pal().outline)));
        let head_text = |at: egui::Rect, words: &str| {
            let its = grid_painter.with_clip_rect(grid_painter.clip_rect().intersect(at));
            its.text(egui::pos2(at.left() + 8.0, at.center().y), egui::Align2::LEFT_CENTER, words, body_font.clone(), c32(pal().text));
        };
        head_text(egui::Rect::from_min_size(heading.min, egui::vec2(names, HEAD)), "Object or class");
        for (place, what) in columns.iter().enumerate() {
            let at = egui::Rect::from_min_size(egui::pos2(rect.left() + lefts[place], head), egui::vec2(wide[place], HEAD));
            grid_painter.vline(at.left(), at.y_range(), line_stroke);
            head_text(at.with_max_x(at.right() - CROSS), &labels[place]);
            let kind = what.attribute.value_type().map(|kind| format!(": {kind}")).unwrap_or_default();
            ui.interact(at.intersect(clip), id.with(("heading", place)), egui::Sense::hover()).on_hover_text(format!("{}{kind}", labels[place]));
            if cross(ui, &grid_painter, at, id.with(("take a column", place)), "Take this column out, with all that is changed in it. Undo brings it back") {
                change = table.take_column(scenario, facts, what);
            }
        }
        let at = egui::Rect::from_min_size(egui::pos2(rect.left() + across, head), egui::vec2(ADD, HEAD));
        grid_painter.vline(at.left(), at.y_range(), line_stroke);
        let field = PickField { value: "", shown: "", hint: "+ value", hover: "Another attribute to change. Type to narrow the list", width: ADD - 8.0, height: HEAD - 2.0, focus: Some(&column_field(scenario)) };
        let picked = placed(ui, at, |ui| pick_in_a_row(ui, (id, "add a column"), &field, || table.columns_to_add(facts)));
        if let Some(what) = picked.value.and_then(|label| table.column_called(facts, &label)) {
            table.add_column(what.clone());
            if count == 0 {
                want_focus(ui.ctx(), &line_field(scenario));
            } else {
                table.begins = Some(what);
            }
            ui.ctx().request_repaint();
        }
        let frame = egui::Rect::from_min_max(egui::pos2(rect.left(), head), egui::pos2(rect.left() + across, rect.bottom()));
        grid_painter.rect_stroke(frame, 0.0, egui::Stroke::new(1.0, c32(pal().line)), egui::StrokeKind::Inside);

        // ---- The keyboard's cell, and the field in it ----
        if let Some((line, column)) = place_of(table, &columns) {
            let cell = cell_rect(line, column);
            let colour = if focused || table.typing.is_some() { pal().accent } else { pal().outline };
            painter.rect_stroke(cell, 0.0, egui::Stroke::new(1.5, c32(colour)), egui::StrokeKind::Inside);
            if std::mem::take(&mut table.follows) {
                ui.scroll_to_rect(egui::Rect::from_min_max(cell.min - egui::vec2(0.0, HEAD), cell.max), None);
            }
            if table.typing.is_some()
                && let Some(typed) = cell_field(ui, table, scenario, facts, cell, id)
            {
                change = Some(typed);
            }
        }
    });
    ui.data_mut(|data| data.insert_temp(id, widths));
    change.map(Did::Change).or(step)
}

/// The keyboard's cell, by its line and column.
fn place_of(table: &Table, columns: &[What]) -> Option<(usize, Option<usize>)> {
    let At { line, what } = table.at.as_ref()?;
    let line = table.place(line)?;
    match what {
        Some(what) => Some((line, Some(columns.iter().position(|known| known == what)?))),
        None => Some((line, None)),
    }
}

/// Draws a widget in a cell of the grid.
fn placed<R>(ui: &mut egui::Ui, cell: egui::Rect, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.scope_builder(egui::UiBuilder::new().max_rect(cell.shrink2(egui::vec2(3.0, 1.0))), draw).inner
}

/// The cross at the right end of a line's name or a heading. Gives whether it was clicked.
fn cross(ui: &egui::Ui, painter: &egui::Painter, cell: egui::Rect, id: egui::Id, hover: &str) -> bool {
    let at = cell.with_min_x(cell.right() - CROSS);
    // Not to be reached by Tab: Delete does the same.
    let response = ui.interact(at.intersect(painter.clip_rect()), id, egui::Sense::CLICK).on_hover_text(hover);
    let colour = if response.hovered() { pal().text } else { pal().muted };
    painter.text(at.center(), egui::Align2::CENTER_CENTER, "\u{d7}", egui::TextStyle::Body.resolve(ui.style()), c32(colour));
    response.clicked()
}

/// A line's name, with its triangle, how many objects it stands for and the cross that takes it out.
/// Gives how wide it would like to be.
#[allow(clippy::too_many_arguments)]
fn name_cell(ui: &egui::Ui, painter: &egui::Painter, table: &mut Table, line: &Line, cell: egui::Rect, (scenario, place): (&str, usize), change: &mut Option<Change>, facts: &Facts) -> f32 {
    let id = ui.id().with(("scenario line", scenario, place));
    let font = egui::TextStyle::Body.resolve(ui.style());
    let left = cell.left() + 6.0 + line.depth as f32 * STEP;
    let inside = painter.with_clip_rect(painter.clip_rect().intersect(cell));
    let text = |at: f32, words: &str, colour: crabsim_ui::theme::Rgb| inside.text(egui::pos2(at, cell.center().y), egui::Align2::LEFT_CENTER, words, font.clone(), c32(colour)).right();
    let (of, words) = match &line.of {
        LineOf::Named(named) => {
            if let Some(open) = line.open {
                let arrow = egui::Rect::from_min_size(egui::pos2(left - 4.0, cell.top()), egui::vec2(ARROW + 2.0, ROW));
                let response = ui.interact(arrow.intersect(painter.clip_rect()), id.with("fold"), egui::Sense::CLICK).on_hover_text("Shows or hides the objects of this class");
                text(left, if open { "\u{25be}" } else { "\u{25b8}" }, if response.hovered() { pal().text } else { pal().muted });
                if response.clicked() {
                    table.fold(named);
                }
            }
            let mut right = text(left + ARROW, named.text(), if line.missing { pal().problem } else { pal().text });
            if let Some(count) = line.count.filter(|_| !line.missing) {
                right = text(right + 6.0, &count.to_string(), pal().muted);
            }
            if line.missing {
                right = text(right + 6.0, "not in the model", pal().muted);
            }
            if line.own {
                let room = cell.with_min_x(right.min(cell.right() - CROSS));
                if cross(ui, &inside, room, id.with("take"), "Take this line out, with all it changes. Undo brings it back") {
                    *change = table.take_line(scenario, facts, named);
                }
            }
            return right - cell.left() + CROSS + 6.0;
        }
        LineOf::Others { of, count } => (of, format!("{count} more, as {}", of.text())),
        LineOf::Fewer(of) => (of, "Only those that differ".to_string()),
    };
    let every = matches!(line.of, LineOf::Others { .. });
    let response = ui.interact(cell.intersect(painter.clip_rect()), id.with("others"), egui::Sense::CLICK).on_hover_text(if every { "Shows every object, each with what holds for it" } else { "Hides the objects that are as their class" });
    let right = text(left + ARROW, &words, if response.hovered() { pal().accent } else { pal().muted });
    if response.clicked() {
        table.show_all(&of.clone(), every);
    }
    right - cell.left() + 8.0
}

/// Choosing cells by the pointer, and opening one by a double click.
fn pointer(ui: &egui::Ui, table: &mut Table, scenario: &str, facts: &Facts, columns: &[What], response: &egui::Response, place_at: &dyn Fn(egui::Pos2) -> Option<(usize, Option<usize>)>) {
    let Some(at) = response.interact_pointer_pos().or_else(|| response.hover_pos()) else { return };
    let Some((line, column)) = place_at(at) else { return };
    let Some(named) = table.lines().get(line).and_then(Line::named).cloned() else { return };
    let what = column.map(|column| columns[column].clone());
    let (pressed, held) = ui.input(|input| (input.pointer.primary_pressed(), input.modifiers));
    if pressed && (response.is_pointer_button_down_on() || response.clicked()) && table.typing.is_none() {
        response.request_focus();
        table.go_to(named, what, held.command, held.shift);
    } else if response.dragged_by(egui::PointerButton::Primary) && table.at.as_ref().is_some_and(|at| at.line != named) {
        let what = table.at.as_ref().and_then(|at| at.what.clone());
        table.go_to(named, what, false, true);
    } else if response.double_clicked() && !held.any() {
        match &what {
            Some(_) => table.begin(scenario, facts, false),
            None => table.fold(&named),
        }
    } else if response.hovered()
        && table.typing.is_none()
        && let Some(column) = column
    {
        let shows = table.cell(scenario, facts, line, column);
        let words = match (&shows.said, &shows.shut) {
            (Some((said, _)), _) => said.clone(),
            (None, Some(shut)) => shut.clone(),
            _ if shows.in_model.is_empty() => return,
            _ => format!("{} in the model", crabsim_ui::status::capitalised(&shows.in_model)),
        };
        response.clone().on_hover_text_at_pointer(words);
    }
}

/// What the keyboard does in a table that has it. Tab goes on to the next control.
fn keys(ui: &egui::Ui, table: &mut Table, scenario: &str, facts: &Facts, id: egui::Id) -> Option<Did> {
    let filter = egui::EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: false };
    ui.memory_mut(|memory| memory.set_focus_lock_filter(id, filter));
    for event in ui.input(|input| input.events.clone()) {
        match event {
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let go = match key {
                    egui::Key::ArrowUp if modifiers.command => Some(Go::Top),
                    egui::Key::ArrowDown if modifiers.command => Some(Go::Bottom),
                    egui::Key::Home => Some(Go::Top),
                    egui::Key::End => Some(Go::Bottom),
                    egui::Key::ArrowUp => Some(Go::Up),
                    egui::Key::ArrowDown => Some(Go::Down),
                    egui::Key::ArrowLeft => Some(Go::Left),
                    egui::Key::ArrowRight => Some(Go::Right),
                    _ => None,
                };
                if let Some(go) = go {
                    table.go(go, modifiers.shift);
                    table.follows = true;
                    continue;
                }
                let names = table.at.as_ref().filter(|at| at.what.is_none()).map(|at| at.line.clone());
                match (key, names) {
                    (egui::Key::Enter | egui::Key::Space, Some(named)) => {
                        table.fold(&named);
                        return None;
                    }
                    (egui::Key::Enter | egui::Key::F2, None) => {
                        table.begin(scenario, facts, false);
                        table.follows = true;
                        return None;
                    }
                    (egui::Key::Delete | egui::Key::Backspace, _) => return table.clear(scenario, facts).map(Did::Change),
                    (egui::Key::Z, _) if modifiers.command => return Some(Did::Step { redo: modifiers.shift }),
                    (egui::Key::Y | egui::Key::R, _) if modifiers.command => return Some(Did::Step { redo: true }),
                    _ => {}
                }
            }
            egui::Event::Text(text) if !text.trim().is_empty() => {
                table.begin(scenario, facts, true);
                table.follows = true;
                return None;
            }
            _ => {}
        }
    }
    None
}

/// The field over the cell being typed in, with the list of what else it can have, and what comes of
/// leaving it.
fn cell_field(ui: &mut egui::Ui, table: &mut Table, scenario: &str, facts: &Facts, cell: egui::Rect, grid: egui::Id) -> Option<Change> {
    let several = table.chosen().len();
    let hint = table.at.as_ref().and_then(|at| at.what.as_ref()).map(What::hint).unwrap_or_default();
    let typing = table.typing.as_mut()?;
    // The key that began it isn't one for the field.
    if std::mem::take(&mut typing.waits) {
        ui.ctx().request_repaint();
        return None;
    }
    let id = grid.with("cell");
    let open_id = id.with("open");
    let first = !std::mem::replace(&mut typing.has_keyboard, true);
    let mut open: Option<OpenList> = ui.data_mut(|data| data.remove_temp(open_id));
    if first {
        ui.memory_mut(|memory| memory.request_focus(id));
        open = (!typing.offered.is_empty() && typing.wrong.is_none()).then(|| OpenList::new(Picking::narrowed_to(typing.offered.clone(), "")));
    }
    if let Some(list) = &mut open {
        pick_field::step(ui, id, list);
    }
    let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
    let go = way_out(ui);
    let hint = if typing.picked { "choose".to_string() } else { format!("such as {hint}") };
    let hint = if several > 1 { format!("{hint}, for {several} lines") } else { hint };
    let rect = egui::Rect::from_min_size(cell.min, egui::vec2(cell.width().max(FIELD), ROW));
    let edit = egui::TextEdit::singleline(&mut typing.text).id(id).margin(egui::Margin::symmetric(7, 2)).hint_text(hint).desired_width(rect.width()).min_size(rect.size()).vertical_align(egui::Align::Center).lock_focus(true);
    let mut shown = ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| edit.show(ui)).inner;
    if first && !typing.text.is_empty() && !shown.response.changed() {
        let end = egui::text::CCursor::new(typing.text.chars().count());
        shown.state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
        shown.state.store(ui.ctx(), id);
    }
    if shown.response.changed() {
        typing.touched = true;
        typing.wrong = None;
        if open.is_none() && !typing.offered.is_empty() {
            open = Some(OpenList::new(Picking::default()));
        }
        // Narrowed anew, since the list goes once nothing in it fits and comes back when something does.
        if open.is_some() {
            open = Some(OpenList::new(Picking::narrowed_to(typing.offered.clone(), &typing.text))).filter(|list| typing.picked || !list.picking.is_empty());
        }
    }
    let mut taken: Option<Entry> = None;
    let mut over_list = false;
    if let Some(list) = &mut open {
        let (clicked, over) = pick_field::list(ui, id, rect, list);
        taken = clicked.and_then(|place| list.picking.entry(place).cloned());
        over_list = over;
    } else if let Some(wrong) = &typing.wrong {
        egui::Area::new(id.with("wrong")).order(egui::Order::Foreground).fixed_pos(rect.left_bottom()).interactable(false).show(ui.ctx(), |area| {
            egui::Frame::popup(area.style()).show(area, |inside| {
                inside.set_max_width(420.0);
                prose_in(inside, wrong, c32(pal().problem));
            });
        });
    }
    let lost = shown.response.lost_focus();
    let clicked = taken.is_some();
    if !clicked && (!lost || over_list && go.is_none() && !escaped) {
        if lost {
            // Scrolling the list by its bar takes the keyboard, which goes back to the field.
            ui.memory_mut(|memory| memory.request_focus(id));
        }
        if let Some(list) = open {
            ui.data_mut(|data| data.insert_temp(open_id, list));
        }
        return None;
    }
    if taken.is_none()
        && go.is_some()
        && let Some(list) = &open
        && (list.picking.moved() || typing.picked && !typing.text.trim().is_empty())
    {
        taken = list.picking.place(list.picking.marked()).and_then(|place| list.picking.entry(place)).cloned();
    }
    let by_key = go.is_some() || clicked;
    let empty = typing.text.trim().is_empty();
    // Left as it was, it keeps what it had, and so does one emptied and left by a click elsewhere.
    let keeps = taken.is_none() && (escaped || !typing.touched || !by_key && empty);
    let change = if keeps {
        table.typing = None;
        None
    } else {
        table.enter(scenario, facts, taken.as_ref())
    };
    if let Some(typing) = &mut table.typing {
        if by_key {
            // It stays open to put it right.
            typing.has_keyboard = false;
            typing.waits = true;
            ui.ctx().request_repaint();
            return None;
        }
        table.refused = typing.wrong.take().map(|why| format!("`{}` wasn't taken: {why}", typing.text.trim()));
        table.typing = None;
    }
    if by_key || escaped {
        ui.memory_mut(|memory| memory.request_focus(grid));
        // The Enter that ends it isn't one for the table.
        ui.ctx().request_repaint();
    }
    let on = match go {
        Some(tables::Go::Down) if several == 1 => Some(Go::Down),
        Some(tables::Go::Up) if several == 1 => Some(Go::Up),
        Some(tables::Go::Left) => Some(Go::Left),
        Some(tables::Go::Right) => Some(Go::Right),
        _ => None,
    };
    if let Some(on) = on {
        table.go(on, false);
        table.follows = true;
    }
    change
}
