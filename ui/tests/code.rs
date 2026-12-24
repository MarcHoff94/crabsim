//! The window for user code: the Performance window's figures, a breakpoint halted at, the hook
//! fields with their parameters and the log saved to a file.

use std::time::Duration;

use crabsim::{HookFigures, SessionPerformance, SimTime};
use crabsim_ui::performance::PerformanceView;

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
    let mut view = crabsim_ui::view::ViewState::new(&crabsim::demo::model());
    let hit = BreakHit { call: HookCall { function: 0, kind: CallKind::Timer { data: 1 } }, time: SimTime::from_secs(5), function: Some("routing.report".into()) };
    view.observe(&SessionOutput::Breakpoint(hit.clone()), Duration::ZERO);
    assert_eq!(view.break_hit(), Some(&hit));
    view.observe(&SessionOutput::Status(SessionStatus::Advancing), Duration::ZERO);
    assert_eq!(view.break_hit(), None, "going on leaves it");
}

mod fields {
    use crabsim_catalogue::{Catalogue, Settings, Source};
    use crabsim_ui::attributes::{CodeFunction, Form, HookForm, Names};
    use crabsim_ui::workspace::Workspace;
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
            std::fs::create_dir_all(path.join("code")).unwrap();
            std::fs::copy(crabsim_code::testing::routing(), path.join("code/routing.wasm")).unwrap();
            let user = Catalogue::open(Settings::new(&path, Source::Cli)).unwrap();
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
        CodeFunction::from_listed("routing.every_nth", &["n: Int".into(), "left: Object".into(), "right: Object".into()])
    }

    fn names() -> Names {
        Names { functions: vec![every_nth(), CodeFunction::from_listed("routing.pass", &[])], instances: vec!["Left".into(), "Right".into()].into(), ..Names::default() }
    }

    #[test]
    fn the_workspace_offers_the_functions_the_code_folder_declares_with_their_parameters() {
        let folder = Folder::new("functions");
        let mut workspace = Workspace::open(&folder.0);
        assert!(workspace.open_model("split.json"));
        let names = workspace.names();
        let found = names.functions.iter().find(|function| function.function == "routing.every_nth").expect("every_nth is offered");
        assert_eq!(found, &every_nth());
        assert!(names.instances.iter().any(|entry| entry.name == "Left"));
    }

    #[test]
    fn a_hook_field_types_its_functions_parameters_and_saves_them_as_the_file_writes_them() {
        let given = json!({"code": {"function": "routing.every_nth", "with": {"right": "Right", "n": 3, "left": "Left"}}, "at": ["front", "rear"]});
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
        assert_eq!(form.value().unwrap(), json!({"code": {"function": "routing.every_nth", "with": {"n": 4, "left": "Left", "right": "Right"}}}), "the booking point alone is left out");
        // Choosing another function keeps nothing it doesn't declare, and none is no hook.
        let hook = form.hook.as_mut().unwrap();
        hook.choose("routing.pass");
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
        // Ticked on a round robin, it needs a function before it saves.
        let mut form = Form::for_attribute("distribution", None, &[], &names());
        let choice = form.distribution.as_mut().unwrap();
        assert_eq!(choice.functions.len(), 2, "offered from the code folder");
        let mut code = HookForm::distribution(&json!({}));
        code.declare(&choice.functions, &choice.objects);
        choice.code = Some(code);
        assert_eq!(form.value().unwrap_err(), "choose the function that decides, or untick Code");
        form.distribution.as_mut().unwrap().code.as_mut().unwrap().choose("routing.pass");
        assert_eq!(form.value().unwrap(), json!({"code": {"function": "routing.pass"}}));
    }

    #[test]
    fn a_hook_set_in_the_window_is_saved_to_the_model_file() {
        let folder = Folder::new("set");
        let mut workspace = Workspace::open(&folder.0);
        assert!(workspace.open_model("split.json"));
        let mut form = Form::for_attribute("on_exit", None, &[], &workspace.names());
        form.hook.as_mut().unwrap().choose("routing.pass");
        workspace.set_attribute("In", "on_exit", form.value().unwrap(), false).unwrap();
        let attributes = workspace.attributes("In").unwrap();
        let saved = attributes.into_iter().find(|view| view.attribute == "on_exit").unwrap();
        assert_eq!(saved.value, Some(json!({"code": {"function": "routing.pass"}})));
    }

    #[test]
    fn the_log_is_saved_to_a_file_in_the_models_folder() {
        let folder = Folder::new("log");
        let mut workspace = Workspace::open(&folder.0);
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
