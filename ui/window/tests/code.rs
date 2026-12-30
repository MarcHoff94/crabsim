//! The window for user code: the Performance window's figures, a breakpoint halted at, the hook
//! fields with their parameters and the log saved to a file.

use std::time::Duration;

use crabsim::{HookFigures, SessionPerformance, SimTime};
use crabsim_window::performance::PerformanceView;

fn report(events: u64, computed_s: u64, shown_s: u64, computing_ms: u64, code_ms: u64) -> SessionPerformance {
    let code = vec![HookFigures { function: "routing.every_nth".into(), object: Some(2), calls: events / 10, fuel: events, wall: Duration::from_millis(code_ms) }];
    SessionPerformance { events, computed_to: SimTime::from_secs(computed_s), shown: SimTime::from_secs(shown_s), computing: Duration::from_millis(computing_ms), code }
}

#[test]
fn rates_come_from_the_latest_stretch_and_code_is_apart_from_crabsim() {
    let mut view = PerformanceView::default();
    view.observe(&report(0, 0, 0, 0, 0), Duration::from_secs(10));
    assert!(view.rates().is_none(), "one report gives no rate");
    view.observe(&report(1_000_000, 3_600, 1_800, 500, 100), Duration::from_secs(11));
    let rates = view.rates().unwrap();
    assert_eq!(rates.events_per_second, 1_000_000.0);
    assert_eq!(rates.speed, 3_600.0);
    assert_eq!(rates.busy_share, 0.5);
    assert!((rates.code_share - 0.2).abs() < 1e-9);
    assert_eq!(view.ahead(), Some(SimTime::from_secs(1_800)));
    assert_eq!(view.functions()[0].function, "routing.every_nth");
}

#[test]
fn going_back_starts_the_stretch_afresh() {
    let mut view = PerformanceView::default();
    view.observe(&report(0, 0, 0, 0, 0), Duration::from_secs(0));
    view.observe(&report(1_000, 60, 60, 100, 10), Duration::from_secs(1));
    view.observe(&report(400, 20, 20, 150, 4), Duration::from_secs(2));
    assert!(view.rates().is_none(), "the earlier reports went with the future gone back over");
}

#[test]
fn the_view_knows_the_breakpoint_halted_at_until_the_run_goes_on() {
    use crabsim::hooks::{BreakHit, CallKind, HookCall};
    use crabsim::{SessionOutput, SessionStatus};
    let mut view = crabsim_window::view::ViewState::new(&crabsim::demo::model());
    let hit = BreakHit { call: HookCall { function: 0, kind: CallKind::Timer { data: 1 } }, time: SimTime::from_secs(5), function: Some("routing.report".into()) };
    view.observe(&SessionOutput::Breakpoint(hit.clone()), Duration::ZERO);
    assert_eq!(view.break_hit(), Some(&hit));
    view.observe(&SessionOutput::Status(SessionStatus::Advancing), Duration::ZERO);
    assert_eq!(view.break_hit(), None, "going on leaves it");
}

mod fields {
    use crabsim_catalogue::{for_tests, Catalogue, Source};
    use crabsim_window::attributes::{CodeFunction, Form, GivenBy, HookForm, Names};
    use crabsim_window::workspace::Workspace;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    const SPLIT: &str = r#"{"format_version":3,"instances":[
      {"name":"In","class":"Source","position":{"x":0,"y":0},"attributes":{"interval":"10"}},
      {"name":"Split","class":"Station","position":{"x":5,"y":0},"attributes":{"process_time":"5",
        "distribution":{"code":{"function":"routing.every_nth","with":{"n":3,"left":"Left","right":"Right"}},"default":{"weighted":{"by":"process_time","order":"smallest","rank":"route"}}}}},
      {"name":"Left","class":"Drain","position":{"x":10,"y":2}},
      {"name":"Right","class":"Drain","position":{"x":10,"y":-2}}],"connections":[
      {"from":"In","to":"Split","exit":1,"entrance":1},
      {"from":"Split","to":"Left","exit":1,"entrance":1},
      {"from":"Split","to":"Right","exit":2,"entrance":1}]}"#;

    struct Folder(PathBuf);

    impl Folder {
        /// `split.json` with the example module in `code/`.
        fn new(name: &str) -> Folder {
            static COUNT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!("crabsim-ui-code-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            for_tests::put_in(&path, "code/routing.wasm", std::fs::read(crabsim_code::testing::routing()).unwrap());
            let user = Catalogue::open(for_tests::settings(&path, Source::Cli)).unwrap();
            user.call("write_model", json!({ "path": "split.json", "text": SPLIT })).unwrap();
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn every_nth() -> CodeFunction {
        CodeFunction::from_listed("routing.every_nth", &["n: Int".into(), "left: Object".into(), "right: Object".into()]).giving(Some("Answer"))
    }

    /// A function of each kind: two that decide where MUs go, two that act, one that gives a time
    /// and one whose module was built before functions said what they give back.
    fn every_kind() -> Vec<CodeFunction> {
        let split = ["n: Int".into(), "left: Object".into(), "right: Object".into()];
        vec![
            every_nth(),
            CodeFunction::from_listed("routing.pass", &[]).giving(Some("Answer")),
            CodeFunction::from_listed("lines.tally", &split),
            CodeFunction::from_listed("lines.note", &[]),
            CodeFunction::from_listed("lines.watch", &["change: Change<Bool>".into()]).observing(Some("Change<Bool>")),
            CodeFunction::from_listed("times.with_setup", &["setup: Time".into()]).giving(Some("Time")),
            CodeFunction::from_listed("old.anything", &[]).giving(Some("unknown")),
        ]
    }

    fn offered(code: &HookForm) -> Vec<&str> {
        code.functions.iter().map(|function| function.function.as_str()).collect()
    }

    fn names() -> Names {
        Names { functions: every_kind(), built_in: "Station".into(), instances: vec!["Left".into(), "Right".into()].into(), ..Names::default() }
    }

    #[test]
    fn the_workspace_offers_the_functions_the_code_folder_declares_with_their_parameters() {
        let folder = Folder::new("functions");
        let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
        assert!(workspace.open_model("split.json"));
        let names = workspace.names();
        let found = names.functions.iter().find(|function| function.function == "routing.every_nth").expect("every_nth is offered");
        assert_eq!(found, &every_nth());
        assert!(names.instances.iter().any(|entry| entry.name == "Left"));
    }

    #[test]
    fn a_hook_field_types_its_functions_parameters_and_saves_them_as_the_file_writes_them() {
        let given = json!({"code": {"function": "lines.tally", "with": {"right": "Right", "n": 3, "left": "Left"}}, "at": ["front", "rear"]});
        let mut form = Form::for_attribute("on_exit", Some(&given), &[], &names());
        assert!(form.matches(Some(&given)), "as read, nothing waits to be applied");
        let hook = form.hook.as_mut().unwrap();
        let typed: Vec<(&str, &str, &str)> = hook.parameters.iter().map(|parameter| (parameter.name.as_str(), parameter.ty.as_str(), parameter.text.as_str())).collect();
        assert_eq!(typed, [("n", "Int", "3"), ("left", "Object", "Left"), ("right", "Object", "Right")], "a field per declared parameter, in its order");
        assert_eq!(hook.at, Some([true, false, true]));
        hook.parameters[2].text.clear();
        assert_eq!(form.value().unwrap_err(), "give `right` a value");
        let hook = form.hook.as_mut().unwrap();
        hook.parameters[2].text = "Right".into();
        hook.parameters[0].text = "three".into();
        assert_eq!(form.value().unwrap_err(), "`n` takes a whole number, not `three`");
        let hook = form.hook.as_mut().unwrap();
        hook.parameters[0].text = "4".into();
        hook.at = Some([false, true, false]);
        assert_eq!(form.value().unwrap(), json!({"code": {"function": "lines.tally", "with": {"n": 4, "left": "Left", "right": "Right"}}}), "the booking point alone is left out");
        // Choosing another function keeps nothing it doesn't declare, and none is no hook.
        let hook = form.hook.as_mut().unwrap();
        hook.choose("lines.note");
        assert!(hook.parameters.iter().all(|parameter| parameter.given.is_some()), "only what the file gave stays");
        hook.choose("");
        assert_eq!(form.value().unwrap(), serde_json::Value::Null);
        assert!(Form::for_attribute("on_entry", None, &[], &names()).matches(None), "no hook matches none");
    }

    #[test]
    fn a_distribution_by_code_keeps_its_function_and_default_and_can_be_set_from_the_form() {
        let given = json!({"code": {"function": "routing.every_nth", "with": {"n": 3, "left": "Left", "right": "Right"}}, "default": {"weighted": {"by": "process_time", "order": "smallest", "rank": "route"}}, "asked_on_entry": "booking_point"});
        let mut form = Form::for_attribute("distribution", Some(&given), &[], &names());
        assert!(form.matches(Some(&given)), "read and written back the same");
        assert_eq!(form.value().unwrap(), given);
        let choice = form.distribution.as_mut().unwrap();
        assert!(choice.weighted, "its default is read as the strategy below it");
        choice.weighted = false;
        choice.code.as_mut().unwrap().asked_on_entry = None;
        assert_eq!(form.value().unwrap(), json!({"code": {"function": "routing.every_nth", "with": {"n": 3, "left": "Left", "right": "Right"}}}));
        // Chosen on a round robin, it needs a function before it saves.
        let mut form = Form::for_attribute("distribution", None, &[], &names());
        let choice = form.distribution.as_mut().unwrap();
        choice.give_by(GivenBy::Function);
        assert_eq!(offered(choice.code.as_ref().unwrap()), ["routing.every_nth", "routing.pass", "old.anything"], "those that can decide");
        assert_eq!(form.value().unwrap_err(), "choose the function that decides");
        assert!(form.unfinished());
        form.distribution.as_mut().unwrap().code.as_mut().unwrap().choose("routing.pass");
        assert_eq!(form.value().unwrap(), json!({"code": {"function": "routing.pass"}}));
    }

    #[test]
    fn a_hook_set_in_the_window_is_saved_to_the_model_file() {
        let folder = Folder::new("set");
        let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
        assert!(workspace.open_model("split.json"));
        let mut form = Form::for_attribute("on_exit", None, &[], &workspace.names());
        let hook = form.hook.as_mut().unwrap();
        assert_eq!(offered(hook), ["routing.report"], "the only one that acts");
        hook.choose("routing.report");
        (hook.parameters[0].text, hook.parameters[1].text) = ("Left".into(), "1h".into());
        workspace.set_attribute("In", "on_exit", form.value().unwrap(), false).unwrap();
        let attributes = workspace.attributes("In").unwrap();
        let saved = attributes.into_iter().find(|view| view.attribute == "on_exit").unwrap();
        assert_eq!(saved.value.as_ref().map(|value| &value["code"]["function"]), Some(&json!("routing.report")));
    }

    /// Each place offers the functions that fit it, by what they give back and take (ADR 0044).
    #[test]
    fn only_functions_that_fit_are_offered() {
        let hook = Form::for_attribute("on_entry", None, &[], &names()).hook.unwrap();
        assert_eq!(offered(&hook), ["lines.tally", "lines.note", "old.anything"]);
        assert_eq!(hook.note(), None);
        let mut time = Form::for_attribute("process_time", Some(&json!("5s")), &[], &names());
        assert_eq!(GivenBy::of(&time.label.ways), [GivenBy::Value, GivenBy::Lines, GivenBy::Table, GivenBy::Function]);
        time.give_by(GivenBy::Function);
        let code = time.time_code.as_ref().unwrap();
        assert_eq!(offered(code), ["times.with_setup"]);
        assert!(code.note().unwrap().starts_with("The module old was built before"), "{:?}", code.note());
        // Named by hand, one that doesn't fit stays and says why.
        let given = json!({ "code": { "function": "routing.pass" }, "default": "5s" });
        let form = Form::for_attribute("process_time", Some(&given), &[], &names());
        assert_eq!(form.time_code.as_ref().unwrap().shown(), "routing.pass (gives back Answer)");
        assert_eq!(form.value().unwrap(), given);
        let none = Names { functions: vec![every_nth()], ..names() };
        let mut form = Form::for_attribute("process_time", None, &[], &none);
        form.give_by(GivenBy::Function);
        assert!(form.time_code.as_ref().unwrap().note().unwrap().contains("gives back a Time"));
    }

    /// Another way is tried without losing the one before: what is saved is only what shows.
    #[test]
    fn choosing_another_way_and_back_brings_back_what_was_there() {
        let given = json!({ "rules": ["when class = MU then 3s"], "default": "5s" });
        let mut form = Form::for_attribute("process_time", Some(&given), &[], &names());
        assert_eq!(form.given_by(), GivenBy::Lines);
        form.give_by(GivenBy::Function);
        assert_eq!(form.value().unwrap_err(), "choose the function that gives each MU's time");
        let code = form.time_code.as_mut().unwrap();
        code.choose("times.with_setup");
        code.parameters[0].text = "30s".into();
        assert_eq!(form.value().unwrap(), json!({ "code": { "function": "times.with_setup", "with": { "setup": "30s" } }, "default": "5s" }));
        form.give_by(GivenBy::Value);
        assert_eq!(form.value().unwrap(), json!("5s"));
        form.give_by(GivenBy::Lines);
        assert!(form.matches(Some(&given)));
        form.give_by(GivenBy::Function);
        assert_eq!(form.time_code.as_ref().unwrap().function, "times.with_setup");

        // A distribution's function has what decided before as what decides where it doesn't.
        let rules = json!({ "rules": ["when class = MU then to Left"], "default": "round_robin" });
        let mut form = Form::for_attribute("distribution", Some(&rules), &[], &names());
        let choice = form.distribution.as_mut().unwrap();
        choice.give_by(GivenBy::Function);
        assert_eq!((choice.given_by(), choice.otherwise()), (GivenBy::Function, GivenBy::Lines));
        choice.code.as_mut().unwrap().choose("routing.pass");
        choice.otherwise_by(GivenBy::Strategy);
        assert_eq!(form.value().unwrap(), json!({ "code": { "function": "routing.pass" } }));
        let choice = form.distribution.as_mut().unwrap();
        choice.give_by(GivenBy::Lines);
        assert!(form.matches(Some(&rules)));
    }

    /// A share a function takes shows as in every other field of its type, its sign beside it.
    #[test]
    fn a_functions_share_is_typed_without_its_sign() {
        let worn = CodeFunction::from_listed("press.slower", &["extra: Share".into()]).giving(Some("Time"));
        let given = json!({ "code": { "function": "press.slower", "with": { "extra": "50%" } }, "default": "40s" });
        let mut form = Form::for_attribute("process_time", Some(&given), &[], &Names { functions: vec![worn], ..names() });
        assert!(form.matches(Some(&given)));
        let extra = &mut form.time_code.as_mut().unwrap().parameters[0];
        assert_eq!(extra.text, "50");
        extra.text = "much".into();
        assert_eq!(form.value().unwrap_err(), "`extra` takes a percentage, such as 80, not `much`");
    }

    /// Through the model file, and the model has no problem with what the fields write.
    #[test]
    fn a_process_time_by_a_function_is_saved_and_read_again() {
        let folder = Folder::new("time");
        let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
        assert!(workspace.open_model("split.json"));
        let mut form = Form::for_attribute("process_time", Some(&json!("5")), &[], &workspace.names_of_instance("Split"));
        form.give_by(GivenBy::Function);
        let code = form.time_code.as_mut().unwrap();
        assert_eq!(offered(code), ["routing.own_time", "routing.with_setup"]);
        code.choose("routing.with_setup");
        code.parameters[0].text = "30s".into();
        workspace.set_attribute("Split", "process_time", form.value().unwrap(), false).unwrap();
        let saved = workspace.attributes("Split").unwrap().into_iter().find(|view| view.attribute == "process_time").unwrap();
        let read = Form::for_attribute("process_time", saved.value.as_ref(), &[], &workspace.names_of_instance("Split"));
        assert!(read.matches(saved.value.as_ref()));
        assert_eq!((read.given_by(), read.time_code.unwrap().function.as_str()), (GivenBy::Function, "routing.with_setup"));
    }

    #[test]
    fn the_log_is_saved_to_a_file_beside_the_crabsim_file() {
        let folder = Folder::new("log");
        let mut workspace = Workspace::open_with(for_tests::settings(&folder.0, Source::Ui));
        assert!(workspace.open_model("split.json"));
        let lines = [
            crabsim::LoggedLine { time: crabsim::SimTime::from_secs(10), object: Some(1), function: "routing.report".into(), message: "first".into() },
            crabsim::LoggedLine { time: crabsim::SimTime::from_secs(70), object: None, function: "routing.report".into(), message: "second".into() },
        ];
        let path = workspace.save_log(lines.iter(), |object| object.map_or("-".to_string(), |id| format!("#{id}"))).unwrap();
        assert_eq!(path, "logs/split.log");
        let text = std::fs::read_to_string(folder.0.join(&path)).unwrap();
        let at = |secs| crabsim::time::format_time_exact(crabsim::SimTime::from_secs(secs));
        assert_eq!(text, format!("{}  #1  routing.report: first\n{}  -  routing.report: second\n", at(10), at(70)));
    }
}
