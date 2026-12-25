//! Drawing the What the model must do tab (ADR 0043, spec issue 386): the next step, the requests
//! waiting for the user as cards, the layout rules, which need no run (ADR 0046), a block for each
//! scenario with its verdict, its changed values and the expectations that count in it, and the
//! requests that stand or were set aside. What each says is worked out in `crabsim_ui::status`,
//! `crabsim_ui::layout_rules` and `crabsim_ui::scenarios`.

use crate::expectation_rows::{self, cell, Columns as LineColumns, Writing};
use crate::pick_field::{self, OpenList, PickField};
use crate::{c32, line_code, pal, prose, prose_in, request_choices, spinner};
use bevy_egui::egui;
use crabsim_model::{ChangedValue, Model, Scenario};
use crabsim_ui::flaws::fix_first;
use crabsim_ui::layout_rules::{self, Judged, RuleEdit};
use crabsim_ui::pick::Entry;
use crabsim_ui::scenarios::{Facts, Kind, RowEdit, ScenarioEdit, Unclear, What, ALL_OBJECTS};
use crabsim_ui::shared_libraries::AcceptedWith;
use crabsim_ui::status::{line_key, rule_key, ExpectationLine, InScenario, LineEdit, NextButton, RequestLine, Row, RowPlace, ScenarioBlock, Status, StatusAction, StatusTab, ToDecide, Tone};
use std::sync::Arc;

/// What the tab asks of the window.
#[derive(Debug, Clone, PartialEq)]
pub enum StatusAsk {
    Act(Box<StatusAction>),
    /// Esc: the keys go back to the canvas.
    GiveBack,
    /// Its question answered: go ahead, or not.
    Confirm(bool),
}

/// The open model, as the tab shows it.
#[derive(Clone, Copy)]
pub struct Open<'a> {
    pub path: Option<&'a str>,
    /// Where it stands, none until it is read.
    pub status: Option<&'a Result<Status, String>>,
    /// The model file as it is now, which during a run may be a later one than the run's.
    pub model: &'a Model,
    /// That file's hash.
    pub hash: Option<&'a str>,
    /// Its objects' names, a link in each expectation that names one.
    pub names: &'a [String],
    /// The objects selected on the canvas.
    pub selected: &'a [String],
}

const FOLDED: &str = "\u{25b8}";
const UNFOLDED: &str = "\u{25be}";
const PENCIL: &str = "\u{1f58a}";
const REMOVE: &str = "\u{d7}";

/// The width of an expectation's verdict, the longest being "met before a change", so that what
/// follows it stands in a column.
const MARK_WIDTH: f32 = 140.0;

/// Narrower than this, how the model or a scenario stands goes on a line under its name.
const NARROW: f32 = 640.0;

/// The width a field of the tab takes at most.
const FIELD: f32 = 360.0;

pub fn tone_colour(tone: Tone) -> egui::Color32 {
    c32(match tone {
        Tone::Met => pal().met,
        Tone::Bad => pal().problem,
        Tone::Note => pal().note,
        Tone::Quiet => pal().muted,
    })
}

/// The tab: its contents, scrolled, and the question it asks before what can't go ahead without an
/// answer. Esc gives the keys back to the canvas; Tab and Enter work its controls.
pub fn status_in_dock(root: &mut egui::Ui, open: Open, state: &mut StatusTab) -> Option<StatusAsk> {
    let mut asked = None;
    let escaped = state.had_keyboard && root.input(|input| input.key_pressed(egui::Key::Escape));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(root, |inside| {
        if let Some(action) = contents(inside, open, state) {
            asked = Some(StatusAsk::Act(Box::new(action)));
        }
    });
    if let Some(question) = state.asking.clone() {
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::new("status question")).show(root.ctx(), |dialog| {
            dialog.set_max_width(420.0);
            prose(dialog, &question.text);
            dialog.add_space(6.0);
            dialog.horizontal(|row| {
                let yes = row.button(&question.yes);
                // The first answer has the keyboard, so Enter answers it and Tab moves on.
                if !row.memory(|memory| memory.focused().is_some()) {
                    yes.request_focus();
                }
                if yes.clicked() {
                    answer = Some(true);
                }
                if row.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        if modal.should_close() && answer.is_none() {
            answer = Some(false);
        }
        if let Some(answer) = answer {
            asked = Some(StatusAsk::Confirm(answer));
        }
    } else if escaped {
        asked = Some(StatusAsk::GiveBack);
    }
    state.had_keyboard = root.memory(|memory| memory.focused().is_some());
    asked
}

/// What the tab shows, and the action the user took, if any.
fn contents(ui: &mut egui::Ui, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    let Some(path) = open.path else {
        ui.weak("Open a model to see where it stands.");
        return None;
    };
    let status = match open.status {
        Some(Ok(status)) => status,
        Some(Err(error)) => {
            ui.weak(error);
            return None;
        }
        None => {
            ui.weak("Reading where the model stands");
            return None;
        }
    };
    state.facts.outdated = !state.facts.is_of(open.hash);
    for scenario in &open.model.scenarios {
        if state.follow_rows(&scenario.name, &scenario.changes) {
            state.say(format!("A changed value of \"{}\" you were typing in was changed or removed meanwhile, so what you typed is gone", scenario.name));
        }
    }
    let keyboard = state.take_keyboard_wish();

    // ---- The model and all its scenarios ----
    let runnable = status.runnable();
    let narrow = ui.available_width() < NARROW;
    let behind = state.behind;
    let headline = status.headline(&state.rules);
    let stands = |ui: &mut egui::Ui| {
        for (words, tone) in &headline {
            ui.colored_label(tone_colour(*tone), words);
        }
        if behind {
            ui.weak("working out how it stands now");
        }
    };
    let (_, first_control) = egui::Sides::new().shrink_left().truncate().show(
        ui,
        |left| {
            left.heading(path);
            if !narrow {
                stands(left);
            }
        },
        |right| {
            // From the right.
            if right.button("New scenario").on_hover_text("Write another scenario: how long the model runs, how often, and what is different from the model").clicked() {
                state.want_scenario();
            }
            let sound = state.problems == 0;
            let all = right.add_enabled(sound && !runnable.is_empty(), egui::Button::new("Run all"));
            let why_not = if sound { "No scenario has an expectation to judge yet, or they are running or can't run".to_string() } else { fix_first(state.problems, "run") };
            let all = all.on_hover_text("Runs each scenario with an expectation. One that ran as it is now isn't run again").on_disabled_hover_text(why_not);
            if all.clicked() {
                acted = Some(StatusAction::Run(runnable.clone()));
            }
            all
        },
    );
    if narrow {
        ui.horizontal_wrapped(|row| stands(row));
    }
    if let Some(note) = state.note() {
        prose_in(ui, note, c32(pal().note));
    }

    // ---- The next step ----
    ui.add_space(4.0);
    let mut next_button = None;
    egui::Frame::group(ui.style()).show(ui, |frame| {
        frame.set_width(frame.available_width());
        egui::Sides::new().show(
            frame,
            |left| {
                left.strong("Next");
                left.weak(match status.next_step.whose.as_str() {
                    "user" => "your move",
                    "agent" => "the agent's move",
                    "crabsim" => "crabsim's move",
                    "nobody" => "",
                    _ => "yours or an agent's",
                });
            },
            |right| {
                if let Some(button) = status.next_button() {
                    let response = right.button(button.label());
                    next_button = Some((button, response));
                }
            },
        );
        prose(frame, &status.next_words());
    });
    if let Some((button, response)) = next_button {
        if let NextButton::AddLine(scenarios) = &button
            && scenarios.len() > 1
            && let Some(name) = which_scenario(&response, scenarios)
        {
            state.want_line(&name);
        }
        if response.clicked() {
            match button {
                NextButton::Answer(request) => state.open_at(&request),
                NextButton::Run(names) => acted = Some(StatusAction::Run(names)),
                NextButton::RunMore { scenario, runs } => acted = Some(StatusAction::RunMore { scenario, runs }),
                NextButton::Correct(name) => state.open_at_scenario(&name),
                NextButton::ShowProblems => acted = Some(StatusAction::ShowProblems),
                NextButton::ShowRule(id) => state.open_at_rule(&id),
                NextButton::AddLine(scenarios) => match scenarios.as_slice() {
                    [] => state.want_scenario(),
                    [only] => state.want_line(only),
                    // The menu under the button asks which.
                    _ => {}
                },
            }
        }
        // `t5` puts the keyboard on the user's move, if there is one.
        if keyboard {
            response.request_focus();
        }
    } else if keyboard {
        first_control.request_focus();
    }

    // ---- Waiting requests, as cards ----
    for request in status.cards() {
        ui.add_space(6.0);
        let card = egui::Frame::group(ui.style()).fill(ui.visuals().faint_bg_color).show(ui, |card| {
            card.set_width(card.available_width());
            if let Some(action) = request_card(card, request, open, state) {
                acted = Some(action);
            }
        });
        if state.take_scroll(&request.id) {
            card.response.scroll_to_me(Some(egui::Align::Min));
        }
    }

    // ---- What the model itself must keep to ----
    ui.add_space(6.0);
    egui::Frame::group(ui.style()).show(ui, |frame| {
        frame.set_width(frame.available_width());
        if let Some(action) = layout_block(frame, status, open, state) {
            acted = Some(action);
        }
    });

    // ---- The scenarios ----
    if let Some(mut edit) = state.new_scenario.take() {
        ui.add_space(6.0);
        let wanted = state.take_field_wish("new scenario");
        let mut done = None;
        egui::Frame::group(ui.style()).show(ui, |frame| {
            frame.set_width(frame.available_width());
            frame.strong("New scenario");
            done = settings_form(frame, "new scenario", &mut edit, "Add", wanted);
        });
        match done {
            Some(FormDone::Save) => acted = Some(StatusAction::AddScenario(edit.clone())),
            Some(FormDone::Cancel) | None => {}
        }
        if done != Some(FormDone::Cancel) {
            state.new_scenario = Some(edit);
        }
    }
    if status.scenarios.is_empty() {
        ui.add_space(6.0);
        ui.weak("The model has no scenarios yet. A scenario says how long the model runs and what is different from it, and an expectation counts in one or more.");
    }
    for block in &status.scenarios {
        ui.add_space(6.0);
        let frame = egui::Frame::group(ui.style()).show(ui, |frame| {
            frame.set_width(frame.available_width());
            let scenario = open.model.scenarios.iter().find(|scenario| scenario.name == block.name);
            if let Some(action) = scenario_block(frame, block, scenario, status, open, state) {
                acted = Some(action);
            }
        });
        if state.take_scroll(&format!("scenario {}", block.name)) {
            frame.response.scroll_to_me(Some(egui::Align::Min));
        }
    }

    // ---- Requests ----
    ui.add_space(8.0);
    let standing = status.standing();
    if !standing.is_empty() {
        egui::CollapsingHeader::new(format!("Requests that stand ({})", standing.len())).id_salt("requests that stand").default_open(false).show(ui, |list| {
            for request in standing {
                if let Some(action) = request_row(list, request, open.names, true) {
                    acted = Some(action);
                }
            }
        });
    }
    let aside = status.set_aside();
    if !aside.is_empty() {
        let id = ui.make_persistent_id("declined and superseded");
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |header| {
                header.label(format!("Declined and superseded ({})", aside.len()));
                if header.small_button(format!("Remove all {}", aside.len())).on_hover_text("Removes them from the record, asking first: the change history keeps them, so undo brings them back").clicked() {
                    acted = Some(StatusAction::RemoveRequests(aside.iter().map(|request| request.id.clone()).collect()));
                }
            })
            .body(|list| {
                for request in &aside {
                    if let Some(action) = request_row(list, request, open.names, false) {
                        acted = Some(action);
                    }
                }
            });
    }
    acted
}

// ---------- A scenario's block ----------

/// How a form ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormDone {
    Save,
    Cancel,
}

/// A scenario's name and settings as fields, each with what it is when left empty, then the button
/// called `save` and Cancel.
fn settings_form(ui: &mut egui::Ui, salt: &str, edit: &mut ScenarioEdit, save: &str, wanted: bool) -> Option<FormDone> {
    let mut entered = false;
    egui::Grid::new((salt, "settings")).num_columns(2).show(ui, |grid| {
        for (label, value, empty, hover) in [
            ("Name", &mut edit.name, "A bad month", "What it is called everywhere. Expectations that count in it follow a new name"),
            ("Length", &mut edit.length, "1d", "How long each run is measured after the warm-up, such as 8h or 20d"),
            ("Warm-up", &mut edit.warm_up, "0s", "Simulated time at the start that the figures leave out, such as 4h"),
            ("Number of runs", &mut edit.observations, "10, or 1 where nothing is random", "How many runs with different random numbers its figures are the average of, up to 10,000"),
        ] {
            grid.label(label).on_hover_text(hover);
            let field = grid.add(egui::TextEdit::singleline(value).id_salt((salt, label)).hint_text(empty).desired_width(240.0));
            entered |= field.lost_focus() && grid.input(|input| input.key_pressed(egui::Key::Enter));
            if label == "Name" && wanted {
                field.request_focus();
                field.scroll_to_me(Some(egui::Align::Center));
            }
            grid.end_row();
        }
    });
    if salt != "new scenario" {
        ui.checkbox(&mut edit.runs_by_itself, "Runs by itself").on_hover_text("When the model opens and when an agent finishes changing it. Otherwise it runs when you or an agent say so");
    }
    let checked = edit.checked();
    if let Err(why) = &checked
        && !(salt == "new scenario" && edit.name.trim().is_empty())
    {
        prose_in(ui, why, c32(pal().problem));
    }
    let mut done = None;
    ui.horizontal(|row| {
        if row.add_enabled(checked.is_ok(), egui::Button::new(save)).clicked() || (entered && checked.is_ok()) {
            done = Some(FormDone::Save);
        }
        if row.button("Cancel").clicked() {
            done = Some(FormDone::Cancel);
        }
    });
    done
}

fn scenario_block(ui: &mut egui::Ui, block: &ScenarioBlock, scenario: Option<&Scenario>, status: &Status, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    let name = block.name.as_str();
    let mut folded = state.folded.contains(name);
    let mut edit = false;
    let (verdict, tone) = block.verdict_text();
    let narrow = ui.available_width() < NARROW;
    let stands = |ui: &mut egui::Ui| {
        ui.colored_label(tone_colour(tone), &verdict);
        if let Some(settings) = &block.settings {
            ui.weak(settings.words());
        }
    };

    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |left| {
            let title = egui::RichText::new(format!("{} {name}", if folded { FOLDED } else { UNFOLDED })).strong().size(16.0);
            if left.add(egui::Button::new(title).frame(false)).on_hover_text("Fold or unfold this scenario").clicked() {
                folded = !folded;
            }
            if !narrow {
                stands(left);
            }
        },
        |right| {
            // From the right.
            let going = !block.running.is_empty() || state.starting.contains(name);
            let unsaved = state.has_unsaved_rows(name);
            let can_run = state.problems == 0 && !going && !unsaved && block.problems.is_empty();
            let why_not = if state.problems > 0 {
                fix_first(state.problems, "run")
            } else if going {
                "It is running".to_string()
            } else if unsaved {
                "Save or cancel its changed values first".to_string()
            } else {
                "It can't run until its changed values are right".to_string()
            };
            let run = right.add_enabled(can_run, egui::Button::new("Run"));
            if run.on_hover_text("Runs this scenario in the background and judges its expectations, drafts too").on_disabled_hover_text(why_not).clicked() {
                acted = Some(StatusAction::Run(vec![name.to_string()]));
            }
            if going {
                spinner(right);
            }
            if let Some(run) = &block.run
                && right.link("Open results").on_hover_text(block.results_hover()).clicked()
            {
                acted = Some(StatusAction::OpenRun(run.clone()));
            }
            edit = right.small_button(PENCIL).on_hover_text("Change its name, length, warm-up and number of runs, or remove it").clicked();
        },
    );
    if narrow {
        ui.horizontal_wrapped(|row| stands(row));
    }
    if edit && let Some(scenario) = scenario {
        state.edit_settings(name, ScenarioEdit::of(scenario, block.runs_by_itself));
        folded = false;
    }
    if folded {
        state.folded.insert(name.to_string());
        return acted;
    }
    state.folded.remove(name);

    let problem = c32(pal().problem);
    ui.indent(("scenario", name), |inside| {
        if let Some(since) = block.since() {
            let faint = inside.visuals().weak_text_color();
            prose_in(inside, &since, faint);
        }
        for finding in &block.findings {
            let line = prose_in(inside, &format!("{} {}", finding.label(), finding.says), c32(pal().note));
            if let Some(hover) = finding.hover() {
                line.on_hover_text(hover);
            }
        }
        match block.to_decide() {
            Some(ToDecide::Runs(runs)) => {
                inside.horizontal_wrapped(|row| {
                    row.label(format!("Too close to tell yet: about {runs} runs would decide it."));
                    let hover = format!("Sets the scenario to {runs} runs and runs it. Undo brings the number of runs back");
                    if row.add_enabled(state.problems == 0, egui::Button::new(format!("Run it {runs} times"))).on_hover_text(hover).clicked() {
                        acted = Some(StatusAction::RunMore { scenario: name.to_string(), runs });
                    }
                });
            }
            Some(ToDecide::TooClose) => {
                inside.label("Too close to tell, also with 10,000 runs: the figure lies almost on its limit.");
            }
            Some(ToDecide::Varies) => {
                inside.label("It holds in some runs and not in others, which more runs don't change.");
            }
            None => {}
        }

        if let Some(mut edit) = state.settings.take_if(|(of, _)| of == name).map(|(_, edit)| edit) {
            let wanted = state.take_field_wish(&format!("scenario {name}"));
            let done = settings_form(inside, name, &mut edit, "Save", wanted);
            if done == Some(FormDone::Save) {
                acted = Some(StatusAction::ChangeScenario { name: name.to_string(), edit: edit.clone() });
            }
            if inside.button("Remove this scenario").on_hover_text("Removes it, asking first. An expectation that counts in it alone has to go or count in another first").clicked() {
                acted = Some(StatusAction::RemoveScenario(name.to_string()));
            }
            if done != Some(FormDone::Cancel) {
                state.settings = Some((name.to_string(), edit));
            }
            inside.add_space(6.0);
        }

        let mut rows_shown = false;
        if let Some(scenario) = scenario {
            rows_shown = !scenario.changes.is_empty() || state.rows.contains_key(&(name.to_string(), RowPlace::New));
            if rows_shown {
                if let Some(action) = changed_values(inside, scenario, open, state) {
                    acted = Some(action);
                }
                inside.add_space(6.0);
            }
        }
        // What isn't said at a row of its own.
        if !rows_shown || state.problems > 0 {
            for why in &block.problems {
                prose_in(inside, why, problem);
            }
        }

        if let Some(action) = expectations(inside, block, status, open, state) {
            acted = Some(action);
        }

        inside.add_space(4.0);
        let writing = state.new_line.as_ref().is_some_and(|line| line.within == name);
        if writing && let Some(action) = new_expectation(inside, status, open, state) {
            acted = Some(action);
        }
        inside.horizontal_wrapped(|row| {
            if !writing && row.button("Add an expectation").on_hover_text("Write what the model must do in this scenario. It is agreed at once, and only you change it").clicked() {
                state.want_line(name);
            }
            if !rows_shown && scenario.is_some() {
                add_value(row, name, open, state);
            }
        });
    });
    acted
}

/// The menu under Add an expectation beside Next: the scenarios, for the user to say which one the
/// expectation counts in. Opened by a key, the keyboard goes to the first, so Tab and Enter work it. Opened
/// by a click none is lit up, or the first would look chosen already.
fn which_scenario(button: &egui::Response, scenarios: &[String]) -> Option<String> {
    let mut chosen = None;
    egui::Popup::menu(button).show(|list| {
        list.set_min_width(220.0);
        list.weak("In which scenario must it be met?");
        for (at, name) in scenarios.iter().enumerate() {
            let choice = list.selectable_label(false, name);
            if choice.clicked() {
                chosen = Some(name.clone());
                // A menu closes by itself on a click only, not on Enter.
                list.close();
            }
            // After it was asked whether it is clicked: the Enter that opened the menu isn't an answer.
            if at == 0 && button.clicked() && !list.input(|input| input.pointer.any_released()) {
                choice.request_focus();
            }
        }
    });
    chosen
}

/// Add a value, and with objects selected on the canvas the button that takes them.
fn add_value(row: &mut egui::Ui, scenario: &str, open: Open, state: &mut StatusTab) {
    let new = (scenario.to_string(), RowPlace::New);
    if row.add_enabled(!state.rows.contains_key(&new), egui::Button::new("Add a value")).on_hover_text("Give objects another value in this scenario than in the model, such as a lower availability").clicked() {
        state.want_row(scenario);
    }
    let count = open.selected.len();
    let words = if count == 1 { "Use the selected object".to_string() } else { format!("Use the {count} selected objects") };
    if count > 0 && row.button(words).on_hover_text("Adds what is selected on the canvas to the row you are writing, or to a new one").clicked() {
        // The facts are taken out while the row, also of the state, is written.
        let facts = std::mem::take(&mut state.facts);
        state.row_for_selected(scenario).take(open.selected, &facts);
        state.facts = facts;
    }
}

// ---------- Changed values ----------

/// The widths of a row's fields, and whether what stands beside it has room there.
struct Columns {
    objects: f32,
    what: f32,
    value: f32,
    beside: bool,
}

impl Columns {
    fn of(available: f32) -> Columns {
        let objects = (available * 0.32).clamp(130.0, 340.0);
        let (what, value) = if available < 520.0 { (120.0, 70.0) } else { (170.0, 100.0) };
        Columns { objects, what, value, beside: available - objects - what - value > 260.0 }
    }
}

/// What is different in the scenario from the model, a row for each changed value, each a line of
/// fields as it stands in the file until something is typed in it.
fn changed_values(ui: &mut egui::Ui, scenario: &Scenario, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    ui.label("Different from the model").on_hover_text("Rows apply from the top. Where two change the same value of an object, the lower one holds, and a change such as -10% starts from what the rows above left");
    let columns = Columns::of(ui.available_width());
    ui.horizontal(|row| {
        for (words, width) in [("Which objects", columns.objects), ("What", columns.what), ("In this scenario", columns.value)] {
            row.allocate_ui_with_layout(egui::vec2(width - 8.0, 18.0), egui::Layout::left_to_right(egui::Align::Center), |cell| {
                cell.set_min_width(width - 8.0);
                cell.weak(words);
            });
        }
    });
    let mut facts = std::mem::take(&mut state.facts);
    let places = (0..scenario.changes.len()).map(RowPlace::At).chain([RowPlace::New]);
    for place in places {
        let key = (scenario.name.clone(), place);
        let typed = state.rows.remove(&key);
        let mut edit = match (typed, place) {
            (Some(edit), _) => edit,
            (None, RowPlace::At(at)) => RowEdit::of(&scenario.changes[at]),
            (None, RowPlace::New) => continue,
        };
        let wanted = place == RowPlace::New && state.take_field_wish(&format!("row {}", scenario.name));
        let done = value_row(ui, scenario, place, &mut edit, &columns, open.model, &mut facts, wanted);
        // What is typed goes once the change went through, or when it is cancelled.
        let kept = !matches!(done, Some(RowDone::Cancel)) && (place == RowPlace::New || edit.changed());
        let mut rows = scenario.changes.clone();
        match (done, place) {
            (Some(RowDone::Save(row)), RowPlace::At(at)) => rows[at] = row,
            (Some(RowDone::Save(row)), RowPlace::New) => rows.push(row),
            (Some(RowDone::Remove), RowPlace::At(at)) => drop(rows.remove(at)),
            _ => {}
        }
        if rows != scenario.changes {
            acted = Some(StatusAction::SetRows { scenario: scenario.name.clone(), rows, saved: Some(place) });
        }
        if kept {
            state.rows.insert(key, edit);
        }
    }
    state.facts = facts;
    ui.horizontal_wrapped(|row| add_value(row, &scenario.name, open, state));
    acted
}

/// What was done with a row.
enum RowDone {
    Save(ChangedValue),
    /// What is typed goes.
    Cancel,
    Remove,
}

/// One changed value: which objects, what and its value as fields, and beside them how many
/// objects it reaches with what they have in the model, or Save and Cancel once something is typed.
#[allow(clippy::too_many_arguments)]
fn value_row(ui: &mut egui::Ui, scenario: &Scenario, place: RowPlace, edit: &mut RowEdit, columns: &Columns, model: &Model, facts: &mut Facts, wanted: bool) -> Option<RowDone> {
    let mut done = None;
    let mut entered = false;
    let salt = ("changed value", scenario.name.as_str(), place);
    let beside = |ui: &mut egui::Ui, edit: &RowEdit, facts: &mut Facts, entered: bool, done: &mut Option<RowDone>| {
        let row = edit.row(facts);
        let looked = row.as_ref().ok().and_then(|row| {
            let mut rows = scenario.changes.clone();
            let at = match place {
                RowPlace::At(at) => {
                    rows[at] = row.clone();
                    at
                }
                RowPlace::New => {
                    rows.push(row.clone());
                    rows.len() - 1
                }
            };
            facts.look(model, scenario, &rows, at)
        });
        let writing = place == RowPlace::New || edit.changed();
        if writing {
            let sound = matches!(looked, Some(Ok(_)));
            let why_not = match (&row, &looked) {
                _ if facts.outdated && !sound => "The model has just changed: looking at what this does in it".to_string(),
                (Err(why), _) | (_, Some(Err(why))) => why.clone(),
                _ => String::new(),
            };
            if ui.add_enabled(sound, egui::Button::new("Save")).on_disabled_hover_text(why_not).clicked() || (entered && sound) {
                *done = row.clone().ok().map(RowDone::Save);
            }
            if ui.button("Cancel").clicked() {
                *done = Some(RowDone::Cancel);
            }
        } else if ui.small_button(REMOVE).on_hover_text("Remove this changed value: the objects keep what they have in the model. Undo brings it back").clicked() {
            *done = Some(RowDone::Remove);
        }
        match &looked {
            Some(Ok(beside)) => {
                ui.weak(&beside.says);
                if let Some(warning) = &beside.warning {
                    prose_in(ui, warning, c32(pal().note));
                }
            }
            Some(Err(why)) => drop(prose_in(ui, why, c32(pal().problem))),
            // What is missing in a row only begun is said by Save.
            None => {
                if let Err(why) = &row
                    && !facts.outdated
                    && !matches!(edit.which(facts), Err(Unclear::Both(_)))
                    && !edit.objects.trim().is_empty()
                    && edit.what.is_some()
                    && !edit.value.trim().is_empty()
                {
                    prose_in(ui, why, c32(pal().problem));
                }
            }
        }
    };
    ui.horizontal(|row| {
        entered |= objects_field(row, salt, edit, columns.objects, facts, wanted);
        what_field(row, salt, edit, columns.what, facts);
        let only = edit.what.as_ref().and_then(What::only_value);
        let hint = edit.what.as_ref().map(What::hint).unwrap_or_default();
        let field = match only {
            Some(mut only) => row.add(row_field(&mut only, columns.value)).on_hover_text("A scenario can only turn breakdowns off. To change them, change the availability or the repair time"),
            None => row.add(row_field(&mut edit.value, columns.value).id_salt((salt, "value")).hint_text(hint)).on_hover_text("The value in this scenario, or a change from each object's own, such as -10%"),
        };
        entered |= field.lost_focus() && row.input(|input| input.key_pressed(egui::Key::Enter));
        if columns.beside {
            beside(row, edit, facts, entered, &mut done);
        }
    });
    if !columns.beside {
        ui.horizontal_wrapped(|row| beside(row, edit, facts, entered, &mut done));
    }
    if let Err(Unclear::Both(name)) = edit.which(facts) {
        ui.horizontal_wrapped(|row| {
            prose(row, &format!("`{name}` is a class and an object. Which do you mean?"));
            for (words, kind) in [("The class", Kind::Class), ("The object", Kind::Object)] {
                if row.button(words).clicked() {
                    edit.mean(&name, kind);
                }
            }
        });
    }
    done
}

/// A field of a row, as high as the list beside it.
fn row_field(text: &mut dyn egui::TextBuffer, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).desired_width(width - 16.0).min_size(egui::vec2(0.0, 26.0)).vertical_align(egui::Align::Center)
}

/// The field for which objects a row is for, with the names that complete the one being typed in a
/// list under it, every name while nothing is typed. Gives whether Enter was pressed on a finished
/// text: on an unfinished name, Enter takes the one marked.
fn objects_field(ui: &mut egui::Ui, salt: (&str, &str, RowPlace), edit: &mut RowEdit, width: f32, facts: &Facts, wanted: bool) -> bool {
    let id = ui.make_persistent_id((salt, "objects"));
    let open_id = id.with("open");
    let mut open: Option<OpenList> = ui.data_mut(|data| data.remove_temp(open_id));
    if let Some(list) = &mut open {
        pick_field::step(ui, id, list);
    }
    let field = ui.add(row_field(&mut edit.objects, width).id(id).hint_text("Conveyor, or M04, M05"));
    let hover = format!("Objects and classes, with commas between them, or `{ALL_OBJECTS}`. `except` leaves some out, such as Production station except M05");
    if wanted {
        field.request_focus();
        field.scroll_to_me(Some(egui::Align::Center));
    }
    if field.changed() || (field.gained_focus() && edit.objects.is_empty()) {
        open = Some(OpenList::new(edit.suggestions(facts))).filter(|list| !list.picking.is_empty());
    }
    let mut chosen = None;
    let mut over_list = false;
    if let Some(list) = &mut open {
        let (clicked, over) = pick_field::list(ui, id, field.rect, list);
        chosen = clicked;
        over_list = over;
    } else {
        field.clone().on_hover_text(hover.replace('`', ""));
    }
    let mut entered = false;
    if field.lost_focus() && !over_list {
        let (enter, tab) = ui.input(|input| (input.key_pressed(egui::Key::Enter), input.key_pressed(egui::Key::Tab)));
        let marked = open.as_ref().filter(|list| list.picking.moved() || edit.completes(facts)).and_then(|list| list.picking.place(list.picking.marked()));
        match marked {
            Some(place) if enter || tab => chosen = Some(place),
            _ => entered = enter,
        }
        if chosen.is_none() {
            open = None;
        }
    }
    let picked = chosen.and_then(|place| open.take()?.picking.entry(place).cloned());
    if let Some(entry) = picked {
        edit.complete(&entry, facts);
        // The keyboard stays in the field, after the name, for a comma and the next one.
        let mut typing = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
        let end = egui::text::CCursor::new(edit.objects.chars().count());
        typing.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
        typing.store(ui.ctx(), id);
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    if !field.has_focus() && !over_list && ui.input(|input| input.pointer.any_pressed()) {
        open = None;
    }
    if let Some(list) = open {
        ui.data_mut(|data| data.insert_temp(open_id, list));
    }
    entered
}

/// The list of what a row can change of the objects it names.
fn what_field(ui: &mut egui::Ui, salt: (&str, &str, RowPlace), edit: &mut RowEdit, width: f32, facts: &Facts) {
    let shown = edit.what.as_ref().map(What::label).unwrap_or_default();
    let field = PickField { value: &shown, shown: &shown, hint: "Choose", hover: "What it changes of them. Type to narrow the list", width: width - 8.0, height: 26.0, focus: None };
    let picked = pick_field::pick_field(ui, (salt, "what"), &field, || Arc::new(facts.whats(edit).iter().map(|what| Entry::new(what.label(), "")).collect()));
    if let Some(what) = picked.and_then(|picked| facts.whats(edit).into_iter().find(|what| what.label() == picked)) {
        edit.choose(what);
    }
}

// ---------- Expectations ----------

/// A verdict's word, as wide as every other, so that what follows stands in a column.
fn mark(row: &mut egui::Ui, (words, tone): (String, Tone)) {
    row.allocate_ui_with_layout(egui::vec2(MARK_WIDTH, row.spacing().interact_size.y), egui::Layout::left_to_right(egui::Align::Center), |cell| {
        cell.set_min_width(MARK_WIDTH);
        cell.colored_label(tone_colour(tone), words);
    });
}

/// The agreed expectations that count in a scenario, each with its verdict there, what the check
/// found and what it rests on once unfolded.
fn expectations(ui: &mut egui::Ui, block: &ScenarioBlock, status: &Status, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    let rows = status.rows_of(&block.name, &state.unfolded);
    let (columns, wide) = line_columns(ui.available_width());
    if !rows.is_empty() && columns.second_line.is_none() {
        ui.horizontal(|row| {
            row.add_space(FOLD_WIDTH);
            expectation_rows::heads(row, columns, "Found");
            row.weak("Verdict");
        });
    }
    for row in rows {
        match row {
            Row::More { request, more } => {
                let words = status.request(&request).map(RequestLine::origin).unwrap_or_default();
                if ui.selectable_label(false, format!("\u{2026} {more} more for {request}, all met")).on_hover_text(words).clicked() {
                    state.toggle(&request);
                }
            }
            Row::Line(line, inside) => {
                if let Some(action) = expectation(ui, line, inside, (columns, wide), block, status, open, state) {
                    acted = Some(action);
                }
            }
        }
    }
    acted
}

/// How wide the triangle before a line is, and what follows its verdict: its id and buttons, or
/// in a narrow tab its buttons alone.
const FOLD_WIDTH: f32 = 18.0;
const TAIL_WIDTH: f32 = 180.0;
const BUTTONS_WIDTH: f32 = 70.0;

/// The columns of a table of expectations this wide, and whether there is room for each one's id.
fn line_columns(available: f32) -> (LineColumns, bool) {
    let wide = available >= NARROW;
    (LineColumns::of(available, FOLD_WIDTH, MARK_WIDTH + if wide { TAIL_WIDTH } else { BUTTONS_WIDTH } + 24.0), wide)
}

/// An expectation in a scenario's table: its columns, or its fields once the pencil opened them,
/// and under it what it rests on, unfolded by a click on its row.
#[allow(clippy::too_many_arguments)]
fn expectation(ui: &mut egui::Ui, line: &ExpectationLine, inside: &InScenario, (columns, wide): (LineColumns, bool), block: &ScenarioBlock, status: &Status, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    let key = line_key(&line.id, &block.name);
    // A verdict badge's click scrolls to its line.
    if state.take_scroll(&key) || state.take_scroll(&format!("line {}", line.id)) {
        ui.scroll_to_cursor(Some(egui::Align::Center));
    }
    if state.lines.get(&line.id).is_some_and(|edit| edit.within == block.name)
        && let Some(mut edit) = state.lines.remove(&line.id)
    {
        let wanted = state.take_field_wish(&format!("change {}", line.id));
        let mut done = None;
        egui::Frame::group(ui.style()).show(ui, |frame| {
            frame.set_width(frame.available_width());
            done = line_form(frame, &format!("change {}", line.id), &mut edit, status, open, state, "Save", wanted);
        });
        if done == Some(FormDone::Save) {
            acted = Some(StatusAction::ChangeLine { id: line.id.clone(), edit: edit.clone() });
        }
        if done != Some(FormDone::Cancel) {
            state.lines.insert(line.id.clone(), edit);
        }
        return acted;
    }
    let row = LineRow { key: &key, line, found: inside.found.as_deref(), verdict: inside.verdict_text(), columns, wide };
    let (asked, pencil) = line_row(ui, &row, status, open, state);
    acted = asked.or(acted);
    if pencil {
        state.edit_line(line, &block.name);
    }
    if state.is_unfolded(&key) {
        ui.indent(("details", &key), |under| {
            for detail in line.details(inside, block.checked_at.as_deref()) {
                prose(under, &detail);
            }
            if crabsim_ui::status::is_needed_line(&line.text) {
                if under.small_button("Check the mix").on_hover_text("Work out, without a run, the mix of MU classes the model sends to these Stations, and how many they need").clicked() {
                    acted = Some(StatusAction::CheckMix { id: line.id.clone(), text: line.text.clone() });
                }
                match state.mixes.get(&line.id) {
                    Some(Ok(words)) => words.iter().for_each(|said| drop(prose(under, said))),
                    Some(Err(error)) => drop(under.colored_label(c32(pal().problem), error)),
                    None => {}
                }
            }
        });
    }
    acted
}

/// An agreed line as its row shows it, in a scenario's table or among the layout rules.
struct LineRow<'a> {
    /// What it is unfolded by.
    key: &'a str,
    line: &'a ExpectationLine,
    found: Option<&'a str>,
    verdict: (String, Tone),
    columns: LineColumns,
    /// Whether there is room for its id.
    wide: bool,
}

/// Draws an agreed line's row, a click on which unfolds it. Gives what was asked, and whether its
/// pencil was pressed.
fn line_row(ui: &mut egui::Ui, of: &LineRow, status: &Status, open: Open, state: &mut StatusTab) -> (Option<StatusAction>, bool) {
    let LineRow { key, line, found, verdict, columns, wide } = of;
    let mut acted = None;
    let mut pencil = false;
    let unfolded = state.is_unfolded(key);
    // The whole row unfolds it: what can be clicked in it lies over that.
    let row = ui.scope_builder(egui::UiBuilder::new().id_salt(("line", key)).sense(egui::Sense::CLICK), |scope| {
        if scope.response().hovered() {
            let faint = scope.visuals().faint_bg_color;
            let rect = egui::Rect::from_min_size(scope.cursor().min, egui::vec2(scope.available_width(), scope.spacing().interact_size.y));
            scope.painter().rect_filled(rect, 3.0, faint);
        }
        scope.set_min_width(scope.available_width());
        columns.row(scope, |row| {
            let triangle = cell(row, FOLD_WIDTH, |inside| inside.add(egui::Button::new(if unfolded { UNFOLDED } else { FOLDED }).frame(false).small()));
            if triangle.on_hover_text("Unfold what it rests on").clicked() {
                state.toggle(key);
            }
            if let Some(name) = expectation_rows::said_cells(row, &line.text, *columns, open.names) {
                acted = Some(StatusAction::Select(name));
            }
            cell(row, columns.after, |inside_cell| match found {
                Some(found) => inside_cell.label(*found).on_hover_text(*found),
                None => inside_cell.weak("\u{2013}"),
            });
            mark(row, verdict.clone());
            if let Some(request) = &line.request
                && state.is_unfolded(request)
                && status.request(request).is_some_and(|of| of.lines.len() > 1)
                && row.small_button("fold").on_hover_text(format!("Fold {request}'s expectations while all are met")).clicked()
            {
                state.toggle(request);
            }
            let hover = if line.scenarios.is_empty() { "Change this layout rule" } else { "Change this expectation and the scenarios it counts in" };
            pencil = row.small_button(PENCIL).on_hover_text(hover).clicked();
            let hover = if line.scenarios.is_empty() { "Remove this layout rule of yours, asking first" } else { "Remove this expectation of yours from every scenario, asking first" };
            if line.request.is_none() && row.small_button(REMOVE).on_hover_text(hover).clicked() {
                acted = Some(StatusAction::RemoveLine(line.id.clone()));
            }
            if *wide {
                match &line.request {
                    Some(request) => {
                        let words = status.request(request).map(RequestLine::origin).unwrap_or_default();
                        row.weak(format!("{} {request}", line.id)).on_hover_text(words);
                    }
                    None => drop(row.weak(format!("{} yours", line.id))),
                }
            }
        });
    });
    if row.response.clicked() {
        state.toggle(key);
    }
    (acted, pencil)
}

// ---------- Layout rules ----------

/// The Layout block: the agreed rules about the model itself, each with its verdict in the model
/// as it is, and the one being written. Without any it is its header alone.
fn layout_block(ui: &mut egui::Ui, status: &Status, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    let any = !state.rules.agreed().is_empty();
    let writing = state.new_rule.is_some();
    let narrow = ui.available_width() < NARROW;
    let (verdict, tone) = state.rules.summary().unwrap_or_else(|| ("no layout rules yet".to_string(), Tone::Quiet));
    let sound = state.problems == 0;
    let (mut folded, mut add) = (state.layout_folded, false);
    let stands = |ui: &mut egui::Ui| {
        ui.colored_label(tone_colour(tone), &verdict);
        ui.weak(if sound { "judged after each change, without a run" } else { "judged once the model has no problems" });
    };
    egui::Sides::new().shrink_left().truncate().show(
        ui,
        |left| {
            let triangle = if !any && !writing { "" } else if folded { FOLDED } else { UNFOLDED };
            let title = egui::RichText::new(format!("{triangle} Layout").trim_start()).strong().size(16.0);
            let hover = "What the model itself must keep to, such as no curves, nothing on a pillar, or at most so much floor. Agents are held to it";
            if left.add(egui::Button::new(title).frame(false)).on_hover_text(hover).clicked() {
                folded = !folded;
            }
            if !narrow {
                stands(left);
            }
        },
        |right| {
            if right.add_enabled(!writing, egui::Button::new("Add a layout rule")).on_hover_text("Write what the model itself must keep to. It is agreed at once, and only you change it").clicked() {
                add = true;
            }
        },
    );
    state.layout_folded = folded;
    if add {
        state.want_rule();
    }
    if narrow {
        ui.horizontal_wrapped(|row| stands(row));
    }
    if state.layout_folded || !(any || writing || state.new_rule.is_some()) {
        return acted;
    }
    ui.indent("layout rules", |inside| {
        let (columns, wide) = line_columns(inside.available_width());
        if any && columns.second_line.is_none() {
            inside.horizontal(|row| {
                row.add_space(FOLD_WIDTH);
                expectation_rows::heads(row, columns, "Found");
                row.weak("Verdict");
            });
        }
        // Owned, since a row may change the state its verdict is kept in.
        let rows: Vec<(ExpectationLine, Option<Judged>)> = state.rules.rows().into_iter().map(|(line, judged)| (line.clone(), judged.cloned())).collect();
        for (line, judged) in &rows {
            if let Some(action) = layout_rule(inside, line, judged.as_ref(), (columns, wide), status, open, state) {
                acted = Some(action);
            }
        }
        if let Some(mut edit) = state.new_rule.take() {
            inside.add_space(4.0);
            let wanted = state.take_field_wish("new rule");
            let done = egui::Frame::group(inside.style())
                .show(inside, |frame| {
                    frame.set_width(frame.available_width());
                    frame.strong("Add a layout rule");
                    rule_form(frame, "new rule", &mut edit, open, state, "Add", wanted)
                })
                .inner;
            if done == Some(FormDone::Save) {
                acted = Some(StatusAction::AddRule(edit.clone()));
            }
            if done != Some(FormDone::Cancel) {
                state.new_rule = Some(edit);
            }
        }
    });
    acted
}

/// An agreed layout rule: its row, or its fields once the pencil opened them, and unfolded why it
/// isn't met, the objects that have to do with it and what it asks of agents.
fn layout_rule(ui: &mut egui::Ui, line: &ExpectationLine, judged: Option<&Judged>, (columns, wide): (LineColumns, bool), status: &Status, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let key = rule_key(&line.id);
    if state.take_scroll(&key) || state.take_scroll(&format!("line {}", line.id)) {
        ui.scroll_to_cursor(Some(egui::Align::Center));
    }
    if let Some(mut edit) = state.changed_rules.remove(&line.id) {
        let wanted = state.take_field_wish(&key);
        let done = egui::Frame::group(ui.style())
            .show(ui, |frame| {
                frame.set_width(frame.available_width());
                rule_form(frame, &key, &mut edit, open, state, "Save", wanted)
            })
            .inner;
        let acted = (done == Some(FormDone::Save)).then(|| StatusAction::ChangeRule { id: line.id.clone(), edit: edit.clone() });
        if done != Some(FormDone::Cancel) {
            state.changed_rules.insert(line.id.clone(), edit);
        }
        return acted;
    }
    let verdict = judged.map_or_else(|| (if state.problems > 0 { "not judged" } else { "judging" }.to_string(), Tone::Quiet), Judged::verdict_text);
    let row = LineRow { key: &key, line, found: judged.and_then(|judged| judged.found.as_deref()), verdict, columns, wide };
    let (mut acted, pencil) = line_row(ui, &row, status, open, state);
    if pencil {
        state.edit_rule(line);
    }
    if state.is_unfolded(&key) {
        ui.indent(("details", &key), |under| {
            if let Some(why) = judged.and_then(|judged| judged.why.as_ref()) {
                prose(under, why);
            }
            if let Some(objects) = judged.map(|judged| &judged.objects).filter(|objects| !objects.is_empty()) {
                let words = if objects.len() == 1 { "Select it on the canvas".to_string() } else { format!("Select the {} objects on the canvas", objects.len()) };
                if under.small_button(words).on_hover_text("Selects what has to do with it, and brings it into view").clicked() {
                    acted = Some(StatusAction::SelectAll(objects.to_vec()));
                }
            }
            if let Some(rule) = layout_rules::SaidRule::of(&line.text) {
                under.add(egui::Label::new(egui::RichText::new(layout_rules::binds(rule.figure)).weak()).wrap());
            }
            for (label, said) in [("Source", &line.source), ("Assumes", &line.assumptions)] {
                if let Some(said) = said {
                    prose(under, &format!("{label}: {said}"));
                }
            }
        });
    }
    acted
}

/// A layout rule being written: what it says, and under Details its source and assumptions.
fn rule_form(ui: &mut egui::Ui, salt: &str, edit: &mut RuleEdit, open: Open, state: &mut StatusTab, save: &str, wanted: bool) -> Option<FormDone> {
    let written = expectation_rows::writing_rule(ui, salt, &mut edit.text, &mut edit.fields, &state.rules, open.model, wanted);
    details_fields(ui, salt, &mut edit.source, &mut edit.assumptions);
    let mut done = None;
    ui.horizontal(|row| {
        let why_not = written.ready.as_ref().err().cloned().unwrap_or_default();
        let ready = written.ready.is_ok();
        if row.add_enabled(ready, egui::Button::new(save)).on_disabled_hover_text(&why_not).clicked() || (written.entered && ready) {
            done = Some(FormDone::Save);
        }
        if row.button("Cancel").clicked() {
            done = Some(FormDone::Cancel);
        }
        if !ready && !written.said {
            expectation_rows::says_why_not(row, &why_not);
        }
    });
    done
}

/// Where a line comes from and what it takes for granted, folded unless it says either.
fn details_fields(ui: &mut egui::Ui, salt: &str, source: &mut String, assumptions: &mut String) {
    let has_details = !source.is_empty() || !assumptions.is_empty();
    egui::CollapsingHeader::new("Details").id_salt((salt, "details")).default_open(has_details).show(ui, |inside| {
        egui::Grid::new((salt, "details grid")).num_columns(2).show(inside, |grid| {
            for (label, value, hint) in [
                ("Source", source, "Where it comes from: a document, a person, the MES"),
                ("Assumptions", assumptions, "What it takes for granted, such as two shifts a day"),
            ] {
                grid.label(label).on_hover_text(hint);
                grid.add(egui::TextEdit::singleline(value).id_salt((salt, label)).desired_width(FIELD));
                grid.end_row();
            }
        });
    });
}

/// An expectation being written: what it says, a tick for each scenario it counts in, and under
/// Details its source and assumptions.
#[allow(clippy::too_many_arguments)]
fn line_form(ui: &mut egui::Ui, salt: &str, edit: &mut LineEdit, status: &Status, open: Open, state: &mut StatusTab, save: &str, wanted: bool) -> Option<FormDone> {
    let mut line = Writing { text: &mut edit.text, fields: &mut edit.fields, subjects: state.facts.subjects(), settled: false };
    let written = expectation_rows::writing(ui, salt, &mut line, open.model, open.hash, &mut state.checks, wanted);
    let all: Vec<String> = status.scenarios.iter().map(|scenario| scenario.name.clone()).collect();
    ui.horizontal_wrapped(|row| {
        row.label("Counts in").on_hover_text("The scenarios whose runs judge it. It has to be met in each of them");
        for name in &all {
            let mut counts = edit.scenarios.contains(name);
            if row.checkbox(&mut counts, name).changed() {
                edit.count_in(name, counts, &all);
            }
        }
    });
    details_fields(ui, salt, &mut edit.source, &mut edit.assumptions);
    let ready = written.ready.is_ok() && !edit.scenarios.is_empty();
    let why_not = written.ready.err().unwrap_or_else(|| "Tick at least one scenario it counts in".to_string());
    let mut done = None;
    ui.horizontal(|row| {
        if row.add_enabled(ready, egui::Button::new(save)).on_disabled_hover_text(&why_not).clicked() || (written.entered && ready) {
            done = Some(FormDone::Save);
        }
        if row.button("Cancel").clicked() {
            done = Some(FormDone::Cancel);
        }
        if !ready && !written.said {
            expectation_rows::says_why_not(row, &why_not);
        }
    });
    done
}

/// An expectation of the user's own being written at the foot of a scenario's block, with the
/// forms it can have behind its ?.
fn new_expectation(ui: &mut egui::Ui, status: &Status, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    let mut edit = state.new_line.take()?;
    let mut done = None;
    egui::Frame::group(ui.style()).show(ui, |frame| {
        frame.set_width(frame.available_width());
        frame.horizontal(|row| {
            row.strong("Add an expectation");
            if row.small_button("?").on_hover_text("The form of an expectation, with examples").clicked() {
                if state.syntax.is_some() {
                    state.syntax = None;
                } else {
                    acted = Some(StatusAction::Syntax);
                }
            }
        });
        let wanted = state.take_line_wish();
        done = line_form(frame, "new line", &mut edit, status, open, state, "Add", wanted);
        match &state.syntax {
            Some(Ok(forms)) => {
                for (form, kind) in forms.iter().zip(["An expectation", "An expectation about each MU entering an object"]) {
                    frame.add_space(4.0);
                    prose(frame, &format!("{kind}: `{}`", form.form));
                    for (text, means) in &form.examples {
                        frame.add(egui::Label::new(egui::RichText::new(text).code()).wrap());
                        frame.indent(("means", text), |inside| {
                            inside.weak(means);
                        });
                    }
                }
            }
            Some(Err(why)) => drop(frame.colored_label(c32(pal().problem), why)),
            None => {}
        }
    });
    if done == Some(FormDone::Save) {
        acted = Some(StatusAction::AddLine(edit.clone()));
    }
    if done != Some(FormDone::Cancel) {
        state.new_line = Some(edit);
    }
    acted
}

// ---------- Requests ----------

/// A request that waits, for the user or for its agent, as a card: what it asks, its drafts, the
/// scenarios it proposes, what was said, and the user's answer.
fn request_card(card: &mut egui::Ui, request: &RequestLine, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    let by = request.agent.as_ref().map(|agent| format!(", by {agent}")).unwrap_or_default();
    card.horizontal_wrapped(|row| {
        row.strong(&request.id);
        row.label(format!("{}{by}", request.state_text()));
    });
    let origin = request.origin();
    if !origin.is_empty() {
        card.add(egui::Label::new(egui::RichText::new(origin).italics()).wrap());
    }
    if let Some(restatement) = &request.restatement {
        prose(card, restatement);
    }
    if let Some(library) = &request.library {
        prose(card, library);
    }
    let choices = request_choices(card, request, state);
    let columns = LineColumns::of(card.available_width(), 0.0, TAIL_WIDTH);
    if !request.drafts.is_empty() && columns.second_line.is_none() {
        card.horizontal(|row| expectation_rows::heads(row, columns, if request.drafts.iter().any(|draft| draft.replaces.is_some()) { "Now" } else { "" }));
    }
    for draft in &request.drafts {
        if let Some(action) = draft_row(card, request, draft, columns, open, state) {
            acted = Some(action);
        }
    }
    for proposal in &request.scenarios {
        card.horizontal_wrapped(|row| {
            row.label(proposal.title());
            row.weak(&proposal.conditions);
            if row.small_button(REMOVE).on_hover_text("Take this scenario out of the request before you answer: its agent is told").clicked() {
                acted = Some(StatusAction::RemoveScenarioDraft { request: request.id.clone(), name: proposal.name.clone() });
            }
        });
        card.indent(("proposed scenario", &request.id, &proposal.name), |inside| {
            if proposal.changes.is_empty() {
                inside.weak("Nothing different from the model");
            }
            for change in &proposal.changes {
                prose(inside, change);
            }
        });
    }
    for out in &request.removes_scenarios {
        card.horizontal_wrapped(|row| {
            row.label(format!("Removes the scenario \"{out}\""));
            if row.small_button(REMOVE).on_hover_text("Keep the scenario: takes its removal out of the request, and its agent is told").clicked() {
                acted = Some(StatusAction::RemoveScenarioDraft { request: request.id.clone(), name: out.clone() });
            }
        });
    }
    for why in &request.problems {
        prose_in(card, why, c32(pal().problem));
    }
    for out in &request.removes {
        prose(card, &format!("Removes the agreed line `{out}`"));
    }
    for said in &request.thread {
        let faint = card.visuals().weak_text_color();
        prose_in(card, &said.text(), faint).on_hover_text(said.at.as_str());
    }
    if request.awaits_user() {
        let comment = state.comments.entry(request.id.clone()).or_default();
        card.add(egui::TextEdit::singleline(comment).id_salt(("comment", &request.id)).hint_text("What to change, or why you decline").desired_width(f32::INFINITY));
        let comment = Some(comment.trim().to_string()).filter(|comment| !comment.is_empty());
        card.horizontal(|row| {
            // What it lets the user choose is chosen first.
            let accept = row.add_enabled(choices.is_some(), egui::Button::new("Accept")).on_disabled_hover_text("Choose above first what happens where versions meet or clash");
            if accept.on_hover_text("Accepts the whole request: its drafts become agreed lines, which only you change").clicked()
                && let Some(with) = choices.clone()
            {
                acted = Some(StatusAction::Answer { request: request.id.clone(), answer: "accept", comment: comment.clone(), with });
            }
            let given = comment.is_some();
            if row.add_enabled(given, egui::Button::new("Ask for changes")).on_hover_text("Sends your comment to the agent, which works it into this request; it then waits for you again").on_disabled_hover_text("Type what you want changed first").clicked() {
                acted = Some(StatusAction::Answer { request: request.id.clone(), answer: "ask_for_changes", comment: comment.clone(), with: AcceptedWith::default() });
            }
            if row.add_enabled(given, egui::Button::new("Decline")).on_hover_text("Declines it with your reason: it stays, set aside, so no agent proposes it again without knowing").on_disabled_hover_text("Type why you decline it first").clicked() {
                acted = Some(StatusAction::Answer { request: request.id.clone(), answer: "decline", comment: comment.clone(), with: AcceptedWith::default() });
            }
        });
    }
    acted
}

/// A draft on its request's card, with its verdict in each scenario it would count in.
fn draft_row(card: &mut egui::Ui, request: &RequestLine, draft: &ExpectationLine, columns: LineColumns, open: Open, state: &mut StatusTab) -> Option<StatusAction> {
    let mut acted = None;
    let red = c32(pal().problem);
    let key = (request.id.clone(), draft.id.clone());
    // What the line it replaces says now, beside what it would say.
    let replaced = draft.replaces.as_ref().map(|id| (id, open.status.and_then(|status| status.as_ref().ok()).and_then(|status| status.expectations.iter().find(|line| &line.id == id))));
    columns.row(card, |row| {
        let writing = state.drafts.contains_key(&key);
        if !writing {
            if let Some(name) = expectation_rows::said_cells(row, &draft.text, columns, open.names) {
                acted = Some(StatusAction::Select(name));
            }
            cell(row, columns.after, |inside| match &replaced {
                Some((_, Some(line))) => drop(inside.label(now_says(&line.text, &draft.text)).on_hover_text(format!("{} says now: {}", line.id, line.text))),
                Some((id, None)) => drop(inside.weak(format!("replaces {id}"))),
                None => {}
            });
        }
        if !writing && row.small_button(PENCIL).on_hover_text("Change this draft before you answer: its agent is told what you changed").clicked() {
            state.edit_draft(&request.id, draft);
        }
        if row.small_button(REMOVE).on_hover_text("Take this draft out of the request before you answer: its agent is told").clicked() {
            acted = Some(StatusAction::RemoveDraft { request: request.id.clone(), id: draft.id.clone(), was: draft.text.clone() });
        }
        let id = row.weak(&draft.id);
        if let Some((replaces, _)) = &replaced {
            id.on_hover_text(format!("Replaces {replaces}"));
        }
    });
    card.indent(("draft in scenarios", &key), |under| {
        if layout_rules::is_rule(&draft.text) {
            let judged = state.rules.of_draft(&request.id, draft);
            under.horizontal_wrapped(|row| {
                row.weak("a layout rule, about the model itself");
                let (words, tone) = judged.map_or_else(|| ("not judged yet".to_string(), Tone::Quiet), Judged::verdict_text);
                row.colored_label(tone_colour(tone), words);
                if let Some(found) = judged.and_then(|judged| judged.found.as_ref()) {
                    row.weak(format!("found {found}"));
                }
            });
            if let Some(why) = judged.and_then(|judged| judged.why.as_ref()) {
                let faint = under.visuals().weak_text_color();
                prose_in(under, why, faint);
            }
        }
        for inside in &draft.scenarios {
            under.horizontal_wrapped(|row| {
                row.weak(format!("in \"{}\"", inside.scenario));
                if inside.proposed && inside.verdict.is_none() {
                    row.weak("judged once you accept the scenario");
                } else {
                    let (words, tone) = inside.verdict_text();
                    row.colored_label(tone_colour(tone), words);
                }
                if let Some(found) = &inside.found {
                    row.weak(format!("found {found}"));
                }
            });
            if let Some(why) = &inside.cannot_be_met {
                prose_in(under, &format!("Can't be met: {why}"), red).on_hover_text("crabsim works this out from the model, without running it");
            }
        }
    });
    let mut close = false;
    let wanted = state.take_field_wish(&format!("draft {} {}", request.id, draft.id));
    if let Some(edit) = state.drafts.get_mut(&key) {
        if let Some(revised) = &edit.revised {
            prose(card, &format!("{} revised it since you began: `{revised}`. Carry your change over, then Save.", request.agent.as_deref().unwrap_or("Its agent")));
        }
        let salt = format!("draft {} {}", key.0, key.1);
        let written = match &mut edit.rule {
            Some(fields) => expectation_rows::writing_rule(card, &salt, &mut edit.text, fields, &state.rules, open.model, wanted),
            None => {
                let mut line = Writing { text: &mut edit.text, fields: &mut edit.fields, subjects: state.facts.subjects(), settled: false };
                expectation_rows::writing(card, &salt, &mut line, open.model, open.hash, &mut state.checks, wanted)
            }
        };
        card.horizontal(|row| {
            let ready = written.ready.is_ok() && edit.text.trim() != edit.was;
            let why_not = written.ready.err().unwrap_or_else(|| "It says what the draft says already".to_string());
            if row.add_enabled(ready, egui::Button::new("Save")).on_disabled_hover_text(&why_not).clicked() || (written.entered && ready) {
                acted = Some(StatusAction::ChangeDraft { request: request.id.clone(), id: draft.id.clone(), was: edit.was.clone(), text: edit.text.trim().to_string() });
            }
            if row.button("Cancel").clicked() {
                close = true;
            }
            if !ready && !written.said {
                expectation_rows::says_why_not(row, &why_not);
            }
        });
    }
    if close {
        state.drafts.remove(&key);
    }
    acted
}

/// What a line says now beside a draft that replaces it: only what it expects where they are about
/// the same figure of the same object.
fn now_says(now: &str, draft: &str) -> String {
    use crabsim_ui::expecting::Said;
    use crabsim_ui::layout_rules::SaidRule;
    if let Some(rule) = SaidRule::of(now) {
        let same = SaidRule::of(draft).is_some_and(|other| (other.subject, other.figure) == (rule.subject.clone(), rule.figure));
        return if same { rule.expected } else { format!("{} {} {}", rule.subject, rule.figure.name(), rule.expected) };
    }
    match (Said::of(now), Said::of(draft)) {
        (Said::Columns { subject, figure, own, expected, .. }, Said::Columns { subject: of, figure: other, own: its, .. }) if (&subject, figure, &own) == (&of, other, &its) => expected,
        (Said::Columns { subject, figure, own, expected, .. }, _) => format!("{subject} {} {expected}", crabsim_ui::expecting::measured(figure, &own)),
        (Said::Text(text), _) => text,
    }
}

/// A request on its one line in a list: its id, standing, words cut short and the lines it gave,
/// a click unfolding its restatement and thread. One that stands has Remove only unfolded.
fn request_row(list: &mut egui::Ui, request: &RequestLine, names: &[String], stands: bool) -> Option<StatusAction> {
    let mut acted = None;
    let id = list.make_persistent_id(("request row", &request.id));
    let mut open = list.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
    list.horizontal_wrapped(|row| {
        if row.selectable_label(open, egui::RichText::new(&request.id).strong()).on_hover_text("Unfold its restatement and what was said").clicked() {
            open = !open;
        }
        row.weak(request.state_text());
        row.label(request.short());
        let gave = request.gave();
        if !gave.is_empty() {
            row.weak(format!("gave {gave}"));
        }
        if !stands && row.small_button("Remove").on_hover_text("Removes it from the record, asking first").clicked() {
            acted = Some(StatusAction::RemoveRequests(vec![request.id.clone()]));
        }
    });
    list.data_mut(|data| data.insert_temp(id, open));
    if open {
        list.indent(("request details", &request.id), |inside| {
            let origin = request.origin();
            if !origin.is_empty() {
                inside.add(egui::Label::new(egui::RichText::new(origin).italics()).wrap());
            }
            if let Some(restatement) = &request.restatement {
                prose(inside, restatement);
            }
            if let Some(library) = &request.library {
                prose(inside, library);
            }
            for draft in &request.drafts {
                inside.horizontal_wrapped(|row| {
                    row.strong(&draft.id);
                    if let Some(name) = line_code(row, &draft.text, names) {
                        acted = Some(StatusAction::Select(name));
                    }
                });
            }
            for said in &request.thread {
                let faint = inside.visuals().weak_text_color();
                prose_in(inside, &said.text(), faint).on_hover_text(said.at.as_str());
            }
            if stands && inside.small_button("Remove").on_hover_text("Removes it from the record, asking first: its agreed lines become your own").clicked() {
                acted = Some(StatusAction::RemoveRequests(vec![request.id.clone()]));
            }
        });
    }
    acted
}
