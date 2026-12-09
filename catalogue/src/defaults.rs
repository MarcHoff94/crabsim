//! crabsim's defaults for agents (ADR 0035, spec issue 254): the first message, and the user's own
//! guidance beside it. crabsim writes its defaults into the models folder's `.crabsim/defaults/` on
//! every start, to read and copy, not to edit; the user's own are in `agent/`, in the user's
//! crabsim folder or in the models folder, the models folder's replacing the user's of the same name.

use crate::folder::ModelsFolder;
use std::path::{Path, PathBuf};

/// The folder in the models folder's `.crabsim` that crabsim writes its defaults into.
pub const DEFAULTS_FOLDER: &str = "defaults";
/// The user's own folder for agents, in the user's crabsim folder or in a models folder.
pub const AGENT_FOLDER: &str = "agent";
/// The user's own guidance for agents in `agent/`, added after the first message.
pub const AGENTS_FILE: &str = "agents.md";
/// crabsim's first message as a file in `.crabsim/defaults/`.
pub const FIRST_MESSAGE_FILE: &str = "first-message.md";
/// The most characters an MCP server's instructions reach an agent with: Claude Code is reported
/// to cut them there, so crabsim keeps its own within it (ADR 0035).
pub const INSTRUCTIONS_LIMIT: usize = 2048;

const FIRST_MESSAGE: &str = include_str!("defaults/first-message.md");

/// crabsim's own first message: what crabsim is, how to pilot it, that pinning down what the
/// system must and may not do as requests is the agent's core job, and where to learn crabsim. Its
/// line ends are `\n` whatever git checked out.
pub fn first_message() -> String {
    FIRST_MESSAGE.replace("\r\n", "\n").trim_end().to_string()
}

/// Writes crabsim's defaults into the models folder's `.crabsim/defaults/`, each only when missing
/// or different, and gives that folder's path.
pub fn write_defaults(folder: &ModelsFolder) -> std::io::Result<PathBuf> {
    let directory = folder.crabsim_folder().join(DEFAULTS_FOLDER);
    std::fs::create_dir_all(&directory)?;
    crate::model_files::write_if_different(&directory, FIRST_MESSAGE_FILE, &(first_message() + "\n"))?;
    Ok(directory)
}

/// The user's own file `name` in `agent/`: the models folder's, else the one in the user's crabsim
/// folder `home`, else none.
pub fn users_own(models: &Path, home: &Path, name: &str) -> Option<PathBuf> {
    [models, home].into_iter().map(|folder| folder.join(AGENT_FOLDER).join(name)).find(|file| file.is_file())
}

/// The first message an agent is given, with the user's `agents.md` if there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstMessage {
    /// The first message itself.
    pub text: String,
    /// The user's `agents.md`, its path and text, which follows the first message.
    pub agents: Option<(PathBuf, String)>,
}

impl FirstMessage {
    /// crabsim's first message, with the user's `agents.md` from the models folder or the user's
    /// crabsim folder `home`.
    pub fn find(models: &Path, home: &Path) -> FirstMessage {
        let agents = users_own(models, home, AGENTS_FILE)
            .and_then(|file| std::fs::read_to_string(&file).ok().map(|text| (file, text.replace("\r\n", "\n").trim().to_string())))
            .filter(|(_, text)| !text.is_empty());
        FirstMessage { text: first_message(), agents }
    }

    /// The first message with the user's `agents.md` in full after it, as crabsim's chat gives it.
    pub fn in_full(&self) -> String {
        match &self.agents {
            Some((file, text)) => format!("{}\n\nThe user's own guidance for agents, from {}:\n\n{text}", self.text, plain(file)),
            None => self.text.clone(),
        }
    }

    /// The first message with the user's `agents.md` named rather than given, as the MCP server's
    /// instructions give it within `INSTRUCTIONS_LIMIT`.
    pub fn naming_agents(&self) -> String {
        match &self.agents {
            Some((file, _)) => format!("{}\n\nThe user's own guidance for agents is {}: read it before you start.", self.text, plain(file)),
            None => self.text.clone(),
        }
    }
}

/// A path as people write it, without the `\\?\` canonicalising puts before it on Windows.
fn plain(path: &Path) -> String {
    let shown = path.display().to_string();
    shown.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crabsims_first_message_leaves_room_within_the_limit() {
        // About 1.5 KB, leaving room for the drafts folder and a staleness warning (ADR 0035).
        let text = first_message();
        assert!(text.len() <= 1600, "crabsim's first message is {} characters", text.len());
        assert!(text.contains("get_status") && text.contains("add_request") && text.contains("restatement"), "{text}");
        assert!(text.contains(".crabsim/format/index.md") && text.contains(".crabsim/results-tables.md"), "{text}");
    }

    #[test]
    fn the_models_folders_agents_file_replaces_the_users() {
        let root = std::env::temp_dir().join(format!("crabsim-defaults-{}", std::process::id()));
        let (models, home) = (root.join("models"), root.join("home"));
        for folder in [&models, &home] {
            std::fs::create_dir_all(folder.join(AGENT_FOLDER)).unwrap();
        }
        assert_eq!(FirstMessage::find(&models, &home).agents, None);
        std::fs::write(home.join(AGENT_FOLDER).join(AGENTS_FILE), "Talk German.\r\n").unwrap();
        let first = FirstMessage::find(&models, &home);
        assert_eq!(first.agents.as_ref().map(|(_, text)| text.as_str()), Some("Talk German."));
        assert!(first.in_full().ends_with("Talk German.") && first.in_full().starts_with(&first_message()));
        std::fs::write(models.join(AGENT_FOLDER).join(AGENTS_FILE), "Pallets are 1.2 m.").unwrap();
        let first = FirstMessage::find(&models, &home);
        assert!(first.in_full().ends_with("Pallets are 1.2 m."));
        assert!(!first.naming_agents().contains("Pallets") && first.naming_agents().contains(AGENTS_FILE));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
