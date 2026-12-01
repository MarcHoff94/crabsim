//! A conversation's state, replaying recorded ACP sessions through a fake agent with no threads
//! (`Replay`): what the chat shows, crabsim's permission rules, steering and stopping. No Node,
//! login or tokens.

use crabsim_chat::{Conversation, Entry, NOTE, Operations, Phase, Recording, Replay, Sent, Setup, ToolStatus, Whose};
use std::path::{Path, PathBuf};

fn setup() -> Setup {
    Setup { models: std::env::temp_dir(), mcp: PathBuf::from("crabsim-mcp"), operations: Operations::crabsim() }
}

fn replay(name: &str) -> (Conversation, Replay) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recordings").join(name);
    let recording = Recording::read(&path).unwrap();
    (Conversation::new(setup()), Replay::new(recording))
}

fn permission(conversation: &Conversation, at: usize) -> &crabsim_chat::Permission {
    match &conversation.entries()[at] {
        Entry::Permission(permission) => permission,
        other => panic!("not a permission: {other:?}"),
    }
}

fn labels(conversation: &Conversation, at: usize) -> Vec<String> {
    permission(conversation, at).choices.iter().map(|choice| choice.label.clone()).collect()
}

#[test]
fn a_first_turn_shows_thinking_tool_calls_a_plan_and_the_answer() {
    let (mut conversation, mut replay) = replay("first-turn.acp");
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::Ready, "the session is open");
    let header = conversation.header();
    assert_eq!(header.agent.as_deref(), Some("Claude Code 0.113.0"));
    assert!(header.steers, "Claude's adapter steers");
    assert_eq!(header.mode.as_deref(), Some("default"));
    assert_eq!(header.modes.iter().map(|mode| mode.name.as_str()).collect::<Vec<_>>(), ["Default", "Accept Edits", "Plan Mode", "Bypass Permissions"]);
    let settings: Vec<(&str, &str, usize)> = header.settings.iter().map(|setting| (setting.name.as_str(), setting.current.as_str(), setting.items.len())).collect();
    assert_eq!(settings, [("Model", "default", 3), ("Effort", "medium", 3)]);
    assert_eq!(header.commands.len(), 2);

    assert_eq!(conversation.send("Which station is the bottleneck in line.json?"), Sent::Prompted);
    assert!(conversation.working());
    replay.finished(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::Ready, "the turn ended");

    let entries = conversation.entries();
    assert_eq!(entries[0], Entry::Note(NOTE.to_string()), "crabsim's note is at the top");
    assert!(matches!(&entries[1], Entry::User { text, steered: false, .. } if text == "Which station is the bottleneck in line.json?"));
    assert_eq!(entries[2], Entry::Thought { message: None, text: "The user wants the bottleneck. I'll read the status first.".to_string() }, "chunks join");
    let Entry::Tool(search) = &entries[3] else { panic!("{:?}", entries[3]) };
    assert!(search.hidden, "loading tools is the agent's plumbing");
    // One plan for the turn, updated in place.
    let plans: Vec<_> = entries.iter().filter_map(|entry| if let Entry::Plan(steps) = entry { Some(steps) } else { None }).collect();
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].iter().map(|step| step.done()).collect::<Vec<_>>(), [true, false]);
    let status = conversation.tool("toolu_02").unwrap();
    assert_eq!(status.whose, Whose::Crabsim { operation: "get_status".to_string(), read_only: true });
    assert_eq!(status.status, ToolStatus::Completed, "by id across its updates");
    assert_eq!(status.line(), "Read where line.json stands", "in crabsim's words");
    assert_eq!(status.note.as_deref(), Some("get_status only reads, so crabsim allowed it without asking"));
    assert!(!status.hidden);
    assert_eq!(status.content, [r#"{"stage":"verified"}"#]);
    assert!(conversation.open_permissions().is_empty(), "nothing asked the user");
    assert!(!entries.iter().any(|entry| matches!(entry, Entry::Permission(_))));
    let Some(Entry::Agent { text, .. }) = entries.last() else { panic!("{:?}", entries.last()) };
    assert_eq!(text, "The **Press** is the bottleneck:\n\n- busy 92% of the time\n- its predecessor blocked 40%");
    let header = conversation.header();
    assert_eq!(header.context.as_ref().unwrap().text(), "Context 45k of 200k (23%)");
    assert_eq!(header.context.as_ref().unwrap().cost.as_deref(), Some("0.07 USD"));
    assert_eq!(header.title.as_deref(), Some("Finding the bottleneck"));
}

#[test]
fn crabsim_asks_for_its_changes_in_its_own_words_and_never_passes_on_always() {
    let (mut conversation, mut replay) = replay("changes.acp");
    replay.exchange(&mut conversation).unwrap();
    conversation.send("Connect Split to Mill 2");
    replay.exchange(&mut conversation).unwrap();

    // claim_model asks, once or for this conversation, but never always.
    let open = conversation.open_permissions();
    assert_eq!(open.len(), 1);
    let claim = permission(&conversation, open[0]);
    assert_eq!(claim.title, "Claim line.json: connect Split to Mill 2?");
    assert_eq!(labels(&conversation, open[0]), ["Allow once", "Allow for this conversation", "Deny"]);
    assert!(claim.choices.iter().all(|choice| choice.option != "allow_always"));
    conversation.answer(open[0], 1).unwrap();
    assert!(conversation.allowed_for_conversation("claim_model"));
    replay.exchange(&mut conversation).unwrap();

    // edit_model lists its changes, one a line.
    let open = conversation.open_permissions();
    let edit = permission(&conversation, open[0]);
    assert_eq!(edit.title, "Change line.json?");
    assert_eq!(edit.details, ["connect Split > Mill 2", "set Mill 2.process_time 0:45"]);
    assert_eq!(conversation.tool("toolu_11").unwrap().line(), "Change line.json: connect Split > Mill 2; set Mill 2.process_time 0:45");
    conversation.answer(open[0], 0).unwrap();
    assert!(!conversation.allowed_for_conversation("edit_model"), "allowed once only");
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(conversation.tool("toolu_11").unwrap().line(), "Changed line.json: connect Split > Mill 2; set Mill 2.process_time 0:45");

    // The agent's own tool, as the agent words it, with all its options passed through.
    let open = conversation.open_permissions();
    let bash = permission(&conversation, open[0]);
    assert_eq!(bash.whose, Whose::Agent);
    assert_eq!(bash.title, "`ls code`");
    assert_eq!(bash.details, ["List the code modules"]);
    assert_eq!(labels(&conversation, open[0]), ["Always Allow", "Allow", "Reject"]);
    conversation.answer(open[0], 0).unwrap();
    replay.exchange(&mut conversation).unwrap();

    // claim_model again: allowed for the conversation, so not asked.
    assert_eq!(conversation.tool("toolu_13").unwrap().note.as_deref(), Some("You allowed claim_model for this conversation"));
    // edit_model again: asked again, and denied.
    let open = conversation.open_permissions();
    assert_eq!(permission(&conversation, open[0]).details, ["remove Mill 1"]);
    conversation.answer(open[0], 2).unwrap();
    assert_eq!(permission(&conversation, open[0]).answer.as_deref(), Some("Deny"));
    assert!(conversation.answer(open[0], 0).is_err(), "answered once");
    replay.finished(&mut conversation).unwrap();
    assert_eq!(conversation.tool("toolu_14").unwrap().line(), "Didn't: change line.json: remove Mill 1");
    // Every permission card, three asked of crabsim's and one of the agent's, is answered.
    assert_eq!(conversation.entries().iter().filter(|entry| matches!(entry, Entry::Permission(_))).count(), 4);
    assert!(conversation.open_permissions().is_empty());
}

#[test]
fn a_message_while_the_agent_works_steers_its_turn_and_stop_cancels_it() {
    let (mut conversation, mut replay) = replay("steering.acp");
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(conversation.send("Add a buffer before the Press"), Sent::Prompted);
    replay.exchange(&mut conversation).unwrap();
    assert!(conversation.working());
    assert_eq!(conversation.send("Make it hold 5"), Sent::Steered);
    assert!(matches!(conversation.entries().last(), Some(Entry::User { steered: true, .. })));
    replay.exchange(&mut conversation).unwrap();
    assert!(!conversation.working(), "both prompts ended with the turn");

    conversation.send("Now run it for a year");
    replay.exchange(&mut conversation).unwrap();
    let open = conversation.open_permissions();
    assert_eq!(permission(&conversation, open[0]).title, "Start a run of line.json?");
    assert_eq!(conversation.cancel(), "", "nothing waited");
    assert!(conversation.cancelling());
    assert_eq!(permission(&conversation, open[0]).answer.as_deref(), Some("Cancelled"));
    // Sent after Stop, it waits for the turn to end rather than steering a stopped one.
    assert_eq!(conversation.send("Run it for a month instead"), Sent::Queued);
    replay.exchange(&mut conversation).unwrap();
    assert!(conversation.entries().iter().any(|entry| *entry == Entry::Info("Stopped".to_string())));
    replay.finished(&mut conversation).unwrap();
    assert!(!conversation.working());
    assert!(conversation.queued().is_empty());
}

#[test]
fn an_agent_that_doesnt_steer_gets_waiting_messages_as_one_turn_and_offers_its_settings() {
    let (mut conversation, mut replay) = replay("queued.acp");
    replay.exchange(&mut conversation).unwrap();
    let header = conversation.header();
    assert!(!header.steers);
    assert_eq!(header.settings.iter().map(|setting| (setting.id.as_str(), setting.items.len())).collect::<Vec<_>>(), [("reasoning", 2), ("model", 2)], "a group is flattened, and models come the older way");

    conversation.set_mode("code");
    assert_eq!(conversation.header().mode.as_deref(), Some("code"));
    replay.exchange(&mut conversation).unwrap();
    conversation.set_setting("reasoning", "on");
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(conversation.header().settings[0].current, "on");
    conversation.set_setting("model", "large");
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(conversation.header().settings[1].current, "small", "refused, so as it was");
    assert!(matches!(conversation.entries().last(), Some(Entry::Info(said)) if said.contains("isn't available")));

    conversation.send("Describe line.json");
    replay.agent_lines(&mut conversation, 1).unwrap();
    assert_eq!(conversation.send("And the Drain?"), Sent::Queued);
    assert_eq!(conversation.send("And the Source?"), Sent::Queued);
    assert_eq!(conversation.queued(), ["And the Drain?", "And the Source?"]);
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(conversation.header().mode.as_deref(), Some("ask"), "the agent switched back");
    assert!(conversation.queued().is_empty(), "sent as one turn");
    assert!(matches!(conversation.entries().last(), Some(Entry::Info(said)) if said.contains("the most it may write")));

    conversation.send("Run it");
    assert_eq!(conversation.send("and compare"), Sent::Queued);
    assert_eq!(conversation.cancel(), "and compare", "given back to the user");
    replay.finished(&mut conversation).unwrap();
    assert!(!conversation.working());
}

/// An agent refusing a session for a login but offering none ends the conversation; one offering
/// logins shows them on a card (`tests/login.rs`).
#[test]
fn an_agent_needing_a_login_it_offers_no_way_to_ends_the_conversation_saying_how_to_go_on() {
    let recording = Recording::parse(concat!(
        "-> {\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":1}}
",
        "<- {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1,\"authMethods\":[],\"agentInfo\":{\"name\":\"some-agent\",\"version\":\"1\"}}}
",
        "-> {\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"session/new\",\"params\":{\"cwd\":\"*\",\"mcpServers\":\"*\"}}
",
        "<- {\"jsonrpc\":\"2.0\",\"id\":2,\"error\":{\"code\":-32000,\"message\":\"Authentication required\"}}
",
    ))
    .unwrap();
    let (mut conversation, mut replay) = (Conversation::new(setup()), Replay::new(recording));
    assert_eq!(conversation.send("Hello"), Sent::Queued, "kept until the session opens");
    replay.finished(&mut conversation).unwrap();
    let Phase::Ended(why) = conversation.phase() else { panic!("{:?}", conversation.phase()) };
    assert!(why.contains("Authentication required") && why.contains("log in"), "{why}");
    assert_eq!(conversation.send("Hello?"), Sent::Not);
}

/// An agent reads its own commands, such as Copilot's `/model`, only at the very start of what it
/// is sent: Copilot 1.0.117, sent `/model` after crabsim's note on 2026-12-01, answered it as a
/// message instead. So a message starting with `/` goes alone, its chips with it shown as not sent,
/// and crabsim's note and what the user attached go with the next message.
#[test]
fn a_message_starting_with_a_slash_goes_to_the_agent_alone_as_its_command() {
    let recording = Recording::parse(concat!(
        "-> {\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":1}}\n",
        "<- {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1,\"authMethods\":[],\"agentInfo\":{\"name\":\"Copilot\",\"version\":\"1.0.117\"}}}\n",
        "-> {\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"session/new\",\"params\":{\"cwd\":\"*\",\"mcpServers\":\"*\"}}\n",
        "<- {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"s\"}}\n",
        "<- {\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"s\",\"update\":{\"sessionUpdate\":\"available_commands_update\",\"availableCommands\":[{\"name\":\"model\",\"description\":\"Select the AI model for this session\",\"input\":{\"hint\":\"model\"}},{\"name\":\"env\",\"description\":\"Show loaded environment details\"}]}}}\n",
        "-> {\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"session/prompt\",\"params\":{\"sessionId\":\"s\",\"prompt\":[{\"type\":\"text\",\"text\":\"/model auto\"}]}}\n",
        "<- {\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"s\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"Model set to Auto.\"}}}}\n",
        "<- {\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"stopReason\":\"end_turn\"}}\n",
        "-> {\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"session/prompt\",\"params\":{\"sessionId\":\"s\",\"prompt\":[{\"type\":\"text\",\"text\":\"*\"},{\"type\":\"text\",\"text\":\"[crabsim] In crabsim's window the user has line.json open.\"},{\"type\":\"text\",\"text\":\"Which Station is the bottleneck?\"}]}}\n",
        "<- {\"jsonrpc\":\"2.0\",\"id\":4,\"result\":{\"stopReason\":\"end_turn\"}}\n",
    ))
    .unwrap();
    let (mut conversation, mut replay) = (Conversation::new(setup()), Replay::new(recording));
    replay.exchange(&mut conversation).unwrap();
    let commands: Vec<(&str, Option<&str>)> = conversation.header().commands.iter().map(|command| (command.name.as_str(), command.hint.as_deref())).collect();
    assert_eq!(commands, [("model", Some("model")), ("env", None)], "with what each takes");
    assert_eq!(conversation.header().commands[0].description, "Select the AI model for this session");

    let attached = crabsim_chat::Attached { model: Some("line.json".to_string()), objects: Vec::new() };
    assert_eq!(conversation.send_attached("/model auto", &attached), Sent::Prompted);
    assert!(
        matches!(conversation.entries().last(), Some(Entry::User { text, attached, .. }) if text == "/model auto" && attached.is_empty()),
        "nothing went with it: {:?}",
        conversation.entries().last()
    );
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(conversation.send_attached("Which Station is the bottleneck?", &attached), Sent::Prompted);
    replay.finished(&mut conversation).unwrap();
}
