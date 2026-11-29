//! The chat docked in the window (ADR 0031, spec issue 174), driven through the workspace without
//! Bevy: the agent starts only when the chat is first opened, in the models folder with
//! `crabsim-mcp` on it, and its conversation goes through the workspace, here with a fake agent
//! replaying `crabsim-chat`'s recorded sessions. The panel's own state and keys, with no window.

use crabsim_chat::{Chat, Entry, FakeAgent, Phase, Recording, Sent, Setup};
use crabsim_ui::chat::{ChatPanel, Escape};
use crabsim_ui::workspace::Workspace;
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
    Recording::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../chat/tests/recordings").join(name)).unwrap()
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
        assert_eq!(setup.models.canonicalize().unwrap(), folder.0.canonicalize().unwrap(), "it works in the models folder");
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
