//! What the library dialogs show and ask (ADR 0040, spec issue 339, F4): the libraries installed
//! and what a model could do with each version, where versions of a library meet, and the clashes
//! of an import, each with its choices worded for the user. Plain Rust with no egui types, so it
//! is tested without a window; `window.rs` draws the dialogs and `Workspace` does what they ask.

use crate::libraries::shown_library;
use crabsim_catalogue::{Catalogue, BUILT_IN_LIBRARY};
use crabsim_model::{is_library_name, ClashAnswer, ClashChoice, MeetingChoice, VersionsMeeting, VERSION_MARK};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// A library installed in crabsim or copied into the models folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    pub library: String,
    pub description: String,
    /// Its versions, latest first.
    pub versions: Vec<u32>,
    /// The version the open model names, if it does.
    pub used: Option<u32>,
}

/// What the open model can do with an installed version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Use the library, which it doesn't yet.
    Add,
    /// Move to this later version, from the one it uses.
    Upgrade(u32),
    /// Nothing: it uses this version.
    InUse,
    /// Nothing: it uses a later version, and a model only moves forward.
    Older(u32),
}

impl Installed {
    pub fn offer(&self, version: u32) -> Offer {
        match self.used {
            None => Offer::Add,
            Some(used) if version > used => Offer::Upgrade(used),
            Some(used) if version == used => Offer::InUse,
            Some(used) => Offer::Older(used),
        }
    }
}

/// The installed libraries as `list_libraries` gives them, `used` telling the version the open
/// model names.
pub fn installed(value: &Value, used: impl Fn(&str) -> Option<u32>) -> Vec<Installed> {
    value["libraries"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|listed| {
            let library = listed["library"].as_str().unwrap_or_default().to_string();
            let versions = listed["versions"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|version| version as u32).rev().collect();
            Installed { used: used(&library), description: listed["description"].as_str().unwrap_or_default().to_string(), versions, library }
        })
        .collect()
}

/// Publishing a module of the model's own code as a library's version, as its dialog asks for the
/// library's name.
#[derive(Debug, Clone, PartialEq)]
pub struct ModulePublishing {
    /// The module, in the model's own code.
    pub module: String,
    /// The library's name as typed, the module's own to begin with.
    pub name: String,
    /// The newest version of each library installed.
    pub newest: BTreeMap<String, u32>,
    /// The newest version of each library that a request waiting for an answer would publish.
    pub proposed: BTreeMap<String, u32>,
    /// Why it wasn't published under a name, with that name.
    pub refused: Option<(String, String)>,
}

impl ModulePublishing {
    pub fn library(&self) -> &str {
        self.name.trim()
    }

    /// The version it becomes, or why the library can't be called that. It is the one the
    /// catalogue gives it: after those installed and those waiting requests propose.
    pub fn version(&self) -> Result<u32, String> {
        let library = self.library();
        if library == BUILT_IN_LIBRARY {
            return Err(format!("{BUILT_IN_LIBRARY} is the name of the built-in classes."));
        }
        if !is_library_name(library) {
            return Err("A library's name is lowercase letters, digits and _, starting with a letter.".to_string());
        }
        let newest = |of: &BTreeMap<String, u32>| of.get(library).copied().unwrap_or(0);
        Ok(newest(&self.newest).max(newest(&self.proposed)) + 1)
    }

    /// What publishing it under this name makes, once the name is one.
    pub fn becomes(&self) -> Option<String> {
        let (library, version) = (self.library(), self.version().ok()?);
        Some(match self.newest.get(library) {
            None => format!("Makes a new library, {library} v{version}, with this code in it."),
            Some(newest) => format!("{library} is installed already, so this makes its v{version}: the classes of v{newest}, with this code in place of v{newest}'s."),
        })
    }
}

/// What to say of the version an accepted request published, from `answer_request`'s answer.
pub fn published_words(answered: &Value) -> Option<String> {
    let published = &answered["published"];
    let (library, version) = (published["library"].as_str()?, published["version"].as_u64()?);
    let shared = published["folder"].as_str().map_or_else(String::new, |folder| format!(" and lies in {folder}"));
    let where_to = match published["was"].as_str() {
        Some(was) => format!(", and this model uses it in place of {was}"),
        None if published["from_draft"] == true => ", and this model uses it".to_string(),
        None => ". Add library\u{2026} puts it in a model".to_string(),
    };
    let unbuilt = if published["built"] == false { ". Its code isn't built yet, as Rust isn't installed" } else { "" };
    let builders: Vec<&str> = published["still_brought_by"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let brought = match (builders.as_slice(), published["was"].as_str()) {
        ([], _) | (_, None) => String::new(),
        (some, Some(was)) => format!(". {} still build{} on {was}, so what comes from there isn't of the classes of {library}", some.join(" and "), if some.len() == 1 { "s" } else { "" }),
    };
    Some(format!("{library} v{version} is published{shared}{where_to}{unbuilt}{brought}"))
}

/// Installs the libraries of a `.crablib` or a folder into crabsim, `clashes` answering for each
/// version installed already with other files. With one unanswered nothing is imported.
pub fn import(catalogue: &Catalogue, file: &str, clashes: &[ClashChoice]) -> Result<ImportOutcome, String> {
    let imported = catalogue.call("import_library", json!({ "file": file.trim(), "clashes": clashes })).map_err(|error| error.message)?;
    Ok(ImportOutcome::from_json(&imported))
}

/// Writes an installed version, with every version it builds on, as one `.crablib`, saying so.
pub fn export(catalogue: &Catalogue, library: &str, version: u32, file: &str) -> Result<String, String> {
    let written = catalogue.call("export_library", json!({ "library": library, "version": version, "file": file.trim() })).map_err(|error| error.message)?;
    let with: Vec<String> = written["libraries"].as_array().into_iter().flatten().skip(1).map(|item| format!("{} v{}", item["library"].as_str().unwrap_or_default(), item["version"])).collect();
    let with = if with.is_empty() { String::new() } else { format!(", with {}", with.join(", ")) };
    Ok(format!("{library} v{version} is written to {}{with}.", written["file"].as_str().unwrap_or_default()))
}

/// One choice of a question, with what choosing it does.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice<T> {
    pub value: T,
    pub label: String,
    pub means: String,
}

/// Versions of one library meeting in a model, and what the user chose.
#[derive(Debug, Clone, PartialEq)]
pub struct Meeting {
    pub library: String,
    /// Each version with who uses it, such as "this model" or "robots".
    pub versions: Vec<(u32, String)>,
    /// The version that keeps the library's own name when all are kept.
    pub main: u32,
    /// The version of this library asked for, when it is the one being added or upgraded: using
    /// an earlier one for everything would undo what was asked, so it isn't offered.
    pub asked: Option<u32>,
    pub chosen: Option<MeetingChoice>,
}

fn listed(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

impl Meeting {
    /// The meetings the model crate found once the model uses `asked`, a library and its version,
    /// each answered as `chosen` has it.
    pub fn of(meetings: &[VersionsMeeting], asked: (&str, u32), chosen: &BTreeMap<String, MeetingChoice>) -> Vec<Meeting> {
        let meeting = |meeting: &VersionsMeeting| {
            // The one that keeps the name when all are kept first, most often the model's own.
            let main = meeting.main_version();
            let mut met: Vec<_> = meeting.versions.iter().collect();
            met.sort_by_key(|version| version.version != main);
            Meeting {
                library: meeting.library.clone(),
                versions: met
                    .into_iter()
                    .map(|version| {
                        let users: Vec<String> = version.used_by.iter().map(|(user, _)| user.as_deref().map_or_else(|| "this model".to_string(), |user| shown_library(user, None))).collect();
                        (version.version, listed(&users))
                    })
                    .collect(),
                main,
                asked: (meeting.library == asked.0).then_some(asked.1),
                chosen: chosen.get(&meeting.library).copied(),
            }
        };
        meetings.iter().map(meeting).collect()
    }

    /// What meets, such as "Two versions of conveyors meet: this model uses v4, robots uses v3."
    pub fn words(&self) -> String {
        let users: Vec<String> = self.versions.iter().map(|(version, users)| format!("{users} use{} v{version}", if users.contains(" and ") { "" } else { "s" })).collect();
        let count = if self.versions.len() == 2 { "Two".to_string() } else { self.versions.len().to_string() };
        format!("{count} versions of {} meet: {}.", self.library, users.join(", "))
    }

    /// Keep every version, or use one of them for all.
    pub fn choices(&self) -> Vec<Choice<MeetingChoice>> {
        let library = &self.library;
        let kept: Vec<String> = self.versions.iter().filter(|(version, _)| *version != self.main).map(|(version, _)| format!("{library}{VERSION_MARK}{version}/\u{2026}")).collect();
        let keep = Choice {
            value: MeetingChoice::KeepAll,
            label: if self.versions.len() > 2 { "Keep them all".to_string() } else { "Keep both".to_string() },
            means: format!("Each stays a set of classes of its own: v{} as {library}/\u{2026} and {} as {}, and crabsim warns where objects of both meet.", self.main, if kept.len() > 1 { "the others" } else { "the other" }, listed(&kept)),
        };
        let offered = self.versions.iter().filter(|(version, _)| self.asked.is_none_or(|asked| asked == *version));
        let one = offered.map(|(version, _)| {
            let others: Vec<String> = self.versions.iter().filter(|(other, _)| other != version).map(|(other, users)| format!("{users} in place of v{other}")).collect();
            Choice { value: MeetingChoice::Use(*version), label: format!("Use v{version}"), means: format!("v{version} serves everything, also {}. Results may change.", listed(&others)) }
        });
        std::iter::once(keep).chain(one).collect()
    }
}

/// The answers of `meetings`, as `use_library` takes them, once every one is chosen.
pub fn meetings_answered(meetings: &[Meeting]) -> Option<BTreeMap<String, MeetingChoice>> {
    meetings.iter().map(|meeting| Some((meeting.library.clone(), meeting.chosen?))).collect()
}

/// A library version an import brings that is installed already with other files.
#[derive(Debug, Clone, PartialEq)]
pub struct Clash {
    pub library: String,
    pub version: u32,
    pub chosen: Option<ClashAnswer>,
}

impl Clash {
    pub fn words(&self) -> String {
        format!("{} v{} is installed already, with other files.", self.library, self.version)
    }

    pub fn choices(&self) -> Vec<Choice<ClashAnswer>> {
        let Clash { library, version, .. } = self;
        let choice = |value, label: &str, means: String| Choice { value, label: label.to_string(), means };
        vec![
            choice(ClashAnswer::KeepBoth, "Keep both", format!("The imported one is installed as the next free version of {library}, and what comes with it uses that.")),
            choice(ClashAnswer::Replace, "Replace", format!("The imported one takes the place of the installed v{version}. Models keep the copies they use.")),
            choice(ClashAnswer::UseExisting, "Use the installed one", format!("The imported v{version} is left out, and what comes with it uses the installed one.")),
        ]
    }

    /// The clashes of a request's `import_library`, each with the agent's choice.
    fn of_request(import: &Value) -> Vec<Clash> {
        let clash = |clash: &Value| {
            let chosen: ClashChoice = serde_json::from_value(clash.clone()).ok()?;
            Some(Clash { library: chosen.library, version: chosen.version, chosen: Some(chosen.choice) })
        };
        import["clashes"].as_array().into_iter().flatten().filter_map(clash).collect()
    }
}

/// The answers of `clashes`, as `import_library` takes them, once every one is chosen.
pub fn clashes_answered(clashes: &[Clash]) -> Option<Vec<ClashChoice>> {
    clashes.iter().map(|clash| Some(ClashChoice { library: clash.library.clone(), version: clash.version, choice: clash.chosen? })).collect()
}

/// What an import did, or which clashes it waits for.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportOutcome {
    /// What was installed, in a sentence, and crabsim's warnings.
    Imported(String),
    Clashes(Vec<Clash>),
}

impl ImportOutcome {
    /// From `import_library`'s output.
    pub fn from_json(value: &Value) -> ImportOutcome {
        let brought: Vec<(&str, u64, &str, Option<u64>)> = value["libraries"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| (item["library"].as_str().unwrap_or_default(), item["version"].as_u64().unwrap_or_default(), item["outcome"].as_str().unwrap_or_default(), item["installed_as"].as_u64()))
            .collect();
        if value["imported"] != true {
            return ImportOutcome::Clashes(
                brought.iter().filter(|(_, _, outcome, _)| *outcome == "clash").map(|(library, version, ..)| Clash { library: library.to_string(), version: *version as u32, chosen: None }).collect(),
            );
        }
        let said: Vec<String> = brought
            .iter()
            .map(|(library, version, outcome, installed_as)| match (*outcome, installed_as) {
                (_, Some(at)) => format!("{library} v{version} is installed as v{at}"),
                ("same", _) => format!("{library} v{version} was installed already"),
                ("used_existing", _) => format!("{library} v{version} stays as installed"),
                ("replaced", _) => format!("{library} v{version} is replaced"),
                _ => format!("{library} v{version} is installed"),
            })
            .collect();
        let warnings: String = value["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|warning| format!(" {warning}")).collect();
        ImportOutcome::Imported(format!("{}.{warnings}", listed(&said)))
    }
}

/// The choices a waiting request about a library carries, which the user may change before
/// accepting it.
#[derive(Debug, Clone, PartialEq)]
pub enum RequestChoices {
    /// Using this library at this version: where versions of a library meet then.
    Meetings(Vec<Meeting>),
    Clashes(Vec<Clash>),
}

/// The choices accepting a request goes with, where the user changed them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AcceptedWith {
    pub versions: Option<BTreeMap<String, MeetingChoice>>,
    pub clashes: Option<Vec<ClashChoice>>,
    /// The name of a new library of the user's own that the draft is published as instead.
    pub publish_as: Option<String>,
}

impl RequestChoices {
    /// Those of a request as `get_status` gives it: `meetings` finds where versions of a library
    /// would meet once the model uses it. None for a request with nothing to choose.
    pub fn of(request: &Value, meetings: impl Fn(&str, u32) -> Vec<VersionsMeeting>) -> Option<RequestChoices> {
        let using = &request["use_library"];
        if let (Some(library), Some(version)) = (using["library"].as_str(), using["version"].as_u64()) {
            let proposed: BTreeMap<String, MeetingChoice> = using["versions"].as_object().into_iter().flatten().filter_map(|(library, choice)| Some((library.clone(), MeetingChoice::from_value(choice)?))).collect();
            let version = version as u32;
            let found = Meeting::of(&meetings(library, version), (library, version), &proposed);
            return (!found.is_empty()).then_some(RequestChoices::Meetings(found));
        }
        let clashes = Clash::of_request(&request["import_library"]);
        (!clashes.is_empty()).then_some(RequestChoices::Clashes(clashes))
    }

    /// What accepting goes with: nothing where the choices are as `proposed`, and none while one
    /// isn't chosen.
    pub fn accepted_over(&self, proposed: &RequestChoices) -> Option<AcceptedWith> {
        let mut with = AcceptedWith::default();
        match self {
            RequestChoices::Meetings(meetings) => with.versions = Some(meetings_answered(meetings)?),
            RequestChoices::Clashes(clashes) => with.clashes = Some(clashes_answered(clashes)?),
        }
        Some(if self == proposed { AcceptedWith::default() } else { with })
    }

    /// Whether it asks the same as `other`, whatever is chosen, so what the user chose on one
    /// stands for the other.
    pub fn asks_as(&self, other: &RequestChoices) -> bool {
        match (self, other) {
            (RequestChoices::Meetings(ours), RequestChoices::Meetings(theirs)) => {
                ours.iter().map(|meeting| (&meeting.library, &meeting.versions)).eq(theirs.iter().map(|meeting| (&meeting.library, &meeting.versions)))
            }
            (RequestChoices::Clashes(ours), RequestChoices::Clashes(theirs)) => ours.iter().map(|clash| (&clash.library, clash.version)).eq(theirs.iter().map(|clash| (&clash.library, clash.version))),
            _ => false,
        }
    }
}
