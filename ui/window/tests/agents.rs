//! The chat's agent through the workspace (spec issue 174, PR 3), with no window: with none
//! chosen the chat offers the ACP registry's agents, Claude first, and starts none; one installed
//! from the picker starts and is kept for the user; a command given or typed starts as it is; a
//! failed install and an unreadable registry say why; another version in the registry is offered
//! as an update; a login runs in the workspace's terminal. Fetches are served by the test, and the
//! agents started are fake agents replaying `crabsim-chat`'s recordings.

use crabsim_catalogue::{for_tests, Source};
use crabsim_chat::install::{Chosen, Fetch, Home};
use crabsim_chat::login::{LoginWindow, Terminal};
use crabsim_chat::{AgentCommand, Chat, Entry, FakeAgent, Phase, Recording, Sent, Waker, registry};
use crabsim_window::agents::RegistryShown;
use crabsim_window::workspace::Workspace;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("crabsim-ui-agents-{name}-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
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

/// Serves what the test put at each address, which it may change, and keeps what was asked.
#[derive(Default)]
struct FakeFetch {
    served: Mutex<HashMap<String, Vec<u8>>>,
    asked: Mutex<Vec<String>>,
}

impl FakeFetch {
    fn serve(&self, url: &str, bytes: Vec<u8>) {
        self.served.lock().unwrap().insert(url.to_string(), bytes);
    }
}

impl Fetch for FakeFetch {
    fn fetch(&self, url: &str, into: &mut dyn Write, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
        self.asked.lock().unwrap().push(url.to_string());
        let bytes = self.served.lock().unwrap().get(url).cloned().ok_or_else(|| format!("{url} answered 404"))?;
        into.write_all(&bytes).map_err(|error| error.to_string())?;
        progress(bytes.len() as u64, Some(bytes.len() as u64));
        Ok(())
    }
}

const PLATFORM: &str = "windows-x86_64";

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Serves a registry listing `fake` at `version`, a program on its own, whose download is served
/// too, checked by `sha256` (its own if not given).
fn list_fake(fetch: &FakeFetch, version: &str, sha256_given: Option<&str>) {
    let program = format!("the fake agent {version}").into_bytes();
    let url = format!("https://example.test/fake-{version}.exe");
    let sha = sha256_given.map_or_else(|| sha256(&program), str::to_string);
    fetch.serve(&url, program);
    let entry = serde_json::json!({
        "id": "fake", "name": "Fake Agent", "version": version, "description": "Replays a recording", "license": "MIT",
        "distribution": { "binary": { PLATFORM: { "archive": url, "cmd": "./agent.exe", "sha256": sha } } }
    });
    let claude: serde_json::Value = serde_json::from_str::<serde_json::Value>(include_str!("../../../chat/tests/registry/registry.json")).unwrap()["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|agent| agent["id"] == "claude-acp")
        .unwrap()
        .clone();
    fetch.serve(registry::URL, serde_json::json!({ "version": "1.0.0", "agents": [entry, claude] }).to_string().into_bytes());
}

fn recording(name: &str) -> Recording {
    Recording::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../chat/tests/recordings").join(name)).unwrap()
}

/// What the workspace started: each command, and the fake agents standing for them.
#[derive(Default)]
struct Launched {
    commands: Vec<AgentCommand>,
    fakes: Vec<FakeAgent>,
}

/// A workspace on `models` with crabsim's folder for agents at `home`, fetching through `fetch`,
/// whose agents are fake agents replaying `name`.
fn workspace(models: &Folder, home: &Folder, fetch: &Arc<FakeFetch>, name: &'static str) -> (Workspace, Arc<Mutex<Launched>>) {
    let mut workspace = Workspace::open_with(for_tests::settings(&models.0, Source::Ui));
    workspace.set_agents(Home::new(&home.0), fetch.clone());
    workspace.chat_agent_mut().set_platform(Some(PLATFORM));
    let launched = Arc::new(Mutex::new(Launched::default()));
    let kept = launched.clone();
    workspace.chat_agent_mut().set_launcher(Box::new(move |command, setup, waker| {
        let (fake, link) = FakeAgent::start(recording(name), waker);
        let mut launched = kept.lock().unwrap();
        launched.commands.push(command.clone());
        launched.fakes.push(fake);
        Chat::on(link, setup).with_agent(command.clone())
    }));
    workspace.set_mcp(PathBuf::from("/opt/crabsim/crabsim-mcp"));
    (workspace, launched)
}

fn no_waker() -> Waker {
    Arc::new(|| {})
}

/// Polls the workspace, as the window does each frame, until `done` holds.
fn until(workspace: &mut Workspace, done: impl Fn(&Workspace) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(workspace) {
        assert!(Instant::now() < deadline, "timed out: choosing {:?}, chat {:#?}", workspace.chat_agent().choosing(), workspace.chat().map(|chat| chat.conversation().entries().to_vec()));
        workspace.poll_chat();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn registry_read(workspace: &Workspace) -> bool {
    matches!(workspace.chat_agent().registry(), RegistryShown::Read(_))
}

fn ready(workspace: &Workspace) -> bool {
    workspace.chat().is_some_and(|chat| *chat.conversation().phase() == Phase::Ready)
}

/// Installs `fake` from the picker, which shows.
fn install_fake(workspace: &mut Workspace) {
    until(workspace, registry_read);
    let plan = workspace.chat_agent().plan("fake").unwrap();
    workspace.install_agent(plan);
    until(workspace, ready);
}

#[test]
fn with_no_agent_chosen_the_chat_offers_the_registrys_agents_claude_first_and_starts_none() {
    let (models, home, fetch) = (Folder::new("offer"), Folder::new("offer-home"), Arc::new(FakeFetch::default()));
    fetch.serve(registry::URL, include_bytes!("../../../chat/tests/registry/registry.json").to_vec());
    let (mut workspace, launched) = workspace(&models, &home, &fetch, "first-turn.acp");
    assert!(fetch.asked.lock().unwrap().is_empty(), "nothing is fetched before the chat opens");
    assert!(!workspace.open_chat(no_waker()), "no agent starts");
    assert!(workspace.chat_agent().choosing().is_some(), "the picker shows");
    until(&mut workspace, registry_read);
    let RegistryShown::Read(registry) = workspace.chat_agent().registry() else { unreachable!() };
    assert_eq!(registry.in_order()[0].id, "claude-acp");
    let plan = workspace.chat_agent().plan("claude-acp").unwrap();
    assert_eq!(plan.fetches.len(), 2, "Node.js, then Claude's package through npm: {:?}", plan.fetches);
    assert!(plan.into.starts_with(&home.0));
    assert!(workspace.chat_agent().plan("cursor").unwrap_err().contains("checksum"));
    assert!(launched.lock().unwrap().commands.is_empty());
    assert_eq!(*fetch.asked.lock().unwrap(), [registry::URL]);
    assert!(!workspace.open_chat(no_waker()), "the picker stays while it shows");
}

#[test]
fn an_agent_installed_from_the_picker_starts_and_is_kept_for_the_user_next_time() {
    let (models, home, fetch) = (Folder::new("install"), Folder::new("install-home"), Arc::new(FakeFetch::default()));
    list_fake(&fetch, "1.0.0", None);
    {
        let (mut workspace, launched) = workspace(&models, &home, &fetch, "first-turn.acp");
        workspace.open_chat(no_waker());
        install_fake(&mut workspace);
        assert!(workspace.chat_agent().choosing().is_none());
        let program = PathBuf::from(&launched.lock().unwrap().commands[0].program);
        assert_eq!(program, home.0.join("agents").join("fake").join("1.0.0").join("agent.exe"));
        assert_eq!(std::fs::read(&program).unwrap(), b"the fake agent 1.0.0");
        assert_eq!(Home::new(&home.0).agents().chosen, Some(Chosen::Registry("fake".to_string())));
        assert!(workspace.chat_agent().update().is_none(), "the registry's version is the one installed");
    }
    // The next window, on any models folder, starts it straight away.
    let other = Folder::new("install-next");
    let (mut workspace, launched) = workspace(&other, &home, &fetch, "first-turn.acp");
    assert!(workspace.open_chat(no_waker()));
    assert!(workspace.chat_agent().choosing().is_none());
    assert_eq!(PathBuf::from(&launched.lock().unwrap().commands[0].program), home.0.join("agents/fake/1.0.0/agent.exe"));
    until(&mut workspace, ready);
}

#[test]
fn an_agent_given_as_a_command_starts_whatever_was_chosen() {
    let (models, home, fetch) = (Folder::new("given"), Folder::new("given-home"), Arc::new(FakeFetch::default()));
    let (mut workspace, launched) = workspace(&models, &home, &fetch, "first-turn.acp");
    let given = AgentCommand::parse("my-agent --acp").unwrap();
    workspace.set_agent(given.clone(), None);
    assert!(workspace.open_chat(no_waker()));
    assert_eq!(launched.lock().unwrap().commands, [given]);
    assert_eq!(workspace.agent_line(), "my-agent --acp");
    until(&mut workspace, ready);
    assert!(fetch.asked.lock().unwrap().is_empty(), "the registry isn't read for an agent given");
    assert_eq!(Home::new(&home.0).agents().chosen, None, "nothing is chosen for the user");
}

#[test]
fn a_command_typed_in_the_picker_is_chosen_kept_and_started() {
    let (models, home, fetch) = (Folder::new("typed"), Folder::new("typed-home"), Arc::new(FakeFetch::default()));
    let (mut workspace, launched) = workspace(&models, &home, &fetch, "first-turn.acp");
    workspace.open_chat(no_waker());
    assert!(workspace.run_agent_command(r#"npx "open"#).is_err());
    assert!(workspace.chat_agent().choosing().is_some(), "the picker stays");
    workspace.run_agent_command("my-agent --acp").unwrap();
    assert_eq!(launched.lock().unwrap().commands, [AgentCommand::parse("my-agent --acp").unwrap()]);
    assert_eq!(Home::new(&home.0).agents().chosen, Some(Chosen::Command("my-agent --acp".to_string())));
    until(&mut workspace, ready);
}

#[test]
fn a_failed_install_says_why_in_the_picker_and_starts_nothing() {
    let (models, home, fetch) = (Folder::new("failed"), Folder::new("failed-home"), Arc::new(FakeFetch::default()));
    list_fake(&fetch, "1.0.0", Some(&sha256(b"another program")));
    let (mut workspace, launched) = workspace(&models, &home, &fetch, "first-turn.acp");
    workspace.open_chat(no_waker());
    until(&mut workspace, registry_read);
    workspace.install_agent(workspace.chat_agent().plan("fake").unwrap());
    until(&mut workspace, |workspace| workspace.chat_agent().choosing().is_some_and(|choosing| choosing.failed.is_some()));
    let failed = workspace.chat_agent().choosing().unwrap().failed.clone().unwrap();
    assert!(failed.contains("checksum"), "{failed}");
    assert!(workspace.chat().is_none());
    assert!(launched.lock().unwrap().commands.is_empty());
    assert!(workspace.chat_agent().installing().is_none());
}

#[test]
fn a_registry_that_cant_be_read_says_why_and_is_read_again_when_asked() {
    let (models, home, fetch) = (Folder::new("unread"), Folder::new("unread-home"), Arc::new(FakeFetch::default()));
    let (mut workspace, _) = workspace(&models, &home, &fetch, "first-turn.acp");
    workspace.open_chat(no_waker());
    until(&mut workspace, |workspace| matches!(workspace.chat_agent().registry(), RegistryShown::Failed(_)));
    let RegistryShown::Failed(why) = workspace.chat_agent().registry() else { unreachable!() };
    assert!(why.contains("404"), "{why}");
    list_fake(&fetch, "1.0.0", None);
    workspace.chat_agent_mut().read_registry(true);
    until(&mut workspace, registry_read);
}

#[test]
fn another_version_in_the_registry_is_offered_and_installing_it_starts_it_in_a_new_conversation() {
    let (models, home, fetch) = (Folder::new("update"), Folder::new("update-home"), Arc::new(FakeFetch::default()));
    list_fake(&fetch, "1.0.0", None);
    {
        let (mut workspace, _) = workspace(&models, &home, &fetch, "first-turn.acp");
        workspace.open_chat(no_waker());
        install_fake(&mut workspace);
    }
    list_fake(&fetch, "1.1.0", None);
    let (mut workspace, launched) = workspace(&models, &home, &fetch, "first-turn.acp");
    assert!(workspace.open_chat(no_waker()), "the version installed starts");
    until(&mut workspace, |workspace| workspace.chat_agent().update().is_some());
    let plan = workspace.chat_agent().update().unwrap().clone();
    assert_eq!(plan.version, "1.1.0");
    assert_eq!(Home::new(&home.0).agents().installed("fake").unwrap().version, "1.0.0", "nothing is updated without the user");
    workspace.install_agent(plan);
    assert!(workspace.chat().is_none(), "the conversation ends for the update");
    until(&mut workspace, ready);
    let launched = launched.lock().unwrap();
    assert_eq!(PathBuf::from(&launched.commands.last().unwrap().program), home.0.join("agents/fake/1.1.0/agent.exe"));
    assert!(!home.0.join("agents/fake/1.0.0").exists());
    assert!(workspace.chat_agent().update().is_none());
}

#[test]
fn changing_the_agent_ends_the_conversation_and_shows_the_picker() {
    let (models, home, fetch) = (Folder::new("change"), Folder::new("change-home"), Arc::new(FakeFetch::default()));
    list_fake(&fetch, "1.0.0", None);
    let (mut workspace, _) = workspace(&models, &home, &fetch, "first-turn.acp");
    workspace.open_chat(no_waker());
    install_fake(&mut workspace);
    workspace.change_agent();
    assert!(workspace.chat().is_none());
    assert!(workspace.chat_agent().choosing().is_some());
    assert!(!workspace.open_chat(no_waker()));
}

#[test]
fn the_picker_offers_an_agent_installed_already_as_it_is_without_downloading_it_again() {
    let (models, home, fetch) = (Folder::new("use"), Folder::new("use-home"), Arc::new(FakeFetch::default()));
    list_fake(&fetch, "1.0.0", None);
    let (mut workspace, launched) = workspace(&models, &home, &fetch, "first-turn.acp");
    workspace.open_chat(no_waker());
    install_fake(&mut workspace);
    workspace.change_agent();
    let installed: Vec<(String, String)> = workspace.chat_agent().installed().iter().map(|installed| (installed.id.clone(), installed.version.clone())).collect();
    assert_eq!(installed, [("fake".to_string(), "1.0.0".to_string())]);
    let fetched = fetch.asked.lock().unwrap().len();
    assert!(workspace.use_agent("claude-acp").is_err(), "only an agent installed");
    workspace.use_agent("fake").unwrap();
    until(&mut workspace, ready);
    assert_eq!(fetch.asked.lock().unwrap().len(), fetched, "nothing is downloaded again");
    let launched = launched.lock().unwrap();
    assert_eq!(launched.commands.len(), 2);
    assert_eq!(launched.commands[0], launched.commands[1]);
}

/// A terminal keeping the command it was asked to run, whose window closes with success at once.
#[derive(Clone, Default)]
struct FakeTerminal(Arc<Mutex<Vec<AgentCommand>>>);

struct Closed(bool);

impl LoginWindow for Closed {
    fn ended(&mut self) -> Option<Result<(), String>> {
        // It closes once, with success.
        (!std::mem::replace(&mut self.0, true)).then_some(Ok(()))
    }
}

impl Terminal for FakeTerminal {
    fn open(&self, command: &AgentCommand, _cwd: &Path, _waker: Waker) -> Result<Box<dyn LoginWindow>, String> {
        self.0.lock().unwrap().push(command.clone());
        Ok(Box::new(Closed(false)))
    }
}

#[test]
fn a_login_card_runs_the_agents_own_login_in_the_workspaces_terminal() {
    let (models, home, fetch) = (Folder::new("login"), Folder::new("login-home"), Arc::new(FakeFetch::default()));
    Home::new(&home.0).choose(Chosen::Command("my-agent --acp".to_string())).unwrap();
    let (mut workspace, _) = workspace(&models, &home, &fetch, "login.acp");
    let terminal = FakeTerminal::default();
    workspace.set_terminal(Box::new(terminal.clone()));
    assert!(workspace.open_chat(no_waker()));
    until(&mut workspace, |workspace| workspace.chat().is_some_and(|chat| *chat.conversation().phase() == Phase::LoggingIn));
    assert_eq!(workspace.chat_mut().unwrap().send("Hello"), Sent::Queued);
    let at = workspace.chat().unwrap().conversation().entries().iter().position(|entry| matches!(entry, Entry::Login(_))).unwrap();
    workspace.log_in(at, "claude-ai-login").unwrap();
    let ran = terminal.0.lock().unwrap().clone();
    assert_eq!(ran.len(), 1);
    assert_eq!(ran[0].program, "my-agent");
    assert_eq!(ran[0].args, ["--acp", "--cli", "auth", "login", "--claudeai"]);
    until(&mut workspace, |workspace| workspace.chat().unwrap().conversation().entries().iter().any(|entry| matches!(entry, Entry::Agent { text, .. } if text == "Logged in and ready.")));
}
