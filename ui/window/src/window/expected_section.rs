//! Drawing what is expected of an object or a class beside its figures, in the Statistics section
//! of its window (ADR 0045): the scenario shown, the rows, and an expectation being set. What the
//! rows say is worked out in `crabsim_ui::at_object`.

use crate::expectation_rows::{self, cell, Writing};
use crate::must_do::tone_colour;
use crate::{c32, figure_name, figures, pal, prose_in};
use bevy_egui::egui;
use crabsim::figures::Figure;
use crabsim_model::Model;
use crabsim_ui::at_object::{About, Checked, InWhich, Line, Row, Saving, Setting, Values, What};
use crabsim_ui::expecting::Said;
use crabsim_ui::status::{LineChecks, ScenarioBlock};
use std::sync::Arc;

/// What the section is drawn from.
pub struct Shown<'a> {
    pub of: &'a About,
    pub in_which: InWhich,
    pub scenarios: Vec<String>,
    /// Where the scenario shown stands.
    pub block: Option<ScenarioBlock>,
    pub lines: Arc<Vec<Line>>,
    /// Its last check's figures, none without a check or until they are read.
    pub checked: Option<Arc<Checked>>,
    /// Why they couldn't be read.
    pub unread: Option<String>,
    pub model: &'a Model,
    pub hash: Option<&'a str>,
    pub setting: Option<&'a mut Setting>,
    /// The new or changed expectation's first field takes the keyboard.
    pub wanted: bool,
    pub checks: &'a mut LineChecks,
    /// A run was asked for and hasn't begun.
    pub starting: bool,
}

/// What the user asked for in the section.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Shows this scenario here, in every object's window. What runs stays as it is.
    Choose(String),
    /// Runs this scenario's check.
    Run(String),
    NewScenario,
    /// A new expectation on this figure, or on one still to be chosen.
    Set(Option<Figure>),
    /// The fields of the agreed line with this id.
    Change(String),
    OpenClass(String),
    Save { take_over: bool },
    Remove { take_over: bool },
    Cancel,
}

/// As wide as this the rows have columns, and take two lines in a narrower window.
const WIDE: f32 = 470.0;
/// The verdict's column and the pencil's: wider contents would widen the window, and the columns
/// with it, frame after frame.
const VERDICT_WIDTH: f32 = 86.0;
const PENCIL_WIDTH: f32 = 34.0;

/// The scenario shown, and the last check in it with a button to run one where it is needed.
/// `running` says a run is on the canvas, whose values the rows show.
fn scenario(ui: &mut egui::Ui, shown: &Shown, running: bool) -> Option<Ask> {
    let mut asked = None;
    ui.horizontal_wrapped(|row| match &shown.in_which {
        InWhich::None => {
            row.label("What is expected counts in a scenario, and this model has none yet.");
            if row.small_button("New scenario").on_hover_text("Say how long the model runs and what is different in it, in What the model must do").clicked() {
                asked = Some(Ask::NewScenario);
            }
        }
        InWhich::Played(name) => {
            row.label("In scenario");
            row.strong(name).on_hover_text("The scenario the run on the canvas plays");
        }
        InWhich::Only(name) => {
            row.label("In scenario");
            row.strong(name).on_hover_text("The model's only scenario");
        }
        InWhich::Chosen(_) | InWhich::Unsaid => {
            row.label("In scenario");
            let name = shown.in_which.name();
            let menu = egui::ComboBox::from_id_salt("in scenario").width(180.0).selected_text(name.unwrap_or("Choose a scenario")).show_ui(row, |menu| {
                for scenario in &shown.scenarios {
                    if menu.selectable_label(name == Some(scenario), scenario).clicked() && name != Some(scenario) {
                        asked = Some(Ask::Choose(scenario.clone()));
                    }
                }
            });
            menu.response.on_hover_text("Whose last check and expectations the windows of objects and classes show. What Init and Start run is chosen beside Init");
        }
    });
    if shown.in_which == InWhich::Unsaid {
        ui.weak("Choose one to see what is expected in it and what its last check found, and to add to it.");
    }
    if running && !matches!(shown.in_which, InWhich::Played(_)) {
        ui.weak("The run on the canvas is of the model as it is, so it says nothing of what is expected here.");
        return asked;
    }
    let Some(block) = &shown.block else { return asked };
    let checking = shown.starting || !block.running.is_empty();
    // Beside a run's own values a check that is up to date has nothing to add.
    if checking || block.run.is_none() || !block.current || !running {
        ui.horizontal_wrapped(|row| {
            if checking {
                row.weak("Checking\u{2026}");
            } else if block.run.is_none() {
                row.weak("Not checked yet");
            } else if !block.current {
                row.weak(match &block.changed_files[..] {
                    [] => "The last check is of the model before a change".to_string(),
                    _ => format!("Since the last check {}", block.what_changed().replacen(" since", "", 1)),
                })
                .on_hover_text(&block.summary);
            } else {
                row.weak(crabsim_ui::status::capitalised(&block.summary));
            }
            if !checking && (block.run.is_none() || !block.current) {
                let run = row.add_enabled(block.problems.is_empty(), egui::Button::new("Run").small());
                if run.on_hover_text(format!("Run the check of \"{}\"", block.name)).on_disabled_hover_text(block.problems.join("\n")).clicked() {
                    asked = Some(Ask::Run(block.name.clone()));
                }
            }
        });
    }
    if let Some(why) = &shown.unread {
        prose_in(ui, &format!("Its figures can't be read: {why}"), ui.visuals().weak_text_color());
    }
    asked
}

/// The section, whose rows have `values`. `running` says those are the run's on the canvas, which
/// come first then: the window opens no higher than its sections before this one leave room for a
/// few rows, and the figures are what a run is watched for. The scenario stands under them.
pub fn section(ui: &mut egui::Ui, shown: &mut Shown, kind: Option<crabsim::ObjectKind>, values: Values, running: bool) -> Option<Ask> {
    let mut asked = if running { None } else { scenario(ui, shown, running) };
    let named = shown.in_which.name().is_some();
    // Whether the canvas' run is this scenario: the last check's verdicts say nothing of another.
    let judged = !running || matches!(shown.in_which, InWhich::Played(_));
    let old = !running && shown.block.as_ref().is_some_and(|block| !block.current);
    // With several scenarios and none chosen there is nothing to say of the figures yet.
    let rows = if running || shown.in_which != InWhich::Unsaid { crabsim_ui::at_object::rows(kind, values, &shown.lines) } else { Vec::new() };
    let columns = Columns::of(ui.available_width());
    if columns.wide && !rows.is_empty() {
        ui.horizontal(|row| {
            let value = if running { "This run" } else { "Last check" };
            // The verdict isn't on the values of a run on the canvas.
            let verdict = if running && judged { "Last check" } else { "" };
            for (words, width) in [("Figure", columns.figure), (value, columns.value), ("Expected", columns.expected), ("For", columns.whom), (verdict, VERDICT_WIDTH)] {
                let head = cell(row, width, |inside| inside.weak(words));
                if words == "Expected"
                    && let Some(name) = shown.in_which.name()
                {
                    head.on_hover_text(format!("In scenario \"{name}\""));
                }
            }
        });
    }
    let striped = ui.visuals().faint_bg_color;
    let mut form_drawn = false;
    for (at, row) in rows.iter().enumerate() {
        let back = ui.painter().add(egui::Shape::Noop);
        let area = ui.scope(|inside| {
            // As close as the figures of a table are read.
            (inside.spacing_mut().interact_size.y, inside.spacing_mut().item_spacing.y) = (20.0, 2.0);
            asked = asked.take().or(draw_row(inside, row, columns, Drawn { shown, named, judged, old }));
        });
        if at % 2 == 1 {
            ui.painter().set(back, egui::Shape::rect_filled(area.response.rect, 2.0, striped));
        }
        // An expectation being set stands under the figure it is on.
        let last_of_it = rows.get(at + 1).is_none_or(|next| !next.goes_on);
        let here = shown.setting.as_ref().is_some_and(|setting| match &setting.id {
            Some(id) => row.line.as_ref().is_some_and(|line| &line.id == id),
            None => last_of_it && matches!((&row.what, setting.at), (What::Figure(figure), Some(at)) if *figure == at),
        });
        if here && !form_drawn {
            form_drawn = true;
            asked = asked.take().or(form(ui, shown));
        }
    }
    if !form_drawn && shown.setting.is_some() {
        asked = asked.take().or(form(ui, shown));
    } else if named && shown.setting.is_none() {
        ui.add_space(4.0);
        if ui.link("+ Add an expectation").on_hover_text("On any of its figures, chosen from a list").clicked() {
            asked = Some(Ask::Set(None));
        }
    }
    if running {
        ui.add_space(4.0);
        asked = asked.take().or(scenario(ui, shown, running));
    }
    asked
}

#[derive(Clone, Copy)]
struct Columns {
    wide: bool,
    figure: f32,
    value: f32,
    expected: f32,
    whom: f32,
}

impl Columns {
    fn of(available: f32) -> Columns {
        let wide = available >= WIDE;
        let rest = (available - VERDICT_WIDTH - PENCIL_WIDTH).clamp(200.0, 760.0);
        if wide {
            Columns { wide, figure: rest * 0.3, value: rest * 0.18, expected: rest * 0.255, whom: rest * 0.265 }
        } else {
            Columns { wide, figure: available * 0.55, value: available * 0.25, expected: rest * 0.5 - 6.0, whom: rest * 0.5 - 6.0 }
        }
    }
}

/// What drawing a row needs of the section.
struct Drawn<'a, 'b> {
    shown: &'a Shown<'b>,
    /// A scenario is chosen, so an expectation can be added.
    named: bool,
    /// The verdicts are of what the rows show.
    judged: bool,
    /// The values are of the model before a change.
    old: bool,
}

fn draw_row(ui: &mut egui::Ui, row: &Row, columns: Columns, of: Drawn) -> Option<Ask> {
    let mut asked = None;
    let first = |line: &mut egui::Ui| match &row.what {
        What::Figure(figure) if row.goes_on => cell(line, columns.figure, |inside| drop(inside.weak("").on_hover_text(figure.name()))),
        What::Figure(figure) => cell(line, columns.figure, |inside| drop(figure_name(inside, figure.name(), figures::is_part(*figure)).on_hover_text(figures::meaning(*figure)))),
        What::Own(name) if row.goes_on => cell(line, columns.figure, |inside| drop(inside.weak("").on_hover_text(name))),
        What::Own(name) => cell(line, columns.figure, |inside| drop(figure_name(inside, name, false).on_hover_text("An attribute of your own, as it is now or was when the check ended."))),
        What::Pauses => cell(line, columns.figure, |inside| drop(inside.label("Pauses").on_hover_text("How often it was paused."))),
        // Across the columns a line with fields has.
        What::Text(text) => cell(line, columns.figure + columns.value + if columns.wide { columns.expected } else { 0.0 }, |inside| drop(inside.monospace(text).on_hover_text(text))),
    };
    let value = |line: &mut egui::Ui| {
        if matches!(row.what, What::Text(_)) {
            return;
        }
        cell(line, columns.value, |inside| {
            let text = egui::RichText::new(&row.value);
            let label = inside.label(if of.old { text.weak() } else { text });
            if of.old {
                label.on_hover_text("From before a change: run the check again for its value now");
            } else if !row.value.is_empty() {
                label.on_hover_text(&row.value);
            }
        });
    };
    let rest = |line: &mut egui::Ui, asked: &mut Option<Ask>| {
        let Some(on_it) = &row.line else {
            if let What::Figure(figure) = &row.what
                && of.named
                && of.shown.setting.is_none()
                && line.add(egui::Label::new(egui::RichText::new("+ Add").weak()).sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Add an expectation on {}", figure.name())).clicked()
            {
                *asked = Some(Ask::Set(Some(*figure)));
            }
            return;
        };
        if let Said::Columns { expected, .. } = &on_it.said {
            cell(line, columns.expected, |inside| {
                let text = egui::RichText::new(expected);
                inside.label(if on_it.class.is_some() { text.weak() } else { text }).on_hover_text(&on_it.text);
            });
        }
        // One of the class has no pencil here, whose place it takes in a narrow window.
        let whom = columns.whom + if columns.wide || on_it.class.is_none() { 0.0 } else { PENCIL_WIDTH };
        cell(line, whom, |inside| match &on_it.class {
            Some(class) => {
                if inside.link(&on_it.whom).on_hover_text("It is for the whole class, and changed in the class's window: open that").clicked() {
                    *asked = Some(Ask::OpenClass(class.clone()));
                }
            }
            None => drop(inside.label(&on_it.whom).on_hover_text(&on_it.whom)),
        });
        cell(line, VERDICT_WIDTH, |inside| {
            if !of.judged {
                return;
            }
            let (words, tone) = &on_it.verdict;
            let word = words.strip_suffix(" before a change").unwrap_or(words);
            let found = on_it.found.as_deref().map(|found| format!(", found {found}")).unwrap_or_default();
            inside.colored_label(tone_colour(*tone), word).on_hover_text(format!("In the last check: {words}{found}"));
        });
        if on_it.class.is_none() && line.small_button(PENCIL).on_hover_text("Change this expectation, or remove it").clicked() {
            *asked = Some(Ask::Change(on_it.id.clone()));
        }
    };
    if columns.wide {
        ui.horizontal(|line| {
            line.set_min_width(line.available_width());
            first(line);
            value(line);
            rest(line, &mut asked);
        });
    } else {
        ui.horizontal(|line| {
            line.set_min_width(line.available_width());
            first(line);
            value(line);
            if row.line.is_none() {
                rest(line, &mut asked);
            }
        });
        if row.line.is_some() {
            ui.horizontal(|line| {
                line.add_space(12.0);
                rest(line, &mut asked);
            });
        }
    }
    asked
}

/// The button that changes one line, the pencil What the model must do has.
const PENCIL: &str = "\u{1f58a}";

/// The fields of an expectation being set here: whom it is for, a figure of that, and what it is
/// held against.
fn form(ui: &mut egui::Ui, shown: &mut Shown) -> Option<Ask> {
    let setting = shown.setting.as_deref_mut()?;
    let mut asked = None;
    egui::Frame::group(ui.style()).show(ui, |frame| {
        frame.set_width(frame.available_width());
        if setting.saving != Saving::Not {
            frame.disable();
        }
        if setting.removing {
            frame.label("Remove this expectation from every scenario it counts in? Undo (u) brings it back.");
            frame.horizontal(|row| {
                let held = matches!(&setting.refused, Some((_, true)));
                if row.button(if held { "Remove anyway" } else { "Remove" }).clicked() {
                    asked = Some(Ask::Remove { take_over: held });
                }
                if row.button("Keep").clicked() {
                    (setting.removing, setting.refused) = (false, None);
                }
            });
        } else {
            asked = fields(frame, setting, shown.of, shown.model, shown.hash, &shown.scenarios, shown.checks, shown.wanted);
        }
        if let Some((why, _)) = &setting.refused {
            prose_in(frame, why, c32(pal().problem));
        }
    });
    asked
}

#[allow(clippy::too_many_arguments)]
fn fields(frame: &mut egui::Ui, setting: &mut Setting, of: &About, model: &Model, hash: Option<&str>, scenarios: &[String], checks: &mut LineChecks, wanted: bool) -> Option<Ask> {
    let mut asked = None;
    let edit = &mut setting.edit;
    let salt = format!("expected of {}", of.name());
    if let Some(fields) = &mut edit.fields {
        frame.horizontal_wrapped(|row| {
            row.label("For");
            let subjects = of.subjects(model);
            let said = subjects.iter().find(|(subject, _)| *subject == fields.subject).map_or(fields.subject.clone(), |(_, said)| said.clone());
            egui::ComboBox::from_id_salt("for whom").width(180.0).selected_text(said).show_ui(row, |menu| {
                for (subject, said) in subjects {
                    if menu.selectable_label(subject == fields.subject, said).clicked() && subject != fields.subject {
                        fields.choose_subject(subject, model);
                        expectation_rows::want_next(menu.ctx(), &salt, fields);
                    }
                }
            });
        });
    }
    let mut line = Writing { text: &mut edit.text, fields: &mut edit.fields, subjects: Arc::default(), settled: true };
    let written = expectation_rows::writing(frame, &salt, &mut line, model, hash, checks, wanted);
    if scenarios.len() > 1 {
        frame.horizontal_wrapped(|row| {
            row.label("Counts in");
            for scenario in scenarios {
                let mut ticked = edit.scenarios.contains(scenario);
                if row.checkbox(&mut ticked, scenario).changed() {
                    if ticked { edit.scenarios.push(scenario.clone()) } else { edit.scenarios.retain(|other| other != scenario) }
                }
            }
        });
    }
    frame.horizontal(|row| {
        let ready = written.ready.is_ok() && !edit.scenarios.is_empty();
        let why_not = written.ready.err().unwrap_or_else(|| "Tick at least one scenario it counts in".to_string());
        let held = matches!(&setting.refused, Some((_, true)));
        let words = match (&setting.id, held) {
            (_, true) => "Change anyway",
            (Some(_), _) => "Save",
            (None, _) => "Add",
        };
        if row.add_enabled(ready, egui::Button::new(words)).on_disabled_hover_text(&why_not).clicked() || (written.entered && ready) {
            asked = Some(Ask::Save { take_over: held });
        }
        if row.button("Cancel").clicked() {
            asked = Some(Ask::Cancel);
        }
        if setting.removable && row.button("Remove\u{2026}").clicked() {
            (setting.removing, setting.refused) = (true, None);
        }
        if !ready && !written.said {
            expectation_rows::says_why_not(row, &why_not);
        }
    });
    asked
}
