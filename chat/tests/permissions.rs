//! crabsim's permission rules on their own: whose a tool call is, and what is answered or asked.

use crabsim_chat::permissions::{AgentOption, Decision, decide, is_plumbing, whose};
use crabsim_chat::{Operations, Whose};
use serde_json::json;

fn options() -> Vec<AgentOption> {
    AgentOption::list(&json!({ "options": [
        { "optionId": "always", "name": "Always Allow", "kind": "allow_always" },
        { "optionId": "once", "name": "Allow", "kind": "allow_once" },
        { "optionId": "no", "name": "Reject", "kind": "reject_once" },
        { "optionId": "never", "name": "Always Reject", "kind": "reject_always" }
    ] }))
}

#[test]
fn a_tool_is_crabsims_only_when_it_names_one_of_its_operations_behind_its_server() {
    let operations = Operations::crabsim();
    let crabsim = |read_only| Whose::Crabsim { operation: "get_status".into(), read_only };
    assert_eq!(whose(&json!({ "_meta": { "claudeCode": { "toolName": "mcp__crabsim__get_status" } } }), &operations), crabsim(true));
    assert_eq!(whose(&json!({ "title": "crabsim: get_status" }), &operations), crabsim(true));
    assert_eq!(whose(&json!({ "title": "mcp__crabsim__edit_model" }), &operations), Whose::Crabsim { operation: "edit_model".into(), read_only: false });
    assert_eq!(whose(&json!({ "title": "mcp__crabsim__take_model" }), &operations), Whose::Agent, "the user's own operations aren't offered to agents");
    assert_eq!(whose(&json!({ "title": "mcp__other__get_status" }), &operations), Whose::Agent, "another server's tool");
    assert_eq!(whose(&json!({ "title": "Read line.json" }), &operations), Whose::Agent);
    assert!(is_plumbing(&json!({ "title": "ToolSearch" })));
    assert!(!is_plumbing(&json!({ "title": "Read" })));
}

#[test]
fn read_only_operations_are_allowed_once_and_changing_ones_asked_without_always() {
    let never = |_: &str| false;
    let reading = Whose::Crabsim { operation: "get_status".into(), read_only: true };
    assert_eq!(decide(&reading, &options(), &never), Decision::Allow { option: "once".into(), why: "get_status only reads, so crabsim allowed it without asking".into() });
    let changing = Whose::Crabsim { operation: "edit_model".into(), read_only: false };
    let Decision::Ask(choices) = decide(&changing, &options(), &never) else { panic!() };
    assert_eq!(choices.iter().map(|choice| (choice.label.as_str(), choice.option.as_str(), choice.for_conversation)).collect::<Vec<_>>(), [
        ("Allow once", "once", false),
        ("Allow for this conversation", "once", true),
        ("Deny", "no", false)
    ]);
    let allowed = |operation: &str| operation == "edit_model";
    assert!(matches!(decide(&changing, &options(), &allowed), Decision::Allow { option, .. } if option == "once"));
    // An agent offering only "always" is never answered with it for crabsim's operations.
    let only_always = AgentOption::list(&json!({ "options": [{ "optionId": "always", "name": "Always", "kind": "allow_always" }, { "optionId": "no", "name": "No", "kind": "reject_once" }] }));
    let Decision::Ask(choices) = decide(&reading, &only_always, &never) else { panic!("not allowed with always") };
    assert_eq!(choices.iter().map(|choice| choice.option.as_str()).collect::<Vec<_>>(), ["no"]);
}

#[test]
fn the_agents_own_tools_ask_with_all_its_options_as_it_words_them() {
    let Decision::Ask(choices) = decide(&Whose::Agent, &options(), &|_: &str| true) else { panic!() };
    assert_eq!(choices.iter().map(|choice| (choice.label.as_str(), choice.option.as_str())).collect::<Vec<_>>(), [("Always Allow", "always"), ("Allow", "once"), ("Reject", "no"), ("Always Reject", "never")]);
}
