//! Drawing the Layout panel (ADR 0046, spec issue 416, L3): the folder's layouts, the drawings of
//! the one shown with their layers, strength and place, the dialogs adding a drawing and naming a
//! layout, and the strip over the canvas while a layout shows alone or something is being placed.
//! What they say and do is worked out in `crabsim_ui::layouts`.

use crate::{answers, build, c32, focus_if_wanted, pal, plural, prose_in, read_layouts_behind, spinner, want_focus, Building, Ui, CLICK_PIXELS};
use bevy_egui::egui;
use crabsim_model::layout::{LengthUnit, Scale};
use crabsim_model::{Drawing, LayoutUse};
use crabsim_ui::camera::Camera as ViewCamera;
use crabsim_ui::drawing_files::{Contents, Standing};
use crabsim_ui::layouts::{size_words, LayoutChange, Layouts, Moving, Naming, Row, Step, Whole};
use crabsim_ui::rail::Place;
use crabsim_ui::view::Point;

/// What the user asked for in the panel or on the strip.
pub enum Ask {
    /// Shows this layout alone, or the open model again.
    Show(Option<String>),
    /// Has the open model stand in this layout, or in none.
    Stand(Option<String>),
    Name(Option<String>),
    Delete(String),
    Add,
    Change(LayoutChange),
    /// Saves where the open model's layout was put.
    PutModel,
    Move(Option<Moving>),
    ShowWhole(Whole),
    /// Opens the window finding the hall in this drawing.
    Find(String),
    StopFinding,
    /// Takes what was found into the hall.
    UseFound,
}

/// How tall a drawing's list of layers gets before it scrolls, and from how many layers on it has
/// a field to find one.
const LAYERS_HEIGHT: f32 = 260.0;
const MANY_LAYERS: usize = 14;

/// The room beside the strength's slider for its value, with the gap between them. With less, the
/// row is wider than the panel, which then grows a little every frame.
const STRENGTH_WIDTH: f32 = 78.0;

/// How tall the list of layouts gets before it scrolls.
const LIST_HEIGHT: f32 = 160.0;

/// Has the layouts read and shown as the folder, the open model and the user have them. Once a
/// frame, before the panel is drawn.
pub fn follow(ui: &mut Ui) {
    let use_ = ui.workspace.latest().layout.clone().filter(|_| ui.workspace.opened().is_some());
    ui.layouts.stand(ui.workspace.root(), use_.as_ref());
    let listing = ui.left.open == Some(Place::Layout) || ui.layouts.adding.is_some();
    while let Some(next) = ui.layouts.next(listing) {
        read_layouts_behind(ui, next);
    }
    let waker = ui.waker.clone();
    ui.layouts.read_drawings(waker.as_ref());
    // A layout shown alone is fitted into the canvas, and the model comes back as it was looked at.
    if ui.layouts.alone() != ui.alone_shown.as_deref() {
        match (&ui.alone_shown, ui.layouts.alone()) {
            (_, Some(_)) => {
                if ui.alone_shown.is_none() {
                    ui.model_camera = Some((ui.camera, ui.camera_moved));
                }
                ui.camera_moved = false;
            }
            (_, None) => (ui.camera, ui.camera_moved) = ui.model_camera.take().unwrap_or((ui.camera, false)),
        }
        ui.alone_shown = ui.layouts.alone().map(str::to_string);
        ui.placing_from = None;
    }
    if let Some(canvas) = ui.canvas
        && let Some(mut whole) = ui.layouts.take_show_whole()
    {
        // With the model on it, which may lie beside it.
        if ui.layouts.alone().is_none() && !ui.view.objects().is_empty() {
            let model = ui.view.bounds();
            (whole.min.x, whole.min.y) = (whole.min.x.min(model.min.x), whole.min.y.min(model.min.y));
            (whole.max.x, whole.max.y) = (whole.max.x.max(model.max.x), whole.max.y.max(model.max.y));
        }
        // Beside the window that finds the hall in it, while that is open.
        let taken = if ui.layouts.finding().is_some() { f64::from(crate::finding_window::takes(canvas)) } else { 0.0 };
        let mut camera = ViewCamera::fitting(whole, Point { x: f64::from(canvas.width()) - taken, y: f64::from(canvas.height()) });
        camera.centre.x += taken / 2.0 / camera.pixels_per_metre;
        ui.camera = Some(camera);
        ui.camera_moved = true;
    }
}

/// Does what was asked.
pub fn does(ctx: &egui::Context, ui: &mut Ui, asked: Ask) {
    match asked {
        Ask::Show(layout) => ui.layouts.show_alone(layout.as_deref()),
        Ask::Stand(layout) => build(ui, Building::UseLayout { layout: layout.map(LayoutUse::new) }),
        Ask::Name(copy_of) => {
            let typed = copy_of.as_ref().map(|name| format!("{name} copy")).unwrap_or_default();
            ui.layouts.naming = Some(Naming { copy_of, typed });
            want_focus(ctx, "layout name");
        }
        Ask::Delete(name) => ui.layouts.deleting = Some(name),
        Ask::Add => {
            ui.layouts.begin_adding();
            want_focus(ctx, "drawing path");
        }
        Ask::Change(change) => build(ui, Building::Layout(change)),
        Ask::PutModel => {
            if let Some(layout) = ui.layouts.save_model() {
                build(ui, Building::UseLayout { layout: Some(layout) });
            }
        }
        Ask::Move(moving) => ui.layouts.move_on_canvas(moving),
        Ask::ShowWhole(whole) => ui.layouts.show_whole(whole),
        Ask::Find(file) => {
            ui.layouts.begin_finding(&file);
            ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, crate::finding_window::window_id()));
        }
        Ask::StopFinding => ui.layouts.stop_finding(),
        Ask::UseFound => {
            if let Some(change) = ui.layouts.use_found() {
                build(ui, Building::Layout(change));
            }
        }
    }
}

/// Saves what was just dragged on the canvas.
pub fn placed(ui: &mut Ui) {
    match ui.layouts.moving() {
        Some(Moving::Layout) => {
            if let Some(layout) = ui.layouts.save_model() {
                build(ui, Building::UseLayout { layout: Some(layout) });
            }
        }
        Some(Moving::Drawing(_)) => {
            if let Some(change) = ui.layouts.save() {
                build(ui, Building::Layout(change));
            }
        }
        Some(Moving::Hall) | None => {
            if let Some(change) = ui.layouts.let_go() {
                build(ui, Building::Layout(change));
            }
        }
    }
}

/// What came of a change to a layout. A refusal is for the banner, unless the dialog says it.
pub fn settled(ui: &mut Ui, change: &LayoutChange, refused: Option<String>) -> Option<String> {
    match refused {
        None => {
            ui.layouts.made(change);
            if change.connects && ui.workspace.opened().is_some() {
                build(ui, Building::UseLayout { layout: Some(LayoutUse::new(change.layout.clone())) });
            }
            None
        }
        Some(why) => {
            ui.layouts.not_made(change, Some(&why));
            (!change.adds()).then_some(why)
        }
    }
}

/// The open model's name as the panel gives it.
fn model_name(ui: &Ui) -> Option<String> {
    ui.workspace.opened().map(|path| short(path).to_string())
}

fn short(model: &str) -> &str {
    model.strip_suffix(".json").unwrap_or(model)
}

/// Which models stand in a layout, in a few words.
fn used_words(row: &Row, opened: Option<&str>) -> String {
    let here = opened.is_some_and(|opened| row.used_by.iter().any(|model| model == opened));
    match (here, row.used_by.len()) {
        (_, 0) => "no model".to_string(),
        (true, 1) => "this model".to_string(),
        (true, count) => format!("this model, {} more", count - 1),
        (false, count) => format!("{count} model{}", plural(count)),
    }
}

/// The panel. Returns what was asked for.
pub fn panel(panel: &mut egui::Ui, ui: &mut Ui) -> Option<Ask> {
    if !ui.workspace.has_folder() {
        panel.weak("No models folder is open.");
        return None;
    }
    let mut asked = None;
    let opened = ui.workspace.opened().map(str::to_string);
    let selected = ui.layouts.selected().map(str::to_string);
    match ui.layouts.listed() {
        // Read within moments.
        None => {}
        Some(Err(why)) => drop(prose_in(panel, why, c32(pal().problem))),
        Some(Ok(listed)) if listed.rows.is_empty() => {
            panel.weak("A layout is where models stand: a hall with its walls and pillars, and CAD drawings of it. This folder has none yet.");
        }
        Some(Ok(listed)) => {
            egui::ScrollArea::vertical().id_salt("layouts").max_height(LIST_HEIGHT).show(panel, |list| {
                for row in &listed.rows {
                    asked = layout_row(list, row, selected.as_deref(), opened.as_deref()).or(asked.take());
                }
            });
        }
    }
    panel.horizontal(|row| {
        if row.button("New layout\u{2026}").on_hover_text("An empty layout, to add drawings to. Any model of this folder can stand in it.").clicked() {
            asked = Some(Ask::Name(None));
        }
    });
    panel.separator();
    let Some(name) = selected else {
        if let Some(model) = model_name(ui) {
            panel.weak(format!("{model} stands in no layout. Make one, click one above, or add a drawing to put it under the model."));
        }
        if panel.button("Add a drawing\u{2026}").on_hover_text("A DXF file from your CAD program, copied into this folder. You can also drop it on the window.").clicked() {
            asked = Some(Ask::Add);
        }
        return asked;
    };
    asked = layout_head(panel, ui, &name).or(asked);
    let files: Vec<String> = match ui.layouts.shown() {
        None => return asked,
        Some(Err(why)) => {
            prose_in(panel, why, c32(pal().problem));
            return asked;
        }
        Some(Ok(layout)) => layout.drawings.iter().map(|drawing| drawing.file.clone()).collect(),
    };
    asked = crate::hall_section::section(panel, ui).or(asked);
    panel.separator();
    for file in &files {
        panel.add_space(6.0);
        asked = panel.push_id(file, |section| drawing_section(section, &mut ui.layouts, file)).inner.or(asked);
        panel.add_space(2.0);
        panel.separator();
    }
    if panel.button("Add a drawing\u{2026}").on_hover_text("A DXF file from your CAD program, copied into this folder. You can also drop it on the window.").clicked() {
        asked = Some(Ask::Add);
    }
    asked
}

fn layout_row(list: &mut egui::Ui, row: &Row, selected: Option<&str>, opened: Option<&str>) -> Option<Ask> {
    let mut asked = None;
    list.horizontal(|line| {
        line.with_layout(egui::Layout::right_to_left(egui::Align::Center), |line| {
            let used = egui::Label::new(egui::RichText::new(used_words(row, opened)).weak()).selectable(false);
            let used = line.add(used);
            if !row.used_by.is_empty() {
                used.on_hover_text(row.used_by.join("\n"));
            }
            line.with_layout(egui::Layout::left_to_right(egui::Align::Center), |line| {
                let button = egui::Button::selectable(selected == Some(row.name.as_str()), row.name.as_str()).truncate();
                let response = line.add(button).on_hover_text("Click to show it. The open model's shows under the model, any other on its own.");
                if response.clicked() {
                    asked = Some(Ask::Show(Some(row.name.clone())));
                }
                response.context_menu(|menu| {
                    if menu.button("Duplicate\u{2026}").clicked() {
                        asked = Some(Ask::Name(Some(row.name.clone())));
                    }
                    let free = row.used_by.is_empty();
                    let delete = menu.add_enabled(free, egui::Button::new("Delete\u{2026}"));
                    if delete.on_disabled_hover_text("Models stand in it. Take them out of it first.").clicked() {
                        asked = Some(Ask::Delete(row.name.clone()));
                    }
                });
            });
        });
    });
    asked
}

/// What there is to say and do about the layout shown as a whole.
fn layout_head(panel: &mut egui::Ui, ui: &mut Ui, name: &str) -> Option<Ask> {
    let mut asked = None;
    let opened = ui.workspace.opened().map(str::to_string);
    let model = model_name(ui);
    let alone = ui.layouts.alone().is_some();
    panel.horizontal(|row| {
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
            if row.small_button("Redo").on_hover_text("Bring back the change to this layout that was last undone.").clicked() {
                asked = ui.layouts.step(false, 1).map(Ask::Change);
            }
            if row.small_button("Undo").on_hover_text("Take back the last change to this layout. The key u does it too while something of it is moved on the canvas, and otherwise undoes the model's.").clicked() {
                asked = ui.layouts.step(true, 1).map(Ask::Change);
            }
            row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                row.add(egui::Label::new(egui::RichText::new(name).strong()).truncate());
            });
        });
    });
    let row = ui.layouts.row(name).cloned();
    if let Some(row) = &row {
        if let Some(description) = &row.description {
            panel.label(description.as_str());
        }
        let others: Vec<&str> = row.used_by.iter().filter(|model| Some(model.as_str()) != opened.as_deref()).map(|model| short(model)).collect();
        match others.as_slice() {
            [] => {}
            [one] => {
                panel.weak(format!("{one} stands in it: a change here is for that model too."));
            }
            many => {
                panel.weak(format!("{} other models stand in it: a change here is for all of them.", many.len())).on_hover_text(many.join("\n"));
            }
        }
        for problem in &row.problems {
            prose_in(panel, problem, c32(pal().problem));
        }
        for warning in &row.warnings {
            prose_in(panel, warning, c32(pal().note));
        }
        if row.changed_outside {
            prose_in(panel, "Its file was changed outside crabsim.", c32(pal().note));
            if panel.button("Adopt it").on_hover_text("Accept the file as it is now, so that crabsim and agents may change it again.").clicked() {
                asked = ui.layouts.adopt().map(Ask::Change);
            }
        }
    }
    if alone {
        if let Some(model) = &model
            && panel.button(format!("Put it under {model}")).on_hover_text("The model stands in this layout from then on. Its objects stay where they are.").clicked()
        {
            asked = Some(Ask::Stand(Some(name.to_string())));
        }
        return asked;
    }
    let Some(use_) = ui.layouts.model_use().cloned() else { return asked };
    if let (Some(model), Some((hall, _))) = (&model, ui.layouts.models_hall())
        && !hall.is_empty()
        && !ui.status_tab.rules.agreed().is_empty()
    {
        panel.weak(format!("{model} has agreed layout rules, so agents can't change this layout.")).on_hover_text("Agents are held to the rules agreed for the model, so the hall they are judged against is yours. An agent that needs another hall proposes it as a copy, which you put under the model yourself.");
    }
    egui::CollapsingHeader::new("Where it lies under the model").id_salt("in the model").show(panel, |section| {
        let mut save = false;
        let (mut x, mut y, mut turn) = (use_.position.x, use_.position.y, use_.rotation_degrees);
        section.horizontal_wrapped(|row| {
            row.label("Its zero at");
            save |= metres(row, &mut x, "x ");
            save |= metres(row, &mut y, "y ");
        });
        section.horizontal(|row| {
            row.label("Turned by");
            save |= degrees(row, &mut turn);
        });
        if (x, y, turn) != (use_.position.x, use_.position.y, use_.rotation_degrees) {
            ui.layouts.put_model(|use_| (use_.position.x, use_.position.y, use_.rotation_degrees) = (x, y, turn));
        }
        if save {
            asked = Some(Ask::PutModel);
        }
        section.horizontal_wrapped(|row| {
            if let Some(ask) = move_button(row, &ui.layouts, Moving::Layout, "Drag the whole layout to where it belongs under the model.") {
                asked = Some(ask);
            }
            if row.button("Take it away").on_hover_text("The model stands in no layout then. The layout stays in the folder.").clicked() {
                asked = Some(Ask::Stand(None));
            }
        });
    });
    asked
}

/// A length in metres, dragged or typed. Whether it is to be saved now.
fn metres(row: &mut egui::Ui, value: &mut f64, prefix: &str) -> bool {
    let field = egui::DragValue::new(value).speed(0.1).max_decimals(3).prefix(prefix).suffix(" m").update_while_editing(false);
    ended(&row.add(field))
}

fn degrees(row: &mut egui::Ui, value: &mut f64) -> bool {
    let field = egui::DragValue::new(value).speed(0.5).max_decimals(3).suffix("\u{b0}").update_while_editing(false);
    let response = row.add(field).on_hover_text("Counter-clockwise.");
    ended(&response)
}

/// Whether a value set by dragging or typing is done with.
pub fn ended(response: &egui::Response) -> bool {
    response.drag_stopped() || (response.changed() && !response.dragged())
}

/// The button that starts and ends placing something by dragging it on the canvas.
pub fn move_button(row: &mut egui::Ui, layouts: &Layouts, moving: Moving, hint: &str) -> Option<Ask> {
    let on = layouts.moving() == Some(&moving);
    let clicked = row.add(egui::Button::new(if on { "Done moving" } else { "Move on the canvas" }).selected(on)).on_hover_text(hint).clicked();
    clicked.then(|| Ask::Move((!on).then_some(moving)))
}

/// One drawing of the layout: what it is, how strongly it shows, its layers, and its place.
fn drawing_section(section: &mut egui::Ui, layouts: &mut Layouts, file: &str) -> Option<Ask> {
    let mut asked = None;
    let drawing = layouts.shown()?.ok()?.drawings.iter().find(|drawing| drawing.file == file)?.clone();
    section.add(egui::Label::new(egui::RichText::new(file).strong()).truncate());
    let shown_after;
    let contents: Contents = match layouts.standing(file) {
        None | Some(Standing::Reading(_)) => {
            section.horizontal(|row| {
                spinner(row);
                row.weak("Reading it\u{2026}");
            });
            return remove_button(section, layouts, file);
        }
        Some(Standing::Failed(why)) => {
            prose_in(section, &format!("It can't be shown: {why}."), c32(pal().problem));
            return remove_button(section, layouts, file);
        }
        Some(Standing::Ready(ready)) => {
            shown_after = ready.shown_after();
            ready.contents.clone()
        }
    };
    let unit = drawing.unit.or(contents.unit);
    match (unit, contents.bounds) {
        (Some(unit), Some(bounds)) => {
            let size = size_words(bounds.size().map(|side| side * unit.metres() * drawing.scale.times()));
            let from = if drawing.unit.is_some() { "given" } else { "from the file" };
            let scale = if drawing.scale.times() == 1.0 { String::new() } else { format!(", drawn {}", drawing.scale.written()) };
            let line = section.weak(format!("{size}, unit {} {from}{scale}", unit.name()));
            if let Some(after) = shown_after {
                line.on_hover_text(format!("{} lines, on the canvas {:.2} s after asking for it.", contents.lines, after.as_secs_f64()));
            }
        }
        (None, _) => drop(prose_in(section, "Its file names no unit, so it can't be shown yet: choose one below.", c32(pal().note))),
        (_, None) => drop(prose_in(section, "There is nothing in it that crabsim can draw.", c32(pal().note))),
    }
    for note in notes(&contents) {
        prose_in(section, &note, c32(pal().note));
    }
    section.horizontal(|row| {
        row.label("Strength");
        let mut strength = drawing.strength * 100.0;
        row.spacing_mut().slider_width = (row.available_width() - STRENGTH_WIDTH).clamp(40.0, 180.0);
        let slider = egui::Slider::new(&mut strength, 5.0..=100.0).step_by(5.0).custom_formatter(|value, _| format!("{}", (value * 10.0).round() / 10.0)).suffix("%").update_while_editing(false);
        let response = row.add(slider).on_hover_text("How strongly it shows: less lets the model stand out.");
        if response.changed() {
            layouts.edit(file, |drawing| drawing.strength = strength / 100.0);
        }
        if ended(&response) {
            asked = layouts.save().map(Ask::Change);
        }
    });
    if !contents.layers.is_empty() {
        let shown = contents.layers.iter().filter(|layer| !drawing.layer_is_off(&layer.name)).count();
        let words = if shown == contents.layers.len() { format!("Layers ({shown})") } else { format!("Layers ({shown} of {})", contents.layers.len()) };
        egui::CollapsingHeader::new(words).id_salt("layers").default_open(true).show(section, |list| {
            asked = layers(list, layouts, &drawing, &contents).or(asked.take());
        });
    }
    egui::CollapsingHeader::new("Unit, scale and place").id_salt("place").default_open(unit.is_none()).show(section, |place| {
        asked = drawing_place(place, layouts, &drawing, &contents).or(asked.take());
    });
    section.horizontal_wrapped(|row| {
        if unit.is_some() && contents.bounds.is_some() {
            if row.button("Show it whole").on_hover_text("Zooms so that the whole drawing is in view.").clicked() {
                asked = Some(Ask::ShowWhole(Whole::Drawing(file.to_string())));
            }
            asked = move_button(row, layouts, Moving::Drawing(file.to_string()), "Drag the drawing to where it belongs in the layout.").or(asked.take());
            if row.button("Find the hall in it\u{2026}").on_hover_text("Reads the walls, the pillars and the areas kept clear from the layers you name.").clicked() {
                asked = Some(Ask::Find(file.to_string()));
            }
        }
        asked = remove_button(row, layouts, file).or(asked.take());
    });
    asked
}

fn remove_button(row: &mut egui::Ui, layouts: &mut Layouts, file: &str) -> Option<Ask> {
    let clicked = row.button("Take it out").on_hover_text("The layout doesn't show it any more. Its file stays in layouts/drawings.").clicked();
    clicked.then(|| layouts.remove_drawing(file).map(Ask::Change)).flatten()
}

/// What of a drawing doesn't show, in sentences.
fn notes(contents: &Contents) -> Vec<String> {
    let mut notes = Vec::new();
    if !contents.not_drawn.is_empty() {
        let kinds: Vec<String> = contents.not_drawn.iter().take(5).map(|(kind, count)| format!("{kind} ({count})")).collect();
        let more = contents.not_drawn.len().saturating_sub(kinds.len());
        let more = if more > 0 { format!(" and {more} more kinds") } else { String::new() };
        notes.push(format!("Left out, as crabsim can't draw it: {}{more}.", kinds.join(", ")));
    }
    if contents.too_much {
        notes.push("It holds more than crabsim draws, so a part of it is missing.".to_string());
    }
    if contents.broke_off {
        notes.push("Its file breaks off or is damaged, so what comes after that is missing.".to_string());
    }
    if contents.far_off {
        notes.push("A few things in it lie far away from the rest. The size given is without them.".to_string());
    }
    notes
}

/// A drawing's layers, each with its switch, its colour and its name.
fn layers(list: &mut egui::Ui, layouts: &mut Layouts, drawing: &Drawing, contents: &Contents) -> Option<Ask> {
    let mut switched: Option<(Vec<String>, bool)> = None;
    let many = contents.layers.len() > MANY_LAYERS;
    if many {
        list.add(egui::TextEdit::singleline(&mut layouts.find_layer).hint_text("Find a layer").desired_width(f32::INFINITY));
    }
    let wanted = if many { layouts.find_layer.trim().to_lowercase() } else { String::new() };
    let found: Vec<usize> = (0..contents.layers.len()).filter(|&layer| wanted.is_empty() || contents.layers[layer].name.to_lowercase().contains(&wanted)).collect();
    list.horizontal(|row| {
        let all = || found.iter().map(|&layer| contents.layers[layer].name.clone()).collect::<Vec<_>>();
        let whose = if wanted.is_empty() { "every layer" } else { "every layer found" };
        if row.small_button("All").on_hover_text(format!("Shows {whose}.")).clicked() {
            switched = Some((all(), true));
        }
        if row.small_button("None").on_hover_text(format!("Hides {whose}.")).clicked() {
            switched = Some((all(), false));
        }
    });
    let height = list.spacing().interact_size.y;
    egui::ScrollArea::vertical().id_salt("layer list").max_height(LAYERS_HEIGHT).auto_shrink([false, true]).show_rows(list, height, found.len(), |list, rows| {
        for &layer in &found[rows] {
            let layer = &contents.layers[layer];
            list.horizontal(|row| {
                let mut on = !drawing.layer_is_off(&layer.name);
                if row.checkbox(&mut on, "").on_hover_text(if on { "Shown" } else { "Hidden" }).changed() {
                    switched = Some((vec![layer.name.clone()], on));
                }
                let (swatch, _) = row.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                row.painter().rect(swatch, 2.0, c32(layer.colour), egui::Stroke::new(1.0, c32(pal().outline)), egui::StrokeKind::Inside);
                let name = egui::RichText::new(&layer.name);
                row.add(egui::Label::new(if on { name } else { name.weak() }).truncate());
            });
        }
    });
    let (names, on) = switched?;
    layouts.switch_layers(&drawing.file, &names, on);
    layouts.save().map(Ask::Change)
}

/// A drawing's unit, scale and place in the layout.
fn drawing_place(place: &mut egui::Ui, layouts: &mut Layouts, drawing: &Drawing, contents: &Contents) -> Option<Ask> {
    let mut set = drawing.clone();
    let mut save = false;
    let from_file = contents.unit.map_or("not in the file".to_string(), |unit| format!("{}, from the file", unit.name()));
    place.horizontal(|row| {
        row.label("Unit");
        let shown = drawing.unit.map_or(from_file.clone(), |unit| unit.name().to_string());
        egui::ComboBox::from_id_salt("unit").selected_text(shown).show_ui(row, |menu| {
            if contents.unit.is_some() {
                save |= menu.selectable_value(&mut set.unit, None, from_file).changed();
            }
            for unit in LengthUnit::ALL {
                save |= menu.selectable_value(&mut set.unit, Some(unit), unit.name()).changed();
            }
        });
    });
    place.horizontal(|row| {
        row.label("Scale");
        let mut typed = match &layouts.scale_typed {
            Some((file, typed)) if *file == drawing.file => typed.clone(),
            _ => drawing.scale.written(),
        };
        let field = row.add(egui::TextEdit::singleline(&mut typed).desired_width(56.0)).on_hover_text("1:1 when the CAD drawing is drawn in real size, as nearly all are. 1:100 when 1 in it is 100 in the hall.");
        if field.changed() {
            layouts.scale_typed = Some((drawing.file.clone(), typed.clone()));
        }
        if field.lost_focus() {
            layouts.scale_typed = None;
            if let Some(scale) = Scale::parse(&typed) {
                save |= scale != set.scale;
                set.scale = scale;
            }
        }
    });
    if let Some((file, typed)) = &layouts.scale_typed
        && *file == drawing.file
        && Scale::parse(typed).is_none()
    {
        prose_in(place, "Write the scale such as 1:100.", c32(pal().problem));
    }
    place.horizontal_wrapped(|row| {
        row.label("At");
        save |= metres(row, &mut set.position.x, "x ");
        save |= metres(row, &mut set.position.y, "y ");
    });
    place.horizontal(|row| {
        row.label("Turned by");
        save |= degrees(row, &mut set.rotation_degrees);
    });
    let unit = drawing.unit.or(contents.unit).map_or("", LengthUnit::name);
    place.horizontal_wrapped(|row| {
        row.label("Its point").on_hover_text("The point of the drawing, in its own numbers, that lies at x and y above and that it turns about.");
        for (value, prefix) in [(&mut set.base_point.x, "x "), (&mut set.base_point.y, "y ")] {
            save |= ended(&row.add(egui::DragValue::new(value).speed(10.0).max_decimals(3).prefix(prefix).suffix(format!(" {unit}")).update_while_editing(false)));
        }
    });
    if set != *drawing {
        layouts.edit(&drawing.file, |drawing| *drawing = set);
    }
    if save { layouts.save().map(Ask::Change) } else { None }
}

/// The strip over the canvas while a layout shows alone, or something is being placed.
pub fn strip(ctx: &egui::Context, ui: &Ui, canvas: egui::Rect) -> Option<Ask> {
    let moving = ui.layouts.moving();
    if moving.is_none() && ui.layouts.alone().is_none() {
        return None;
    }
    let mut asked = None;
    let below = if ui.layouts.alone().is_none() && ui.view.has_model() { 48.0 } else { 10.0 };
    let at = canvas.left_top() + egui::vec2(10.0, below);
    egui::Area::new(egui::Id::new("layout strip")).fixed_pos(at).order(egui::Order::Middle).show(ctx, |area| {
        egui::Frame::new().fill(c32(pal().panel)).stroke(egui::Stroke::new(1.0, c32(pal().accent))).corner_radius(6.0).inner_margin(egui::Margin::symmetric(8, 5)).show(area, |frame| {
            frame.horizontal(|row| {
                if let Some(moving) = moving {
                    row.label(match moving {
                        Moving::Drawing(file) => format!("Drag on the canvas to move {file}."),
                        Moving::Layout => format!("Drag on the canvas to move the layout {}.", ui.layouts.selected().unwrap_or_default()),
                        Moving::Hall => "Drag the hall's pillars and areas to where they belong.".to_string(),
                    });
                    if row.button("Done").on_hover_text("Esc does the same.").clicked() {
                        asked = Some(Ask::Move(None));
                    }
                    return;
                }
                let Some(alone) = ui.layouts.alone() else { return };
                row.label(format!("The layout {alone}, on its own"));
                if ui.layouts.waits() {
                    spinner(row);
                }
                if let Some(model) = model_name(ui) {
                    if row.button(format!("Put it under {model}")).on_hover_text("The model stands in this layout from then on. Its objects stay where they are.").clicked() {
                        asked = Some(Ask::Stand(Some(alone.to_string())));
                    }
                    if row.button(format!("Back to {model}")).on_hover_text("Esc does the same.").clicked() {
                        asked = Some(Ask::Show(None));
                    }
                } else if row.button("Close").on_hover_text("Esc does the same.").clicked() {
                    asked = Some(Ask::Show(None));
                }
            });
        });
    });
    if let Some(at) = ctx.pointer_hover_pos().filter(|at| canvas.contains(*at) && !ctx.is_pointer_over_egui())
        && let Some(camera) = ui.camera
    {
        let on = Point { x: f64::from(at.x - canvas.min.x), y: f64::from(at.y - canvas.min.y) };
        let floor = camera.to_world(on, Point { x: f64::from(canvas.width()), y: f64::from(canvas.height()) });
        let grips = if ui.layouts.hall_is_held() { ui.layouts.holds() || ui.layouts.under(floor, CLICK_PIXELS / camera.pixels_per_metre).is_some() } else { moving.is_some() };
        if grips {
            ctx.set_cursor_icon(egui::CursorIcon::Move);
        }
    }
    asked
}

/// The dialogs: adding a drawing, naming a layout and deleting one.
pub fn dialogs(ctx: &egui::Context, ui: &mut Ui) -> Option<Ask> {
    let mut asked = adding(ctx, ui);
    if let Some(naming) = ui.layouts.naming.clone() {
        let mut typed = naming.typed.clone();
        let mut answer = None;
        let problem = ui.layouts.naming_problem();
        let modal = egui::Modal::new(egui::Id::new("layout name dialog")).show(ctx, |modal| {
            modal.set_max_width(420.0);
            modal.heading(naming.copy_of.as_ref().map_or("New layout".to_string(), |of| format!("Duplicate {of}")));
            modal.label("Its name, such as hall 3.");
            let field = modal.add(egui::TextEdit::singleline(&mut typed).hint_text("hall 3").desired_width(300.0));
            focus_if_wanted(modal, &field, "layout name");
            let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
            if let Some(problem) = &problem {
                prose_in(modal, problem, c32(pal().problem));
            }
            modal.add_space(8.0);
            modal.horizontal(|row| {
                let can = !typed.trim().is_empty() && problem.is_none();
                if row.add_enabled(can, egui::Button::new("Make it")).clicked() || entered && can {
                    answer = Some(true);
                }
                if row.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        ui.layouts.naming = Some(Naming { typed, ..naming });
        if answer == Some(true) {
            asked = ui.layouts.name_it().map(Ask::Change).or(asked);
        } else if answer == Some(false) || modal.should_close() {
            ui.layouts.naming = None;
        }
    }
    if let Some(name) = ui.layouts.deleting.clone() {
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::new("delete layout")).show(ctx, |modal| {
            modal.set_max_width(420.0);
            modal.heading(format!("Delete the layout {name}?"));
            modal.label("Its drawings stay in layouts/drawings, for other layouts.");
            modal.add_space(8.0);
            answer = answers(modal, &["Delete", "Keep it"]);
        });
        if answer == Some(0) {
            asked = Some(Ask::Change(ui.layouts.delete(&name)));
        }
        if answer.is_some() || modal.should_close() {
            ui.layouts.deleting = None;
        }
    }
    asked
}

/// The dialog adding a drawing: which file, then what its file leaves open.
fn adding(ctx: &egui::Context, ui: &mut Ui) -> Option<Ask> {
    let step = ui.layouts.adding_step()?;
    if step == Step::Add {
        let connect = ui.layouts.model_use().is_none() && ui.workspace.opened().is_some();
        return ui.layouts.add(connect).map(Ask::Change);
    }
    let model = model_name(ui).filter(|_| ui.layouts.model_use().is_none());
    let mut close = false;
    let mut choose: Option<String> = None;
    let mut there: Option<String> = None;
    let modal = egui::Modal::new(egui::Id::new("add a drawing")).show(ctx, |modal| {
        modal.set_width(460.0);
        modal.heading("Add a drawing");
        let into = ui.layouts.adding.as_ref().and_then(|adding| adding.into.clone());
        modal.weak(match (&into, &model) {
            (Some(into), _) => format!("Into the layout {into}, for every model that stands in it."),
            (None, Some(model)) => format!("Into a new layout, which {model} then stands in."),
            (None, None) => "Into a new layout.".to_string(),
        });
        modal.add_space(6.0);
        match &step {
            Step::Choose => {
                let files: Vec<String> = ui.layouts.files_to_add().into_iter().map(str::to_string).collect();
                let Some(adding) = ui.layouts.adding.as_mut() else { return };
                modal.label("Drop a DXF file on the window, or give its path:");
                let field = modal.add(egui::TextEdit::singleline(&mut adding.typed).hint_text(r"C:\CAD\hall 3.dxf").desired_width(f32::INFINITY));
                focus_if_wanted(modal, &field, "drawing path");
                let entered = field.lost_focus() && modal.input(|input| input.key_pressed(egui::Key::Enter));
                if let Some(why) = &adding.refused {
                    prose_in(modal, why, c32(pal().problem));
                }
                if !files.is_empty() {
                    modal.add_space(4.0);
                    modal.label("Or one that is in this folder already:");
                    egui::ScrollArea::vertical().id_salt("files there").max_height(140.0).show(modal, |list| {
                        for file in &files {
                            if list.selectable_label(false, file.as_str()).clicked() {
                                there = Some(file.clone());
                            }
                        }
                    });
                }
                modal.add_space(8.0);
                modal.horizontal(|row| {
                    let can = !adding.typed.trim().is_empty();
                    if row.add_enabled(can, egui::Button::new("Add it")).clicked() || entered && can {
                        choose = Some(adding.typed.clone());
                    }
                    close |= row.button("Cancel").clicked();
                });
            }
            Step::Reading(_) | Step::Saving => {
                let name = ui.layouts.adding.as_ref().and_then(|adding| Some(adding.source.as_ref()?.name())).unwrap_or_default();
                modal.horizontal(|row| {
                    spinner(row);
                    row.label(if step == Step::Saving { format!("Copying {name} into this folder\u{2026}") } else { format!("Reading {name}\u{2026}") });
                });
                modal.add_space(8.0);
                if step != Step::Saving {
                    close |= modal.button("Cancel").clicked();
                }
            }
            Step::SameName => {
                let name = ui.layouts.adding.as_ref().and_then(|adding| Some(adding.source.as_ref()?.name())).unwrap_or_default();
                modal.label(format!("This folder has a drawing {name} already. Replacing it changes every layout that shows it."));
                modal.add_space(8.0);
                match answers(modal, &["Use the one there", "Replace it", "Cancel"]) {
                    Some(0) => there = ui.layouts.file_there(&name),
                    Some(1) => {
                        if let Some(adding) = &mut ui.layouts.adding {
                            adding.replace = true;
                        }
                    }
                    Some(_) => close = true,
                    None => {}
                }
            }
            Step::Unit => close |= ask_unit(modal, &mut ui.layouts),
            Step::Add => {}
        }
    });
    if modal.should_close() && step != Step::Saving || close {
        ui.layouts.adding = None;
        return None;
    }
    if let Some(typed) = choose {
        ui.layouts.choose_path(&typed);
    }
    if let Some(file) = there {
        ui.layouts.choose_there(&file);
    }
    None
}

/// Asks for the unit and scale of a drawing whose file names none, with the size each unit would
/// give it. Whether the dialog is to close.
fn ask_unit(modal: &mut egui::Ui, layouts: &mut Layouts) -> bool {
    let name = layouts.adding.as_ref().and_then(|adding| Some(adding.source.as_ref()?.name())).unwrap_or_default();
    modal.label(format!("{name} doesn't say which unit it is drawn in. Choose the one that gives it the size it has in the hall:"));
    modal.add_space(4.0);
    let sizes: Vec<(LengthUnit, Option<[f64; 2]>)> = LengthUnit::ALL.into_iter().map(|unit| (unit, layouts.adding_size(unit))).collect();
    let Some(adding) = &mut layouts.adding else { return false };
    egui::Grid::new("units").num_columns(2).spacing([16.0, 4.0]).show(modal, |grid| {
        for (unit, size) in sizes {
            if grid.radio(adding.unit == Some(unit), unit.name()).clicked() {
                adding.unit = Some(unit);
            }
            grid.label(size.map_or("?".to_string(), size_words));
            grid.end_row();
        }
    });
    modal.add_space(4.0);
    modal.horizontal(|row| {
        row.label("Scale");
        row.add(egui::TextEdit::singleline(&mut adding.scale).desired_width(70.0));
        row.weak("1:1 when it is drawn in real size");
    });
    let scale = Scale::parse(&adding.scale);
    if scale.is_none() {
        prose_in(modal, "Write the scale such as 1:100.", c32(pal().problem));
    }
    modal.add_space(8.0);
    let mut close = false;
    modal.horizontal(|row| {
        let can = adding.unit.is_some() && scale.is_some();
        if row.add_enabled(can, egui::Button::new("Add it")).on_disabled_hover_text("Choose its unit first.").clicked() {
            adding.confirmed = true;
        }
        close = row.button("Cancel").clicked();
    });
    close
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsim_catalogue::{Catalogue, Settings, Source};

    /// A row wider than the left panel makes it grow every frame: it went from 316 to 386 points
    /// on its own while the strength's value was wider than the room kept for it.
    #[test]
    fn a_drawings_section_stays_within_the_left_panel() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-layout-width-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("layouts/drawings")).unwrap();
        let there = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("dxf/tests/files");
        let files = ["hall_r2018.dxf", "site_plan_without_unit.dxf"];
        for file in files {
            std::fs::copy(there.join(file), folder.join("layouts/drawings").join(file)).unwrap();
        }
        let layout = r#"{ "layout_version": 1, "drawings": [
            { "file": "hall_r2018.dxf", "position": { "x": -119.819, "y": 115.855 } },
            { "file": "site_plan_without_unit.dxf", "base_point": { "x": 3456789012.5, "y": 5512345678.25 } }
        ] }"#;
        std::fs::write(folder.join("layouts/hall.json"), layout).unwrap();
        let mut settings = Settings::new(folder.clone(), Source::Cli);
        settings.home = Some(folder.join("home"));
        let catalogue = Catalogue::open(settings).unwrap();
        let mut layouts = Layouts::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while files.iter().any(|file| !matches!(layouts.standing(file), Some(Standing::Ready(_)))) {
            assert!(std::time::Instant::now() < deadline, "the drawings are read");
            layouts.stand(Some(&folder), Some(&LayoutUse::new("hall".to_string())));
            while let Some(next) = layouts.next(true) {
                layouts.came(crabsim_ui::layouts::read(&catalogue, &next));
            }
            layouts.read_drawings(None);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let ctx = egui::Context::default();
        crate::style_context(&ctx, crabsim_ui::theme::Theme::Dark);
        // The panel at its least, less its margins, and as it opens.
        for width in [176.0, 260.0] {
            for file in files {
                let mut took = 0.0;
                for _ in 0..3 {
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 1200.0));
                    drop(ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |root| {
                        root.set_max_width(width);
                        root.push_id((file, width as i32), |section| drawing_section(section, &mut layouts, file));
                        took = root.min_rect().width();
                    }));
                }
                assert!(took <= width + 0.5, "{file} takes {took} of {width}");
            }
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
