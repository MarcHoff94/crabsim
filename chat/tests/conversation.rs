//! A conversation's state, replaying recorded ACP sessions through a fake agent with no threads
//! (`Replay`): what the chat shows, crabsim's permission rules, steering and stopping. No Node,
//! login or tokens.

use crabsim_chat::{Conversation, Entry, Operations, Phase, Recording, Replay, Project, Sent, Setup, ToolStatus, Whose};
use std::path::{Path, PathBuf};

fn setup() -> Setup {
    Setup { project: Project { file: PathBuf::from("/lines/Seat line.crabsim"), work: std::env::temp_dir() }, mcp: PathBuf::from("crabsim-mcp"), operations: Operations::crabsim(), first_message: crabsim_catalogue::first_message(), profile: None }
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
    assert_eq!(entries[0], Entry::Note(setup().project.note()), "crabsim's note is at the top");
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
    replay.agent_lines(&mut conversation, 1).unwrap();
    assert!(conversation.working());
    // Kept by crabsim until the agent's next step, so the user can still take one back.
    assert!(conversation.steers_at_next_step());
    assert_eq!(conversation.send("Make it hold 4"), Sent::Queued);
    assert_eq!(conversation.send("Make it hold 5"), Sent::Queued);
    assert_eq!(conversation.queued(), ["Make it hold 4", "Make it hold 5"]);
    assert!(conversation.outgoing().is_empty(), "nothing sent yet");
    assert_eq!(conversation.withdraw(0).as_deref(), Some("Make it hold 4"));
    assert_eq!(conversation.withdraw(5), None);
    assert_eq!(conversation.queued(), ["Make it hold 5"]);
    // The agent starts a tool call: the message goes into its running turn.
    replay.agent_lines(&mut conversation, 1).unwrap();
    assert!(conversation.queued().is_empty());
    assert!(matches!(conversation.entries().last(), Some(Entry::User { steered: true, text, .. }) if text == "Make it hold 5"));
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

/// A message sent while the agent works waits until the agent takes it in, which Claude's adapter
/// shows by answering the running prompt then, as in the owner's stator trial (#233).
#[test]
fn a_steered_message_waits_until_the_agent_takes_it_in() {
    let (mut conversation, mut replay) = replay("steering.acp");
    replay.exchange(&mut conversation).unwrap();
    conversation.send("Add a buffer before the Press");
    replay.agent_lines(&mut conversation, 1).unwrap();
    let waits = |conversation: &Conversation| match conversation.entries().iter().rev().find(|entry| matches!(entry, Entry::User { .. })) {
        Some(Entry::User { text, waits, .. }) => (text.clone(), *waits),
        other => panic!("{other:?}"),
    };
    assert!(!matches!(&conversation.entries()[1], Entry::User { waits: true, .. }), "a turn's own message is taken at once");
    assert_eq!(conversation.send("Make it hold 5"), Sent::Queued);
    replay.agent_lines(&mut conversation, 1).unwrap();
    assert_eq!(waits(&conversation), ("Make it hold 5".to_string(), true), "sent at the agent's next step, not taken in yet");
    conversation.receive(r#"{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}"#);
    assert_eq!(waits(&conversation), ("Make it hold 5".to_string(), false), "the running prompt ended: the agent took it in");
    assert!(conversation.working(), "its own turn goes on");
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

// Earlier conversations (spec issue 174, PR 5).

/// 2026-12-08T20:00:00Z, in seconds since 1970.
const EIGHT_PM: i64 = 1_796_760_000;

fn ids(conversation: &Conversation) -> Vec<&str> {
    conversation.earlier().iter().map(|earlier| earlier.id.as_str()).collect()
}

#[test]
fn earlier_conversations_are_listed_newest_first_without_the_open_one() {
    let (mut conversation, mut replay) = replay("earlier.acp");
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(ids(&conversation), ["sess-2", "sess-1"], "the open one isn't earlier");
    assert!(conversation.more_earlier(), "the agent has another page");
    let earlier = &conversation.earlier()[0];
    assert_eq!(earlier.name(), "Stator line simulation model");
    assert_eq!(earlier.ago(EIGHT_PM).as_deref(), Some("2 h ago"));
    // A title that is crabsim's note, as Claude's adapter gives a conversation it hasn't named.
    assert_eq!(conversation.earlier()[1].name(), "A conversation of 2 Dec 2026");
    assert_eq!(conversation.earlier()[1].ago(EIGHT_PM).as_deref(), Some("6 d ago"));
    assert_eq!(conversation.carry_on().map(|earlier| earlier.id.as_str()), Some("sess-2"), "a new conversation offers the latest to carry on");
    conversation.list_more();
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(ids(&conversation), ["sess-2", "sess-1", "sess-0"]);
    assert!(!conversation.more_earlier());
}

#[test]
fn an_earlier_conversation_is_loaded_with_its_history() {
    let (mut conversation, mut replay) = replay("earlier.acp");
    replay.exchange(&mut conversation).unwrap();
    conversation.list_more();
    replay.exchange(&mut conversation).unwrap();
    let generation = conversation.generation();
    conversation.open_earlier("sess-2").unwrap();
    assert!(conversation.loading());
    assert!(!conversation.can_switch(), "not while one is loading");
    replay.exchange(&mut conversation).unwrap();
    assert!(!conversation.loading());
    assert_eq!(*conversation.phase(), Phase::Ready);
    assert!(conversation.generation() > generation, "the window forgets what it kept of the last one");
    let entries = conversation.entries();
    assert_eq!(entries[0], Entry::Note(setup().project.note()));
    let Entry::User { text, steered: false, attached, .. } = &entries[1] else { panic!("{:?}", entries[1]) };
    assert_eq!(text, "Build the stator line", "crabsim's note and what went with it aren't the user's words");
    assert_eq!(attached.model.as_deref(), Some("stator_line.json"));
    assert_eq!(attached.objects, ["Winding 1", "Winding 2", "Press"]);
    assert!(matches!(&entries[2], Entry::Agent { text, .. } if text == "I'll read where it stands."));
    let Entry::Tool(status) = &entries[3] else { panic!("{:?}", entries[3]) };
    assert_eq!(status.line(), "Read where stator_line.json stands");
    assert_eq!(entries[4], Entry::Crabsim("[crabsim] The user answered your requests. In stator_line.json: carry on.".to_string()));
    assert!(matches!(&entries[5], Entry::User { text, .. } if text == "and make it fast"));
    assert!(matches!(&entries[6], Entry::Agent { text, .. } if text == "Done: the line is built."));
    assert_eq!(entries.len(), 7);
    assert_eq!(conversation.header().mode.as_deref(), Some("auto"));
    assert_eq!(conversation.header().title.as_deref(), Some("Stator line simulation model"));
    assert!(conversation.take_reading(), "its requests are read, for their cards");
    assert_eq!(ids(&conversation), ["sess-1"]);
    assert!(conversation.carry_on().is_none(), "it carries on already");

    // A message goes without crabsim's note, which the conversation had.
    assert_eq!(conversation.send("Is it done?"), Sent::Prompted);
    assert_eq!(conversation.open_earlier("sess-1"), Err("Wait for the agent's turn to end, or stop it".to_string()));
    assert_eq!(conversation.new_conversation(), Err("Wait for the agent's turn to end, or stop it".to_string()));
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::Ready);

    conversation.new_conversation().unwrap();
    replay.finished(&mut conversation).unwrap();
    assert_eq!(conversation.entries(), [Entry::Note(setup().project.note())]);
    assert_eq!(conversation.header().title, None);
    assert_eq!(conversation.carry_on().map(|earlier| earlier.id.as_str()), Some("sess-2"));
}

#[test]
fn an_agent_that_only_resumes_carries_on_without_showing_the_history() {
    let (mut conversation, mut replay) = replay("resumed.acp");
    replay.exchange(&mut conversation).unwrap();
    conversation.open_earlier("s-a").unwrap();
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::Ready);
    assert_eq!(conversation.entries()[1], Entry::Info("Carrying on “Line A”: the agent remembers it, and the chat shows what follows".to_string()));
    assert_eq!(conversation.header().title.as_deref(), Some("Line A"));
    conversation.open_earlier("s-b").unwrap();
    replay.finished(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::Ready, "a new conversation opened instead");
    let Some(Entry::Info(said)) = conversation.entries().last() else { panic!("{:?}", conversation.entries()) };
    assert_eq!(said, "The agent couldn't open “Line B”: No conversation found with session ID: s-b. This is a new conversation.");
}

#[test]
fn an_agent_that_lists_nothing_offers_no_earlier_conversations() {
    let (mut conversation, mut replay) = replay("first-turn.acp");
    replay.exchange(&mut conversation).unwrap();
    assert!(!conversation.lists_earlier());
    assert!(conversation.earlier().is_empty());
    assert!(conversation.open_earlier("sess-0").is_err());
}

/// The agent's own mode skipping crabsim's cards, as Claude Code's Auto mode did in the owner's
/// trial of 2026-11-29: crabsim says so once, and again after the mode changes (spec issue 174, PR 6).
#[test]
fn crabsim_says_when_the_agents_mode_ran_its_change_without_a_card() {
    let (mut conversation, mut replay) = replay("skipped.acp");
    replay.exchange(&mut conversation).unwrap();
    conversation.send("Connect Split to Mill 2, then remove Mill 1");
    replay.exchange(&mut conversation).unwrap();
    let infos = |conversation: &Conversation| -> Vec<String> { conversation.entries().iter().filter_map(|entry| if let Entry::Info(text) = entry { Some(text.clone()) } else { None }).collect() };
    assert_eq!(infos(&conversation), ["The agent's mode Auto ran a change of crabsim's without asking you: Changed line.json: connect Split > Mill 2. crabsim's changes stay guarded by claims, agreement and undo."], "once, for the first change, not for reading");
    let at = conversation.entries().iter().position(|entry| matches!(entry, Entry::Info(_))).unwrap();
    assert!(matches!(&conversation.entries()[at - 1], Entry::Tool(call) if call.id == "toolu_2"), "under the change");
    conversation.set_mode("bypassPermissions");
    conversation.send("Remove Mill 2");
    replay.finished(&mut conversation).unwrap();
    assert_eq!(infos(&conversation).len(), 2, "again once the mode changed");
    assert!(infos(&conversation)[1].starts_with("The agent's mode Bypass Permissions ran a change"), "{:?}", infos(&conversation));
}

/// The runs a start_run or run_scenarios call gave, for their progress bars (spec issue 174, PR 6):
/// from its output as Claude Code gives it, in the call's content.
#[test]
fn a_run_call_names_its_runs() {
    let call = |operation: &str, content: &str| crabsim_chat::ToolCall {
        id: "toolu_1".to_string(),
        title: String::new(),
        kind: String::new(),
        status: ToolStatus::Completed,
        whose: Whose::Crabsim { operation: operation.to_string(), read_only: false },
        content: vec![content.to_string()],
        locations: Vec::new(),
        input: serde_json::Value::Null,
        output: serde_json::Value::Null,
        hidden: false,
        note: None,
    };
    assert_eq!(call("run_scenarios", r#"{"runs":[{"scenario":"Smooth","run":"run-16"},{"scenario":"Rough","run":"run-17"}],"started":["Rough"]}"#).runs(), ["run-16", "run-17"]);
    assert_eq!(call("start_run", r#"{"run":"run-3","state":"queued","checks":[{"scenario":"Smooth","run":"run-2"}]}"#).runs(), ["run-3", "run-2"]);
    assert!(call("get_status", r#"{"runs":["run-1"]}"#).runs().is_empty(), "only runs' calls");
    assert!(call("start_run", "not JSON").runs().is_empty());
}

/// What fills the agent's context, worked out from what passed through the chat, and the agent's
/// own breakdown asked between turns, kept out of the conversation (spec issue 174, PR 6).
#[test]
fn the_context_is_worked_out_from_the_chat_and_the_agents_breakdown_goes_to_its_section() {
    use crabsim_chat::{ContextKind, ContextPart};
    let (mut conversation, mut replay) = replay("breakdown.acp");
    replay.exchange(&mut conversation).unwrap();
    assert!(conversation.can_ask_breakdown(), "the agent offers /context");
    let before = conversation.context_parts(4000);
    assert_eq!(before.iter().map(|part| part.kind).collect::<Vec<_>>(), [ContextKind::CrabsimTools, ContextKind::CrabsimResults, ContextKind::AgentTools, ContextKind::Messages, ContextKind::Replies], "no usage yet: no rest");
    assert_eq!(before[0], ContextPart { kind: ContextKind::CrabsimTools, tokens: 1000, estimated: true });
    conversation.send("Where does line.json stand?");
    assert!(!conversation.can_ask_breakdown(), "not while the agent works");
    replay.exchange(&mut conversation).unwrap();
    let parts = conversation.context_parts(4000);
    let tokens = |kind: ContextKind| parts.iter().find(|part| part.kind == kind).unwrap().tokens;
    assert_eq!(tokens(ContextKind::CrabsimResults), (40 + r#"{"path":"line.json"}"#.len() as u64).div_ceil(4), "its result and input");
    assert_eq!(tokens(ContextKind::Replies), ("It is verified.".len() as u64).div_ceil(4));
    assert_eq!(tokens(ContextKind::AgentTools), 0);
    let seen: u64 = parts.iter().filter(|part| part.kind != ContextKind::AgentSetup).map(|part| part.tokens).sum();
    assert_eq!(tokens(ContextKind::AgentSetup), 20_000 - seen, "the rest of what the agent says it uses");
    let shown = conversation.entries().len();
    conversation.ask_breakdown().unwrap();
    assert!(conversation.breakdown_asked());
    replay.finished(&mut conversation).unwrap();
    assert_eq!(conversation.breakdown(), Some("## Context Usage\n\n- System prompt: 3k tokens\n- MCP tools: 9k tokens"));
    assert_eq!(conversation.entries().len(), shown, "nothing of it in the conversation");
    assert!(!conversation.working());
}

/// The first message goes where the agent takes it (ADR 0035): appended to Claude's own system
/// prompt as the session opens, else after crabsim's note with the user's first message.
#[test]
fn the_first_message_is_appended_to_the_system_prompt_where_the_agent_takes_it() {
    fn opened(agent: &str) -> (Conversation, serde_json::Value) {
        let mut conversation = Conversation::new(setup());
        conversation.outgoing();
        let info = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": { "protocolVersion": 1, "agentCapabilities": {}, "agentInfo": { "name": agent, "version": "1" } } });
        conversation.receive(&info.to_string());
        let new = conversation.outgoing().pop().unwrap();
        assert_eq!(new["method"], "session/new");
        conversation.receive(&serde_json::json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "s" } }).to_string());
        conversation.send("Hello");
        let prompt = conversation.outgoing().pop().unwrap();
        assert_eq!(prompt["method"], "session/prompt");
        (conversation, serde_json::json!({ "new": new, "prompt": prompt }))
    }
    let first = crabsim_catalogue::first_message();

    let (conversation, sent) = opened("@agentclientprotocol/claude-agent-acp");
    assert!(conversation.header().appends);
    assert_eq!(sent["new"]["params"]["systemPrompt"]["mode"], "append");
    assert_eq!(sent["new"]["params"]["systemPrompt"]["content"][0]["text"], first.as_str());
    let note = sent["prompt"]["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(note.starts_with(&setup().project.note()) && !note.contains(&first), "not sent twice: {note}");

    let (conversation, sent) = opened("some-other-agent");
    assert!(!conversation.header().appends);
    assert!(sent["new"]["params"].get("systemPrompt").is_none());
    let note = sent["prompt"]["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(note.starts_with(&setup().project.note()) && note.ends_with(&first), "{note}");
}

/// The project is a crabsim file (ADR 0049): the agent works in crabsim's folder for it, never
/// where the file lies, reaches it with `--file`, and is told so.
#[test]
fn an_agent_on_a_crabsim_file_works_in_crabsims_folder_for_it() {
    let (file, work) = (PathBuf::from("/downloads/Seat line.crabsim"), PathBuf::from("/crabsim/files/Seat line-1"));
    let project = Project { file, work: work.clone() };
    let note = project.note();
    assert!(note.contains("the crabsim file /downloads/Seat line.crabsim") && note.contains("--file \"/downloads/Seat line.crabsim\""), "{note}");
    assert!(!note.contains("models folder") && note.contains("Your requests show as cards"), "{note}");

    let mut conversation = Conversation::new(Setup { project, ..setup() });
    assert_eq!(conversation.entries()[0], Entry::Note(note));
    conversation.set_agent_name("some-agent");
    conversation.outgoing();
    conversation.receive(&serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": { "protocolVersion": 1, "agentCapabilities": {}, "agentInfo": { "name": "some-agent", "version": "1" } } }).to_string());
    let new = conversation.outgoing().pop().unwrap();
    assert_eq!((&new["method"], new["params"]["cwd"].as_str()), (&serde_json::json!("session/new"), work.to_str()));
    let args: Vec<&str> = new["params"]["mcpServers"][0]["args"].as_array().unwrap().iter().filter_map(|arg| arg.as_str()).collect();
    assert!(args.windows(2).any(|pair| pair == ["--file", "/downloads/Seat line.crabsim"]) && !args.contains(&"--models"), "{args:?}");
    conversation.receive(&serde_json::json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "s" } }).to_string());
    assert_eq!(conversation.send("Hello"), Sent::Prompted);
    let sent = conversation.outgoing().pop().unwrap().to_string();
    assert!(sent.contains("/crabsim/files/Seat line-1/drafts/some-agent"), "its drafts are in there too: {sent}");
}

/// A profile chooses Claude's built-in tools, narrows crabsim's server and adds another, whose
/// tools outside its list crabsim refuses; an agent that can't have its built-in tools chosen
/// says so (ADR 0035, spec issue 254, PR 3).
#[test]
fn a_profile_chooses_the_agents_tools_and_servers() {
    const ANALYST: &str = "---\nname: analyst\ntools:\n  - Read\n  - Grep\n  - crabsim: [get_status, describe_model]\n  - mcp: github\n    command: npx\n    args: [-y, server-github]\n    tools: [list_issues]\n---\nYou read.\n";
    fn opened(agent: &str) -> (Conversation, serde_json::Value) {
        let profile = crabsim_catalogue::Profile::read(ANALYST, "analyst", crabsim_catalogue::SkillOrigin::Folder, None);
        assert!(profile.problems.is_empty(), "{:?}", profile.problems);
        let mut conversation = Conversation::new(Setup { profile: Some(profile), ..setup() });
        conversation.outgoing();
        let info = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "result": { "protocolVersion": 1, "agentCapabilities": {}, "agentInfo": { "name": agent, "version": "1" } } });
        conversation.receive(&info.to_string());
        let new = conversation.outgoing().pop().unwrap();
        assert_eq!(new["method"], "session/new");
        conversation.receive(&serde_json::json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "s" } }).to_string());
        (conversation, new)
    }

    let (mut conversation, new) = opened("@agentclientprotocol/claude-agent-acp");
    assert_eq!(new["params"]["_meta"]["claudeCode"]["options"]["tools"], serde_json::json!(["Read", "Grep", "ToolSearch"]), "ToolSearch kept, so crabsim's deferred tools are reached");
    let servers = new["params"]["mcpServers"].as_array().unwrap();
    assert_eq!(servers.len(), 2);
    let crabsim: Vec<&str> = servers[0]["args"].as_array().unwrap().iter().filter_map(|arg| arg.as_str()).collect();
    assert!(crabsim.windows(2).any(|pair| pair == ["--profile", "analyst"]), "{crabsim:?}");
    assert_eq!((servers[1]["name"].as_str(), servers[1]["command"].as_str()), (Some("github"), Some("npx")));
    assert!(!conversation.entries().iter().any(|entry| matches!(entry, Entry::Info(text) if text.contains("built-in tools"))));
    let options = serde_json::json!([{ "optionId": "yes", "name": "Allow", "kind": "allow_once" }, { "optionId": "no", "name": "Reject", "kind": "reject_once" }]);
    for (id, tool, refused) in [(10, "mcp__github__create_issue", true), (11, "mcp__github__list_issues", false)] {
        let asked = serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": "session/request_permission", "params": { "sessionId": "s", "toolCall": { "toolCallId": format!("t{id}"), "title": tool }, "options": options } });
        conversation.receive(&asked.to_string());
        let replied = conversation.outgoing();
        if refused {
            assert_eq!(replied[0]["result"]["outcome"]["optionId"], "no", "{replied:?}");
        } else {
            assert!(replied.is_empty(), "the user is asked, as for any of the agent's tools: {replied:?}");
        }
    }

    let (conversation, new) = opened("some-other-agent");
    assert!(new["params"].get("_meta").is_none());
    assert!(conversation.entries().iter().any(|entry| matches!(entry, Entry::Info(text) if text == crabsim_chat::TOOLS_NOT_CHOSEN)));
}
