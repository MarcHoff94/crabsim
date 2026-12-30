//! The chat inside crabsim's window (ADR 0031, spec issue 174): crabsim hosts an existing agent,
//! Claude Code first, over the Agent Client Protocol, rather than being one. This crate is the ACP
//! client, a conversation's state and crabsim's permission rules, as plain Rust without egui, like
//! the window's view state; the window draws it. The engine gains nothing (ADR 0009).
//!
//! - `conversation`: one conversation as state with no I/O, messages in and out.
//! - `permissions`: whose a tool is, and what crabsim answers or asks for it.
//! - `words`: crabsim's operations in crabsim's words.
//! - `link`: the agent's process, and `Chat`, a conversation on its link.
//! - `replay`: recorded sessions and the fake agent replaying them, for tests.
//! - `requests`: the agent's requests as cards, and what crabsim tells it of the answers.
//! - `registry`: the agents the ACP registry lists, and how each is installed here.
//! - `install`: installing them into crabsim's own folder, and which the user chose.
//! - `login`: the agent's own logins, run in a window of their own.
//! - `measure`: what crabsim's operations sent the agent in a recorded session (issue 58).

pub mod conversation;
pub mod install;
pub mod link;
pub mod login;
pub mod measure;
pub mod permissions;
pub mod registry;
pub mod replay;
pub mod requests;
pub mod words;

pub use conversation::{Attached, Context, ContextKind, ContextPart, Conversation, Earlier, Entry, Header, MenuItem, NOTE, Permission, Phase, PlanStep, Project, SERVERS_CHANGED, Sent, Setting, Setup, SlashCommand, TOOLS_NOT_CHOSEN, ToolCall, ToolStatus, is_command};
pub use link::{AgentCommand, CLAUDE_ADAPTER, Chat, Incoming, Link, Waker, find_mcp, wait_for_ended_agents};
pub use login::{ConsoleWindow, Login, LoginCard, LoginKind, LoginState, TerminalLogin};
pub use permissions::{Choice, Operations, Whose};
pub use replay::{FakeAgent, Recording, Replay};
pub use requests::{Answer, DraftLine, RequestCard, Standing};
