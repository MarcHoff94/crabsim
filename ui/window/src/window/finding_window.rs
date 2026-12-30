//! Drawing the window that finds a layout's hall in one of its drawings (ADR 0046, spec issue 416,
//! L11): the drawing's layers, each with what it holds and ticks for what it shows, and what was
//! found in them, to be taken into the hall or not. The canvas shows it meanwhile
//! (`Layouts::hall_on_canvas`). What it says and does is worked out in `crate::finding`.

use crate::window::hall_section::painted;
use crate::window::layout_windows::Ask;
use crate::window::{above_the_bar, c32, canvas_with_bar, focus_if_wanted, pal, prose_in, spinner, theme, Ui};
use crabsim_top_view::look;
use crate::finding::{words, Finding, Shows};
use crate::layouts::Layouts;

/// How wide the window is, and the columns of its layers beside their names.
const WIDTH: f32 = 520.0;
const HOLDS: f32 = 170.0;
const TICK: f32 = 52.0;

/// The most and the least height of the list of layers, the least also on a small canvas.
const LAYERS_HEIGHT: f32 = 300.0;
const LEAST_HEIGHT: f32 = 90.0;

/// The room kept for what is under the list.
const FOUND_HEIGHT: f32 = 230.0;

/// From how many layers on there is a field to find one.
const MANY_LAYERS: usize = 12;

/// How tall the notes on what was found get before they scroll.
const NOTES_HEIGHT: f32 = 84.0;

/// How long an answer may take before a spinner says that it is worked out: one that is there at
/// once would only flicker.
const SOON: std::time::Duration = std::time::Duration::from_millis(150);

/// How much of the canvas's right the window takes where it opens, as far as the rest is still the
/// larger part: what is found shows beside it then.
pub fn takes(canvas: egui::Rect) -> f32 {
    let taken = WIDTH + 50.0;
    if canvas.width() >= 2.0 * taken { taken } else { 0.0 }
}

pub fn window_id() -> egui::Id {
    egui::Id::new("find the hall window")
}

/// Its title, for its title row and the window bar.
pub fn title(finding: &Finding) -> String {
    format!("Find the hall in {}", finding.file)
}

/// Draws the window while a hall is looked for. Returns what was asked for.
pub fn window(ctx: &egui::Context, ui: &mut Ui, canvas: egui::Rect) -> Option<Ask> {
    ui.layouts.finding()?;
    let id = window_id();
    let at = egui::pos2((canvas.right() - WIDTH - 30.0).max(canvas.left() + 10.0), canvas.top() + 56.0);
    let window = egui::Window::new("Find the hall").title_bar(false).id(id).default_pos(at).resizable(false);
    let shown = above_the_bar(ctx, window, id, canvas_with_bar(ui)).show(ctx, |area| {
        area.set_width(WIDTH.min(canvas.width() - 40.0));
        contents(area, &mut ui.layouts, canvas.height() - 90.0)
    });
    shown?.inner?
}

/// The window's contents, at most `room` high where that can be.
pub fn contents(area: &mut egui::Ui, layouts: &mut Layouts, room: f32) -> Option<Ask> {
    let mut asked = None;
    let title = title(layouts.finding()?);
    area.horizontal(|row| {
        row.with_layout(egui::Layout::right_to_left(egui::Align::Center), |row| {
            if row.small_button("\u{d7}").on_hover_text("Leaves the hall as it is.").clicked() {
                asked = Some(Ask::StopFinding);
            }
            row.with_layout(egui::Layout::left_to_right(egui::Align::Center), |row| {
                row.add(egui::Label::new(egui::RichText::new(title).strong().size(theme::TEXT_SIZE + 2.0)).truncate().selectable(false));
            });
        });
    });
    area.separator();
    let ready = match layouts.layers_to_find_in() {
        None => {
            area.horizontal(|row| {
                spinner(row);
                row.weak("Reading the drawing\u{2026}");
            });
            return asked;
        }
        Some(Err(why)) => {
            prose_in(area, &why, c32(pal().problem));
            return asked;
        }
        Some(Ok(ready)) => ready.clone(),
    };
    area.label("Tick the layers that show the walls, the pillars and the areas kept clear. Point at a layer to see it alone on the canvas.");
    area.add_space(4.0);
    layers(area, layouts, &ready.contents.layers, (room - FOUND_HEIGHT).clamp(LEAST_HEIGHT, LAYERS_HEIGHT));
    area.separator();
    found(area, layouts).or(asked)
}

/// The list of layers under its heads, which stay in sight.
fn layers(area: &mut egui::Ui, layouts: &mut Layouts, layers: &[crate::drawing_files::LayerIn], height: f32) {
    let wanted = if layers.len() >= MANY_LAYERS {
        let field = area.add(egui::TextEdit::singleline(&mut layouts.find_hall_layer).hint_text("Find a layer").desired_width(f32::INFINITY));
        focus_if_wanted(area, &field, "hall layer");
        layouts.find_hall_layer.trim().to_lowercase()
    } else {
        String::new()
    };
    let shown: Vec<usize> = (0..layers.len()).filter(|&layer| wanted.is_empty() || layers[layer].name.to_lowercase().contains(&wanted)).collect();
    if let Some(why) = layouts.finding().and_then(Finding::holds_problem) {
        prose_in(area, why, c32(pal().problem));
    }
    if shown.is_empty() {
        area.weak("No layer has this in its name.");
    }
    let row_height = area.spacing().interact_size.y;
    let gap = area.spacing().item_spacing.x;
    // The bar beside the list takes room of its own, so that it covers no tick.
    let bar = area.spacing().scroll.bar_width + 6.0;
    let name_width = area.available_width() - bar - HOLDS - 3.0 * TICK - 4.0 * gap;
    let cell = |row: &mut egui::Ui, width: f32, layout: egui::Layout, draw: &mut dyn FnMut(&mut egui::Ui)| {
        row.allocate_ui_with_layout(egui::vec2(width, row_height), layout, |cell| {
            cell.set_min_width(width);
            draw(cell);
        });
    };
    let (left, middle) = (egui::Layout::left_to_right(egui::Align::Center), egui::Layout::centered_and_justified(egui::Direction::LeftToRight));
    area.horizontal(|row| {
        cell(row, name_width, left, &mut |cell| drop(cell.weak("Layer")));
        cell(row, HOLDS, left, &mut |cell| drop(cell.weak("What is on it")));
        for shows in Shows::ALL {
            cell(row, TICK, middle, &mut |cell| drop(cell.weak(shows.name()).on_hover_text(shows.about())));
        }
    });
    let (mut ticked, mut pointed) = (None, None);
    let list = egui::ScrollArea::vertical().id_salt("hall layers").max_height(height).auto_shrink([false, true]);
    list.show_rows(area, row_height, shown.len(), |list, rows| {
        let Some(finding) = layouts.finding() else { return };
        for &layer in &shown[rows] {
            let layer = &layers[layer];
            let holds = finding.holds(&layer.name);
            let row = list.horizontal(|row| {
                cell(row, name_width, left, &mut |cell| {
                    let (swatch, _) = cell.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    cell.painter().rect(swatch, 2.0, c32(layer.colour), egui::Stroke::new(1.0, c32(pal().outline)), egui::StrokeKind::Inside);
                    cell.add(egui::Label::new(layer.name.as_str()).truncate().selectable(false));
                });
                cell(row, HOLDS, left, &mut |cell| {
                    let Some(holds) = holds else { return };
                    let words = egui::Label::new(egui::RichText::new(&holds.short).weak()).truncate().show_tooltip_when_elided(false).selectable(false);
                    cell.add(words).on_hover_ui(|hover| {
                        hover.set_max_width(crate::window::HOVER_WIDTH);
                        holds.all.iter().for_each(|line| drop(hover.label(line)));
                    });
                });
                for shows in Shows::ALL {
                    cell(row, TICK, middle, &mut |cell| {
                        let mut on = finding.is_ticked(&layer.name, shows);
                        let tick = cell.checkbox(&mut on, "");
                        tick.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, format!("{} on {}", shows.name(), layer.name)));
                        if tick.changed() {
                            ticked = Some((layer.name.clone(), shows, on));
                        }
                    });
                }
            });
            // The whole row, up to the next one, so that nothing flickers on the way down.
            let rect = egui::Rect::from_x_y_ranges(list.max_rect().x_range(), row.response.rect.y_range()).expand2(egui::vec2(0.0, list.spacing().item_spacing.y / 2.0));
            if list.rect_contains_pointer(rect) {
                pointed = Some(layer.name.clone());
            }
        }
    });
    layouts.point_at_layer(pointed.as_deref());
    if let Some((layer, shows, on)) = ticked {
        layouts.tick_layer(&layer, shows, on);
    }
}

/// What was found in the layers ticked, and taking it.
fn found(area: &mut egui::Ui, layouts: &mut Layouts) -> Option<Ask> {
    let finding = layouts.finding()?;
    let looking = finding.looking();
    let mut keep = None;
    if finding.nothing_ticked() {
        area.weak("What is found shows here and on the canvas, for you to check against the drawing. Nothing changes until you use it.");
    }
    match finding.found() {
        None => {}
        Some(Err(why)) => drop(prose_in(area, why, c32(pal().problem))),
        Some(Ok(found)) => {
            for (shows, words) in words(&found.hall) {
                area.horizontal(|row| {
                    let (swatch, _) = row.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                    row.painter().rect_filled(swatch, 2.0, painted(colour(shows)));
                    row.add(egui::Label::new(words).wrap());
                });
            }
            if !found.notes.is_empty() {
                egui::ScrollArea::vertical().id_salt("notes on the hall").max_height(NOTES_HEIGHT).auto_shrink([false, true]).show(area, |notes| {
                    found.notes.iter().for_each(|note| drop(prose_in(notes, note, c32(pal().note))));
                });
            }
            let there = layouts.hall().map(|(hall, _)| hall)?;
            let (gone, can_stay) = finding.replaces(there);
            if !gone.is_empty() {
                area.label(format!("It takes the place of {} the hall has now.", listed(&gone)));
            }
            if can_stay {
                let mut kept = finding.keeps();
                if area.checkbox(&mut kept, "Keep the hall's own pillars and areas beside it").changed() {
                    keep = Some(kept);
                }
            }
        }
    }
    let can = finding.can_be_used();
    let mut asked = None;
    area.add_space(4.0);
    area.horizontal(|row| {
        let hint = "Tick a layer something is found on first.";
        if row.add_enabled(can, egui::Button::new("Use it as the hall")).on_hover_text("Saves it in the layout. Undo beside the layout's name takes it back.").on_disabled_hover_text(hint).clicked() {
            asked = Some(Ask::UseFound);
        }
        if row.button("Cancel").on_hover_text("Leaves the hall as it is. Esc does the same.").clicked() {
            asked = Some(Ask::StopFinding);
        }
        if let Some(looking) = looking {
            if looking >= SOON {
                spinner(row);
                row.weak("Looking\u{2026}");
            } else {
                row.ctx().request_repaint_after(SOON - looking);
            }
        }
    });
    if let Some(keep) = keep {
        layouts.keep_beside_found(keep);
    }
    asked
}

/// The colour the canvas shows it in.
fn colour(shows: Shows) -> look::Colour {
    match shows {
        Shows::Walls => look::WALLS,
        Shows::Pillars => look::PILLAR,
        Shows::KeepClear => look::KEEP_CLEAR_EDGE,
    }
}

/// Such as `the outline, 15 pillars and 2 areas`.
fn listed(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsim_catalogue::{Catalogue, Settings, Source};
    use std::time::{Duration, Instant};

    /// The window as it is drawn, with the hall looked for in the reader's test plant, of which
    /// crabsim leaves out much and says so.
    #[test]
    fn a_click_ticks_a_layer_and_everything_stays_within_the_window() {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-finding-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("layouts/drawings")).unwrap();
        std::fs::copy(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../dxf/tests/files/plant.dxf"), folder.join("layouts/drawings/plant.dxf")).unwrap();
        let layout = r#"{ "layout_version": 1, "drawings": [{ "file": "plant.dxf" }], "hall": {
            "outline": [[0, 0], [10, 0], [10, 10], [0, 10]], "pillars": [{ "size": [0.4, 0.4], "every": [12, 12], "from": [6, 6], "to": [30, 18] }],
            "keep_clear": [{ "name": "Charging", "area": [[50, 2], [58, 2], [58, 5], [50, 5]] }] } }"#;
        std::fs::write(folder.join("layouts/plant.json"), layout).unwrap();
        let mut settings = Settings::new(folder.clone(), Source::Cli);
        settings.home = Some(folder.join("home"));
        let catalogue = Catalogue::open(settings).unwrap();
        let mut layouts = Layouts::default();
        let stands = crabsim_model::LayoutUse::new("plant".to_string());
        let follow = |layouts: &mut Layouts, what: &str, done: &dyn Fn(&Layouts) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !done(layouts) {
                assert!(Instant::now() < deadline, "{what}");
                layouts.stand(Some(&(&folder).into()), Some(&stands));
                while let Some(next) = layouts.next(false) {
                    layouts.came(crate::layouts::read(&catalogue, &next));
                }
                layouts.read_drawings(None);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        follow(&mut layouts, "the drawing is read", &|layouts| !layouts.drawings_to_find_in().is_empty());
        layouts.begin_finding("plant.dxf");
        follow(&mut layouts, "what the layers hold", &|layouts| layouts.finding().unwrap().holds("A-COLS").is_some());

        let ctx = egui::Context::default();
        crate::window::style_context(&ctx, crate::theme::Theme::Dark);
        ctx.enable_accesskit();
        // A frame of the window, with how wide it is and where its ticks are.
        let frame = |layouts: &mut Layouts, events: Vec<egui::Event>| {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 900.0));
            let (mut took, mut asked) = (egui::Vec2::ZERO, None);
            let output = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), events, ..Default::default() }, |root| {
                root.set_max_width(WIDTH);
                asked = contents(root, layouts, 700.0);
                took = root.min_rect().size();
            });
            let nodes = output.platform_output.accesskit_update.map(|update| update.nodes).unwrap_or_default();
            let at = |label: &str| {
                let bounds = nodes.iter().find(|(_, node)| node.label() == Some(label)).unwrap_or_else(|| panic!("no {label}")).1.bounds().unwrap();
                egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32)
            };
            let places = [at("Walls on A-WALL"), at("Pillars on A-COLS"), at("Areas on A-AREA"), at("Use it as the hall")];
            (took, places, asked)
        };
        let click = |layouts: &mut Layouts, at: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            frame(layouts, vec![egui::Event::PointerMoved(at)]);
            frame(layouts, vec![button(true)]);
            frame(layouts, vec![button(false)]).2
        };
        frame(&mut layouts, Vec::new());
        let (took, [walls, pillars, areas, using], _) = frame(&mut layouts, Vec::new());
        assert!(took.x <= WIDTH + 0.5, "{took}");
        assert!(click(&mut layouts, using).is_none(), "there is nothing to use yet");
        for at in [walls, pillars, areas] {
            click(&mut layouts, at);
        }
        let finding = layouts.finding().unwrap();
        assert!(finding.is_ticked("A-WALL", Shows::Walls) && finding.is_ticked("A-COLS", Shows::Pillars) && finding.is_ticked("A-AREA", Shows::KeepClear));
        follow(&mut layouts, "the hall is found", &|layouts| layouts.finding().unwrap().can_be_used());
        let mut took = Vec::new();
        for _ in 0..4 {
            took.push(frame(&mut layouts, Vec::new()).0);
        }
        assert!(took.iter().all(|took| took.x <= WIDTH + 0.5 && took.y <= 700.0) && took[2] == took[3], "{took:?}");
        let using = frame(&mut layouts, Vec::new()).1[3];
        assert!(matches!(click(&mut layouts, using), Some(Ask::UseFound)));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
