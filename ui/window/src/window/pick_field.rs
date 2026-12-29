//! Drawing the list one can pick from or type in (ADR 0045), and the fields that fit a value's
//! type (ADR 0044): a tick box, a menu of an enum's words, the list, or a text field with its
//! unit. What a list offers and takes is worked out in `crate::pick`, and what a field holds
//! in `crate::value_types`.

use crate::window::{c32, focus_if_wanted, left, pal};
use crabsim_model::Type;
use crate::pick::{shown_as, Entries, Entry, Leaving, Left, Picking};
use crate::value_types::{how_typed, unit, Drawn, Part, TypeLabel};
use std::sync::Arc;

/// How high an entry is, how many show before the list scrolls, and how wide the list is at least.
const ROW: f32 = 20.0;
const ROWS: usize = 12;
const LIST_WIDTH: f32 = 280.0;
const WIDEST_LIST: f32 = 460.0;

/// How long the field says that what was typed names nothing, in seconds.
const SAID_FOR: f64 = 5.0;

/// A field that opens a list to pick from or type in.
pub struct PickField<'a> {
    /// What it holds now, one of the entries' values, and how that shows.
    pub value: &'a str,
    pub shown: &'a str,
    /// What it shows holding nothing.
    pub hint: &'a str,
    pub hover: &'a str,
    pub width: f32,
    /// How high it is at least, to stand in a row with higher ones.
    pub height: f32,
    /// What the window's wish to give a field the keyboard calls this one.
    pub focus: Option<&'a str>,
}

/// An open list as it is drawn.
#[derive(Clone, Default)]
pub struct OpenList {
    pub picking: Picking,
    /// How far it is scrolled.
    offset: f32,
    /// Whether it was drawn before, and whether it is to scroll to the marked entry.
    drawn: bool,
    follow: bool,
    /// How many letters its longest entry has, so that it opens wide enough to read each.
    longest: usize,
}

impl OpenList {
    pub fn new(picking: Picking) -> OpenList {
        let longest = (0..picking.len()).filter_map(|row| picking.row(row)).map(|entry| entry.name.chars().count() + entry.says.chars().count()).max().unwrap_or(0);
        OpenList { picking, longest, ..OpenList::default() }
    }

    /// Narrows it to what is typed, its beginning in view.
    pub fn narrow(&mut self, typed: &str) {
        self.picking.narrow(typed);
        self.follow = true;
    }
}

/// What a field keeps between frames: its open list, or what it last said wasn't in the list.
#[derive(Clone, Default)]
struct State {
    open: Option<OpenList>,
    said: Option<(String, f64)>,
}

/// What came of drawing a field that opens a list.
#[derive(Debug, Default, PartialEq)]
pub struct Picked {
    /// The value picked, once, where it is another than it held.
    pub value: Option<String>,
    /// An entry was taken by Enter or a click, the one it held too, and the field let go of the
    /// keyboard, which no other has now. Tab gives it to the next field by itself.
    pub done: bool,
}

/// Draws the field, and its list while it is open. `entries` is asked for only when the list
/// opens. Returns the value picked, once.
pub fn pick_field(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, field: &PickField<'_>, entries: impl FnOnce() -> Entries) -> Option<String> {
    pick_in_a_row(ui, salt, field, entries).value
}

/// As `pick_field`, for one of several fields filled one after the other: says when the next is to
/// take the keyboard, without which what is typed next goes to the canvas as commands.
pub fn pick_in_a_row(ui: &mut egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug, field: &PickField<'_>, entries: impl FnOnce() -> Entries) -> Picked {
    let id = ui.make_persistent_id(salt);
    let mut state: State = ui.data_mut(|data| data.remove_temp(id)).unwrap_or_default();
    if let Some(list) = &mut state.open {
        step(ui, id, list);
    }
    let open = state.open.is_some();
    let mut text = state.open.as_ref().map_or(field.shown, |list| list.picking.typed()).to_string();
    // Open, it is empty for typing, what it holds greyed out behind.
    let hint = if open && !field.shown.is_empty() { field.shown } else { field.hint };
    let margin = egui::Margin { left: 4, right: 16, top: 2, bottom: 2 };
    let edit = egui::TextEdit::singleline(&mut text).id(id).hint_text(hint).margin(margin).desired_width(field.width).min_size(egui::vec2(field.width, field.height)).vertical_align(egui::Align::Center);
    let response = ui.add(edit);
    let corner = egui::pos2(response.rect.right() - 9.0, response.rect.center().y);
    ui.painter().text(corner, egui::Align2::CENTER_CENTER, "\u{25be}", egui::TextStyle::Small.resolve(ui.style()), ui.visuals().weak_text_color());
    if let Some(key) = field.focus {
        focus_if_wanted(ui, &response, key);
    }
    if !open && (response.gained_focus() || response.changed()) {
        let mut list = OpenList::new(Picking::open(entries(), field.value));
        if response.changed() {
            list.narrow(&text);
        }
        state = State { open: Some(list), said: None };
        ui.ctx().request_repaint();
    } else if response.changed()
        && let Some(list) = &mut state.open
    {
        list.narrow(&text);
    }
    let mut picked = Picked::default();
    if let Some(open) = &mut state.open {
        let (clicked, over) = list(ui, id, response.rect, open);
        let picking = &open.picking;
        let left = if let Some(place) = clicked {
            Some(Left::Takes(place))
        } else if response.lost_focus() && !over {
            Some(picking.leave(how_left(ui)))
        } else if !response.has_focus() && !response.gained_focus() {
            // Scrolling the list by its bar takes the keyboard, which goes back to the field.
            if over {
                response.request_focus();
                None
            } else {
                ui.input(|input| input.pointer.any_pressed()).then(|| picking.leave(Leaving::Elsewhere))
            }
        } else {
            None
        };
        // A name that isn't in the list, by Enter: the list says so, and the field keeps the
        // keyboard to put it right.
        let unknown_entered = matches!(left, Some(Left::Unknown(_))) && how_left(ui) == Leaving::Enter;
        if unknown_entered {
            response.request_focus();
        }
        if let Some(left) = left.filter(|_| !unknown_entered) {
            match left {
                Left::Takes(place) => {
                    picked.value = picking.entry(place).map(|entry| entry.value.clone()).filter(|value| value != field.value);
                    picked.done = clicked.is_some() || how_left(ui) == Leaving::Enter;
                }
                Left::Keeps => {}
                Left::Unknown(typed) => state.said = Some((typed, ui.input(|input| input.time) + SAID_FOR)),
            }
            state.open = None;
            if clicked.is_some() {
                response.surrender_focus();
            }
        }
    }
    match &state.said {
        Some((typed, until)) if ui.input(|input| input.time) < *until => says_unknown(ui, id, response.rect, typed, *until),
        _ => state.said = None,
    }
    if state.open.is_some() || state.said.is_some() {
        ui.data_mut(|data| data.insert_temp(id, state));
    } else if !field.hover.is_empty() {
        response.on_hover_text(field.hover);
    }
    picked
}

/// Moves in the list by Up, Down, Page Up and Page Down.
pub fn step(ui: &egui::Ui, id: egui::Id, list: &mut OpenList) {
    use egui::{Key, Modifiers};
    if !ui.memory(|memory| memory.has_focus(id)) {
        return;
    }
    let by = ui.input_mut(|input| {
        let mut by = 0;
        for (key, rows) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1), (Key::PageUp, 1 - ROWS as isize), (Key::PageDown, ROWS as isize - 1)] {
            by += rows * input.count_and_consume_key(Modifiers::NONE, key) as isize;
        }
        by
    });
    if by != 0 {
        list.picking.step(by);
        list.follow = true;
    }
}

/// How the keyboard left a field just now.
fn how_left(ui: &egui::Ui) -> Leaving {
    ui.input(|input| {
        if input.key_pressed(egui::Key::Escape) {
            Leaving::Esc
        } else if input.key_pressed(egui::Key::Enter) {
            Leaving::Enter
        } else if input.key_pressed(egui::Key::Tab) {
            Leaving::Tab
        } else {
            Leaving::Elsewhere
        }
    })
}

/// The open list under its `field`, or above it where there is no room, with only the rows in
/// view drawn. Returns the place of the entry clicked, and whether the pointer is over the list.
pub fn list(ui: &egui::Ui, id: egui::Id, field: egui::Rect, list: &mut OpenList) -> (Option<usize>, bool) {
    let rows = list.picking.len().clamp(1, ROWS);
    let height = rows as f32 * ROW;
    let above = field.bottom() + height + 16.0 > ui.ctx().content_rect().bottom() && field.top() - height - 16.0 > ui.ctx().content_rect().top();
    let (at, pivot) = if above { (field.left_top(), egui::Align2::LEFT_BOTTOM) } else { (field.left_bottom(), egui::Align2::LEFT_TOP) };
    // Opened, it shows what is chosen now; marked by the keys, it follows.
    let opened = !std::mem::replace(&mut list.drawn, true);
    let follow = std::mem::take(&mut list.follow) || opened;
    // About as wide as its letters are drawn, with room between a name and what it says.
    let wide = (list.longest as f32 * 7.2 + 36.0).clamp(LIST_WIDTH, WIDEST_LIST);
    let OpenList { picking, offset, .. } = list;
    let mut clicked = None;
    let shown = egui::Area::new(id.with("list")).order(egui::Order::Foreground).fixed_pos(at).pivot(pivot).fade_in(false).show(ui.ctx(), |area| {
        egui::Frame::popup(area.style()).inner_margin(4.0).show(area, |inside| {
            let width = field.width().max(wide);
            inside.set_width(width);
            inside.spacing_mut().item_spacing.y = 0.0;
            if picking.is_empty() {
                let words = if picking.typed().trim().is_empty() { "Nothing to choose from".to_string() } else { format!("Nothing is called `{}`", picking.typed().trim()) };
                inside.weak(words);
                return;
            }
            let moved = inside.input(|input| input.pointer.delta() != egui::Vec2::ZERO);
            let mut area = egui::ScrollArea::vertical().id_salt((id, "rows")).max_height(height).min_scrolled_height(height).auto_shrink([false, true]);
            if follow {
                let marked = picking.marked() as f32 * ROW;
                let to = match () {
                    _ if opened => marked - height / 2.0,
                    _ if marked < *offset => marked,
                    _ if marked + ROW > *offset + height => marked + ROW - height,
                    _ => *offset,
                };
                area = area.vertical_scroll_offset(to.max(0.0));
            }
            let output = area.show_rows(inside, ROW, picking.len(), |rows, range| {
                // Not to be reached by Tab, which goes on to the next field.
                for row in range {
                    let (rect, response) = rows.allocate_exact_size(egui::vec2(rows.available_width(), ROW), egui::Sense::CLICK);
                    if response.hovered() && moved {
                        picking.mark(row);
                    }
                    if let Some(entry) = picking.row(row) {
                        draw_entry(rows, rect, entry, picking.typed(), row == picking.marked());
                    }
                    if response.clicked() {
                        clicked = picking.place(row);
                    }
                }
            });
            *offset = output.state.offset.y;
        });
    });
    (clicked, shown.response.contains_pointer())
}

/// An entry: its name, what was typed of it marked, and what tells it apart in grey at the right.
fn draw_entry(ui: &egui::Ui, rect: egui::Rect, entry: &Entry, typed: &str, marked: bool) {
    let visuals = ui.visuals();
    if marked {
        ui.painter().rect_filled(rect, 2.0, visuals.selection.bg_fill.gamma_multiply(0.5));
    }
    let font = egui::TextStyle::Body.resolve(ui.style());
    let plain = egui::TextFormat::simple(font.clone(), visuals.text_color());
    let mut job = egui::text::LayoutJob::default();
    match crate::pick::matched(&entry.name, typed) {
        Some(at) if !at.is_empty() => {
            job.append(&entry.name[..at.start], 0.0, plain.clone());
            job.append(&entry.name[at.clone()], 0.0, egui::TextFormat::simple(font, c32(pal().accent)));
            job.append(&entry.name[at.end..], 0.0, plain);
        }
        _ => job.append(&entry.name, 0.0, plain),
    }
    let inner = rect.shrink2(egui::vec2(4.0, 0.0));
    job.wrap = egui::text::TextWrapping::truncate_at_width(inner.width());
    let name = ui.painter().layout_job(job);
    let left = inner.width() - name.size().x - 12.0;
    ui.painter().galley(egui::pos2(inner.left(), inner.center().y - name.size().y / 2.0), name, visuals.text_color());
    if !entry.says.is_empty() && left > 30.0 {
        let mut job = egui::text::LayoutJob::simple_singleline(entry.says.clone(), egui::TextStyle::Small.resolve(ui.style()), visuals.weak_text_color());
        job.wrap = egui::text::TextWrapping::truncate_at_width(left);
        let says = ui.painter().layout_job(job);
        ui.painter().galley(egui::pos2(inner.right() - says.size().x, inner.center().y - says.size().y / 2.0), says, visuals.weak_text_color());
    }
}

/// Says under a field that what was typed isn't in its list, over what is there so nothing moves.
fn says_unknown(ui: &egui::Ui, id: egui::Id, field: egui::Rect, typed: &str, until: f64) {
    egui::Area::new(id.with("unknown")).order(egui::Order::Foreground).fixed_pos(field.left_bottom()).interactable(false).show(ui.ctx(), |area| {
        egui::Frame::popup(area.style()).show(area, |inside| {
            inside.colored_label(c32(pal().problem), format!("Nothing is called `{typed}`, so what was there stays"));
        });
    });
    let left = until - ui.input(|input| input.time);
    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left.max(0.0)));
}

/// The entries of a field that may hold none, "none" first.
fn with_none(entries: &Entries, none: &str) -> Entries {
    let none = if none.is_empty() { "none" } else { none };
    Arc::new(std::iter::once(Entry::shown("", none, "nothing set")).chain(entries.iter().cloned()).collect())
}

/// A field that fits its type. Returns whether to apply it now, as when it is left or something
/// is picked.
pub fn part_field(ui: &mut egui::Ui, part: &mut Part, width: f32, salt: impl std::hash::Hash + std::fmt::Debug, focus: Option<&str>) -> bool {
    let wanted = |ui: &egui::Ui, response: &egui::Response| {
        if let Some(key) = focus {
            focus_if_wanted(ui, response, key);
        }
    };
    match part.drawn() {
        Drawn::Tick => {
            let mut on = part.text == "true";
            let mixed = part.is_empty();
            let tick = ui.add(egui::Checkbox::without_text(&mut on).indeterminate(mixed)).on_hover_text(if mixed { "They differ: a click sets it on all" } else { "Ticked is true" });
            wanted(ui, &tick);
            if tick.changed() {
                part.text = on.to_string();
            }
            tick.changed()
        }
        Drawn::Menu => {
            let chosen = part.offers.iter().find(|entry| entry.value == part.text);
            let shown = match (chosen, &part.empty) {
                (Some(entry), _) => entry.name.clone(),
                (None, Some(empty)) if part.is_empty() => empty.clone(),
                _ => part.text.clone(),
            };
            let before = part.text.clone();
            let truths = [Entry::from("true"), Entry::from("false")];
            let offers = if part.kind == Type::Bool { &truths[..] } else { &part.offers[..] };
            let says = chosen.map(|entry| entry.says.clone()).unwrap_or_default();
            // Grey where it is left empty, as a text field's hint is.
            let shown = if chosen.is_none() && part.is_empty() { egui::RichText::new(shown).weak() } else { egui::RichText::new(shown) };
            let menu = egui::ComboBox::from_id_salt(salt).width(width).selected_text(shown).show_ui(ui, |menu| {
                if let Some(empty) = &part.empty
                    && menu.selectable_label(part.text.is_empty(), if empty.is_empty() { "none" } else { empty }).clicked()
                {
                    part.text.clear();
                }
                for entry in offers {
                    if menu.selectable_label(part.text == entry.value, word(menu, entry)).clicked() {
                        part.text = entry.value.clone();
                    }
                }
            });
            wanted(ui, &menu.response);
            if !says.is_empty() {
                menu.response.on_hover_text(says);
            }
            part.text != before
        }
        Drawn::List => {
            let field = PickField { value: &part.text, shown: shown_as(&part.offers, &part.text), hint: part.empty.as_deref().unwrap_or("choose"), hover: "Type to narrow the list", width, height: 0.0, focus };
            let picked = pick_field(ui, salt, &field, || part.empty.as_deref().map_or_else(|| part.offers.clone(), |none| with_none(&part.offers, none)));
            let commit = picked.is_some();
            if let Some(value) = picked {
                part.text = value;
            }
            commit
        }
        Drawn::Text => {
            let hint = part.empty.clone().unwrap_or_default();
            // At least as wide too: a grid gives its cells no more than they took before.
            let field = ui.add(egui::TextEdit::singleline(&mut part.text).hint_text(hint).desired_width(width).min_size(egui::vec2(width, 0.0)));
            wanted(ui, &field);
            let left = left(&field);
            let how = how_typed(&part.kind);
            if !how.is_empty() {
                field.on_hover_text(how);
            }
            let unit = unit(&part.kind);
            if !unit.is_empty() {
                ui.weak(unit);
            }
            left
        }
    }
}

/// A word of a menu with what it means beside it in grey.
fn word(ui: &egui::Ui, entry: &Entry) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.append(&entry.name, 0.0, egui::TextFormat::simple(egui::TextStyle::Button.resolve(ui.style()), ui.visuals().text_color()));
    if !entry.says.is_empty() {
        job.append(&entry.says, 10.0, egui::TextFormat::simple(egui::TextStyle::Small.resolve(ui.style()), ui.visuals().weak_text_color()));
    }
    job
}

/// An attribute's name as the model file writes it, with its type beside it.
pub fn name_and_type(ui: &mut egui::Ui, attribute: &str, label: &TypeLabel) {
    let name = ui.label(egui::RichText::new(attribute).strong());
    let about = if label.name.is_empty() { name } else { type_tag(ui, &label.name) };
    if !label.about.is_empty() {
        about.on_hover_text(&label.about);
    }
}

/// A type's name, small and set apart from what stands around it.
pub fn type_tag(ui: &mut egui::Ui, name: &str) -> egui::Response {
    let words = egui::RichText::new(name).small().color(ui.visuals().weak_text_color());
    egui::Frame::NONE.fill(ui.visuals().faint_bg_color).corner_radius(3.0).inner_margin(egui::Margin::symmetric(4, 0)).show(ui, |tag| tag.label(words)).inner
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELD: egui::Pos2 = egui::pos2(60.0, 20.0);

    /// A window with one field that opens a list, and one after it that Tab goes on to.
    struct Stage {
        ctx: egui::Context,
        time: f64,
        entries: Entries,
        value: String,
        other: String,
        /// How often the list was asked for.
        asked: usize,
        text: String,
    }

    impl Stage {
        fn new(entries: Vec<Entry>, value: &str) -> Stage {
            let ctx = egui::Context::default();
            crate::window::style_context(&ctx, crate::window::Theme::Dark);
            let mut stage = Stage { ctx, time: 0.0, entries: Arc::new(entries), value: value.into(), other: String::new(), asked: 0, text: String::new() };
            stage.frame(Vec::new());
            stage
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.02;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 600.0));
            let input = egui::RawInput { screen_rect: Some(screen), time: Some(self.time), events, ..Default::default() };
            let (entries, asked, value, other) = (&self.entries, &mut self.asked, &mut self.value, &mut self.other);
            let output = self.ctx.clone().run_ui(input, |root| {
                egui::CentralPanel::default().show(root, |panel| {
                    let field = PickField { value, shown: shown_as(entries, value), hint: "choose", hover: "", width: 200.0, height: 0.0, focus: None };
                    let picked = pick_field(panel, "field", &field, || {
                        *asked += 1;
                        entries.clone()
                    });
                    if let Some(picked) = picked {
                        *value = picked;
                    }
                    panel.add_space(400.0);
                    panel.text_edit_singleline(other);
                });
            });
            self.text = crate::window::tests::drawn_text(&output);
        }

        /// The events, then a frame for what they lead to.
        fn events(&mut self, events: Vec<egui::Event>) {
            self.frame(events);
            self.frame(Vec::new());
        }

        fn click(&mut self, at: egui::Pos2) {
            self.events(vec![egui::Event::PointerMoved(at)]);
            let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            self.frame(vec![button(true)]);
            self.events(vec![button(false)]);
        }

        fn key(&mut self, key: egui::Key) {
            let press = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
            self.events(vec![press(true), press(false)]);
        }

        fn types(&mut self, text: &str) {
            self.events(vec![egui::Event::Text(text.into())]);
        }

        fn is_open(&self) -> bool {
            self.text.contains("the last station")
        }
    }

    fn stations() -> Vec<Entry> {
        vec![Entry::new("Saw", "Station"), Entry::new("Mill 1", "Station"), Entry::new("Paint mill", "Station"), Entry::new("Out", "the last station")]
    }

    #[test]
    fn a_click_opens_the_whole_list_and_a_click_in_it_takes_what_is_there() {
        let mut stage = Stage::new(stations(), "Saw");
        assert!(!stage.is_open());
        stage.click(FIELD);
        assert!(stage.is_open() && stage.text.contains("Paint mill"), "{}", stage.text);
        // The list begins under the field: its second row.
        stage.click(FIELD + egui::vec2(0.0, 14.0 + 1.5 * ROW));
        assert_eq!(stage.value, "Mill 1");
        assert!(!stage.is_open() && stage.asked == 1, "asked for once, when it opened");
    }

    #[test]
    fn typing_narrows_it_and_enter_takes_the_one_marked() {
        let mut stage = Stage::new(stations(), "Saw");
        stage.click(FIELD);
        stage.types("MILL");
        assert!(stage.text.contains("Mill 1") && !stage.is_open(), "Out isn't one of them: {}", stage.text);
        stage.key(egui::Key::ArrowDown);
        stage.key(egui::Key::Enter);
        assert_eq!(stage.value, "Paint mill");
        assert_eq!(stage.asked, 1);
    }

    #[test]
    fn tab_takes_the_one_marked_and_goes_on() {
        let mut stage = Stage::new(stations(), "Saw");
        stage.click(FIELD);
        stage.types("pai");
        stage.key(egui::Key::Tab);
        assert_eq!(stage.value, "Paint mill");
        stage.types("next");
        assert_eq!(stage.other, "next", "the keyboard is in the field after it");
    }

    #[test]
    fn esc_leaves_it_as_it_was() {
        let mut stage = Stage::new(stations(), "Saw");
        stage.click(FIELD);
        stage.types("mill");
        stage.key(egui::Key::Escape);
        assert_eq!(stage.value, "Saw");
        assert!(!stage.text.contains("Mill 1") && stage.text.contains("Saw"), "{}", stage.text);
    }

    #[test]
    fn a_name_that_isnt_in_the_list_is_not_taken_and_the_field_says_so() {
        let mut stage = Stage::new(stations(), "Saw");
        stage.click(FIELD);
        stage.types("Lathe");
        assert!(stage.text.contains("Nothing is called"), "{}", stage.text);
        stage.click(egui::pos2(300.0, 300.0));
        assert_eq!(stage.value, "Saw");
        assert!(stage.text.contains("Nothing is called `Lathe`, so what was there stays"), "{}", stage.text);
        for _ in 0..(SAID_FOR / 0.02) as usize + 2 {
            stage.frame(Vec::new());
        }
        assert!(!stage.text.contains("Lathe"), "it says so for a while");
    }

    #[test]
    fn its_arrow_is_in_the_font() {
        let stage = Stage::new(stations(), "");
        assert!(stage.ctx.fonts_mut(|fonts| fonts.has_glyph(&egui::FontId::proportional(12.0), '\u{25be}')));
    }

    /// The list of 3,000 objects opens, narrows and scrolls without a slow frame (spec issue 408).
    /// `cargo test -p crabsim-window --profile ui -- --nocapture three_thousand` prints what each costs.
    #[test]
    fn a_list_of_three_thousand_objects_costs_no_slow_frame() {
        // Three times, the least of each counted, since other tests run beside it.
        let runs: Vec<_> = (0..3).map(|_| frames_of_a_long_list()).collect();
        for (place, (what, first)) in runs[0].iter().enumerate() {
            let took = runs.iter().map(|run| run[place].1).fold(*first, f64::min);
            println!("{what}: {took:.2} ms");
            // A frame has 16 ms: half of it, with room for a busy computer. Unoptimised it takes
            // several times as long, beside other tests on GitHub's machines 11 ms.
            assert!(took < if cfg!(debug_assertions) { 40.0 } else { 8.0 }, "{what}: {took} ms");
        }
    }

    /// What each frame of using it takes, in milliseconds.
    fn frames_of_a_long_list() -> Vec<(String, f64)> {
        let entries: Vec<Entry> = (0..3000).map(|n| Entry::new(format!("Conveyor {n}"), "Belt")).collect();
        let mut stage = Stage::new(entries, "Conveyor 1500");
        let timed = |stage: &mut Stage, what: &str, events: Vec<egui::Event>| {
            let started = std::time::Instant::now();
            stage.frame(events);
            (what.to_string(), started.elapsed().as_secs_f64() * 1e3)
        };
        let mut frames = vec![timed(&mut stage, "closed", Vec::new())];
        stage.frame(vec![egui::Event::PointerMoved(FIELD)]);
        let button = |pressed| egui::Event::PointerButton { pos: FIELD, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        frames.push(timed(&mut stage, "pressed", vec![button(true)]));
        frames.push(timed(&mut stage, "opened", vec![button(false)]));
        frames.push(timed(&mut stage, "open", Vec::new()));
        assert!(stage.text.contains("Conveyor 1500") && !stage.text.contains("Conveyor 1200"), "it opens on what is chosen: {}", stage.text);
        for letter in ["e", "y", "o", "r", " ", "2", "9"] {
            frames.push(timed(&mut stage, &format!("typed {letter:?}"), vec![egui::Event::Text(letter.into())]));
        }
        stage.frame(Vec::new());
        assert!(stage.text.contains("Conveyor 29") && !stage.text.contains("Conveyor 1500"), "{}", stage.text);
        frames
    }
}
