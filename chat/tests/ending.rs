//! An agent that doesn't end when it is told to: dropping its chat, as the window does on its
//! drawing thread, doesn't wait for it, and it is killed all the same. On its own in this file,
//! since `wait_for_ended_agents` waits for every agent of the process.
#![cfg(unix)]

use crabsim_chat::{AgentCommand, Chat, Operations, Project, Setup, wait_for_ended_agents};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn a_chat_dropped_never_waits_for_an_agent_that_doesnt_end() {
    let models = std::env::temp_dir().join(format!("crabsim-chat-ending-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&models);
    std::fs::create_dir_all(&models).unwrap();
    // It never reads its stdin, so it doesn't notice it closing.
    let command = AgentCommand { program: "sh".to_string(), args: vec!["-c".to_string(), "echo $$ > pid.partial; mv pid.partial pid; exec sleep 60".to_string()], env: Vec::new() };
    let setup = Setup { project: Project { file: PathBuf::from("/lines/Seat line.crabsim"), work: models.clone() }, mcp: PathBuf::from("crabsim-mcp"), operations: Operations::crabsim(), first_message: crabsim_catalogue::first_message(), profile: None };
    let chat = Chat::start(&command, setup, Arc::new(|| {}), None);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !models.join("pid").exists() {
        assert!(Instant::now() < deadline, "the agent never started");
        std::thread::sleep(Duration::from_millis(5));
    }
    let pid = std::fs::read_to_string(models.join("pid")).unwrap().trim().to_string();
    let runs = || std::process::Command::new("kill").args(["-0", &pid]).stderr(std::process::Stdio::null()).status().unwrap().success();

    let dropped = Instant::now();
    drop(chat);
    let held_up = dropped.elapsed();
    assert!(held_up < Duration::from_millis(100), "dropping the chat held its caller up for {held_up:?}");
    assert!(runs(), "it has its two seconds to end by itself");

    wait_for_ended_agents();
    assert!(!runs(), "it was killed");
    assert!(dropped.elapsed() < Duration::from_secs(4), "{:?}", dropped.elapsed());
    let _ = std::fs::remove_dir_all(&models);
}
