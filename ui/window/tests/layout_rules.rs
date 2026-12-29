//! The Layout block of What the model must do without a window (ADR 0046, spec issue 416, L9): the
//! fields a layout rule is chosen in, and the open model's rules judged away from the drawing
//! thread after each change of the model or of the hall it stands in.

#[path = "common/desk.rs"]
mod desk;

use crabsim_catalogue::{Catalogue, Settings, Source};
use crabsim_model::expect::{Comparison, Verdict};
use crabsim_model::{load, LayoutFigure, LayoutUse};
use crabsim_window::hall::corners_of;
use crabsim_window::layout_rules::{check_rule, is_rule, offered, subjects, Answer, RuleEdit, RuleFields, SaidRule};
use crabsim_window::layouts::Naming;
use crabsim_window::status::{check_line, rule_key, NextButton, StatusTab, Tone};
use crabsim_window::view::{Point, Rect};
use crabsim_window::workspace::{Came, Refusal};
use desk::Desk;
use serde_json::json;

/// A curved conveyor, two Stations on the same floor and an MU class.
const MODEL: &str = r#"{ "format_version": 5, "classes": [{ "name": "Pallet", "parent": "MU", "attributes": { "length": 1.2, "width": 0.8 } }],
  "instances": [
    { "name": "Bend", "class": "Conveyor", "position": { "x": 5, "y": 5 }, "attributes": { "path": [{ "straight": 3 }, { "arc": { "radius": 2, "angle": 90 } }] } },
    { "name": "Saw", "class": "Station", "position": { "x": 30, "y": 5 } },
    { "name": "Press", "class": "Station", "position": { "x": 30.5, "y": 5 } } ],
  "scenarios": [{ "name": "Normal day" }] }"#;

fn rule(text: &str) -> RuleEdit {
    RuleEdit { text: text.to_string(), ..RuleEdit::default() }
}

fn state() -> StatusTab {
    let mut state = StatusTab::new();
    state.another_model();
    state
}

/// Follows the desk's model as the window does each frame. Gives whether something was asked.
fn follow(desk: &mut Desk, state: &mut StatusTab) -> bool {
    desk.workspace.check();
    let sound = desk.workspace.problem_count() == 0;
    let reads = state.rule_reads();
    state.rules.read(reads);
    let of = desk.workspace.file_hash().map(str::to_string);
    state.rules.follow(of.as_deref(), desk.workspace.latest(), desk.layouts.models_hall().map(|(hall, _)| hall), sound);
    let Some(question) = state.rules.question() else { return false };
    desk.workspace.read_behind(move |workspace| Box::new(workspace.judge_rules(question)));
    desk.workspace.wait_for_runs();
    for came in desk.workspace.came() {
        // One about the layouts asked for before can come only now.
        if let Came::Read(answer) = came
            && let Ok(answer) = answer.downcast::<Answer>()
        {
            state.rules.came(*answer);
        }
    }
    true
}

/// Each agreed rule's text, verdict and what was found, as the block lists them.
fn rows(state: &StatusTab) -> Vec<(String, String, Option<String>)> {
    let row = |(line, judged): (&crabsim_window::status::ExpectationLine, Option<&crabsim_window::layout_rules::Judged>)| {
        (line.text.clone(), judged.map_or("judging".to_string(), |judged| judged.verdict_text().0), judged.and_then(|judged| judged.found.clone()))
    };
    state.rules.rows().into_iter().map(row).collect()
}

#[test]
fn every_figure_can_be_chosen_and_reads_back() {
    let model = load(MODEL).unwrap();
    for figure in LayoutFigure::ALL {
        let mut fields = RuleFields::default();
        if figure.of_mu_class() {
            fields.choose_subject("Pallet".to_string());
        }
        assert!(offered(&fields.subject).iter().any(|entry| entry.name == figure.name()), "{}", figure.name());
        fields.choose(figure.name());
        assert_eq!(fields.comparison, if figure.of_mu_class() { Comparison::Equal } else { Comparison::AtMost });
        assert!(fields.line().is_err(), "a value is missing");
        fields.value = "2".to_string();
        let line = fields.line().unwrap();
        assert!(is_rule(&line), "{line}");
        assert_eq!(check_rule(&line, &model), Ok(()), "{line}");
        assert_eq!(RuleFields::of(&line), Some(fields.clone()), "{line}");
        assert_eq!(SaidRule::of(&line).unwrap().figure, figure);
        assert!(check_line(&line, &model).unwrap_err().contains("under Layout"), "a scenario's block sends it there");
    }
    let named: Vec<String> = subjects(&model).iter().map(|entry| entry.name.to_string()).collect();
    assert_eq!(named[0], "model");
    assert!(named.contains(&"Pallet".to_string()) && !named.contains(&"Station".to_string()), "{named:?}");
}

#[test]
fn fields_keep_what_fits_and_say_what_doesnt() {
    let mut fields = RuleFields::default();
    fields.choose("curves");
    fields.value = "0".to_string();
    fields.choose("overlaps");
    assert_eq!(fields.value, "0", "both are counts");
    fields.choose("floor_space_m2");
    assert_eq!((fields.value.as_str(), fields.unit_beside()), ("", "m²"));
    fields.choose_subject("Pallet".to_string());
    assert_eq!(fields.figure, None, "a class has no floor");
    fields.choose("length");
    fields.value = "1800 mm".to_string();
    assert_eq!((fields.unit_beside(), fields.line().unwrap().as_str()), ("", "Pallet.length = 1800 mm"));
    assert_eq!(RuleFields::of("Pallet.length = 1800 mm").unwrap().value, "1800 mm");
    assert_eq!(SaidRule::of("model.floor_space_m2 <= 2000").unwrap().expected, "at most 2000 m²");
    assert_eq!(SaidRule::of("Pallet.length = 1.8").unwrap().expected, "equal to 1.8 m");
    assert_eq!(RuleFields::of("model.throughput_per_hour since start >= 60/h"), None);
    let model = load(MODEL).unwrap();
    assert!(check_rule("model.throughput_per_hour since start >= 60/h", &model).unwrap_err().contains("expectation of a scenario"));
    assert!(check_rule("Palette.length = 1 m", &model).is_err());
}

#[test]
fn rules_are_judged_after_each_change_of_the_model_without_a_run() {
    let mut desk = Desk::of("rules", MODEL);
    let mut state = state();
    assert!(!follow(&mut desk, &mut state), "nothing to judge without a rule");
    assert_eq!(state.rules.summary(), None);
    for text in ["model.curves = 0", "model.cross_conveyors = 0", "model.overlaps = 0"] {
        desk.workspace.add_rule(&rule(text), false).unwrap();
    }
    assert!(follow(&mut desk, &mut state));
    let found = |text: &str| Some(text.to_string());
    assert_eq!(
        rows(&state),
        [
            ("model.curves = 0".to_string(), "not met".to_string(), found("1")),
            ("model.overlaps = 0".to_string(), "not met".to_string(), found("1")),
            ("model.cross_conveyors = 0".to_string(), "met".to_string(), found("0")),
        ],
        "those not met first"
    );
    assert_eq!(state.rules.summary(), Some(("1 of 3 layout rules met".to_string(), Tone::Bad)));
    let broken: Vec<Vec<String>> = state.rules.not_met().map(|(_, judged)| judged.objects.to_vec()).collect();
    assert_eq!(broken, [vec!["Bend".to_string()], vec!["Saw".to_string(), "Press".to_string()]]);
    assert!(!follow(&mut desk, &mut state), "and not again while nothing changes");
    // A rule is changed and removed as it stands in the model.
    let id = state.rules.agreed()[0].id.clone();
    desk.workspace.change_rule(&id, &RuleEdit { source: "the planner".to_string(), ..rule("model.curves <= 1") }, false).unwrap();
    assert!(follow(&mut desk, &mut state));
    assert_eq!(state.rules.agreed()[0].source.as_deref(), Some("the planner"));
    assert_eq!(state.rules.summary().unwrap().0, "2 of 3 layout rules met");
    let overlaps = state.rules.agreed()[2].id.clone();
    desk.workspace.remove_line(&overlaps, false).unwrap();
    follow(&mut desk, &mut state);
    assert_eq!(state.rules.summary(), Some(("2 of 2 layout rules met".to_string(), Tone::Met)));
    // The status words the next step and leads to the rule.
    desk.workspace.change_rule(&id, &rule("model.curves = 0"), false).unwrap();
    follow(&mut desk, &mut state);
    let status = desk.workspace.status().unwrap();
    assert_eq!(status.next_step.kind, "layout_rules");
    assert_eq!(status.next_button(), Some(NextButton::ShowRule(id.clone())));
    assert!(status.next_words().contains("No run is needed"), "{}", status.next_words());
    assert_eq!(status.headline(&state.rules), [("1 of 2 layout rules met".to_string(), Tone::Bad)], "no scenario judges anything");
    state.open_at_rule(&id);
    assert!(state.is_unfolded(&rule_key(&id)) && !state.layout_folded);
}

#[test]
fn a_rule_being_written_shows_what_the_model_has_now() {
    let mut desk = Desk::of("reads", MODEL);
    let mut state = state();
    state.want_rule();
    let fields = |state: &StatusTab| state.new_rule.as_ref().unwrap().fields.clone().unwrap();
    assert!(!follow(&mut desk, &mut state), "nothing chosen yet");
    for (figure, now) in [("curves", "1"), ("overlaps", "1"), ("cross_conveyors", "0")] {
        state.new_rule.as_mut().unwrap().fields.as_mut().unwrap().choose(figure);
        assert!(follow(&mut desk, &mut state));
        assert_eq!(state.rules.now(&fields(&state)), Some(now), "{figure}");
        assert!(!follow(&mut desk, &mut state));
    }
    let writing = state.new_rule.as_mut().unwrap().fields.as_mut().unwrap();
    writing.choose_subject("Pallet".to_string());
    writing.choose("length");
    assert_eq!(state.rules.now(&fields(&state)), None, "not the last figure's");
    follow(&mut desk, &mut state);
    assert_eq!(state.rules.now(&fields(&state)), Some("1.2 m"));
}

#[test]
fn rules_about_the_hall_follow_it_and_none_is_judged_with_problems() {
    let mut desk = Desk::of("rules-hall", MODEL);
    let mut state = state();
    desk.workspace.add_rule(&rule("model.out_of_place = 0"), false).unwrap();
    follow(&mut desk, &mut state);
    assert_eq!(rows(&state)[0].1, "can't be judged", "it stands in no hall");
    desk.until("the list", |layouts| layouts.listed().is_some());
    desk.layouts.naming = Some(Naming { copy_of: None, typed: "hall 3".to_string() });
    let made = desk.layouts.name_it().unwrap();
    desk.make(made).unwrap();
    desk.workspace.use_layout(Some(&LayoutUse::new("hall 3")), false).unwrap();
    desk.until("the layout", |layouts| layouts.hall().is_some());
    let walls = |desk: &mut Desk, state: &mut StatusTab, length: f64| {
        desk.layouts.edit_hall(|hall| hall.outline = corners_of(Rect { min: Point { x: 0.0, y: 0.0 }, max: Point { x: length, y: 20.0 } }));
        assert!(follow(desk, state), "judged again before it is saved");
        rows(state)[0].1.clone()
    };
    assert_eq!(walls(&mut desk, &mut state, 60.0), "met");
    assert_eq!(walls(&mut desk, &mut state, 20.0), "not met");
    let (_, judged) = state.rules.not_met().next().unwrap();
    assert_eq!(judged.objects[..], ["Saw", "Press"]);
    // With problems no rule has a verdict: figures of a model that can't be right mislead.
    let model = desk.workspace.latest().clone();
    state.rules.follow(Some("broken"), &model, None, false);
    assert!(state.rules.question().is_none() && rows(&state)[0].1 == "judging");
}

#[test]
fn an_agents_rule_is_judged_before_it_is_accepted_and_the_users_takes_over() {
    let mut desk = Desk::of("rules-agent", MODEL);
    let mut settings = Settings::new(desk.folder.join("models"), Source::Mcp);
    settings.home = Some(desk.folder.join("home"));
    let agent = Catalogue::open(settings).unwrap();
    agent.set_client_name("test-harness");
    agent.call("claim_model", json!({ "path": "line.json", "goal": "straight", "doing": "proposing" })).unwrap();
    agent.call("add_request", json!({ "path": "line.json", "words": "no curves please", "drafts": [{ "id": "straight", "text": "model.curves = 0" }] })).unwrap();
    let mut state = state();
    assert!(follow(&mut desk, &mut state));
    let status = desk.workspace.status().unwrap();
    let draft = &status.requests[0].drafts[0];
    let judged = state.rules.of_draft("r1", draft).expect("judged as a draft");
    assert_eq!((judged.verdict, judged.found.as_deref()), (Verdict::NotMet, Some("1")));
    assert_eq!(state.rules.summary(), None, "it isn't agreed");
    state.edit_draft("r1", draft);
    let edit = &state.drafts[&("r1".to_string(), "straight".to_string())];
    assert_eq!(edit.rule.as_ref().unwrap().as_ref().unwrap().figure, Some(LayoutFigure::Curves), "its fields are a rule's");
    // One of the user's own asks for a take-over, as every change of the user's does.
    assert!(matches!(desk.workspace.add_rule(&rule("model.overlaps = 0"), false), Err(Refusal::NotEditor(_))));
    desk.workspace.add_rule(&rule("model.overlaps = 0"), true).unwrap();
    follow(&mut desk, &mut state);
    assert_eq!(state.rules.summary().unwrap().0, "0 of 1 layout rule met");
    // Another model opened keeps nothing, and an answer still out for the last one is let go.
    state.another_model();
    assert!(state.rules.agreed().is_empty() && state.rules.asked_for().is_none());
}
