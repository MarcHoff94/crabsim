//! Logging in through the agent's own login (spec issue 174, PR 3): an agent refusing a session
//! until the user logs in shows its logins on a card; a terminal login runs the agent's own
//! command with the login's arguments in a window of its own, and the session opens once that
//! window closes with success; a login the agent runs itself is asked of it. crabsim never sees a
//! credential: it only runs the agent's command.

use crabsim_chat::login::{LoginKind, LoginState, LoginWindow, Terminal};
use crabsim_chat::{AgentCommand, Chat, Conversation, Entry, LoginCard, Operations, Phase, Recording, Replay, Sent, Setup, Waker};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn setup() -> Setup {
    Setup { models: std::env::temp_dir(), mcp: PathBuf::from("crabsim-mcp"), operations: Operations::crabsim() }
}

fn recording(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/recordings").join(name)
}

fn replay(name: &str) -> (Conversation, Replay) {
    (Conversation::new(setup()), Replay::new(Recording::read(&recording(name)).unwrap()))
}

fn card(conversation: &Conversation) -> (usize, &LoginCard) {
    conversation
        .entries()
        .iter()
        .enumerate()
        .rev()
        .find_map(|(at, entry)| if let Entry::Login(card) = entry { Some((at, card)) } else { None })
        .expect("a login card")
}

#[test]
fn an_agent_needing_a_login_shows_its_logins_on_a_card_and_the_session_opens_once_logged_in() {
    let (mut conversation, mut replay) = replay("login.acp");
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::LoggingIn);
    let (at, login) = card(&conversation);
    assert!(login.why.contains("Authentication required"), "{}", login.why);
    assert_eq!(login.methods.iter().map(|method| method.name.as_str()).collect::<Vec<_>>(), ["Claude Subscription", "Anthropic Console"]);
    assert_eq!(login.methods[1].description, "Use Anthropic Console (API usage billing)");
    assert_eq!(login.state, LoginState::Waiting);
    assert_eq!(conversation.send("Hello"), Sent::Queued, "kept until the session opens");

    let run = conversation.log_in(at, "claude-ai-login").unwrap();
    assert_eq!(run, Some((vec!["--cli".to_string(), "auth".to_string(), "login".to_string(), "--claudeai".to_string()], Vec::new())));
    assert_eq!(card(&conversation).1.state, LoginState::Running("Claude Subscription".to_string()));
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::LoggingIn, "nothing goes to the agent while the login's window is open");

    conversation.login_ended(Ok(()));
    replay.finished(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::Ready, "the session opened and the message kept for it went");
    assert_eq!(card(&conversation).1.state, LoginState::Done);
    assert!(conversation.entries().iter().any(|entry| matches!(entry, Entry::Agent { text, .. } if text == "Logged in and ready.")));
}

#[test]
fn a_login_that_failed_says_so_and_can_be_tried_again() {
    let (mut conversation, mut replay) = replay("login.acp");
    replay.exchange(&mut conversation).unwrap();
    let (at, _) = card(&conversation);
    conversation.log_in(at, "console-login").unwrap();
    conversation.login_ended(Err("The login ended (exit code 1)".to_string()));
    let LoginState::Failed(why) = &card(&conversation).1.state else { panic!("{:?}", card(&conversation).1.state) };
    assert!(why.contains("exit code 1"), "{why}");
    assert_eq!(*conversation.phase(), Phase::LoggingIn);
    assert!(conversation.log_in(at, "claude-ai-login").unwrap().is_some(), "another login can be tried");
    assert!(conversation.log_in(at, "no-such-login").is_err());
}

#[test]
fn a_login_the_agent_runs_itself_is_asked_of_it_and_its_refusal_shown() {
    let (mut conversation, mut replay) = replay("no-login.acp");
    assert_eq!(conversation.send("Hello"), Sent::Queued, "kept until the session opens");
    replay.exchange(&mut conversation).unwrap();
    assert_eq!(*conversation.phase(), Phase::LoggingIn);
    let (at, login) = card(&conversation);
    assert_eq!(login.methods[0].name, "Log in with Claude");
    assert_eq!(login.methods[0].kind, LoginKind::Agent);
    assert_eq!(conversation.log_in(at, "claude-login").unwrap(), None, "the agent runs it, asked through authenticate");
    replay.finished(&mut conversation).unwrap();
    let LoginState::Failed(why) = &card(&conversation).1.state else { panic!("{:?}", card(&conversation).1.state) };
    assert!(why.contains("Unsupported authentication method"), "{why}");
}

/// A terminal that keeps the command it was asked to run, and a window that closes when the test says.
#[derive(Default, Clone)]
struct FakeTerminal {
    ran: Arc<Mutex<Vec<(AgentCommand, PathBuf)>>>,
    closes: Arc<Mutex<Option<Result<(), String>>>>,
    refuses: bool,
}

struct FakeWindow(Arc<Mutex<Option<Result<(), String>>>>);

impl LoginWindow for FakeWindow {
    fn ended(&mut self) -> Option<Result<(), String>> {
        self.0.lock().unwrap().take()
    }
}

impl Terminal for FakeTerminal {
    fn open(&self, command: &AgentCommand, cwd: &Path, _waker: Waker) -> Result<Box<dyn LoginWindow>, String> {
        self.ran.lock().unwrap().push((command.clone(), cwd.to_path_buf()));
        if self.refuses {
            return Err("crabsim can't open a terminal window here".to_string());
        }
        Ok(Box::new(FakeWindow(self.closes.clone())))
    }
}

fn until(chat: &mut Chat, done: impl Fn(&Chat) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done(chat) {
        assert!(Instant::now() < deadline, "timed out: {:#?}", chat.conversation().entries());
        chat.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn logging_in(terminal: &FakeTerminal) -> (Chat, usize) {
    let command = AgentCommand { program: env!("CARGO_BIN_EXE_crabsim-fake-agent").to_string(), args: vec![recording("login.acp").display().to_string()], env: vec![("AGENT_SETTING".to_string(), "on".to_string())] };
    let mut chat = Chat::start(&command, setup(), Arc::new(|| {}), None);
    until(&mut chat, |chat| *chat.conversation().phase() == Phase::LoggingIn);
    assert_eq!(chat.send("Hello"), Sent::Queued);
    let at = card(chat.conversation()).0;
    chat.log_in(at, "claude-ai-login", terminal).unwrap();
    (chat, at)
}

#[test]
fn a_terminal_login_runs_the_agents_own_command_with_its_arguments_in_a_window_of_its_own() {
    let terminal = FakeTerminal::default();
    let (mut chat, _) = logging_in(&terminal);
    let ran = terminal.ran.lock().unwrap().clone();
    assert_eq!(ran.len(), 1);
    let (command, cwd) = &ran[0];
    assert_eq!(command.program, env!("CARGO_BIN_EXE_crabsim-fake-agent"));
    assert_eq!(command.args, [recording("login.acp").display().to_string(), "--cli".to_string(), "auth".to_string(), "login".to_string(), "--claudeai".to_string()]);
    assert!(command.env.contains(&("AGENT_SETTING".to_string(), "on".to_string())), "the agent's own environment goes with it");
    assert_eq!(cwd, &std::env::temp_dir(), "in the models folder, as the agent runs");

    chat.poll();
    assert_eq!(*chat.conversation().phase(), Phase::LoggingIn, "the session waits for the window to close");
    *terminal.closes.lock().unwrap() = Some(Ok(()));
    until(&mut chat, |chat| chat.conversation().entries().iter().any(|entry| matches!(entry, Entry::Agent { text, .. } if text == "Logged in and ready.")));
}

#[test]
fn without_a_window_for_logins_the_card_shows_the_command_to_run_and_the_user_says_when_done() {
    let terminal = FakeTerminal { refuses: true, ..FakeTerminal::default() };
    let (mut chat, _) = logging_in(&terminal);
    let LoginState::ToRun { line, why } = &card(chat.conversation()).1.state else { panic!("{:?}", card(chat.conversation()).1.state) };
    assert!(line.ends_with("--cli auth login --claudeai"), "{line}");
    assert!(why.contains("can't open a terminal window"), "{why}");
    chat.logged_in();
    until(&mut chat, |chat| chat.conversation().entries().iter().any(|entry| matches!(entry, Entry::Agent { text, .. } if text == "Logged in and ready.")));
}

#[test]
fn a_login_window_runs_the_command_through_cmd_c_with_every_word_quoted_or_shows_it_instead() {
    let command = AgentCommand { program: r"C:\Users\some one\npx.cmd".to_string(), args: vec!["-y".to_string(), "@scope/agent@1.0.0".to_string(), "--cli".to_string()], env: Vec::new() };
    assert_eq!(crabsim_chat::login::console_line(&command).unwrap(), r#"cmd /c ""C:\Users\some one\npx.cmd" "-y" "@scope/agent@1.0.0" "--cli"""#);
    let reads_itself = AgentCommand { program: r"C:\R&D\agent.exe".to_string(), args: Vec::new(), env: Vec::new() };
    assert!(crabsim_chat::login::console_line(&reads_itself).is_err(), "cmd would read the & itself");
}
