//! Drawing the hall in the Layout panel (ADR 0046, spec issue 416, L6): its walls, its pillars and
//! the areas kept clear as one list, the values of the one chosen, and the objects that don't fit
//! in it; and on the canvas the areas' names. What it sets shows at once and is saved when the
//! gesture ends. What is worked out of it is in `crabsim_ui::hall` and `crabsim_ui::layouts`.

use crate::layout_windows::{ended, move_button, Ask};
use crate::{c32, focus_if_wanted, pal, plural, prose_in, want_focus, Ui};
use bevy_egui::egui;
use crabsim_model::hall::PillarPlace;
use crabsim_model::layout::Point as PlanPoint;
use crabsim_model::Hall;
use crabsim_top_view::look;
use crabsim_ui::camera::Camera as ViewCamera;
use crabsim_ui::hall::{self, Item, NewPillars};
use crabsim_ui::layouts::{in_layout, Layouts, Moving, Whole};
use crabsim_ui::view::{Point, Rect};

/// How tall the list of pillars and areas gets before it scrolls, and that of the objects that
/// don't fit.
const LIST_HEIGHT: f32 = 130.0;

/// What a field is called when nothing is given yet.
const NOT_SET: &str = "not set";

/// A length in metres, typed or dragged, none at 0, which shows as `none`. A comma is read as a
/// decimal point.
fn length(row: &mut egui::Ui, value: &mut f64, prefix: &str, none: &'static str, least: f64) -> egui::Response {
    let read = |text: &str| text.trim().trim_end_matches('m').trim().replace(',', ".").parse::<f64>().ok();
    let written = move |value: f64, _: std::ops::RangeInclusive<usize>| {
        if value == 0.0 && !none.is_empty() { none.to_string() } else { format!("{} m", (value * 1000.0).round() / 1000.0 + 0.0) }
    };
    row.add(egui::DragValue::new(value).speed(0.05).range(least..=1e6).max_decimals(3).prefix(prefix).custom_formatter(written).custom_parser(read).update_while_editing(false))
}

/// Gives a field the keyboard if it is wanted there, with its `text` selected, so that typing
/// replaces it as after a click or Tab.
fn focus_all(row: &egui::Ui, field: &egui::Response, key: &str, text: &str) {
    let had = field.has_focus();
    focus_if_wanted(row, field, key);
    if !had && field.has_focus() {
        let mut state = egui::TextEdit::load_state(row.ctx(), field.id).unwrap_or_default();
        let whole = egui::text::CCursorRange::two(egui::text::CCursor::default(), egui::text::CCursor::new(text.chars().count()));
        state.cursor.set_char_range(Some(whole));
        state.store(row.ctx(), field.id);
    }
}

/// A length that can be anywhere, such as a place along x.
fn place(row: &mut egui::Ui, value: &mut f64, prefix: &str) -> egui::Response {
    length(row, value, prefix, "", -1e6)
}

/// The hall's part of the panel.
pub fn section(panel: &mut egui::Ui, ui: &mut Ui) -> Option<Ask> {
    let centre = ui.camera.map_or(Point::default(), |camera| camera.centre);
    let model = (ui.layouts.alone().is_none() && !ui.view.objects().is_empty()).then(|| ui.view.bounds());
    let header = header(ui.layouts.hall()?.0);
    let drawn = header.show(panel, |section| {
        if let Some(finding) = ui.layouts.finding() {
            // Nothing else is set meanwhile, or the canvas would show neither the one nor the other.
            section.weak(format!("It is being looked for in {}: the window on the canvas has what is found.", finding.file));
            return section.button("Stop looking").on_hover_text("Leaves the hall as it is.").clicked().then_some(Ask::StopFinding);
        }
        let asked = parts(section, &mut ui.layouts, centre, model);
        if ui.layouts.alone().is_none() {
            out_of_place(section, ui);
        }
        asked
    });
    if let Some(all) = hall::summary(ui.layouts.hall()?.0) {
        drawn.header_response.on_hover_text(all);
    }
    drawn.body_returned.flatten()
}

/// Short enough for the narrowest panel, which a wider one would push out: how large the hall is.
fn header(hall: &Hall) -> egui::CollapsingHeader {
    let outline = Hall { outline: hall.outline.clone(), ..Hall::default() };
    let title = hall::summary(&outline).map_or("Hall".to_string(), |size| format!("Hall, {size}"));
    egui::CollapsingHeader::new(title).id_salt("hall").default_open(true)
}

/// Everything known of the hall, to be set.
fn parts(section: &mut egui::Ui, layouts: &mut Layouts, centre: Point, model: Option<Rect>) -> Option<Ask> {
    let known = !layouts.hall()?.0.is_empty();
    let mut asked = None;
    if !known {
        section.weak("What objects are checked against: walls, pillars and areas kept clear. Nothing of it is known yet.");
        find_in_a_drawing(section, layouts, &mut asked);
    }
    asked = walls(section, layouts).or(asked);
    asked = entries(section, layouts, centre, model).or(asked.take());
    if known {
        section.horizontal_wrapped(|row| {
            if row.button("Show it whole").on_hover_text("Zooms so that the whole hall is in view.").clicked() {
                asked = Some(Ask::ShowWhole(Whole::Hall));
            }
            // In a layout on its own they can always be dragged.
            if layouts.alone().is_none() && layouts.hall().is_some_and(|(hall, _)| hall::items(hall) > 0) {
                asked = move_button(row, layouts, Moving::Hall, "Drag pillars and areas to where they belong. A click chooses one.").or(asked.take());
            }
        });
    }
    asked
}

/// The button that finds the hall in a drawing of the layout, asking which when it has several.
fn find_in_a_drawing(section: &mut egui::Ui, layouts: &Layouts, asked: &mut Option<Ask>) {
    const HINT: &str = "Reads the walls, the pillars and the areas kept clear from the drawing's layers you name.";
    match layouts.drawings_to_find_in().as_slice() {
        [] => {}
        [file] => {
            if section.button("Find it in the drawing\u{2026}").on_hover_text(HINT).clicked() {
                *asked = Some(Ask::Find(file.to_string()));
            }
        }
        files => {
            let menu = section.menu_button("Find it in a drawing\u{2026}", |menu| {
                for file in files {
                    if menu.button(*file).clicked() {
                        *asked = Some(Ask::Find(file.to_string()));
                    }
                }
            });
            menu.response.on_hover_text(HINT);
        }
    }
}

/// The outline, the walls' height and the distance to keep.
fn walls(section: &mut egui::Ui, layouts: &mut Layouts) -> Option<Ask> {
    let hall = layouts.hall()?.0;
    let (outline, mut height, mut clearance) = (hall.outline.clone(), hall.wall_height.unwrap_or_default(), hall.clearance);
    let rect = hall::rectangle(&outline);
    let mut save = false;
    let mut first = false;
    let mut set: Option<Vec<PlanPoint>> = None;
    section.horizontal_wrapped(|row| {
        row.label("Outline").on_hover_text("The inside of the hall's walls.");
        if outline.is_empty() || rect.is_some() {
            let [mut width, mut depth] = rect.map_or(layouts.new_outline, |rect| [rect.max.x - rect.min.x, rect.max.y - rect.min.y]);
            let least = if rect.is_some() { 0.1 } else { 0.0 };
            let along = length(row, &mut width, "", NOT_SET, least).on_hover_text("How long the hall is, along x.");
            row.label("\u{d7}");
            let across = length(row, &mut depth, "", NOT_SET, least).on_hover_text("How wide the hall is, along y.");
            if along.changed() || across.changed() {
                let min = rect.map_or(Point::default(), |rect| rect.min);
                if width > 0.0 && depth > 0.0 {
                    first = rect.is_none();
                    set = Some(hall::corners_of(Rect { min, max: Point { x: min.x + width, y: min.y + depth } }));
                } else {
                    layouts.new_outline = [width, depth];
                }
            }
            save |= ended(&along) | ended(&across);
        } else {
            row.weak(format!("{} corners", outline.len())).on_hover_text("An outline that isn't a rectangle is changed in the layout's file, or by an agent.");
        }
        if !outline.is_empty() && row.small_button("\u{d7}").on_hover_text("Take the outline away: the walls aren't known then.").clicked() {
            set = Some(Vec::new());
            save = true;
        }
    });
    if let Some(rect) = rect {
        section.horizontal_wrapped(|row| {
            row.label("Corner at").on_hover_text("Where its lower left corner lies in the layout.");
            let (mut x, mut y) = (rect.min.x, rect.min.y);
            let fields = [place(row, &mut x, "x "), place(row, &mut y, "y ")];
            if fields.iter().any(egui::Response::changed) {
                let max = Point { x: x + rect.max.x - rect.min.x, y: y + rect.max.y - rect.min.y };
                set = Some(hall::corners_of(Rect { min: Point { x, y }, max }));
            }
            save |= fields.iter().any(ended);
        });
    }
    let before = (height, clearance);
    section.horizontal_wrapped(|row| {
        row.label("Clearance").on_hover_text("The distance objects keep from the walls and the pillars.");
        save |= ended(&length(row, &mut clearance, "", "none", 0.0));
    });
    if !outline.is_empty() || height > 0.0 {
        section.horizontal_wrapped(|row| {
            row.label("Wall height").on_hover_text("For a view only: nothing is checked against it.");
            save |= ended(&length(row, &mut height, "", NOT_SET, 0.0));
        });
    }
    if set.is_some() || before != (height, clearance) {
        layouts.edit_hall(|hall| {
            hall.outline = set.unwrap_or(outline);
            hall.wall_height = (height > 0.0).then_some(height);
            hall.clearance = clearance;
        });
    }
    if first {
        layouts.new_outline = [0.0; 2];
        layouts.show_whole(Whole::Hall);
        save = true;
    }
    if save { layouts.save().map(Ask::Change) } else { None }
}

/// The pillars and the areas kept clear, the values of the one chosen, and adding one. `centre` is
/// the middle of the canvas and `model` the rectangle around the model on it.
fn entries(section: &mut egui::Ui, layouts: &mut Layouts, centre: Point, model: Option<Rect>) -> Option<Ask> {
    let mut asked = None;
    let mut choose = None;
    let hall = layouts.hall()?.0;
    let count = hall::items(hall);
    if count > 0 {
        section.add_space(4.0);
        section.label("Pillars and areas kept clear");
        let height = section.spacing().interact_size.y;
        let chosen = layouts.chosen();
        // One chosen on the canvas is brought into sight once.
        let seen = section.id().with("chosen seen");
        let anew = section.data(|data| data.get_temp::<Option<Item>>(seen)) != Some(chosen);
        section.data_mut(|data| data.insert_temp(seen, chosen));
        let mut list = egui::ScrollArea::vertical().id_salt("hall list").max_height(LIST_HEIGHT).auto_shrink([false, true]);
        if let Some(place) = chosen.filter(|_| anew).map(|item| hall::place_of(hall, item) as f32) {
            let spacing = section.spacing().item_spacing.y;
            list = list.vertical_scroll_offset((place * (height + spacing) - LIST_HEIGHT / 2.0).max(0.0));
        }
        list.show_rows(section, height, count, |list, rows| {
            for place in rows {
                let item = hall::item_at(hall, place);
                list.horizontal(|row| {
                    let (swatch, _) = row.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    let colour = if matches!(item, Item::Pillars(_)) { look::PILLAR } else { look::KEEP_CLEAR_EDGE };
                    row.painter().rect_filled(swatch, 2.0, painted(colour));
                    let button = egui::Button::selectable(chosen == Some(item), hall::words(hall, item)).truncate();
                    if row.add(button).clicked() {
                        choose = Some(if chosen == Some(item) { None } else { Some(item) });
                    }
                });
            }
        });
    }
    if let Some(choose) = choose {
        layouts.choose(choose);
    }
    if let Some(item) = layouts.chosen() {
        asked = section.indent("chosen", |fields| match item {
            Item::Pillars(index) => pillars(fields, layouts, index),
            Item::Area(index) => area(fields, layouts, index),
        }).inner;
    }
    if layouts.new_pillars.is_some() {
        return new_pillars(section, layouts, centre, model).or(asked);
    }
    section.horizontal_wrapped(|row| {
        if row.button("Add pillars\u{2026}").on_hover_text("A grid of them through the hall, or a single one.").clicked() {
            layouts.choose(None);
            layouts.new_pillars = Some(NewPillars::default());
            want_focus(row.ctx(), "pillar size");
        }
        if row.button("Add an area").on_hover_text("An area where no object may stand, such as an aisle.").clicked() {
            let middle = middle(layouts, centre);
            let change = layouts.add_to_hall(|hall| {
                hall.keep_clear.push(hall::new_area(hall, middle));
                Item::Area(hall.keep_clear.len() - 1)
            });
            want_focus(row.ctx(), "area name");
            asked = change.map(Ask::Change).or(asked.take());
        }
        // Without anything known it stands above.
        if layouts.hall().is_some_and(|(hall, _)| !hall.is_empty()) {
            find_in_a_drawing(row, layouts, &mut asked);
        }
    });
    asked
}

/// Where something new goes: the middle of the canvas, or of the hall when that is outside it.
fn middle(layouts: &Layouts, centre: Point) -> PlanPoint {
    let Some((hall, stands)) = layouts.hall() else { return PlanPoint::default() };
    let at = in_layout(centre, stands);
    match hall::around(hall.outline.iter().copied()) {
        Some(room) if at.x < room.min.x || at.x > room.max.x || at.y < room.min.y || at.y > room.max.y => PlanPoint { x: (room.min.x + room.max.x) / 2.0, y: (room.min.y + room.max.y) / 2.0 },
        _ => at,
    }
}

/// The floor pillars are to fill: the hall's, or without an outline what the model takes, or else
/// a small hall's.
fn room(layouts: &Layouts, model: Option<Rect>) -> Rect {
    let known = layouts.hall().and_then(|(hall, stands)| {
        hall::around(hall.outline.iter().copied()).or_else(|| {
            let model = model?;
            let corners = hall::corners_of(model).into_iter().map(|at| in_layout(Point { x: at.x, y: at.y }, stands));
            hall::around(corners)
        })
    });
    known.unwrap_or(Rect { min: Point::default(), max: Point { x: 48.0, y: 24.0 } })
}

/// Two lengths side by side, the second taking the first's as long as it has none.
fn both_ways(row: &mut egui::Ui, values: &mut [f64; 2], none: &'static str, least: f64) -> [egui::Response; 2] {
    let [x, y] = values;
    let first = length(row, x, "", none, least).on_hover_text("Along x.");
    if ended(&first) && *y == 0.0 {
        *y = *x;
    }
    row.label("\u{d7}");
    let second = length(row, y, "", none, least).on_hover_text("Along y.");
    [first, second]
}

/// The pillars being added.
fn new_pillars(section: &mut egui::Ui, layouts: &mut Layouts, centre: Point, model: Option<Rect>) -> Option<Ask> {
    let mut new = layouts.new_pillars?;
    let made = new.made(room(layouts, model), middle(layouts, centre));
    let mut add = false;
    let mut cancel = false;
    egui::Frame::group(section.style()).show(section, |form| {
        form.set_min_width(form.available_width());
        form.horizontal_wrapped(|row| {
            row.label("Size").on_hover_text("How thick a pillar is. Specifications often leave it out: ask for it.");
            let [first, _] = both_ways(row, &mut new.size, NOT_SET, 0.0);
            focus_all(row, &first, "pillar size", NOT_SET);
        });
        form.horizontal_wrapped(|row| {
            row.label("Every").on_hover_text("How far it is from the middle of one pillar to the next. Leave it out for a single pillar.");
            both_ways(row, &mut new.every, NOT_SET, 0.0);
        });
        match &made {
            Ok(pillars) => {
                let count = hall::count(pillars);
                form.weak(match pillars.place {
                    PillarPlace::At(_) => "A single pillar, to drag to its place.".to_string(),
                    PillarPlace::Grid { .. } => format!("{count} pillar{} through the hall.", plural(count)),
                });
            }
            Err(why) => drop(form.weak(*why)),
        }
        form.horizontal(|row| {
            add = row.add_enabled(made.is_ok(), egui::Button::new("Add")).clicked();
            cancel = row.button("Cancel").clicked();
        });
    });
    layouts.new_pillars = Some(new);
    if cancel {
        layouts.new_pillars = None;
    }
    let made = made.ok().filter(|_| add)?;
    let change = layouts.add_to_hall(|hall| {
        hall.pillars.push(made);
        Item::Pillars(hall.pillars.len() - 1)
    });
    change.map(Ask::Change)
}

/// The values of the chosen pillars.
fn pillars(fields: &mut egui::Ui, layouts: &mut Layouts, index: usize) -> Option<Ask> {
    let mut pillars = *layouts.hall()?.0.pillars.get(index)?;
    let before = pillars;
    let mut save = false;
    fields.horizontal_wrapped(|row| {
        row.label("Size").on_hover_text("How thick a pillar is.");
        let mut size = [pillars.size.x, pillars.size.y];
        save |= both_ways(row, &mut size, "", 0.01).iter().any(ended);
        pillars.size = PlanPoint { x: size[0], y: size[1] };
    });
    if let PillarPlace::Grid { every, from, .. } = pillars.place {
        let (columns, rows) = pillars.counts();
        let (mut apart, mut numbers) = ([every.x, every.y], (columns, rows));
        fields.horizontal_wrapped(|row| {
            row.label("Every").on_hover_text("How far it is from the middle of one pillar to the next.");
            save |= both_ways(row, &mut apart, "", 0.01).iter().any(ended);
        });
        fields.horizontal_wrapped(|row| {
            row.label("Number").on_hover_text("How many there are along x and along y.");
            let mut number = |row: &mut egui::Ui, value: &mut usize, others: usize| {
                let field = row.add(egui::DragValue::new(value).speed(0.05).range(1..=(hall::MOST_PILLARS / others.max(1)).max(1)).update_while_editing(false));
                save |= ended(&field);
            };
            number(row, &mut numbers.0, rows);
            row.label("\u{d7}");
            number(row, &mut numbers.1, numbers.0);
        });
        if (apart, numbers) != ([every.x, every.y], (columns, rows)) {
            pillars.place = hall::grid(PlanPoint { x: apart[0], y: apart[1] }, from, numbers);
        }
    }
    let at = hall::first(&pillars);
    let mut to = at;
    fields.horizontal_wrapped(|row| {
        match pillars.place {
            PillarPlace::At(_) => row.label("At").on_hover_text("Where its middle is in the layout."),
            PillarPlace::Grid { .. } => row.label("From").on_hover_text("Where the middle of the first is in the layout, the one with the smallest x and y."),
        };
        save |= ended(&place(row, &mut to.x, "x ")) | ended(&place(row, &mut to.y, "y "));
    });
    fields.horizontal_wrapped(|row| {
        row.label("Height").on_hover_text("Only for pillars that something may stand over.");
        let mut height = pillars.height.unwrap_or_default();
        save |= ended(&length(row, &mut height, "", "to the roof", 0.0));
        pillars.height = (height > 0.0).then_some(height);
    });
    let mut one = Hall { pillars: vec![pillars], ..Hall::default() };
    if to != at {
        hall::shift(&mut one, Item::Pillars(0), PlanPoint { x: to.x - at.x, y: to.y - at.y });
    }
    if one.pillars[0] != before {
        layouts.edit_hall(|hall| hall.pillars[index] = one.pillars[0]);
    }
    remove_or_save(fields, layouts, save)
}

/// The values of the chosen area.
fn area(fields: &mut egui::Ui, layouts: &mut Layouts, index: usize) -> Option<Ask> {
    let hall = layouts.hall()?.0;
    let mut area = hall.keep_clear.get(index)?.clone();
    let mut typed = layouts.area_typed.clone().unwrap_or_else(|| area.name.clone());
    let problem = hall::area_name_problem(hall, index, &typed);
    let before = area.clone();
    let mut save = false;
    fields.horizontal(|row| {
        row.label("Name");
        let field = row.add(egui::TextEdit::singleline(&mut typed).desired_width(f32::INFINITY));
        focus_all(row, &field, "area name", &typed);
        if field.changed() {
            layouts.area_typed = Some(typed.clone());
        }
        if field.lost_focus() {
            layouts.area_typed = None;
            if problem.is_none() {
                area.name = typed.trim().to_string();
                save = true;
            }
        }
    });
    if let Some(problem) = problem {
        prose_in(fields, &problem, c32(pal().problem));
    }
    let rect = hall::rectangle(&area.area);
    if let Some(around) = hall::around(area.area.iter().copied()) {
        let (mut x, mut y) = (around.min.x, around.min.y);
        let (mut size, held) = ([around.max.x - around.min.x, around.max.y - around.min.y], around.min);
        fields.horizontal_wrapped(|row| {
            row.label("Size");
            if rect.is_some() {
                save |= both_ways(row, &mut size, "", 0.01).iter().any(ended);
            } else {
                row.weak(format!("{} corners", area.area.len())).on_hover_text("An area that isn't a rectangle is changed in the layout's file, or by an agent.");
            }
        });
        fields.horizontal_wrapped(|row| {
            row.label("Corner at").on_hover_text("Where its lower left corner lies in the layout.");
            save |= ended(&place(row, &mut x, "x ")) | ended(&place(row, &mut y, "y "));
        });
        if rect.is_some() {
            area.area = hall::corners_of(Rect { min: Point { x, y }, max: Point { x: x + size[0], y: y + size[1] } });
            // The same rectangle keeps its corners as the file has them.
            if hall::rectangle(&area.area) == rect {
                area.area = before.area.clone();
            }
        } else if (x, y) != (held.x, held.y) {
            area.area.iter_mut().for_each(|corner| (corner.x, corner.y) = (corner.x + x - held.x, corner.y + y - held.y));
        }
    }
    fields.horizontal_wrapped(|row| {
        row.label("Up to").on_hover_text("How far up it is kept clear: something higher, such as a conveyor overhead, may cross it.");
        let mut up_to = area.up_to.unwrap_or_default();
        save |= ended(&length(row, &mut up_to, "", "all the way", 0.0));
        area.up_to = (up_to > 0.0).then_some(up_to);
    });
    if area != before {
        layouts.edit_hall(|hall| hall.keep_clear[index] = area);
    }
    remove_or_save(fields, layouts, save)
}

fn remove_or_save(fields: &mut egui::Ui, layouts: &mut Layouts, save: bool) -> Option<Ask> {
    if fields.button("Remove").on_hover_text("Undo beside the layout's name brings it back.").clicked() {
        return layouts.remove_chosen().map(Ask::Change);
    }
    if save { layouts.save().map(Ask::Change) } else { None }
}

/// The open model's objects that don't fit in the hall, each a link that shows it.
fn out_of_place(section: &mut egui::Ui, ui: &mut Ui) {
    let ids: Vec<u32> = ui.out_of_place.ids().filter(|&id| (id as usize) < ui.view.objects().len()).collect();
    if ids.is_empty() {
        return;
    }
    section.add_space(4.0);
    let count = ids.len();
    prose_in(section, &format!("{count} object{} {} fit in it:", plural(count), if count == 1 { "doesn't" } else { "don't" }), c32(pal().note));
    let mut clicked = None;
    let height = section.spacing().interact_size.y;
    egui::ScrollArea::vertical().id_salt("out of place").max_height(LIST_HEIGHT).auto_shrink([false, true]).show_rows(section, height, count, |list, rows| {
        for &id in &ids[rows] {
            let button = egui::Button::selectable(ui.view.selection().contains(&id), &ui.view.objects()[id as usize].name).truncate();
            let row = list.add(button).on_hover_ui(|hover| {
                hover.set_max_width(crate::HOVER_WIDTH);
                for why in ui.out_of_place.why(ui.workspace.model(), id) {
                    prose_in(hover, &why, c32(pal().note));
                }
            });
            if row.clicked() {
                clicked = Some(id);
            }
        }
    });
    if let Some(id) = clicked {
        crate::select_and_follow(ui, id);
    }
}

pub fn painted([r, g, b, solid]: look::Colour) -> egui::Color32 {
    let [r, g, b, solid] = [r, g, b, solid].map(|channel| (channel * 255.0).round() as u8);
    egui::Color32::from_rgba_unmultiplied(r, g, b, solid)
}

/// The areas' names in their middles on the canvas, where there is room for them.
pub fn names(ctx: &egui::Context, layouts: &Layouts, camera: &ViewCamera, canvas: egui::Rect) {
    let Some((hall, stands)) = layouts.hall_on_canvas() else { return };
    if hall.keep_clear.is_empty() {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::new("area names"))).with_clip_rect(canvas);
    let size = Point { x: canvas.width() as f64, y: canvas.height() as f64 };
    let [r, g, b, _] = look::KEEP_CLEAR_EDGE;
    let colour = painted([r, g, b, 1.0]);
    for area in &hall.keep_clear {
        let on_canvas = area.area.iter().map(|&corner| {
            let at = stands.map_or(corner, |stands| stands.in_model(corner));
            let at = camera.to_screen(Point { x: at.x, y: at.y }, size);
            PlanPoint { x: at.x, y: at.y }
        });
        let corners: Vec<PlanPoint> = on_canvas.collect();
        let Some(Rect { min, max }) = hall::around(corners.iter().copied()) else { continue };
        if max.x < 0.0 || max.y < 0.0 || min.x > size.x || min.y > size.y {
            continue;
        }
        let count = corners.len() as f64;
        let middle = corners.iter().fold(Point::default(), |sum, corner| Point { x: sum.x + corner.x / count, y: sum.y + corner.y / count });
        let name = painter.layout_no_wrap(area.name.clone(), egui::FontId::proportional(crabsim_ui::theme::TEXT_SIZE), colour);
        if f64::from(name.size().x) <= max.x - min.x && f64::from(name.size().y) <= max.y - min.y {
            let at = canvas.min + egui::vec2(middle.x as f32, middle.y as f32) - name.size() / 2.0;
            painter.galley(at, name, colour);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsim_catalogue::{Catalogue, Settings, Source};

    /// A row wider than the left panel makes it grow, and it stays so.
    #[test]
    fn the_hall_stays_within_the_left_panel() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-hall-width-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("layouts")).unwrap();
        let layout = r#"{ "layout_version": 1, "hall": {
            "outline": [[-120.25, -48.75], [128.5, -48.75], [128.5, 129.25], [-120.25, 129.25]],
            "wall_height": 12.25,
            "pillars": [{ "size": [0.555, 0.555], "every": [12.25, 12.25], "from": [-108.25, -36.25], "to": [111.5, 110.75], "height": 4.55 }],
            "keep_clear": [{ "name": "The aisle for the forklifts along the northern wall", "area": [[-110.25, 80.5], [120.5, 80.5], [120.5, 84.25], [-110.25, 84.25]], "up_to": 4.55 }],
            "clearance": 0.55
        } }"#;
        std::fs::write(folder.join("layouts/hall.json"), layout).unwrap();
        let mut settings = Settings::new(folder.clone(), Source::Cli);
        settings.home = Some(folder.join("home"));
        let catalogue = Catalogue::open(settings).unwrap();
        let mut layouts = Layouts::default();
        layouts.stand(Some(&folder), Some(&crabsim_model::LayoutUse::new("hall".to_string())));
        while let Some(next) = layouts.next(true) {
            layouts.came(crabsim_ui::layouts::read(&catalogue, &next));
        }
        let ctx = egui::Context::default();
        crate::style_context(&ctx, crabsim_ui::theme::Theme::Dark);
        // The panel at its least, less its margins, and as it opens.
        for width in [160.0, 244.0] {
            for shown in 0..3 {
                layouts.choose([Some(Item::Pillars(0)), Some(Item::Area(0)), None][shown]);
                layouts.new_pillars = (shown == 2).then_some(NewPillars { size: [0.555; 2], every: [12.25; 2] });
                let mut took = 0.0;
                for _ in 0..3 {
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 1200.0));
                    drop(ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |root| {
                        root.set_max_width(width);
                        root.push_id((shown, width as i32), |panel| header(layouts.hall().unwrap().0).show(panel, |section| parts(section, &mut layouts, Point::default(), None)));
                        took = root.min_rect().width();
                    }));
                }
                assert!(took <= width + 0.5, "{shown} takes {took} of {width}");
            }
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
