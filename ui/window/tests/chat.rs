//! The chat docked in the window (ADR 0031, spec issue 174), driven through the workspace without
//! Bevy: the agent starts only when the chat is first opened, in the models folder with
//! `crabsim-mcp` on it, and its conversation goes through the workspace, here with a fake agent
//! replaying `crabsim-chat`'s recorded sessions. The panel's own state and keys, with no window.

use crabsim_chat::{Answer, Chat, Entry, FakeAgent, Phase, Recording, Sent, Setup};
use crabsim_window::chat::{self, ChatPanel, Escape, Placement, Remembered, Screen, WindowPlace};
use crabsim_window::workspace::Workspace;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-chat-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn recording(name: &str) -> Recording {
    Recording::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../chat/tests/recordings").join(name)).unwrap()
}

/// What the starter saw: the setups it was given, and the fake agents it started.
#[derive(Default)]
struct Started {
    setups: Vec<Setup>,
    fakes: Vec<FakeAgent>,
}

/// A workspace on a new models folder whose chat starts a fake agent replaying `name`.
fn workspace(folder: &Folder, name: &'static str) -> (Workspace, Arc<Mutex<Started>>) {
    let mut workspace = Workspace::open(&folder.0);
    let started = Arc::new(Mutex::new(Started::default()));
    let kept = started.clone();
    workspace.set_agent_starter(
        "fake agent",
        Box::new(move |setup, waker| {
            let (fake, link) = FakeAgent::start(recording(name), waker);
            let mut started = kept.lock().unwrap();
            started.setups.push(setup.clone());
            started.fakes.push(fake);
            Chat::on(link, setup)
        }),
    );
    workspace.set_mcp(PathBuf::from("/opt/crabsim/crabsim-mcp"));
    (workspace, started)
}

/// Polls the workspace's chat, as the window does each frame, until `done` holds.
fn until(workspace: &mut Workspace, done: impl Fn(&Chat) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(workspace.chat().expect("the chat is open")) {
        assert!(Instant::now() < deadline, "timed out: {:#?}", workspace.chat().unwrap().conversation().entries());
        workspace.poll_chat();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn no_waker() -> crabsim_chat::Waker {
    Arc::new(|| {})
}

#[test]
fn the_agent_starts_when_the_chat_is_first_opened_and_only_then() {
    let folder = Folder::new("start");
    let (mut workspace, started) = workspace(&folder, "first-turn.acp");
    assert_eq!(workspace.agent_line(), "fake agent");
    assert!(workspace.chat().is_none() && !workspace.poll_chat(), "a window without a chat runs nothing");
    assert!(started.lock().unwrap().setups.is_empty());
    let woken = Arc::new(Mutex::new(0));
    let counted = woken.clone();
    assert!(workspace.open_chat(Arc::new(move || *counted.lock().unwrap() += 1)));
    assert!(!workspace.open_chat(no_waker()), "once");
    {
        let started = started.lock().unwrap();
        assert_eq!(started.setups.len(), 1);
        let setup = &started.setups[0];
        assert_eq!(setup.project.working_directory().canonicalize().unwrap(), folder.0.canonicalize().unwrap(), "it works in the models folder");
        assert_eq!(setup.mcp, PathBuf::from("/opt/crabsim/crabsim-mcp"));
    }
    until(&mut workspace, |chat| *chat.conversation().phase() == Phase::Ready);
    assert!(*woken.lock().unwrap() > 0, "the agent's lines wake the window");
    assert_eq!(workspace.chat_mut().unwrap().send("Which station is the bottleneck in line.json?"), Sent::Prompted);
    until(&mut workspace, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    let conversation = workspace.chat().unwrap().conversation();
    assert_eq!(conversation.tool("toolu_02").unwrap().line(), "Read where line.json stands");
    assert!(matches!(conversation.entries().iter().rev().find(|entry| matches!(entry, Entry::Agent { .. })), Some(Entry::Agent { text, .. }) if text.starts_with("The **Press**")));
    started.lock().unwrap().fakes[0].finished(Duration::from_secs(5)).unwrap();
    // Started again, it is a new conversation with a new agent.
    assert!(workspace.restart_chat(no_waker()));
    assert_eq!(started.lock().unwrap().setups.len(), 2);
    assert_eq!(*workspace.chat().unwrap().conversation().phase(), Phase::Starting);
}

#[test]
fn a_permission_card_is_answered_through_the_workspace() {
    let folder = Folder::new("permission");
    let (mut workspace, started) = workspace(&folder, "changes.acp");
    workspace.open_chat(no_waker());
    until(&mut workspace, |chat| *chat.conversation().phase() == Phase::Ready);
    workspace.chat_mut().unwrap().send("Connect Split to Mill 2");
    // Claim for the conversation, edit once, the agent's own tool always, the second edit denied.
    for choice in [1, 0, 0, 2] {
        until(&mut workspace, |chat| !chat.conversation().open_permissions().is_empty());
        let at = workspace.chat().unwrap().conversation().open_permissions()[0];
        workspace.chat_mut().unwrap().answer(at, choice).unwrap();
    }
    until(&mut workspace, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    started.lock().unwrap().fakes[0].finished(Duration::from_secs(5)).unwrap();
}

#[test]
fn a_workspace_without_a_models_folder_starts_no_agent() {
    let mut workspace = Workspace::open(Path::new("/no/such/crabsim/folder"));
    let calls = Arc::new(Mutex::new(0));
    let counted = calls.clone();
    workspace.set_agent_starter(
        "fake agent",
        Box::new(move |setup, _| {
            *counted.lock().unwrap() += 1;
            Chat::on(FakeAgent::start(recording("first-turn.acp"), no_waker()).1, setup)
        }),
    );
    assert!(!workspace.open_chat(no_waker()));
    assert_eq!(*calls.lock().unwrap(), 0);
}

#[test]
fn the_panel_opens_with_t6_hides_with_one_key_and_esc_stops_or_gives_the_keys_back() {
    let mut panel = ChatPanel::default();
    assert!(!panel.shown(), "hidden until opened");
    panel.open();
    assert!(panel.shown());
    panel.open();
    assert!(panel.shown(), "t6 opens, never hides");
    assert!(!panel.toggle());
    assert!(panel.toggle());
    assert_eq!(ChatPanel::escape(true), Escape::Stop);
    assert_eq!(ChatPanel::escape(false), Escape::GiveBack);
    panel.draft = "  \n ".to_string();
    assert_eq!(panel.take_draft(), None, "nothing to send");
    panel.draft = " Add a Buffer\nbefore the Press \n".to_string();
    assert_eq!(panel.take_draft().as_deref(), Some("Add a Buffer\nbefore the Press"));
    assert_eq!(panel.draft, "");
    // A Stop gives back what waited, before what was typed since.
    panel.draft = "and run it".to_string();
    panel.give_back("Make it hold 5".to_string());
    assert_eq!(panel.draft, "Make it hold 5\n\nand run it");
    panel.give_back(String::new());
    assert_eq!(panel.draft, "Make it hold 5\n\nand run it");
}

#[test]
fn the_chat_pops_out_into_a_window_of_its_own_and_docks_back_when_that_window_closes() {
    let mut panel = ChatPanel::default();
    panel.open();
    assert!(panel.docked() && !panel.window_open(), "docked to start with");
    panel.pop_out();
    assert!(panel.shown() && panel.out(), "out, still shown");
    assert!(panel.window_open() && !panel.docked(), "the docked panel goes while it's out");
    // C hides it wherever it is, and shows it there again.
    assert!(!panel.toggle());
    assert!(!panel.window_open() && !panel.docked() && panel.out(), "hidden, its window closes, and it stays out");
    assert!(panel.toggle());
    assert!(panel.window_open(), "shown again in its own window");
    panel.toggle();
    panel.open();
    assert!(panel.window_open(), "t6 shows it out too");
    // Closing its window docks it back, shown, the conversation going on.
    panel.dock();
    assert!(panel.docked() && panel.shown() && !panel.out());
    // Whichever draws the chat gives its field the keyboard, once.
    assert!(!panel.take_keyboard_wish());
    panel.want_keyboard();
    assert!(panel.take_keyboard_wish());
    assert!(!panel.take_keyboard_wish());
    // And the window it is in comes to the front, once, whichever takes the keyboard first.
    assert!(panel.take_to_front());
    assert!(!panel.take_to_front());
}

fn screen(name: &str, x: i32, y: i32, width: u32, height: u32) -> Screen {
    Screen { name: Some(name.to_string()), x, y, width, height }
}

#[test]
fn the_chats_window_opens_where_it_was_or_on_a_screen_other_than_the_main_windows() {
    let main = screen(r"\\.\DISPLAY1", 0, 0, 2560, 1440);
    let second = screen(r"\\.\DISPLAY2", 2560, 0, 1920, 1080);
    let both = [main.clone(), second.clone()];
    // Popped out for the first time, onto the screen the main window isn't on.
    assert_eq!(chat::placement(None, &both, Some(0)), Placement::CentredOn(1));
    assert_eq!(chat::placement(None, &both, Some(1)), Placement::CentredOn(0));
    assert_eq!(chat::placement(None, &both[..1], Some(0)), Placement::Automatic, "with one screen, where the system puts it");
    assert_eq!(chat::placement(None, &both, None), Placement::Automatic, "nor when it isn't known where the main window is");
    // Where it was on its screen, found by its name wherever that screen now is.
    let place = WindowPlace { screen: Some(r"\\.\DISPLAY2".to_string()), x: 100, y: 50, width: 480.0, height: 800.0 };
    assert_eq!(chat::placement(Some(&place), &both, Some(0)), Placement::At { x: 2660, y: 50 });
    let left_of_main = [main.clone(), screen(r"\\.\DISPLAY2", -1920, 200, 1920, 1080)];
    assert_eq!(chat::placement(Some(&place), &left_of_main, Some(0)), Placement::At { x: -1820, y: 250 }, "the screen moved, the window with it");
    // Snapped to its screen's edge, Windows puts the outer corner a few pixels beyond it.
    let snapped = WindowPlace { x: -7, y: 0, ..place.clone() };
    assert_eq!(chat::placement(Some(&snapped), &both, Some(0)), Placement::At { x: 2553, y: 0 });
    // Beyond its screen, which got smaller, pulled back so its title bar can be reached.
    let beyond = WindowPlace { x: 3000, y: 2000, ..place.clone() };
    assert_eq!(chat::placement(Some(&beyond), &both, Some(0)), Placement::At { x: 2560 + 1920 - chat::REACHABLE.0, y: 1080 - chat::REACHABLE.1 });
    // Its screen gone, as if popped out for the first time.
    let without = [main.clone(), screen(r"\\.\DISPLAY3", 2560, 0, 1920, 1080)];
    assert_eq!(chat::placement(Some(&place), &without, Some(0)), Placement::CentredOn(1));
    assert_eq!(chat::placement(Some(&place), std::slice::from_ref(&main), Some(0)), Placement::Automatic);
    // Where a window is, on the screen it is on, its size in whole points.
    assert_eq!(WindowPlace::on(&second, 2660, 50, 480.0, 800.0), place);
    assert_eq!(WindowPlace::on(&second, 2660, 50, 479.71, 800.28), place);
}

#[test]
fn crabsim_remembers_whether_the_chat_was_out_and_where_its_window_was() {
    let folder = Folder::new("remembered");
    let file = folder.0.join(chat::REMEMBERED_FILE);
    assert_eq!(Remembered::read(&file), Remembered::default(), "nothing remembered yet: docked");
    let mut panel = ChatPanel::with_remembered(Remembered::read(&file));
    assert!(!panel.out() && panel.place().is_none() && !panel.shown());
    panel.open();
    panel.pop_out();
    let place = WindowPlace { screen: Some(r"\\.\DISPLAY2".to_string()), x: 40, y: 30, width: 520.0, height: 900.0 };
    panel.moved_to(place.clone());
    assert_eq!(panel.place(), Some(&place));
    panel.remembered().write(&file).unwrap();
    let again = ChatPanel::with_remembered(Remembered::read(&file));
    assert!(again.out(), "out the next time it's opened");
    assert!(!again.shown(), "but not shown before it is, since its agent starts only then");
    assert_eq!(again.place(), Some(&place));
    // Docked back, it says so, and keeps its window's place for when it pops out again.
    panel.dock();
    panel.remembered().write(&file).unwrap();
    assert_eq!(Remembered::read(&file), Remembered { out: false, place: Some(place.clone()), sidebar: None, context_folded: false });
    // The file keeps what else is in it.
    std::fs::write(&file, r#"{"main":{"x":1},"chat":{"out":true}}"#).unwrap();
    panel.remembered().write(&file).unwrap();
    let written: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(written["main"]["x"], 1);
    assert_eq!(written["chat"]["out"], false);
    // A file crabsim can't read leaves the chat docked.
    std::fs::write(&file, "not JSON").unwrap();
    assert_eq!(Remembered::read(&file), Remembered::default());
    std::fs::write(&file, r#"{"chat":{"out":"yes","screen":7,"x":"far"}}"#).unwrap();
    assert_eq!(Remembered::read(&file), Remembered::default(), "nor a place without its numbers");
}

/// Source every 10 s, Press A 8 s, then a Drain.
const LINE: &str = r#"{"format_version":3,"instances":[
  {"name":"In","class":"Source","attributes":{"interval":"10"}},
  {"name":"Press A","class":"Station","attributes":{"process_time":"8"}},
  {"name":"Out","class":"Drain"}],"connections":[
  {"from":"In","to":"Press A","exit":1,"entrance":1},
  {"from":"Press A","to":"Out","exit":1,"entrance":1}]}"#;

/// The agent's own `crabsim-mcp`, which a fake agent doesn't start: a catalogue opened as an agent
/// over MCP, named as Claude Code names itself.
fn agents_crabsim(folder: &Folder) -> crabsim_catalogue::Catalogue {
    let agent = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&folder.0, crabsim_catalogue::Source::Mcp)).unwrap();
    agent.set_client_name("claude-code");
    agent
}

/// `Workspace::sync_requests` as the window calls it frame by frame, until the requests it reads
/// away from the drawing thread have come. Whether anything was read or sent.
fn sync_requests(workspace: &mut Workspace) -> bool {
    let mut changed = false;
    loop {
        changed |= workspace.sync_requests();
        if !workspace.reading_requests() {
            return changed;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
        workspace.came();
    }
}

/// Answers the open permission card with `choice`, once the agent asks.
fn allow(workspace: &mut Workspace, choice: usize) {
    until(workspace, |chat| !chat.conversation().open_permissions().is_empty());
    let at = workspace.chat().unwrap().conversation().open_permissions()[0];
    workspace.chat_mut().unwrap().answer(at, choice).unwrap();
}

/// Spec issue 174, PR 2: the agent's request is a card in the chat, and the user's answer on it
/// goes to the agent as a turn of crabsim's own, once, through the catalogue's `answer_request`
/// and `take_answers`.
#[test]
fn a_request_is_a_card_whose_answer_goes_to_the_agent_as_a_turn() {
    let folder = Folder::new("requests");
    let user = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&folder.0, crabsim_catalogue::Source::Cli)).unwrap();
    user.call("write_model", serde_json::json!({ "path": "line.json", "text": LINE })).unwrap();
    drop(user);
    let (mut workspace, started) = workspace(&folder, "answer-turn.acp");
    let agent = agents_crabsim(&folder);
    workspace.open_chat(no_waker());
    until(&mut workspace, |chat| *chat.conversation().phase() == Phase::Ready);
    workspace.chat_mut().unwrap().send("Keep the press busy");
    // What the recorded agent does through its own crabsim-mcp, done here as it asks.
    until(&mut workspace, |chat| !chat.conversation().open_permissions().is_empty());
    agent.call("claim_model", serde_json::json!({ "path": "line.json", "goal": "keep the press busy", "doing": "proposing" })).unwrap();
    allow(&mut workspace, 1);
    until(&mut workspace, |chat| !chat.conversation().open_permissions().is_empty());
    agent
        .call("add_request", serde_json::json!({ "path": "line.json", "words": "keep the press busy", "restatement": "Press A works at least 70% of the time", "drafts": [{ "id": "busy", "text": "Press A.working_share since start >= 70%", "scenarios": ["With breakdowns"] }] }))
        .unwrap();
    allow(&mut workspace, 0);
    until(&mut workspace, |chat| chat.conversation().entries().iter().any(|entry| matches!(entry, Entry::Agent { text, .. } if text.starts_with("r1 waits"))) && !chat.conversation().working());
    assert!(sync_requests(&mut workspace), "the claim tells the agent's name, and its requests are read");
    let conversation = workspace.chat().unwrap().conversation();
    assert_eq!(conversation.agents(), ["claude-code"]);
    let waiting = conversation.waiting_cards();
    assert_eq!(waiting.len(), 1, "{:#?}", conversation.entries());
    let at = waiting[0];
    let card = conversation.card(at).unwrap();
    assert_eq!((card.path.as_str(), card.id.as_str()), ("line.json", "r1"));
    assert_eq!(card.restatement.as_deref(), Some("Press A works at least 70% of the time"));
    sync_requests(&mut workspace);
    assert_eq!(workspace.chat().unwrap().conversation().waiting_cards(), [at], "read again, the same card");

    // Asking for changes needs a comment: refused, the card says why and still waits.
    assert!(workspace.answer_card(at, Answer::AskForChanges, Some("  ")).is_err());
    let card = workspace.chat().unwrap().conversation().card(at).unwrap();
    assert!(card.waits() && card.refusal.as_deref().is_some_and(|why| why.contains("comment")), "{card:?}");
    workspace.answer_card(at, Answer::Accept, Some("good")).unwrap();
    assert!(!workspace.chat().unwrap().conversation().card(at).unwrap().waits());
    assert!(sync_requests(&mut workspace), "the answer goes to the agent");
    let conversation = workspace.chat().unwrap().conversation();
    let told: Vec<&String> = conversation.entries().iter().filter_map(|entry| if let Entry::Crabsim(text) = entry { Some(text) } else { None }).collect();
    assert_eq!(told.len(), 1, "{:#?}", conversation.entries());
    assert!(told[0].contains("In line.json: r1 is accepted, saying \"good\""), "{}", told[0]);
    until(&mut workspace, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    started.lock().unwrap().fakes[0].finished(Duration::from_secs(5)).unwrap();
    // Given to the agent once: its own wait has nothing new.
    let waited = agent.call("wait_for_answer", serde_json::json!({ "path": "line.json", "wait_s": 1 })).unwrap();
    assert_eq!(waited["answered"], serde_json::json!(false), "{waited:#}");
    let accepted = workspace.chat().unwrap().conversation().card(at).unwrap().standing.clone();
    assert_eq!(accepted, crabsim_chat::Standing::Answered { answer: Answer::Accept, comment: Some("good".to_string()) });
}

/// An answer given in the Status tab reaches the agent the chat hosts too, and its card says so.
#[test]
fn an_answer_in_the_status_tab_goes_to_the_agent_and_onto_its_card() {
    let folder = Folder::new("requests-status");
    let user = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&folder.0, crabsim_catalogue::Source::Cli)).unwrap();
    user.call("write_model", serde_json::json!({ "path": "line.json", "text": LINE })).unwrap();
    drop(user);
    let (mut workspace, started) = workspace(&folder, "answer-turn.acp");
    let agent = agents_crabsim(&folder);
    workspace.open_chat(no_waker());
    until(&mut workspace, |chat| *chat.conversation().phase() == Phase::Ready);
    workspace.chat_mut().unwrap().send("Keep the press busy");
    until(&mut workspace, |chat| !chat.conversation().open_permissions().is_empty());
    agent.call("claim_model", serde_json::json!({ "path": "line.json", "goal": "keep the press busy", "doing": "proposing" })).unwrap();
    allow(&mut workspace, 1);
    until(&mut workspace, |chat| !chat.conversation().open_permissions().is_empty());
    agent.call("add_request", serde_json::json!({ "path": "line.json", "words": "keep the press busy", "drafts": [{ "id": "busy", "text": "Press A.working_share since start >= 70%", "scenarios": ["With breakdowns"] }] })).unwrap();
    allow(&mut workspace, 0);
    until(&mut workspace, |chat| chat.conversation().entries().iter().any(|entry| matches!(entry, Entry::Agent { .. })) && !chat.conversation().working());
    sync_requests(&mut workspace);
    let at = workspace.chat().unwrap().conversation().waiting_cards()[0];
    assert!(!sync_requests(&mut workspace), "nothing new: an idle window reads nothing");
    assert!(workspace.open_model("line.json"));
    workspace.answer("r1", "decline", Some("not now")).unwrap();
    assert!(sync_requests(&mut workspace));
    let conversation = workspace.chat().unwrap().conversation();
    assert_eq!(conversation.card(at).unwrap().standing, crabsim_chat::Standing::Answered { answer: Answer::Decline, comment: Some("not now".to_string()) });
    assert!(conversation.entries().iter().any(|entry| matches!(entry, Entry::Crabsim(text) if text.contains("r1 is declined"))), "{:#?}", conversation.entries());
    until(&mut workspace, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    started.lock().unwrap().fakes[0].finished(Duration::from_secs(5)).unwrap();
}

/// The owner's trial of 2026-11-30: the agent proposed a request, released its claim and ended its
/// turn without waiting, and an answer given in the Status tab never reached it, so the owner had
/// to tell it in the chat. Its requests are known by what its own change said, though the claim
/// that names it is gone before the window looks, and the answer goes to it as a turn.
#[test]
fn an_answer_reaches_an_agent_that_released_its_claim_and_ended_its_turn() {
    let folder = Folder::new("requests-released");
    let user = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&folder.0, crabsim_catalogue::Source::Cli)).unwrap();
    user.call("write_model", serde_json::json!({ "path": "line.json", "text": LINE })).unwrap();
    drop(user);
    let (mut workspace, started) = workspace(&folder, "release-turn.acp");
    let agent = agents_crabsim(&folder);
    workspace.open_chat(no_waker());
    until(&mut workspace, |chat| *chat.conversation().phase() == Phase::Ready);
    workspace.chat_mut().unwrap().send("Keep the press busy");
    until(&mut workspace, |chat| !chat.conversation().open_permissions().is_empty());
    agent.call("claim_model", serde_json::json!({ "path": "line.json", "goal": "keep the press busy", "doing": "proposing" })).unwrap();
    allow(&mut workspace, 1);
    until(&mut workspace, |chat| !chat.conversation().open_permissions().is_empty());
    agent.call("add_request", serde_json::json!({ "path": "line.json", "words": "keep the press busy", "restatement": "Press A works at least 70% of the time", "drafts": [{ "id": "busy", "text": "Press A.working_share since start >= 70%", "scenarios": ["With breakdowns"] }] })).unwrap();
    allow(&mut workspace, 0);
    until(&mut workspace, |chat| !chat.conversation().open_permissions().is_empty());
    agent.call("release_model", serde_json::json!({ "path": "line.json" })).unwrap();
    allow(&mut workspace, 0);
    until(&mut workspace, |chat| chat.conversation().entries().iter().any(|entry| matches!(entry, Entry::Agent { .. })) && !chat.conversation().working());
    // Only now does the window look: nobody holds the file any more.
    assert!(sync_requests(&mut workspace));
    let conversation = workspace.chat().unwrap().conversation();
    assert_eq!(conversation.agents(), ["claude-code"], "from the request its own change wrote");
    let at = conversation.waiting_cards()[0];
    assert!(workspace.open_model("line.json"));
    workspace.answer("r1", "ask_for_changes", Some("make it 75%")).unwrap();
    assert!(sync_requests(&mut workspace));
    let conversation = workspace.chat().unwrap().conversation();
    assert!(matches!(conversation.card(at).unwrap().standing, crabsim_chat::Standing::Answered { answer: Answer::AskForChanges, .. }));
    assert!(conversation.entries().iter().any(|entry| matches!(entry, Entry::Crabsim(text) if text.contains("revise r1 as the user asked: \"make it 75%\""))), "{:#?}", conversation.entries());
    until(&mut workspace, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    started.lock().unwrap().fakes[0].finished(Duration::from_secs(5)).unwrap();
}

/// What goes with a message (spec issue 174, PR 2): the open model and the selection, each a chip
/// the user can take off for the next message, all back once it is sent.
#[test]
fn a_message_goes_with_the_open_model_and_the_selection_unless_taken_off() {
    let mut panel = ChatPanel::default();
    let selected = ["Press A".to_string(), "Mill".to_string()];
    let all = crabsim_chat::Attached { model: Some("line.json".to_string()), objects: selected.to_vec() };
    assert_eq!(panel.attached(Some("line.json"), &selected), all);
    panel.take_off("Press A");
    assert_eq!(panel.attached(Some("line.json"), &selected).objects, ["Mill"]);
    panel.take_off("line.json");
    assert_eq!(panel.attached(Some("line.json"), &selected).model, None);
    panel.draft = "Make it faster".to_string();
    assert!(panel.take_draft().is_some());
    assert_eq!(panel.attached(Some("line.json"), &selected), all, "each message starts with every chip");
    assert_eq!(panel.attached(None, &[]), crabsim_chat::Attached::default());
}

/// `@` in the chat's field offers the open model's objects by name, and choosing one writes it.
#[test]
fn at_offers_the_objects_by_name_and_writes_the_one_chosen() {
    let names = ["Press A", "Press B", "Mill", "Drain"].map(String::from);
    let mut panel = ChatPanel::default();
    panel.draft = "Make @pr".to_string();
    assert_eq!(panel.at_candidates(&names), ["Press A", "Press B"]);
    panel.complete_at("Press B");
    assert_eq!(panel.draft, "Make Press B ");
    assert!(panel.at_candidates(&names).is_empty(), "written, nothing more to offer");
    panel.draft = "@".to_string();
    assert_eq!(panel.at_candidates(&names).len(), 4, "every object, before anything is typed");
    panel.draft = "Mail me@pr".to_string();
    assert!(panel.at_candidates(&names).is_empty(), "an @ inside a word isn't one");
    panel.draft = "Look at @mill and".to_string();
    assert!(panel.at_candidates(&names).is_empty(), "only at the end of what is typed");
    panel.draft = "@ill".to_string();
    assert_eq!(panel.at_candidates(&names), ["Mill"], "a part of a name");
    let many: Vec<String> = (1..=20).map(|n| format!("Station {n}")).collect();
    panel.draft = "@st".to_string();
    assert_eq!(panel.at_candidates(&many).len(), crabsim_window::chat::AT_OFFERED);
}

/// `/` at the start of the chat's field offers the agent's own commands, such as Copilot's `/model`,
/// which the chat never showed until the owner tried Copilot on 2026-12-01, and choosing one writes
/// it. A command goes to the agent alone, so no chips show for it.
#[test]
fn a_slash_offers_the_agents_commands_and_writes_the_one_chosen() {
    let command = |name: &str, hint: Option<&str>| crabsim_chat::SlashCommand { name: name.to_string(), description: format!("What {name} does"), hint: hint.map(str::to_string) };
    let commands = [command("model", Some("model")), command("compact", Some("focus instructions")), command("env", None), command("mcp", Some("list"))];
    let names = |offered: Vec<crabsim_chat::SlashCommand>| offered.into_iter().map(|command| command.name).collect::<Vec<_>>();
    let mut panel = ChatPanel::default();
    panel.draft = "/".to_string();
    assert_eq!(names(panel.slash_candidates(&commands)), ["model", "compact", "env", "mcp"], "every command, before anything is typed");
    panel.draft = "/m".to_string();
    assert_eq!(names(panel.slash_candidates(&commands)), ["model", "mcp", "compact"], "those beginning with it, then those holding it");
    panel.draft = "/pac".to_string();
    assert_eq!(names(panel.slash_candidates(&commands)), ["compact"], "a part of a name");
    panel.draft = "/mo".to_string();
    panel.complete_slash("model");
    assert_eq!(panel.draft, "/model ");
    assert!(panel.slash_candidates(&commands).is_empty(), "written, nothing more to offer");
    panel.draft = "Use /model".to_string();
    assert!(panel.slash_candidates(&commands).is_empty(), "only at the start of the message");
    panel.draft = "/model auto".to_string();
    assert!(panel.slash_candidates(&commands).is_empty());
    let many: Vec<_> = (1..=40).map(|n| command(&format!("command{n}"), None)).collect();
    panel.draft = "/".to_string();
    assert_eq!(panel.slash_candidates(&many).len(), crabsim_window::chat::SLASH_OFFERED);

    let selected = ["Press A".to_string()];
    panel.draft = "/model auto".to_string();
    assert!(panel.attached(Some("line.json"), &selected).is_empty(), "a command goes alone");
    panel.draft = "Make it /faster".to_string();
    assert!(!panel.attached(Some("line.json"), &selected).is_empty());
}

/// An agent's change to the open model, taken into the window, says which objects it touched, so
/// they light up (spec issue 174, PR 2).
#[test]
fn a_change_an_agent_makes_to_the_open_model_says_what_it_touched() {
    let folder = Folder::new("touched");
    let user = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&folder.0, crabsim_catalogue::Source::Cli)).unwrap();
    user.call("write_model", serde_json::json!({ "path": "line.json", "text": LINE })).unwrap();
    drop(user);
    let mut workspace = Workspace::open(&folder.0);
    assert!(workspace.open_model("line.json"));
    let agent = agents_crabsim(&folder);
    agent.call("claim_model", serde_json::json!({ "path": "line.json", "goal": "a faster press", "doing": "changing it" })).unwrap();
    agent
        .call("set_instance_values", serde_json::json!({ "path": "line.json", "values": [{ "name": "Press A", "attribute": "process_time", "value": "12" }] }))
        .unwrap();
    assert!(matches!(workspace.check(), Some(crabsim_window::workspace::ModelChange::Changed)));
    assert_eq!(workspace.apply_pending(), ["Press A"]);
}

// Earlier conversations (spec issue 174, PR 5).

#[test]
fn an_earlier_conversation_opens_through_the_workspace_and_the_list_shrinks_to_the_sidebar() {
    let folder = Folder::new("earlier");
    let (mut workspace, _started) = workspace(&folder, "earlier.acp");
    let mut panel = ChatPanel::default();
    assert_eq!(panel.list(), chat::List::Hidden, "only the header's button to start with");
    workspace.open_chat(no_waker());
    until(&mut workspace, |chat| chat.conversation().earlier().len() == 2);
    let carry = workspace.chat().unwrap().conversation().carry_on().map(|earlier| earlier.id.clone());
    assert_eq!(carry.as_deref(), Some("sess-2"), "a new conversation offers to carry on the latest");
    panel.toggle_list();
    assert_eq!(panel.list(), chat::List::Across, "Conversations shows the list across the chat");
    workspace.chat_mut().unwrap().list_more();
    until(&mut workspace, |chat| chat.conversation().earlier().len() == 3);
    let generation = workspace.chat().unwrap().conversation().generation();
    panel.follow(generation);
    panel.comments.insert(1, "typed on a card".to_string());
    workspace.open_earlier("sess-2").unwrap();
    panel.chose_conversation();
    assert_eq!(panel.list(), chat::List::Side, "chosen, the list shrinks to the sidebar");
    until(&mut workspace, |chat| !chat.conversation().loading() && chat.conversation().entries().len() == 7);
    assert!(panel.follow(workspace.chat().unwrap().conversation().generation()), "another conversation shows");
    assert!(panel.comments.is_empty(), "what was typed on the last one's cards goes");
    assert!(matches!(&workspace.chat().unwrap().conversation().entries()[1], Entry::User { text, .. } if text == "Build the stator line"));
    panel.fold();
    assert!(panel.folded());
    panel.toggle_list();
    assert_eq!(panel.list(), chat::List::Across);
    assert!(!panel.folded(), "the list opens unfolded");
    panel.toggle_list();
    assert_eq!(panel.list(), chat::List::Side, "and back to the conversation, with the sidebar");
}

#[test]
fn crabsim_remembers_the_conversations_sidebar_and_whether_it_was_folded() {
    let folder = Folder::new("sidebar");
    let file = folder.0.join(chat::REMEMBERED_FILE);
    let mut panel = ChatPanel::with_remembered(Remembered::read(&file));
    assert_eq!(panel.list(), chat::List::Hidden);
    panel.toggle_list();
    panel.chose_conversation();
    panel.fold();
    panel.remembered().write(&file).unwrap();
    assert_eq!(Remembered::read(&file).sidebar, Some(true));
    let again = ChatPanel::with_remembered(Remembered::read(&file));
    assert_eq!(again.list(), chat::List::Side, "the sidebar shows the next time");
    assert!(again.folded());
    // The list across the chat is never what opens: it shows as the sidebar.
    panel.fold();
    panel.toggle_list();
    panel.remembered().write(&file).unwrap();
    assert_eq!(Remembered::read(&file).sidebar, Some(false));
    // Its Context section folds on its own (spec issue 174, PR 6).
    assert!(!panel.context_folded());
    panel.fold_context();
    panel.remembered().write(&file).unwrap();
    assert!(ChatPanel::with_remembered(Remembered::read(&file)).context_folded());
}

// What the trials asked for (spec issue 174, PR 6).

/// A run the agent started gets a progress bar, read from the results store through the window's
/// own catalogue, and read no more once it is done.
#[test]
fn a_run_the_agent_started_shows_how_far_it_has_got() {
    let folder = Folder::new("runs");
    {
        let user = crabsim_catalogue::Catalogue::open(crabsim_catalogue::Settings::new(&folder.0, crabsim_catalogue::Source::Cli)).unwrap();
        let demo = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models/demo.json")).unwrap();
        user.call("write_model", serde_json::json!({ "path": "line.json", "text": demo })).unwrap();
        let started = user.call("start_run", serde_json::json!({ "model": "line.json", "length": "1h", "observations": 2 })).unwrap();
        assert_eq!(started["run"], "run-1");
        user.wait_for_runs();
    }
    let (mut workspace, _started) = workspace(&folder, "run-progress.acp");
    workspace.open_chat(no_waker());
    until(&mut workspace, |chat| *chat.conversation().phase() == Phase::Ready);
    let now = Instant::now();
    assert_eq!(workspace.sync_runs(now), (false, false), "no run yet");
    workspace.chat_mut().unwrap().send("Run line.json for an hour, twice");
    allow(&mut workspace, 0);
    until(&mut workspace, |chat| chat.conversation().tool("toolu_1").is_some_and(|call| !call.runs().is_empty()));
    let (changed, going) = workspace.sync_runs(now);
    assert!(changed);
    let progress = workspace.run_progress("run-1").expect("read from the store").clone();
    assert_eq!((progress.state.as_str(), progress.observations, progress.ended), ("done", 2, 2));
    assert_eq!(progress.fraction(), 1.0);
    assert_eq!(progress.text("run-1"), "run-1 done");
    assert!(workspace.run_progress("run-9").is_none(), "a run the store doesn't know has no bar");
    assert!(going, "run-9 may still turn up");
    assert_eq!(workspace.sync_runs(now + Duration::from_secs(2)), (false, false), "read again, nothing changed, and an unknown run keeps no window drawing");
    let mut running = progress.clone();
    running.state = "running".to_string();
    running.ended = 1;
    assert_eq!(running.fraction(), 0.5);
    assert_eq!(running.text("run-1"), "run-1: 1 of 2 observations ended");
}

/// The chat's agent starts with the agent profile chosen (ADR 0035, spec issue 254, PR 3): its first
/// message, only its skills copied for the harness, and its tools; one that can't be used is
/// refused, saying why.
#[test]
fn the_chat_starts_its_agent_with_the_profile_chosen() {
    let folder = Folder::new("profile");
    let profiles = folder.0.join("agent").join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    let reader = "---\nname: reader\nskills: [scripted-models]\ntools:\n  - Read\n  - crabsim: [get_status, describe_model]\n---\nYou only read models.\n";
    std::fs::write(profiles.join("reader.md"), reader).unwrap();
    std::fs::write(profiles.join("broken.md"), "---\ntools: Read\n---\n").unwrap();
    let (mut workspace, started) = workspace(&folder, "first-turn.acp");
    let names: Vec<String> = workspace.profiles().into_iter().map(|profile| profile.name).collect();
    assert_eq!(names, ["crabsim", "broken", "reader"]);
    assert!(workspace.open_chat(no_waker()));
    assert_eq!(started.lock().unwrap().setups[0].profile.as_ref().map(|profile| profile.name.as_str()), Some("crabsim"));
    let skills = folder.0.join(".claude").join("skills");
    assert!(skills.join("agree-and-check").is_dir() && skills.join("scripted-models").is_dir(), "crabsim's profile gives every skill");

    let refused = workspace.set_profile("broken", no_waker()).unwrap_err();
    assert!(refused.contains("broken") && refused.contains("tools"), "{refused}");
    assert_eq!(workspace.profile(), "crabsim", "the chat goes on as it was");

    workspace.set_profile("reader", no_waker()).unwrap();
    {
        let started = started.lock().unwrap();
        assert_eq!(started.setups.len(), 2, "the conversation started again with it");
        let setup = &started.setups[1];
        assert!(setup.first_message.starts_with("You only read models."), "{}", setup.first_message);
        assert_eq!(setup.profile.as_ref().unwrap().builtin_tools, Some(vec!["Read".to_string()]));
    }
    assert!(skills.join("scripted-models").is_dir() && !skills.join("agree-and-check").exists(), "only its skills are copied for the harness");

    std::fs::write(profiles.join("reader.md"), "---\ntools:\n  - crabsim: [fly]\n---\n").unwrap();
    assert!(!workspace.restart_chat(no_waker()));
    assert!(workspace.profile_refused().is_some_and(|why| why.contains("fly")), "{:?}", workspace.profile_refused());
}

/// A new conversation starts with the MCP servers of Settings as they are then (spec issue 417),
/// and is refused, saying why, once the chat's profile can't be used any more.
#[test]
fn a_new_conversation_starts_with_the_mcp_servers_switched_on_by_then() {
    let folder = Folder::new("mcp-servers");
    let models = folder.0.join("models");
    let profiles = models.join("agent").join("profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(profiles.join("planner.md"), "---\ntools:\n  - Read\n  - crabsim: all\n  - mcp: cad\n---\nPlan.\n").unwrap();
    let mut settings = crabsim_catalogue::Settings::new(&models, crabsim_catalogue::Source::Ui);
    settings.home = Some(folder.0.join("home"));
    let mut user = settings.clone();
    user.source = crabsim_catalogue::Source::Cli;
    let user = crabsim_catalogue::Catalogue::open(user).unwrap();
    let mut workspace = Workspace::open_with(settings);
    workspace.set_agent_starter(
        "fake agent",
        Box::new(|setup, waker| {
            let text = concat!(
                r#"-> {"jsonrpc":"2.0","id":1,"method":"initialize"}"#, "\n",
                r#"<- {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}"#, "\n",
                r#"-> {"jsonrpc":"2.0","id":2,"method":"session/new"}"#, "\n",
                r#"<- {"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1"}}"#, "\n",
                r#"-> {"jsonrpc":"2.0","id":3,"method":"session/new"}"#, "\n",
                r#"<- {"jsonrpc":"2.0","id":3,"result":{"sessionId":"s2"}}"#, "\n",
                r#"-> {"jsonrpc":"2.0","id":4,"method":"session/new"}"#, "\n",
            );
            Chat::on(FakeAgent::start(Recording::parse(text).unwrap(), waker).1, setup)
        }),
    );
    let ready = |chat: &Chat| *chat.conversation().phase() == Phase::Ready;
    let servers = |workspace: &Workspace| workspace.chat().unwrap().conversation().mcp_servers().as_array().unwrap().iter().map(|server| server["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(workspace.open_chat(no_waker()));
    until(&mut workspace, ready);
    assert_eq!(servers(&workspace), ["crabsim"]);
    user.call("add_mcp_server", serde_json::json!({ "name": "cad", "command": "cad-server" })).unwrap();
    user.call("set_mcp_server", serde_json::json!({ "name": "cad", "on": true })).unwrap();
    workspace.new_conversation().unwrap();
    assert_eq!(servers(&workspace), ["crabsim", "cad"]);

    workspace.set_profile("planner", no_waker()).unwrap();
    until(&mut workspace, ready);
    assert_eq!(servers(&workspace), ["crabsim", "cad"], "a profile of the user's gets it by naming it");
    user.call("set_mcp_server", serde_json::json!({ "name": "cad", "on": false })).unwrap();
    let refused = workspace.new_conversation().unwrap_err();
    assert!(refused.contains("cad is switched off in Settings"), "{refused}");
    assert_eq!(servers(&workspace), ["crabsim", "cad"], "the open conversation goes on as it was");
    assert_eq!(*workspace.chat().unwrap().conversation().phase(), Phase::Ready);
}
