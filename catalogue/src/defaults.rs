//! crabsim's defaults for agents (ADR 0035, spec issue 254): the first message, the user's own
//! guidance beside it, and skills. crabsim writes its defaults into the models folder's `.crabsim/defaults/` on
//! every start, to read and copy, not to edit; the user's own are in `agent/`, in the user's
//! crabsim folder or in the models folder, the models folder's replacing the user's of the same name.

use crate::folder::ModelsFolder;
use crate::contents::{contents_of, write_into};
use crabsim_model::TreeFolder;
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

/// Skills in `agent/` and in `.crabsim/defaults/`, each a folder holding its `SKILL.md`.
pub const SKILLS_FOLDER: &str = "skills";
/// crabsim's examples in `.crabsim/defaults/`, off until the user copies one into `agent/`.
pub const EXAMPLES_FOLDER: &str = "examples";
/// A skill's file in its folder, in the open `SKILL.md` format.
pub const SKILL_FILE: &str = "SKILL.md";
/// The file crabsim puts in a skill folder it copied into a harness's folder: crabsim replaces or
/// removes only folders holding it, never the user's own.
pub const COPY_MARK: &str = ".crabsim-copy";
/// The folders in a models folder where harnesses look for skills: Claude Code's and the shared
/// `.agents` one other harnesses read.
pub const HARNESS_SKILL_FOLDERS: [&str; 2] = [".claude/skills", ".agents/skills"];
/// The most bytes a skill crabsim ships may have: it costs context only when loaded (issue 58).
pub const SKILL_LIMIT: usize = 8 * 1024;

const FIRST_MESSAGE: &str = include_str!("defaults/first-message.md");

/// crabsim's own skills, by name, on by default.
const SKILLS: [(&str, &str); 2] = [
    ("agree-and-check", include_str!("defaults/skills/agree-and-check/SKILL.md")),
    ("scripted-models", include_str!("defaults/skills/scripted-models/SKILL.md")),
];

/// crabsim's example skills, off.
const EXAMPLES: [(&str, &str); 1] = [("briefing", include_str!("defaults/examples/briefing/SKILL.md"))];

/// The agree-and-check skill's text, which `crabsim call --help` gives too.
pub const AGREE_AND_CHECK: &str = SKILLS[0].1;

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
    for (folder, skills) in [(SKILLS_FOLDER, &SKILLS[..]), (EXAMPLES_FOLDER, &EXAMPLES[..])] {
        for (name, text) in skills {
            let skill = directory.join(folder).join(name);
            std::fs::create_dir_all(&skill)?;
            crate::model_files::write_if_different(&skill, SKILL_FILE, &text.replace("\r\n", "\n"))?;
        }
    }
    let profiles = directory.join(crate::profiles::PROFILES_FOLDER);
    std::fs::create_dir_all(&profiles)?;
    crate::model_files::write_if_different(&profiles, &format!("{}.md", crate::profiles::DEFAULT_PROFILE), &crate::profiles::Profile::crabsims_text())?;
    Ok(directory)
}

/// The user's own file `name` in `agent/`: the models folder's, else the one in the user's crabsim
/// folder `home`, else none.
pub fn users_own(models: impl Into<TreeFolder>, home: &Path, name: &str) -> Option<PathBuf> {
    users_own_in(&models.into(), home, name).map(|agent| agent.place_of(name))
}

/// The `agent/` folder that `users_own` finds the file `name` in.
fn users_own_in(models: &TreeFolder, home: &Path, name: &str) -> Option<TreeFolder> {
    [models.clone(), home.into()].into_iter().map(|folder| folder.folder(AGENT_FOLDER)).find(|agent| agent.has_file(name))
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
    pub fn find(models: impl Into<TreeFolder>, home: &Path) -> FirstMessage {
        let agents = users_own_in(&models.into(), home, AGENTS_FILE)
            .and_then(|agent| agent.read_text(AGENTS_FILE).ok().map(|text| (agent.place_of(AGENTS_FILE), text.replace("\r\n", "\n").trim().to_string())))
            .filter(|(_, text)| !text.is_empty());
        FirstMessage { text: first_message(), agents }
    }

    /// The first message with the user's `agents.md` in full after it, as crabsim's chat gives it.
    pub fn in_full(&self) -> String {
        match &self.agents {
            Some((file, text)) => format!("{}\n\nThe user's own guidance for agents, from {}:\n\n{text}", self.text, plain(file)).trim_start().to_string(),
            None => self.text.clone(),
        }
    }

    /// The first message with the user's `agents.md` named rather than given, as the MCP server's
    /// instructions give it within `INSTRUCTIONS_LIMIT`.
    pub fn naming_agents(&self) -> String {
        match &self.agents {
            Some((file, _)) => format!("{}\n\nThe user's own guidance for agents is {}: read it before you start.", self.text, plain(file)).trim_start().to_string(),
            None => self.text.clone(),
        }
    }
}

/// Where a skill comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillOrigin {
    /// One of crabsim's, on by default.
    Crabsim,
    /// The user's, in `agent/skills/` in the user's crabsim folder.
    User,
    /// The user's, in `agent/skills/` in the models folder.
    Folder,
}

/// A skill an agent can be given: crabsim's, or the user's own, which replaces crabsim's of the
/// same name, the models folder's replacing the user's crabsim folder's.
#[derive(Debug, Clone, PartialEq)]
pub struct Skill {
    pub name: String,
    /// Its `description` from the header, saying when to use it.
    pub description: String,
    pub origin: SkillOrigin,
    /// Its folder, for the user's own; crabsim's are only text.
    pub folder: Option<TreeFolder>,
    /// Its `SKILL.md`.
    pub text: String,
}

/// The value of `key` in a `SKILL.md`'s header, between its `---` lines.
pub fn header_value(text: &str, key: &str) -> Option<String> {
    let text = text.replace("\r\n", "\n");
    let header = text.strip_prefix("---\n")?.split("\n---").next()?;
    header.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(':').map(|value| value.trim().trim_matches('"').to_string()))
}

fn crabsims(skills: &[(&str, &str)]) -> Vec<Skill> {
    skills
        .iter()
        .map(|(name, text)| Skill {
            name: name.to_string(),
            description: header_value(text, "description").unwrap_or_default(),
            origin: SkillOrigin::Crabsim,
            folder: None,
            text: text.replace("\r\n", "\n"),
        })
        .collect()
}

/// crabsim's own skills, on by default.
pub fn crabsims_skills() -> Vec<Skill> {
    crabsims(&SKILLS)
}

/// crabsim's example skills, off.
pub fn example_skills() -> Vec<Skill> {
    crabsims(&EXAMPLES)
}

/// The skills an agent on the models folder `models` can have, by name: crabsim's, the user's in
/// their crabsim folder `home`, and the models folder's, each replacing one of the same name.
pub fn skills(models: impl Into<TreeFolder>, home: &Path) -> Vec<Skill> {
    let mut skills = crabsims_skills();
    for (folder, origin) in [(home.into(), SkillOrigin::User), (models.into(), SkillOrigin::Folder)] {
        let users = folder.folder(AGENT_FOLDER).folder(SKILLS_FOLDER);
        let mut found: Vec<Skill> = users
            .folders()
            .into_iter()
            .filter_map(|called| {
                let folder = users.folder(&called);
                let text = folder.read_text(SKILL_FILE).ok()?.replace("\r\n", "\n");
                let name = header_value(&text, "name").filter(|name| !name.is_empty()).unwrap_or(called);
                Some(Skill { name, description: header_value(&text, "description").unwrap_or_default(), origin, folder: Some(folder), text })
            })
            .collect();
        found.sort_by(|one, other| one.name.cmp(&other.name));
        for skill in found {
            skills.retain(|kept| kept.name != skill.name);
            skills.push(skill);
        }
    }
    skills.sort_by(|one, other| one.name.cmp(&other.name));
    skills
}

/// What installing skills into a harness's folder did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    /// The folder they went into.
    pub folder: PathBuf,
    /// The skills copied, by name.
    pub copied: Vec<String>,
    /// Skills left alone, since the user's own folder of that name is there.
    pub kept: Vec<String>,
    /// crabsim's earlier copies taken away, no longer among the skills.
    pub removed: Vec<String>,
}

/// Copies `skills` into a harness's skill folder `into`, such as the models folder's
/// `.claude/skills`, each a folder of its name marked as crabsim's copy, replacing only crabsim's
/// own earlier copies and taking away those no longer among them.
pub fn install_skills(skills: &[Skill], into: &Path) -> std::io::Result<Installed> {
    std::fs::create_dir_all(into)?;
    let mut installed = Installed { folder: into.to_path_buf(), ..Installed::default() };
    if let Ok(entries) = std::fs::read_dir(into) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if entry.path().join(COPY_MARK).is_file() && !skills.iter().any(|skill| skill.name == name) {
                std::fs::remove_dir_all(entry.path())?;
                installed.removed.push(name);
            }
        }
    }
    for skill in skills {
        let folder = into.join(&skill.name);
        if folder.exists() && !folder.join(COPY_MARK).is_file() {
            installed.kept.push(skill.name.clone());
            continue;
        }
        if folder.exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        match &skill.folder {
            Some(source) => write_into(&folder, &contents_of(source)?)?,
            None => {
                std::fs::create_dir_all(&folder)?;
                std::fs::write(folder.join(SKILL_FILE), &skill.text)?;
            }
        }
        std::fs::write(
            folder.join(COPY_MARK),
            "crabsim copied this skill here and replaces or removes this folder whenever it installs skills again. To change it, copy it into agent/skills/ under the models folder or your crabsim folder, and change it there.\n",
        )?;
        installed.copied.push(skill.name.clone());
    }
    installed.removed.sort();
    Ok(installed)
}

/// A path as people write it, without the `\\?\` canonicalising puts before it on Windows.
pub(crate) fn plain(path: &Path) -> String {
    let shown = path.display().to_string();
    if let Some(on_server) = shown.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{on_server}");
    }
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

    /// Every name a default names that looks like one of crabsim's, `snake_case`, is an operation,
    /// a field of one, a figure or a model file's key, and each skill stays within its budget.
    #[test]
    fn crabsims_defaults_name_only_what_exists_and_stay_small() {
        let mut known: String = crate::Catalogue::all_operations()
            .iter()
            .map(|operation| format!(" {} {} {} ", operation.name, operation.agent_input_schema, operation.output_schema))
            .collect();
        known += &serde_json::to_string(&crabsim_model::schema::schema()).unwrap();
        known += &crabsim::figures::Figure::ALL.iter().map(|figure| format!(" {} ", figure.name())).collect::<String>();
        let mut texts = vec![("first message".to_string(), first_message())];
        for skill in crabsims_skills().into_iter().chain(example_skills()) {
            assert!(skill.text.len() <= SKILL_LIMIT, "{} is {} bytes", skill.name, skill.text.len());
            assert!(!skill.description.is_empty(), "{} says when to use it", skill.name);
            assert_eq!(header_value(&skill.text, "name").as_deref(), Some(skill.name.as_str()));
            texts.push((skill.name.clone(), skill.text.clone()));
        }
        for (name, text) in texts {
            let words = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
            for word in words.filter(|word| word.contains('_') && word.starts_with(|c: char| c.is_ascii_lowercase())) {
                assert!(known.contains(&format!("\"{word}\"")) || known.contains(&format!(" {word} ")), "{name} names `{word}`, which crabsim doesn't have");
            }
        }
    }

    #[test]
    fn the_users_skills_replace_crabsims_and_are_copied_as_crabsims_copies() {
        let root = std::env::temp_dir().join(format!("crabsim-skills-{}", std::process::id()));
        let (models, home) = (root.join("models"), root.join("home"));
        let users = |folder: &Path, name: &str, said: &str| {
            let skill = folder.join(AGENT_FOLDER).join(SKILLS_FOLDER).join(name);
            std::fs::create_dir_all(&skill).unwrap();
            std::fs::write(skill.join(SKILL_FILE), format!("---\nname: {name}\ndescription: {said}\n---\n\n{said}\n")).unwrap();
        };
        let names = |skills: &[Skill]| skills.iter().map(|skill| (skill.name.clone(), skill.origin)).collect::<Vec<_>>();
        assert_eq!(names(&skills(&models, &home)), [("agree-and-check".to_string(), SkillOrigin::Crabsim), ("scripted-models".to_string(), SkillOrigin::Crabsim)]);
        users(&home, "agree-and-check", "Mine.");
        users(&home, "layout", "Lay it out.");
        users(&models, "layout", "This line's.");
        let found = skills(&models, &home);
        assert_eq!(
            names(&found),
            [("agree-and-check".to_string(), SkillOrigin::User), ("layout".to_string(), SkillOrigin::Folder), ("scripted-models".to_string(), SkillOrigin::Crabsim)]
        );
        assert_eq!(found[1].description, "This line's.");

        let into = models.join(HARNESS_SKILL_FOLDERS[0]);
        std::fs::create_dir_all(into.join("scripted-models")).unwrap();
        std::fs::write(into.join("scripted-models").join(SKILL_FILE), "the user's own").unwrap();
        let installed = install_skills(&found, &into).unwrap();
        assert_eq!(installed.copied, ["agree-and-check", "layout"]);
        assert_eq!(installed.kept, ["scripted-models"], "the user's own folder stays");
        assert_eq!(std::fs::read_to_string(into.join("scripted-models").join(SKILL_FILE)).unwrap(), "the user's own");
        assert!(std::fs::read_to_string(into.join("layout").join(SKILL_FILE)).unwrap().contains("This line's.") && into.join("layout").join(COPY_MARK).is_file());
        let installed = install_skills(&found[..1], &into).unwrap();
        assert_eq!(installed.removed, ["layout"], "crabsim's copy no longer among them goes");
        assert!(into.join("scripted-models").is_dir());
        std::fs::remove_dir_all(&root).unwrap();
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
