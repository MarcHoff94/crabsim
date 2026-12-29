//! The MCP servers in Settings, through the workspace as the window asks (spec issue 417, PR M2):
//! added, tried, ticked and removed away from the drawing thread, and the chat told.

use crabsim_catalogue::{Settings, Source};
use crabsim_chat::{Chat, Entry, FakeAgent, Phase, Recording, SERVERS_CHANGED};
use crabsim_window::mcp_servers::{McpServers, Said, Server, Variable};
use crabsim_window::workspace::{Came, Workspace};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("crabsim-ui-mcp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("models")).unwrap();
        Folder(path)
    }

    fn workspace(&self) -> Workspace {
        let mut settings = Settings::new(self.0.join("models"), Source::Ui);
        settings.home = Some(self.0.join("home"));
        Workspace::open_with(settings)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Frames of the window with Settings open, until `done`; gives the longest of them.
fn frames(workspace: &mut Workspace, servers: &mut McpServers, done: impl Fn(&McpServers) -> bool) -> Duration {
    let (deadline, mut longest) = (Instant::now() + Duration::from_secs(20), Duration::ZERO);
    while !done(servers) {
        assert!(Instant::now() < deadline, "timed out");
        let from = Instant::now();
        while let Some(next) = servers.next(true) {
            workspace.ask_servers(next);
        }
        for came in workspace.came() {
            if let Came::Servers(answered) = came {
                servers.came(answered);
            }
        }
        longest = longest.max(from.elapsed());
        std::thread::sleep(Duration::from_millis(2));
    }
    longest
}

fn listed(servers: &McpServers) -> &[Server] {
    servers.list().and_then(|list| list.as_ref().ok()).map_or(&[], Vec::as_slice)
}

/// Types a new server into its window and saves it, trying it too if asked.
fn add(servers: &mut McpServers, name: &str, line: &str, key: &str, then_try: bool) -> u64 {
    assert!(servers.open(None));
    let id = servers.windows().last().unwrap().id;
    let window = servers.window_mut(id).unwrap();
    (window.name, window.line) = (name.to_string(), line.to_string());
    window.env.push(Variable { name: "KEY".into(), value: key.into(), saved: false });
    servers.save(id, then_try);
    id
}

#[test]
fn a_server_that_doesnt_start_says_why_and_the_list_goes_on() {
    let folder = Folder::new("failing");
    let (mut workspace, mut servers) = (folder.workspace(), McpServers::default());
    let window = add(&mut servers, "cad", "no-such-program-here --x", "a secret key", true);
    frames(&mut workspace, &mut servers, |servers| servers.said("cad").is_some());
    let Some(Said::Failed(why)) = servers.said("cad") else { panic!("it was tried") };
    assert!(why.contains("there is no program `no-such-program-here`"), "{why}");
    assert!(!listed(&servers)[0].on, "off until the user switches it on");
    let typed = servers.window_mut(window).unwrap();
    assert!(!typed.changed() && typed.env[0].saved && typed.env[0].value.is_empty(), "the value is gone from the window");
    // Another of the same name is refused in its own window, what was typed kept.
    let other = add(&mut servers, "cad", "x", "", false);
    frames(&mut workspace, &mut servers, |servers| servers.windows().iter().any(|window| window.refused.is_some()));
    let refused = servers.window_mut(other).unwrap();
    assert!(refused.refused.as_ref().unwrap().contains("already") && refused.line == "x");
    servers.remove("cad");
    frames(&mut workspace, &mut servers, |servers| listed(servers).is_empty());
    assert_eq!(servers.windows().len(), 1, "its window goes with it");
}

#[test]
fn a_profile_of_the_users_says_which_servers_it_gets() {
    let folder = Folder::new("profile");
    let profiles = folder.0.join("models/agent/profiles");
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(profiles.join("planner.md"), "---\ntools:\n  - crabsim: all\n  - mcp: cad\n---\nPlan.\n").unwrap();
    let (mut workspace, mut servers) = (folder.workspace(), McpServers::default());
    workspace.set_agent_starter("fake agent", Box::new(|setup, waker| Chat::on(FakeAgent::start(Recording::parse(STARTING).unwrap(), waker).1, setup)));
    for (at, name) in ["cad", "other"].into_iter().enumerate() {
        add(&mut servers, name, "x", "", false);
        frames(&mut workspace, &mut servers, |servers| listed(servers).len() == at + 1);
    }
    assert_eq!(servers.reach().unwrap().note(), None, "crabsim's own profile gets those switched on");
    servers.switch("cad", true);
    frames_until_saved(&mut workspace, &mut servers);
    workspace.set_profile("planner", Arc::new(|| {})).unwrap();
    servers.read_again();
    frames(&mut workspace, &mut servers, |servers| servers.reach().unwrap().note().is_some());
    let reach = servers.reach().unwrap();
    assert_eq!(reach.note().unwrap(), ("The chat works with your profile `planner`, which gets only the servers it names: cad.".to_string(), false));
    assert!(reach.how_to_name("cad").is_none());
    let how = reach.how_to_name("other").unwrap();
    assert!(how.contains("- mcp: other") && how.contains("planner.md"), "{how}");
    servers.switch("cad", false);
    frames(&mut workspace, &mut servers, |servers| servers.reach().unwrap().note().unwrap().1);
    let (note, _) = servers.reach().unwrap().note().unwrap();
    assert!(note.contains("cad is switched off in Settings"), "{note}");
}

/// Frames until every change asked for is surely saved; gives the longest of them.
fn frames_until_saved(workspace: &mut Workspace, servers: &mut McpServers) -> Duration {
    let from = Instant::now();
    let first = frames(workspace, servers, |_| from.elapsed() > Duration::from_millis(200));
    workspace.wait_for_runs();
    let from = Instant::now();
    first.max(frames(workspace, servers, |_| from.elapsed() > Duration::from_millis(50)))
}

const STARTING: &str = concat!(
    r#"-> {"jsonrpc":"2.0","id":1,"method":"initialize"}"#, "\n",
    r#"<- {"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentCapabilities":{}}}"#, "\n",
    r#"-> {"jsonrpc":"2.0","id":2,"method":"session/new"}"#, "\n",
    r#"<- {"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1"}}"#, "\n",
    r#"-> {"jsonrpc":"2.0","id":3,"method":"session/new"}"#, "\n",
);

#[test]
fn an_open_conversation_says_once_that_it_keeps_its_tools() {
    let folder = Folder::new("chat");
    let (mut workspace, mut servers) = (folder.workspace(), McpServers::default());
    workspace.set_agent_starter("fake agent", Box::new(|setup, waker| Chat::on(FakeAgent::start(Recording::parse(STARTING).unwrap(), waker).1, setup)));
    assert!(workspace.open_chat(Arc::new(|| {})));
    let deadline = Instant::now() + Duration::from_secs(10);
    while *workspace.chat().unwrap().conversation().phase() != Phase::Ready {
        assert!(Instant::now() < deadline);
        workspace.poll_chat();
        std::thread::sleep(Duration::from_millis(5));
    }
    let said = |workspace: &Workspace| {
        let entries = workspace.chat().unwrap().conversation().entries();
        entries.iter().filter(|entry| matches!(entry, Entry::Info(text) if text == SERVERS_CHANGED)).count()
    };
    add(&mut servers, "cad", "x", "", false);
    frames(&mut workspace, &mut servers, |servers| listed(servers).len() == 1);
    assert_eq!(said(&workspace), 0, "added and off, it changes nothing for the agent");
    let longest = [true, false, true].map(|on| {
        servers.switch("cad", on);
        assert_eq!(listed(&servers)[0].on, on, "the tick shows at once");
        frames_until_saved(&mut workspace, &mut servers)
    });
    println!("the longest frame of a tick: {:?}", longest.iter().max().unwrap());
    assert_eq!(said(&workspace), 1);
    assert!(listed(&servers)[0].on);
}

/// A server that lists two tools, in shell.
#[cfg(unix)]
const SERVER: &str = r#"while read -r line; do
  case "$line" in
    *'"initialize"'*) echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{}}}' ;;
    *'"tools/list"'*) echo '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"read","description":"Reads."},{"name":"write"}]}}' ;;
  esac
done
"#;

#[cfg(unix)]
#[test]
fn a_server_is_added_tried_and_its_tools_chosen() {
    let folder = Folder::new("trying");
    // A folder with a space, so its path needs its quotes.
    let script = folder.0.join("my server.sh");
    std::fs::write(&script, SERVER).unwrap();
    let (mut workspace, mut servers) = (folder.workspace(), McpServers::default());
    add(&mut servers, "cad", &format!("sh \"{}\"", script.display()), "", true);
    frames(&mut workspace, &mut servers, |servers| listed(servers).first().is_some_and(|server| server.found.is_some()) || servers.said("cad").is_some());
    assert_eq!(servers.said("cad"), None);
    assert_eq!(listed(&servers)[0].tools_words(), "2 tools");
    servers.give_tool("cad", "write", false);
    frames_until_saved(&mut workspace, &mut servers);
    assert_eq!(listed(&servers)[0].tools, Some(vec!["read".to_string()]));
    servers.give_tool("cad", "read", false);
    frames(&mut workspace, &mut servers, |servers| servers.said("cad").is_some());
    assert!(servers.said("cad").unwrap().why().contains("choose at least one"));
    assert_eq!(listed(&servers)[0].tools, Some(vec!["read".to_string()]), "the last tool stays");
}

/// Closing the window ends a server being tried, with what it started.
#[cfg(unix)]
#[test]
fn a_server_being_tried_ends_with_the_window() {
    let folder = Folder::new("ending");
    let (script, pid) = (folder.0.join("silent.sh"), folder.0.join("pid"));
    std::fs::write(&script, format!("echo $$ > '{}'\nsleep 600\n", pid.display())).unwrap();
    let (mut workspace, mut servers) = (folder.workspace(), McpServers::default());
    add(&mut servers, "slow", &format!("sh \"{}\"", script.display()), "", true);
    frames(&mut workspace, &mut servers, |_| std::fs::read_to_string(&pid).is_ok_and(|pid| pid.ends_with('\n')));
    assert!(servers.trying("slow").is_some());
    let from = Instant::now();
    drop(workspace);
    assert!(from.elapsed() < Duration::from_secs(5), "{:?}", from.elapsed());
    let pid = std::fs::read_to_string(&pid).unwrap();
    let there = std::process::Command::new("kill").args(["-0", pid.trim()]).stderr(std::process::Stdio::null()).status().unwrap();
    assert!(!there.success(), "it outlived the window");
}
