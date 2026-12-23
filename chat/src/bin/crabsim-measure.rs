//! What crabsim's operations sent the agent in recorded chat sessions (issue 58): each operation's
//! calls, bytes and largest answer, and get_status's and run_scenarios' statuses replayed folded,
//! and folded with a cache of the status before.
//!
//! `cargo run -p crabsim-chat --bin crabsim-measure -- chat.acp [more.acp ...]`

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    if files.is_empty() {
        eprintln!("usage: crabsim-measure <recording.acp> [...], recordings made with the window's --chat-log");
        std::process::exit(2);
    }
    for file in files {
        match std::fs::read_to_string(&file) {
            Ok(recording) => print!("{file}\n{}\n", crabsim_chat::measure::report(&recording)),
            Err(error) => {
                eprintln!("{file}: {error}");
                std::process::exit(1);
            }
        }
    }
}
