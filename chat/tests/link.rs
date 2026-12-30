//! The chat on a real link: the agent given as a command, its process started in crabsim's
//! folder and ended with the chat, the session recorded as the fake agent replays it, and the fake
//! agent's own checks.

use crabsim_chat::{AgentCommand, Chat, FakeAgent, Operations, Phase, Recording, Project, Sent, Setup, wait_for_ended_agents};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn recording(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recordings").join(name)
}

fn setup(models: &Path) -> Setup {
    Setup { project: Project { file: PathBuf::from("/lines/Seat line.crabsim"), work: models.to_path_buf() }, mcp: PathBuf::from("crabsim-mcp"), operations: Operations::crabsim(), first_message: crabsim_catalogue::first_message(), profile: None }
}

/// Polls until `done` holds, or fails after a few seconds.
fn until(chat: &mut Chat, done: impl Fn(&Chat) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(chat) {
        assert!(Instant::now() < deadline, "timed out: {:#?}", chat.conversation().entries());
        chat.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("crabsim-chat-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn a_command_line_is_read_as_people_write_it() {
    let command = AgentCommand::parse(r#"npx -y "@scope/my agent" --flag"#).unwrap();
    assert_eq!(command.program, "npx");
    assert_eq!(command.args, ["-y", "@scope/my agent", "--flag"]);
    assert_eq!(command.line(), r#"npx -y "@scope/my agent" --flag"#);
    assert!(AgentCommand::parse("  ").is_err());
    assert!(AgentCommand::parse(r#"npx "open"#).is_err());
    assert_eq!(AgentCommand::claude().args, ["-y", "@agentclientprotocol/claude-agent-acp@0.113.0"]);
}

#[test]
fn the_agent_given_as_a_command_runs_in_crabsims_folder_and_its_session_is_recorded() {
    let models = folder("process");
    let command = AgentCommand { program: env!("CARGO_BIN_EXE_crabsim-fake-agent").to_string(), args: vec![recording("first-turn.acp").display().to_string()], env: Vec::new() };
    let woken = Arc::new(AtomicUsize::new(0));
    let counted = woken.clone();
    let log = models.join("session.acp");
    let mut chat = Chat::start(
        &command,
        setup(&models),
        Arc::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        }),
        Some(&log),
    );
    until(&mut chat, |chat| *chat.conversation().phase() == Phase::Ready);
    assert_eq!(chat.send("Which station is the bottleneck in line.json?"), Sent::Prompted);
    // The fake agent ends once its recording has, having checked every message crabsim sent.
    until(&mut chat, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    let Phase::Ended(why) = chat.conversation().phase() else { unreachable!() };
    assert!(why.starts_with("The agent ended (exit code 0)"), "{why}");
    assert!(chat.conversation().tool("toolu_02").is_some());
    assert!(woken.load(Ordering::Relaxed) > 0, "the link woke the window");
    // Times are noted as comments (spec issue 174, PR 6): the first line, and again only once a
    // second has passed, so a quick session has one.
    let text = std::fs::read_to_string(&log).unwrap();
    let stamps: Vec<&str> = text.lines().filter(|line| line.starts_with("# ")).collect();
    assert_eq!(stamps.len(), 1, "{text}");
    assert!(text.starts_with("# 20"), "{text}");
    let stamp = stamps[0].trim_start_matches("# ");
    assert_eq!(stamp.len(), "2026-12-08 21:16:52.123 +01:00".len(), "the local time to the millisecond, with its offset: {stamp}");
    // What was recorded replays.
    let recorded = Recording::read(&log).unwrap();
    assert!(recorded.steps.len() > 10, "{recorded:?}");
    let (fake, link) = FakeAgent::start(recorded, Arc::new(|| {}));
    let mut again = Chat::on(link, setup(&models));
    // As started, it went by its name, which the recording holds (ADR 0033).
    again.conversation_mut().set_agent_name(&command.agent_name());
    until(&mut again, |chat| *chat.conversation().phase() == Phase::Ready);
    again.send("Which station is the bottleneck in line.json?");
    until(&mut again, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    fake.finished(Duration::from_secs(5)).unwrap();
    let _ = std::fs::remove_dir_all(&models);
}

#[test]
fn an_agent_whose_recording_crabsim_breaks_says_why() {
    let models = folder("mismatch");
    let command = AgentCommand { program: env!("CARGO_BIN_EXE_crabsim-fake-agent").to_string(), args: vec![recording("first-turn.acp").display().to_string()], env: Vec::new() };
    let mut chat = Chat::start(&command, setup(&models), Arc::new(|| {}), None);
    until(&mut chat, |chat| *chat.conversation().phase() == Phase::Ready);
    chat.send("Something else");
    until(&mut chat, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    let Phase::Ended(why) = chat.conversation().phase() else { unreachable!() };
    assert!(why.contains("(exit code 1)") && why.contains("Something else"), "{why}");
    let _ = std::fs::remove_dir_all(&models);
}

/// An agent whose stdout closes before it writes why it stops to stderr: the conversation still
/// says what it wrote, since the link waits for stderr to end before saying the agent closed. It
/// failed now and then in CI before, with the fake agent's mismatch missing from why it ended.
#[cfg(unix)]
#[test]
fn what_an_agent_says_on_stderr_after_closing_stdout_is_kept_for_why_it_ended() {
    let models = folder("stderr-last");
    let command = AgentCommand { program: "sh".to_string(), args: vec!["-c".to_string(), "exec 1>&-; sleep 0.3; echo 'gave up on purpose' >&2; exit 1".to_string()], env: Vec::new() };
    let mut chat = Chat::start(&command, setup(&models), Arc::new(|| {}), None);
    until(&mut chat, |chat| matches!(chat.conversation().phase(), Phase::Ended(_)));
    let Phase::Ended(why) = chat.conversation().phase() else { unreachable!() };
    assert!(why.contains("(exit code 1)") && why.contains("gave up on purpose"), "{why}");
    let _ = std::fs::remove_dir_all(&models);
}

#[test]
fn an_agent_that_cant_start_ends_the_conversation_saying_so() {
    let models = folder("missing");
    let command = AgentCommand::parse("crabsim-no-such-agent --acp").unwrap();
    let chat = Chat::start(&command, setup(&models), Arc::new(|| {}), None);
    let Phase::Ended(why) = chat.conversation().phase() else { panic!("{:?}", chat.conversation().phase()) };
    assert!(why.contains("couldn't start: crabsim-no-such-agent --acp"), "{why}");
    let _ = std::fs::remove_dir_all(&models);
}

#[test]
fn dropping_the_chat_ends_the_agent() {
    let models = folder("drop");
    // The fake agent waits for crabsim's prompt for good, as an agent waits for the user.
    let command = AgentCommand { program: env!("CARGO_BIN_EXE_crabsim-fake-agent").to_string(), args: vec![recording("first-turn.acp").display().to_string()], env: Vec::new() };
    let mut chat = Chat::start(&command, setup(&models), Arc::new(|| {}), None);
    until(&mut chat, |chat| *chat.conversation().phase() == Phase::Ready);
    let started = Instant::now();
    drop(chat);
    wait_for_ended_agents();
    assert!(started.elapsed() < Duration::from_secs(2), "it ended on its stdin closing, not by being killed");
    let _ = std::fs::remove_dir_all(&models);
}

/// The agent crabsim starts and the `crabsim-mcp` it starts go by one name, which the CLI in the
/// agent's shell acts as (ADR 0033).
#[test]
fn the_agent_and_its_crabsim_mcp_go_by_one_name() {
    let claude = AgentCommand::claude();
    assert_eq!(claude.agent_name(), "claude-code");
    assert_eq!(AgentCommand::parse("C:/agents/copilot/copilot.exe --acp").unwrap().agent_name(), "copilot-cli");
    assert_eq!(AgentCommand::parse("/usr/local/bin/Gemini --experimental-acp").unwrap().agent_name(), "gemini");
    let started = claude.started();
    assert_eq!(started.env.iter().filter(|(key, _)| key == "CRABSIM_AGENT").collect::<Vec<_>>(), [&("CRABSIM_AGENT".to_string(), "claude-code".to_string())]);
    let mut conversation = crabsim_chat::Conversation::new(setup(&std::env::temp_dir()));
    conversation.set_agent_name(&claude.agent_name());
    let args = conversation.mcp_server()["args"].clone();
    let note = conversation.note();
    let drafts = std::env::temp_dir().join("drafts").join("claude-code");
    assert!(note.starts_with(conversation.project().note().as_str()) && note.contains(&drafts.display().to_string()) && note.contains("scratch copy") && note.contains(".crabsim/format"), "{note}");
    assert_eq!(args.as_array().unwrap()[2..], [serde_json::json!("--agent"), serde_json::json!("claude-code")], "{args}");
}
