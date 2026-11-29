//! A fake ACP agent for tests: replays the recorded session it is given over its stdio, checking
//! crabsim's messages against the recording, and exits with 1, saying why on stderr, when one
//! doesn't match. `crabsim-fake-agent <recording>`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: crabsim-fake-agent <recording>");
        return ExitCode::from(2);
    };
    let recording = match crabsim_chat::Recording::read(std::path::Path::new(&path)) {
        Ok(recording) => recording,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    match crabsim_chat::replay::serve(&recording, std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}
