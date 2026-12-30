//! Models using libraries (ADR 0040, spec issue 339, PR M3): finding each pinned version and the
//! versions it builds on, refusing a cycle, linking their classes into the model under the
//! library's name, `robots/Welding/Robot cell`, so a run, the checks and every analysis treat them
//! as the model's own while the file never holds them; upgrading by the moves each version
//! recorded; and copying a library class into the model. Where two versions of a library meet
//! (PR M4), the model's `libraries` entries say which to use or keep both, a kept version's
//! classes named `conveyors@3/Pallet` and its code module `conveyors@3`; until they say, the
//! meeting is a problem with its choices as data.
//!
//! Where the library versions are is the caller's (`LibraryPlaces`), in a folder on the disk or
//! elsewhere (`TreeFolder`, ADR 0049): the catalogue gives the project's copies first and
//! crabsim's home after them. A version found nowhere but as
//! phase 4's code library, `code/lib/<name>/v<N>.wasm`, is read as a library holding only code.

use crate::library::{library_id, load_library, versions_in, Library, Move, LIBRARY_FILE};
use crate::shapes::Shapes;
use crate::{escape, Model, Problem, TreeFolder, PATH_SEPARATOR, VERSION_MARK};
use std::path::{Path, PathBuf};

/// The project's folder holding a copy of each library version a model uses (#339,
/// question 2): `libraries/robots/v2/library.json`, beside `code/`, so a folder zipped or kept in
/// git carries them.
pub const LIBRARIES_FOLDER: &str = "libraries";

/// Where a library version is looked for, in this order: the project's copies, then each installed
/// root, such as crabsim's home, then phase 4's code libraries in the project.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryPlaces {
    /// The project the model is in, such as a models folder.
    pub project: TreeFolder,
    /// Folders of installed libraries after the project's own, each holding
    /// `<name>/v<N>/library.json`.
    pub installed: Vec<TreeFolder>,
    /// The drafts of libraries the model being read uses, by library name, each a folder holding
    /// a `library.json` of the version it started from (ADR 0040): read in place of that version,
    /// before any other place.
    pub drafts: Vec<(String, TreeFolder)>,
}

/// The libraries the model file `text` names in `libraries`, each with the version it uses, without
/// reading the rest of it: for whoever asks many files. None for a text that names none that way.
pub fn libraries_named(text: &str) -> Vec<(String, u32)> {
    #[derive(serde::Deserialize)]
    struct Named {
        #[serde(default)]
        libraries: serde_json::Map<String, serde_json::Value>,
    }
    let Ok(named) = serde_json::from_str::<Named>(text) else { return Vec::new() };
    let version = |entry: &serde_json::Value| u32::try_from(entry.as_u64().or_else(|| entry.get("version")?.as_u64())?).ok();
    named.libraries.iter().filter_map(|(library, entry)| Some((library.clone(), version(entry)?))).collect()
}

impl LibraryPlaces {
    /// Looking in the project alone.
    pub fn new(project: impl Into<TreeFolder>) -> LibraryPlaces {
        LibraryPlaces { project: project.into(), installed: Vec::new(), drafts: Vec::new() }
    }

    /// Also reading library `name` from its draft in `folder`, in place of the version the
    /// draft's `library.json` names, wherever the model or a library it uses asks for that
    /// version. A draft that isn't there, or names another library, is passed over.
    pub fn and_draft(mut self, name: impl Into<String>, folder: impl Into<TreeFolder>) -> LibraryPlaces {
        self.drafts.push((name.into(), folder.into()));
        self
    }

    /// The draft folder `read` takes for `name` at `version`, if any: one with a `library.json`
    /// that doesn't plainly name another version, taken even with problems, so `read` reports
    /// them rather than passing over the draft. A missing or mistyped version, or a file that
    /// isn't JSON, is such a problem.
    pub fn draft(&self, name: &str, version: u32) -> Option<&TreeFolder> {
        self.drafts.iter().filter(|(library, _)| library == name).map(|(_, folder)| folder).find(|folder| {
            let Ok(text) = folder.read_text(LIBRARY_FILE) else { return false };
            let said = serde_json::from_str::<serde_json::Value>(&text).ok().and_then(|file| file.get("version").and_then(serde_json::Value::as_u64));
            said.is_none_or(|said| said == u64::from(version))
        })
    }

    /// Also looking in `root` after the places before it.
    pub fn and_installed(mut self, root: impl Into<TreeFolder>) -> LibraryPlaces {
        self.installed.push(root.into());
        self
    }

    /// A version's folder under a root holding libraries: `<root>/<name>/v<N>`.
    pub fn version_folder(root: &Path, name: &str, version: u32) -> PathBuf {
        root.join(name).join(format!("v{version}"))
    }

    /// The folder holding a version's `library.json`, the project's copy first.
    pub fn find(&self, name: &str, version: u32) -> Option<TreeFolder> {
        let whole = |versions: &TreeFolder| Some(versions.folder(&format!("v{version}"))).filter(|folder| folder.has_file(LIBRARY_FILE));
        whole(&self.copies(name)).or_else(|| self.installed_as(name).iter().find_map(whole))
    }

    /// The project's copies of library `name`, each `v<N>/library.json` in it.
    pub fn copies(&self, name: &str) -> TreeFolder {
        self.project.folder(&format!("{LIBRARIES_FOLDER}/{name}"))
    }

    /// The folders of `name`'s installed versions, in order, but those of another library than the
    /// project's of that name, told apart by their ids (ADR 0049): it is never taken for it.
    pub fn installed_as(&self, name: &str) -> Vec<TreeFolder> {
        self.installed_apart(name).0
    }

    /// Where another library than the project's is installed under its name, `name`.
    pub fn another_installed(&self, name: &str) -> Option<TreeFolder> {
        self.installed_apart(name).1.into_iter().next()
    }

    fn installed_apart(&self, name: &str) -> (Vec<TreeFolder>, Vec<TreeFolder>) {
        let there: Vec<TreeFolder> = self.installed.iter().map(|root| root.folder(name)).filter(|versions| !versions_in(versions).is_empty()).collect();
        let ours = if there.is_empty() { None } else { library_id(&self.copies(name), name) };
        // One whose id nobody can tell counts as the same, as before there were ids.
        there.into_iter().partition(|versions| ours.is_none() || library_id(versions, name).is_none_or(|id| Some(id) == ours))
    }

    /// Reads a version: its `library.json`, or else phase 4's code library of that name and
    /// version, read as a library holding only its code module.
    fn read(&self, name: &str, version: u32) -> Result<(Library, TreeFolder), String> {
        let draft = self.draft(name, version).cloned();
        if let Some(folder) = draft.clone().or_else(|| self.find(name, version)) {
            // A draft's problems name the draft, not the version it started from.
            let what = match &draft {
                Some(folder) => {
                    let place = folder.place();
                    format!("the model's draft of library `{name}` ({})", place.strip_prefix(self.project.place()).unwrap_or(&place).display())
                }
                None => format!("library `{name}` version {version}"),
            };
            let text = folder.read_text(LIBRARY_FILE).map_err(|error| format!("{what} can't be read: {error}"))?;
            let library = load_library(&text).map_err(|problems| {
                let first: Vec<String> = problems.iter().take(3).map(|problem| format!("{} at {}", problem.message, if problem.pointer.is_empty() { "/" } else { &problem.pointer })).collect();
                let more = if problems.len() > 3 { format!(" and {} more", problems.len() - 3) } else { String::new() };
                format!("{what} has problems in its {LIBRARY_FILE}: {}{more}", first.join("; "))
            })?;
            if (library.name.as_str(), library.version) != (name, version) {
                return Err(format!("the {LIBRARY_FILE} in {} is library `{}` version {}, not `{name}` version {version}", folder.place().display(), library.name, library.version));
            }
            return Ok((library, folder));
        }
        let phase_4 = self.project.folder(&crate::library_folder(name));
        if phase_4.has_file(&format!("v{version}.wasm")) || phase_4.has_folder(&format!("v{version}")) {
            let library = Library { name: name.to_string(), version, code: vec![name.to_string()], ..Library::default() };
            return Ok((library, phase_4));
        }
        let another = self.another_installed(name).map_or_else(String::new, |other| format!(". Another library called `{name}`, in {}, is never taken for it", other.place().display()));
        Err(format!("library `{name}` version {version} isn't installed: crabsim looked in {}{another}", self.looked_in()))
    }

    fn looked_in(&self) -> String {
        let phase_4 = self.project.folder(&format!("{}/{}", crate::CODE_FOLDER, crate::LIBRARIES));
        let places = std::iter::once(&self.project.folder(LIBRARIES_FOLDER)).chain(&self.installed).chain([&phase_4]).map(|root| root.place().display().to_string()).collect::<Vec<_>>();
        places.join(", ")
    }
}

/// A library version a model uses, as loaded with it.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkedLibrary {
    /// The library as its file holds it, its classes named by their paths in it.
    pub library: Library,
    /// The folder its version was read from, holding its code module.
    pub files: TreeFolder,
    /// Where that folder is (`TreeFolder::place`), for a front-end working on a models folder.
    pub folder: PathBuf,
    /// Who uses it: `None` for the model naming it in `libraries`, otherwise the library that
    /// builds on it, the first found, by its name in the model.
    pub needed_by: Option<String>,
    /// Its name in the model, which its classes' paths and its code module's calls start with:
    /// the library's name, or for a kept version the name with its version, `conveyors@3`.
    pub name_in_model: String,
    /// The libraries it builds on, each by its name and its name in the model, which differ where
    /// it uses a kept version. One whose versions meet unanswered is left out.
    pub builds_on: Vec<(String, String)>,
}

impl LinkedLibrary {
    /// The libraries it builds on among `linked`, each with the names its classes may give it: the
    /// library's and the one in the model.
    pub(crate) fn building_on<'a>(&'a self, linked: &'a [LinkedLibrary]) -> impl Iterator<Item = (Vec<&'a str>, &'a LinkedLibrary)> {
        self.builds_on.iter().filter_map(|(name, in_model)| {
            let mut names = vec![name.as_str(), in_model.as_str()];
            names.dedup();
            Some((names, linked.iter().find(|linked| linked.name_in_model == *in_model)?))
        })
    }
}

/// A kept version's name in a model (ADR 0040, spec issue 339, question 1): `conveyors@3`.
pub fn kept_name(library: &str, version: u32) -> String {
    format!("{library}{VERSION_MARK}{version}")
}

/// A library's name without a kept version's mark: `conveyors` for `conveyors@3`.
pub(crate) fn plain_name(name_in_model: &str) -> &str {
    name_in_model.split_once(VERSION_MARK).map_or(name_in_model, |(name, _)| name)
}

/// What a model chose where two versions of a library meet (ADR 0040, spec issue 339, PR M4), as
/// its `libraries` entries hold it: `{"conveyors": {"version": 4, "kept": [3]}}` and
/// `{"robots": {"version": 2, "uses": {"conveyors": 4}}}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VersionChoices {
    /// Each library with the versions kept beside the one the model uses, in the file's order.
    /// A kept version's classes are `<library>@<version>/<path>`, its code module
    /// `<library>@<version>`.
    pub kept: Vec<(String, Vec<u32>)>,
    /// Each library the model names with the versions it, and every library it brings, uses in
    /// place of those they pin.
    pub uses: Vec<(String, Vec<(String, u32)>)>,
}

impl VersionChoices {
    fn kept_of(&self, library: &str) -> &[u32] {
        self.kept.iter().find(|(name, _)| name == library).map_or(&[], |(_, kept)| kept)
    }

    fn uses_of(&self, entry: &str) -> &[(String, u32)] {
        self.uses.iter().find(|(name, _)| name == entry).map_or(&[], |(_, uses)| uses)
    }
}

/// Two or more versions of a library meeting in a model with nothing saying which to use
/// (ADR 0040): found when loading, using, upgrading or importing, given with its choices, to keep
/// them all or use one of them.
#[derive(Debug, Clone, PartialEq)]
pub struct VersionsMeeting {
    /// The library whose versions meet.
    pub library: String,
    /// Each version that meets and who uses it, lowest first.
    pub versions: Vec<MeetingVersion>,
}

/// A version of a library where versions meet, and who uses it.
#[derive(Debug, Clone, PartialEq)]
pub struct MeetingVersion {
    pub version: u32,
    /// Each user: `None` for the model itself, otherwise the library that builds on it, by its
    /// name in the model, with the model's `libraries` entry that brings it.
    pub used_by: Vec<(Option<String>, String)>,
}

/// What to do where versions of a library meet. Written as a request's file and output write it:
/// the version to use, or `"keep"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingChoice {
    /// Keep every version that meets, each a separate set of classes: the one the model names
    /// keeps its name, or the latest if it names none, and the others are kept versions.
    KeepAll,
    /// Use this version everywhere the library is used.
    Use(u32),
}

/// The word a choice to keep every version is written as.
pub const KEEP_ALL: &str = "keep";

impl MeetingChoice {
    /// A choice as written: a whole number from 1, or `"keep"`.
    pub fn from_value(value: &serde_json::Value) -> Option<MeetingChoice> {
        match value {
            serde_json::Value::String(word) if word == KEEP_ALL => Some(MeetingChoice::KeepAll),
            value => value.as_u64().filter(|version| (1..=u64::from(u32::MAX)).contains(version)).map(|version| MeetingChoice::Use(version as u32)),
        }
    }
}

impl serde::Serialize for MeetingChoice {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            MeetingChoice::KeepAll => serializer.serialize_str(KEEP_ALL),
            MeetingChoice::Use(version) => serializer.serialize_u32(*version),
        }
    }
}

impl<'de> serde::Deserialize<'de> for MeetingChoice {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        MeetingChoice::from_value(&value).ok_or_else(|| serde::de::Error::custom(format!("a version to use, a whole number from 1, or \"{KEEP_ALL}\", not {value}")))
    }
}

impl schemars::JsonSchema for MeetingChoice {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "MeetingChoice".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "anyOf": [{ "type": "integer", "minimum": 1 }, { "const": KEEP_ALL }] })
    }
}

/// An answer to where a library's versions meet.
#[derive(Debug, Clone, PartialEq)]
pub struct MeetingAnswer {
    pub library: String,
    pub choice: MeetingChoice,
}

/// Why using, upgrading or answering for a library was refused, the model unchanged.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryRefused {
    /// Something can't be done, saying why.
    Problem(String),
    /// Versions of libraries meet with no answer given: answer each with its choices.
    Meetings(Vec<VersionsMeeting>),
}

impl std::fmt::Display for LibraryRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LibraryRefused::Problem(message) => write!(f, "{message}"),
            LibraryRefused::Meetings(meetings) => write!(f, "{}", meetings.iter().map(VersionsMeeting::message).collect::<Vec<_>>().join("; ")),
        }
    }
}

impl VersionsMeeting {
    /// The version kept by its own name when all are kept: the model's, or the latest.
    pub fn main_version(&self) -> u32 {
        self.versions
            .iter()
            .find(|version| version.used_by.iter().any(|(user, _)| user.is_none()))
            .or(self.versions.last())
            .map_or(1, |version| version.version)
    }

    /// The meeting in words, with how the file writes each choice.
    pub fn message(&self) -> String {
        let library = &self.library;
        let who = |version: &MeetingVersion| {
            let users: Vec<String> = version.used_by.iter().map(|(user, _)| user.as_ref().map_or("the model".to_string(), |user| format!("library `{user}`"))).collect();
            format!("{} uses version {}", users.join(" and "), version.version)
        };
        let main = self.main_version();
        let kept: Vec<String> = self.versions.iter().map(|version| version.version).filter(|version| *version != main).map(|version| version.to_string()).collect();
        let other = self.versions.iter().find(|version| version.version != main).and_then(|version| version.used_by.iter().find(|(user, _)| user.is_some())).map(|(_, entry)| entry.clone());
        let use_one = match other {
            Some(entry) => format!("or use one, such as `\"{entry}\": {{\"version\": <its version>, \"uses\": {{\"{library}\": {main}}}}}`"),
            None => "or use one".to_string(),
        };
        format!(
            "versions of library `{library}` meet: {}. Keep both, `\"{library}\": {{\"version\": {main}, \"kept\": [{}]}}`, a kept version's classes then named `{}/<path>`, {use_one}",
            self.versions.iter().filter(|version| version.version == main).chain(self.versions.iter().filter(|version| version.version != main)).map(who).collect::<Vec<_>>().join(", "),
            kept.join(", "),
            kept_name(library, kept.first().and_then(|version| version.parse().ok()).unwrap_or(main)),
        )
    }
}

impl LinkedLibrary {
    /// Its code module's built `.wasm` in `files`: `<module>.wasm`, or phase 4's `v<N>.wasm` in
    /// `code/lib/<name>/`.
    pub fn wasm_file(&self) -> String {
        let in_folder = format!("{}.wasm", self.library.name);
        if self.files.has_file(&in_folder) { in_folder } else { format!("v{}.wasm", self.library.version) }
    }

    /// Where `wasm_file` is, for a front-end working on a models folder.
    pub fn wasm(&self) -> PathBuf {
        self.files.place_of(&self.wasm_file())
    }
}

/// Reads a model file with the libraries it uses, found in `places`, and returns the model with
/// their classes linked in, or every problem at once: the model's own, each library's that can't
/// be found or read, a cycle, and the problems of library classes in the model, each pointing at
/// the `libraries` entry that brings it.
pub fn load_with_libraries(text: &str, places: &LibraryPlaces) -> Result<Model, Vec<Problem>> {
    let (model, problems) = load_with_libraries_what_can_be_read(text, places);
    if problems.is_empty() { Ok(model) } else { Err(problems) }
}

/// As `load_what_can_be_read`, with the libraries the model uses linked in where they can be
/// found and read.
pub fn load_with_libraries_what_can_be_read(text: &str, places: &LibraryPlaces) -> (Model, Vec<Problem>) {
    crate::read_and_check(text, Some(places))
}

impl Model {
    /// Every library version the model's file names: the version of each `libraries` entry, the
    /// versions it keeps and those an entry uses in place of others, each once, in that order.
    pub fn named_library_versions(&self) -> Vec<(String, u32)> {
        let mut named: Vec<(String, u32)> = self.libraries.clone();
        let choices = &self.version_choices;
        let kept = choices.kept.iter().flat_map(|(library, kept)| kept.iter().map(move |version| (library.clone(), *version)));
        let used = choices.uses.iter().flat_map(|(_, uses)| uses.iter().cloned());
        for version in kept.chain(used) {
            if !named.contains(&version) {
                named.push(version);
            }
        }
        named
    }

    /// The model's own classes, without those of the libraries it uses.
    pub fn own_classes(&self) -> impl Iterator<Item = &crate::Class> {
        self.classes.iter().filter(|class| class.library.is_none())
    }

    /// The library a class comes from, if it comes from one the model uses.
    pub fn library_of(&self, class: &str) -> Option<&LinkedLibrary> {
        let name = self.class(class)?.library.as_deref()?;
        self.linked.iter().find(|linked| linked.name_in_model == name)
    }

    /// The libraries a draft of the model's builds on, by the name it gives each, at the version the
    /// model has it use, which need not be the one it pins.
    pub fn built_on_by<'a>(&'a self, draft: &'a Library) -> Vec<(&'a str, &'a LinkedLibrary)> {
        let of_draft = self.linked.iter().find(|linked| linked.name_in_model == draft.name);
        let used = |name: &str| {
            let (_, in_model) = of_draft?.builds_on.iter().find(|(library, _)| library == name)?;
            self.linked.iter().find(|linked| linked.name_in_model == *in_model)
        };
        let pinned = |name: &str, version: u32| self.linked.iter().find(|linked| linked.library.name == name && linked.library.version == version);
        draft.libraries.iter().filter_map(|(name, version)| Some((name.as_str(), used(name).or_else(|| pinned(name, *version))?))).collect()
    }

    /// Every library version the model uses and the versions they build on, found in `places`,
    /// each once, the model's first in the order it names them, then its kept versions; with a
    /// problem at the model's `libraries` entry for each that can't be found or read, a cycle, a
    /// `uses` naming a library the entry doesn't bring, and each place where versions of a
    /// library meet unanswered, which is given as data too.
    pub fn read_libraries(&self, places: &LibraryPlaces) -> (Vec<LinkedLibrary>, Vec<Problem>, Vec<VersionsMeeting>) {
        let mut resolver = Resolver { model: self, places, linked: Vec::new(), seen: Vec::new(), first: Vec::new() };
        let mut problems = Vec::new();
        for (name, version) in &self.libraries {
            let pointer = format!("/libraries/{}", escape(name));
            if let Err(message) = resolver.visit(name, *version, None, name, &mut Vec::new()) {
                problems.push(Problem { pointer, name: None, message });
            }
        }
        for (name, kept) in &self.version_choices.kept {
            for version in kept {
                let pointer = format!("/libraries/{}/kept", escape(name));
                if let Err(message) = resolver.visit(name, *version, None, name, &mut Vec::new()) {
                    problems.push(Problem { pointer, name: None, message });
                }
            }
        }
        let Resolver { mut linked, seen, .. } = resolver;
        // A library the model names that another brings first is the model's own all the same.
        for linked in &mut linked {
            if self.library_version(&linked.name_in_model).is_some() {
                linked.needed_by = None;
            }
        }
        for (entry, uses) in &self.version_choices.uses {
            for (library, _) in uses {
                if !seen.iter().any(|sighting| sighting.entry == *entry && sighting.user.is_some() && sighting.library == *library) {
                    problems.push(Problem {
                        pointer: format!("/libraries/{}/uses/{}", escape(entry), escape(library)),
                        name: None,
                        message: format!("`{entry}` brings no library `{library}`, so it has none to use in place of another version"),
                    });
                }
            }
        }
        let mut meetings: Vec<VersionsMeeting> = Vec::new();
        for sighting in seen.iter().filter(|sighting| sighting.meets) {
            if meetings.iter().any(|meeting| meeting.library == sighting.library) {
                continue;
            }
            let mut versions: Vec<MeetingVersion> = Vec::new();
            for same in seen.iter().filter(|other| other.library == sighting.library) {
                let user = (same.user.clone(), same.entry.clone());
                match versions.iter_mut().find(|version| version.version == same.version) {
                    Some(version) if !version.used_by.contains(&user) => version.used_by.push(user),
                    Some(_) => {}
                    None => versions.push(MeetingVersion { version: same.version, used_by: vec![user] }),
                }
            }
            versions.sort_by_key(|version| version.version);
            let meeting = VersionsMeeting { library: sighting.library.clone(), versions };
            problems.push(Problem { pointer: format!("/libraries/{}", escape(&sighting.entry)), name: None, message: meeting.message() });
            meetings.push(meeting);
        }
        (linked, problems, meetings)
    }

    /// Links the libraries the model uses where they can be read, giving what is wrong with them.
    pub(crate) fn read_and_link_libraries(&mut self, places: &LibraryPlaces) -> Vec<Problem> {
        let (linked, found, meetings) = self.read_libraries(places);
        self.link(linked);
        self.meetings = meetings;
        found
    }

    /// Links the libraries' classes and enums into the model, replacing those linked before: each's
    /// path, and every name in it of its own library's classes, given the library's name in the
    /// model in front, `robots/` or for a kept version `conveyors@3/`; and every name of a class
    /// or code module of a library it builds on at a kept version given that version's name.
    pub fn link(&mut self, linked: Vec<LinkedLibrary>) {
        self.classes.retain(|class| class.library.is_none());
        self.enums.retain(|own| own.library.is_none());
        // A table's cells name classes where its columns say so, which may lie in a library it builds on.
        let with_tables = linked.iter().flat_map(|linked| &linked.library.classes).any(gives_a_table);
        for library in &linked {
            let mut classes = Model { enums: library.library.enums.clone(), classes: library.library.classes.clone(), ..Model::default() };
            let beyond = if with_tables { Shapes::beyond(library.building_on(&linked), &linked, 0) } else { Shapes::default() };
            for path in library.library.classes.iter().map(|class| class.name.clone()) {
                classes.rename_class_beyond(&path, &format!("{}{PATH_SEPARATOR}{path}", library.name_in_model), &beyond);
            }
            for own in &library.library.enums {
                classes.rename_enum(&own.name, &format!("{}{PATH_SEPARATOR}{}", library.name_in_model, own.name));
            }
            classes.rename_module(&library.library.name, &library.name_in_model);
            for (name, in_model) in library.builds_on.iter().filter(|(name, in_model)| name != in_model) {
                if let Some(built_on) = linked.iter().find(|linked| linked.name_in_model == *in_model) {
                    for path in built_on.library.classes.iter().map(|class| &class.name) {
                        classes.rename_class_beyond(&format!("{name}{PATH_SEPARATOR}{path}"), &format!("{in_model}{PATH_SEPARATOR}{path}"), &beyond);
                    }
                    for own in &built_on.library.enums {
                        classes.rename_enum(&format!("{name}{PATH_SEPARATOR}{}", own.name), &format!("{in_model}{PATH_SEPARATOR}{}", own.name));
                    }
                }
                classes.rename_module(name, in_model);
            }
            for own in classes.enums {
                self.enums.push(crate::Enum { library: Some(library.name_in_model.clone()), ..own });
            }
            for mut class in classes.classes {
                class.library = Some(library.name_in_model.clone());
                self.classes.push(class);
            }
        }
        self.linked = linked;
    }

    /// The model's problems with its libraries linked, a library class's pointing at the
    /// `libraries` entry that brings it, naming the class and where in its file the problem is.
    pub(crate) fn check_with_libraries(&self, broken: &crate::read::Broken) -> Vec<Problem> {
        let own = self.own_classes().count();
        crate::check::check(self, broken)
            .into_iter()
            .map(|problem| {
                let Some(index) = class_index(&problem.pointer) else { return problem };
                if index < own {
                    return problem;
                }
                let class = &self.classes[index];
                let Some(linked) = self.library_of(&class.name) else { return problem };
                let library = &linked.library;
                let path = class.name.strip_prefix(&format!("{}{PATH_SEPARATOR}", linked.name_in_model)).unwrap_or(&class.name);
                let in_file = library.classes.iter().position(|found| found.name == path).unwrap_or_default();
                let rest = problem.pointer.trim_start_matches(&format!("/classes/{index}"));
                let at = format!("/classes/{in_file}{rest}");
                let brought_by = self.brought_by(&linked.name_in_model);
                Problem {
                    pointer: format!("/libraries/{}", escape(&brought_by)),
                    name: problem.name,
                    message: format!("library `{}` version {}, its class `{path}` at {at}: {}", library.name, library.version, problem.message),
                }
            })
            .collect()
    }

    /// The library the model names that brings `library`, by its name in the model: itself or
    /// one building on it.
    pub(crate) fn brought_by(&self, library: &str) -> String {
        let mut at = library.to_string();
        for _ in 0..=self.linked.len() {
            match self.linked.iter().find(|linked| linked.name_in_model == at).and_then(|linked| linked.needed_by.clone()) {
                Some(by) => at = by,
                None => break,
            }
        }
        plain_name(&at).to_string()
    }

    /// Upgrades the library `name` the model uses to `version`, found in `places`: every name of
    /// its classes, and of classes of the libraries it builds on whose versions change with it,
    /// is rewritten by the moves the versions between recorded, the model names the new version,
    /// and the libraries are linked again, `answers` answering where versions then meet.
    /// Refused, the model unchanged, if a version can't be read, the model doesn't use the
    /// library at an older version, or versions meet that `answers` don't answer.
    pub fn upgrade(&mut self, name: &str, version: u32, answers: &[MeetingAnswer], places: &LibraryPlaces) -> Result<(), LibraryRefused> {
        let Some(from) = self.library_version(name) else { return Err(LibraryRefused::Problem(format!("the model doesn't use the library `{name}`"))) };
        if version <= from {
            return Err(LibraryRefused::Problem(format!("the model uses `{name}` version {from}: an upgrade goes to a later version")));
        }
        let mut moves: Vec<(String, Move)> = Vec::new();
        collect_moves(places, name, from, version, &mut moves, 0).map_err(LibraryRefused::Problem)?;
        let before = self.clone();
        for (library, step) in &moves {
            self.rename_class(&format!("{library}{PATH_SEPARATOR}{}", step.from), &format!("{library}{PATH_SEPARATOR}{}", step.to));
        }
        if let Some(entry) = self.libraries.iter_mut().find(|(library, _)| library == name) {
            entry.1 = version;
        }
        self.relink_or_restore(answers, places, before)
    }

    /// Uses the library `name` at `version`, found in `places`, linking it and what it builds
    /// on, `answers` answering where versions then meet. Refused, the model unchanged, if the
    /// model uses it already, a version can't be read, or versions meet that `answers` don't
    /// answer, with those meetings and their choices.
    pub fn use_library(&mut self, name: &str, version: u32, answers: &[MeetingAnswer], places: &LibraryPlaces) -> Result<(), LibraryRefused> {
        if let Some(used) = self.library_version(name) {
            return Err(LibraryRefused::Problem(format!("the model uses `{name}` version {used} already: upgrade it, or keep version {version} beside it where versions meet")));
        }
        let before = self.clone();
        self.libraries.push((name.to_string(), version));
        self.relink_or_restore(answers, places, before)
    }

    /// Uses library `to` at `version`, found in `places`, in place of the library `from` that the
    /// model names, which `to` was made from under a name of its own (ADR 0049): every name of
    /// `from`'s classes and enums and every call of its code module becomes `to`'s. A library that
    /// builds on `from` still brings it (`builders_on`), and what that makes is `from`'s, which no line
    /// of the model means any more. Refused, the model unchanged, if the model keeps other versions of
    /// `from` beside it, uses `to` already, can't read either, or versions of a library would then
    /// meet, as where only `from`'s entry said which to use.
    pub fn use_in_place_of(&mut self, from: &str, to: &str, version: u32, places: &LibraryPlaces) -> Result<(), LibraryRefused> {
        let refused = |why: String| Err(LibraryRefused::Problem(why));
        let Some(place) = self.libraries.iter().position(|(library, _)| library == from) else { return refused(format!("the model doesn't use the library `{from}`")) };
        if self.linked.iter().any(|linked| linked.library.name == to) || self.library_version(to).is_some() {
            return refused(format!("the model uses a library `{to}` already"));
        }
        if !self.version_choices.kept_of(from).is_empty() {
            return refused(format!("the model keeps other versions of `{from}` beside the one it uses, and only one of them can become `{to}`"));
        }
        let before = self.clone();
        let library = self.linked.iter().find(|linked| linked.name_in_model == from).map(|linked| linked.library.clone());
        let Some(library) = library else { return refused(format!("the library `{from}` can't be read")) };
        for path in library.classes.iter().map(|class| &class.name) {
            self.rename_class(&format!("{from}{PATH_SEPARATOR}{path}"), &format!("{to}{PATH_SEPARATOR}{path}"));
        }
        for own in &library.enums {
            self.rename_enum(&format!("{from}{PATH_SEPARATOR}{}", own.name), &format!("{to}{PATH_SEPARATOR}{}", own.name));
        }
        self.rename_module(from, to);
        self.libraries[place] = (to.to_string(), version);
        for (entry, _) in self.version_choices.uses.iter_mut().filter(|(entry, _)| entry == from) {
            *entry = to.to_string();
        }
        self.relink_or_restore(&[], places, before)
    }

    /// The libraries the model uses that build on the library `name`, by their names in it.
    pub fn builders_on(&self, name: &str) -> Vec<&str> {
        self.linked.iter().filter(|linked| linked.library.libraries.iter().any(|(on, _)| on == name)).map(|linked| linked.name_in_model.as_str()).collect()
    }

    /// Answers where versions of libraries meet, as `meetings` gives them, writing each choice in
    /// `libraries`, and links the libraries again. Refused, the model unchanged, if a meeting
    /// stays unanswered or a version can't be read.
    pub fn answer_meetings(&mut self, answers: &[MeetingAnswer], places: &LibraryPlaces) -> Result<(), LibraryRefused> {
        let before = self.clone();
        self.relink_or_restore(answers, places, before)
    }

    fn relink_or_restore(&mut self, answers: &[MeetingAnswer], places: &LibraryPlaces, before: Model) -> Result<(), LibraryRefused> {
        let result = self.relink_answering(answers, places);
        if result.is_err() {
            *self = before;
        }
        result
    }

    /// Links the libraries again, writing the answer to each meeting `answers` answers, until
    /// none meet or one meets unanswered.
    fn relink_answering(&mut self, answers: &[MeetingAnswer], places: &LibraryPlaces) -> Result<(), LibraryRefused> {
        for _ in 0..=answers.len() {
            let (linked, problems, meetings) = self.read_libraries(places);
            let answered: Vec<(VersionsMeeting, MeetingChoice)> =
                meetings.iter().filter_map(|meeting| answers.iter().find(|answer| answer.library == meeting.library).map(|answer| (meeting.clone(), answer.choice))).collect();
            if answered.is_empty() {
                if !meetings.is_empty() {
                    return Err(LibraryRefused::Meetings(meetings));
                }
                if let Some(problem) = problems.first() {
                    return Err(LibraryRefused::Problem(problem.message.clone()));
                }
                self.link(linked);
                self.meetings.clear();
                return Ok(());
            }
            for (meeting, choice) in answered {
                self.answer_meeting(&meeting, choice)?;
            }
        }
        let (_, _, meetings) = self.read_libraries(places);
        Err(LibraryRefused::Meetings(meetings))
    }

    /// Writes the answer to where versions of a library meet in `libraries`: using one version,
    /// the model's entry names it and every entry bringing another uses it in place; keeping
    /// all, the model's entry, added at the latest if it names none, keeps the others.
    fn answer_meeting(&mut self, meeting: &VersionsMeeting, choice: MeetingChoice) -> Result<(), LibraryRefused> {
        let library = meeting.library.as_str();
        let choices = &mut self.version_choices;
        match choice {
            MeetingChoice::Use(version) => {
                if !meeting.versions.iter().any(|met| met.version == version) {
                    let met: Vec<String> = meeting.versions.iter().map(|met| met.version.to_string()).collect();
                    return Err(LibraryRefused::Problem(format!("version {version} of `{library}` doesn't meet here: choose one of {}", met.join(", "))));
                }
                for (user, entry) in meeting.versions.iter().filter(|met| met.version != version).flat_map(|met| &met.used_by) {
                    if user.is_none() {
                        if let Some(own) = self.libraries.iter_mut().find(|(name, _)| name == library) {
                            own.1 = version;
                        }
                        if let Some((_, kept)) = choices.kept.iter_mut().find(|(name, _)| name == library) {
                            kept.retain(|kept| *kept != version);
                        }
                        continue;
                    }
                    let uses = match choices.uses.iter_mut().position(|(name, _)| name == entry) {
                        Some(at) => &mut choices.uses[at].1,
                        None => {
                            choices.uses.push((entry.clone(), Vec::new()));
                            &mut choices.uses.last_mut().expect("just pushed").1
                        }
                    };
                    match uses.iter_mut().find(|(name, _)| name == library) {
                        Some(used) => used.1 = version,
                        None => uses.push((library.to_string(), version)),
                    }
                }
                choices.kept.retain(|(_, kept)| !kept.is_empty());
            }
            MeetingChoice::KeepAll => {
                let main = meeting.main_version();
                if self.library_version(library).is_none() {
                    self.libraries.push((library.to_string(), main));
                }
                let choices = &mut self.version_choices;
                let kept = match choices.kept.iter_mut().position(|(name, _)| name == library) {
                    Some(at) => &mut choices.kept[at].1,
                    None => {
                        choices.kept.push((library.to_string(), Vec::new()));
                        &mut choices.kept.last_mut().expect("just pushed").1
                    }
                };
                for met in meeting.versions.iter().map(|met| met.version).filter(|version| *version != main) {
                    if !kept.contains(&met) {
                        kept.push(met);
                    }
                }
                kept.sort_unstable();
            }
        }
        Ok(())
    }

    /// Copies the library class `class`, as the model names it (`robots/Welding/Robot cell`),
    /// into the model as its own unlinked class at its path in the library (`Welding/Robot
    /// cell`), with the classes of the same library it derives from, which it needs; each copy
    /// names the others by their new paths. Returns the copies' paths, the class's first.
    /// Refused if it isn't a library class or a path the copies take is taken.
    pub fn copy_into_model(&mut self, class: &str) -> Result<Vec<String>, String> {
        let Some(library) = self.library_of(class).map(|linked| linked.name_in_model.clone()) else {
            return Err(format!("`{class}` isn't a class of a library the model uses"));
        };
        let prefix = format!("{library}{PATH_SEPARATOR}");
        let mut chain = vec![class.to_string()];
        while let Some(parent) = self.class(chain.last().expect("one at least")).map(|found| found.parent.clone())
            && self.class(&parent).is_some_and(|found| found.library.as_deref() == Some(library.as_str()))
            && !chain.contains(&parent)
        {
            chain.push(parent);
        }
        let copies: Vec<String> = chain.iter().map(|path| path.strip_prefix(&prefix).unwrap_or(path).to_string()).collect();
        if let Some(taken) = copies.iter().find(|path| self.class(path).is_some()) {
            return Err(format!("the model already has a class `{taken}`: rename it before copying `{class}` into the model"));
        }
        let mut copied = Model { classes: chain.iter().filter_map(|path| self.class(path).cloned()).collect(), ..Model::default() };
        let beyond = Shapes::of(self, true, &Shapes::default());
        for (from, to) in chain.iter().zip(&copies) {
            copied.rename_class_beyond(from, to, &beyond);
        }
        for mut copy in copied.classes {
            copy.library = None;
            let own = self.own_classes().count();
            self.classes.insert(own, copy);
        }
        Ok(copies)
    }
}

/// Whether the class is one of tables, derived from the built-in one itself, or declares an attribute
/// that is a table or list.
fn gives_a_table(class: &crate::Class) -> bool {
    crate::is_table(&class.parent) || class.attributes.own_attributes.iter().flatten().any(|own| matches!(own.kind, crate::Type::Table | crate::Type::List(_)))
}

/// The pointer's class index, for `/classes/<index>...`.
fn class_index(pointer: &str) -> Option<usize> {
    pointer.strip_prefix("/classes/")?.split('/').next()?.parse().ok()
}

/// Where a library was met at a version, by whom.
struct Sighting {
    library: String,
    version: u32,
    /// The library building on it by its name in the model, `None` for the model.
    user: Option<String>,
    /// The model's `libraries` entry that brings it.
    entry: String,
    /// Whether it meets another version unanswered.
    meets: bool,
}

/// Finds the versions a model uses, depth first.
struct Resolver<'m> {
    model: &'m Model,
    places: &'m LibraryPlaces,
    linked: Vec<LinkedLibrary>,
    seen: Vec<Sighting>,
    /// The version first met of each library the model doesn't name, which keeps its name.
    first: Vec<(String, u32)>,
}

impl Resolver<'_> {
    /// The name in the model of `name` at `version`, met by `user`: its name for the version the
    /// model names (or, if it names none, the first met), `name@version` for a kept version,
    /// and `None` where versions meet unanswered.
    fn name_in_model(&mut self, name: &str, version: u32) -> Option<String> {
        let choices = &self.model.version_choices;
        let main = match self.model.library_version(name) {
            Some(main) => main,
            None => match self.first.iter().find(|(library, _)| library == name) {
                Some((_, first)) => *first,
                None => {
                    self.first.push((name.to_string(), version));
                    version
                }
            },
        };
        if version == main {
            Some(name.to_string())
        } else if choices.kept_of(name).contains(&version) {
            Some(kept_name(name, version))
        } else {
            None
        }
    }

    /// Reads `name` at the version `pinned`, or the one the model's entry `entry` uses in its
    /// place, and depth first the versions it builds on, adding each to `linked` once; `path` is
    /// the chain of libraries leading here, for finding a cycle. Returns its name in the model,
    /// `None` where versions meet unanswered.
    fn visit(&mut self, name: &str, pinned: u32, user: Option<&str>, entry: &str, path: &mut Vec<String>) -> Result<Option<String>, String> {
        if let Some(at) = path.iter().position(|library| library == name) {
            let mut circle: Vec<&str> = path[at..].iter().map(String::as_str).collect();
            circle.push(name);
            return Err(format!("the libraries build on each other in a circle: {}", circle.join(" → ")));
        }
        let version = match user {
            Some(_) => self.model.version_choices.uses_of(entry).iter().find(|(library, _)| library == name).map_or(pinned, |(_, version)| *version),
            None => pinned,
        };
        let in_model = self.name_in_model(name, version);
        self.seen.push(Sighting { library: name.to_string(), version, user: user.map(str::to_owned), entry: entry.to_string(), meets: in_model.is_none() });
        let Some(in_model) = in_model else { return Ok(None) };
        if self.linked.iter().any(|linked| linked.name_in_model == in_model) {
            return Ok(Some(in_model));
        }
        let (library, files) = self.places.read(name, version)?;
        let dependencies = library.libraries.clone();
        let at = self.linked.len();
        self.linked.push(LinkedLibrary { library, folder: files.place(), files, needed_by: user.map(str::to_owned), name_in_model: in_model.clone(), builds_on: Vec::new() });
        path.push(name.to_string());
        for (dependency, dependency_version) in dependencies {
            if let Some(dependency_in_model) = self.visit(&dependency, dependency_version, Some(&in_model), entry, path)? {
                self.linked[at].builds_on.push((dependency, dependency_in_model));
            }
        }
        path.pop();
        Ok(Some(in_model))
    }
}

/// The moves of `name`'s versions after `from` up to `to`, in order, each with its library's
/// name, and those of the libraries it builds on whose versions change between the two.
fn collect_moves(places: &LibraryPlaces, name: &str, from: u32, to: u32, moves: &mut Vec<(String, Move)>, depth: usize) -> Result<(), String> {
    if depth > 64 {
        return Err("the libraries build on each other too deeply to upgrade".into());
    }
    let (before, _) = places.read(name, from)?;
    let mut after = before.clone();
    for version in from + 1..=to {
        let (library, _) = places.read(name, version)?;
        moves.extend(library.moves.iter().cloned().map(|step| (name.to_string(), step)));
        after = library;
    }
    for (dependency, now) in &after.libraries {
        if let Some((_, was)) = before.libraries.iter().find(|(library, _)| library == dependency)
            && was < now
        {
            collect_moves(places, dependency, *was, *now, moves, depth + 1)?;
        }
    }
    Ok(())
}

impl Model {
    /// Where MUs built on one version of a library reach a rule, a parts list or another named
    /// MU class of an object, or an expectation, naming a class of another version of it and
    /// none of their own (ADR 0040, spec issue 339, PR M4): an MU of `conveyors/Pallet` never
    /// matches a line naming `conveyors@3/Pallet`. Found only where a library is kept at two
    /// versions; MUs are those Sources make, following the connections.
    pub(crate) fn kept_version_warnings(&self) -> Vec<Problem> {
        let mut kept: Vec<&str> = self.linked.iter().filter(|linked| linked.name_in_model != linked.library.name).map(|linked| linked.library.name.as_str()).collect();
        kept.sort_unstable();
        kept.dedup();
        if kept.is_empty() {
            return Vec::new();
        }
        let version_of = |in_model: &str| self.linked.iter().find(|linked| linked.name_in_model == in_model).map_or(0, |linked| linked.library.version);
        let classes_of = |in_model: &str| -> Vec<&str> { self.classes.iter().filter(|class| class.library.as_deref() == Some(in_model)).map(|class| class.name.as_str()).collect() };
        let names = |attributes: &crate::Attributes, class: &str| {
            let mut renamed = attributes.clone();
            renamed.rename_class(class, "\u{0}");
            renamed != *attributes
        };
        // Each Source making MUs built on a kept library: the library, its version's name in the
        // model, the MU class and the Source.
        let mut made: Vec<(&str, &str, String, usize)> = Vec::new();
        for source in 0..self.instances.len() {
            for class in self.makes(source).into_iter().map(|made| made.class) {
                let Some((chain, _)) = self.chain(&class) else { continue };
                let mut versions: Vec<&str> = chain.iter().filter_map(|link| link.library.as_deref()).filter(|in_model| kept.contains(&plain_name(in_model))).collect();
                versions.dedup();
                for in_model in versions {
                    made.push((plain_name(in_model), in_model, class.clone(), source));
                }
            }
        }
        let index: std::collections::HashMap<&str, usize> = self.instances.iter().enumerate().map(|(i, instance)| (instance.name.as_str(), i)).collect();
        let mut successors = vec![Vec::new(); self.instances.len()];
        for connection in &self.connections {
            if let (Some(&from), Some(&to)) = (index.get(connection.from.as_str()), index.get(connection.to.as_str())) {
                successors[from].push(to);
            }
        }
        let mut warnings = Vec::new();
        let mut warned: std::collections::HashSet<(String, &str)> = std::collections::HashSet::new();
        for (library, in_model, class, source) in &made {
            let own = classes_of(in_model);
            let others: Vec<&str> = self.linked.iter().filter(|linked| linked.library.name == *library && linked.name_in_model != *in_model).flat_map(|linked| classes_of(&linked.name_in_model)).collect();
            let version = version_of(in_model);
            let other_version = |other: &str| self.class(other).and_then(|found| found.library.as_deref()).map_or(0, version_of);
            let mut seen = vec![false; self.instances.len()];
            let mut queue: std::collections::VecDeque<usize> = successors[*source].iter().copied().collect();
            while let Some(at) = queue.pop_front() {
                if std::mem::replace(&mut seen[at], true) {
                    continue;
                }
                queue.extend(successors[at].iter().copied());
                let Some(resolved) = self.resolve(at) else { continue };
                let Some(other) = others.iter().find(|other| names(&resolved.attributes, other)) else { continue };
                if own.iter().any(|mine| names(&resolved.attributes, mine)) || !warned.insert((format!("/instances/{at}"), in_model)) {
                    continue;
                }
                warnings.push(Problem {
                    pointer: format!("/instances/{at}"),
                    name: Some(self.instances[at].name.clone()),
                    message: format!(
                        "MUs of `{class}`, built on `{library}` version {version}, come here from `{}`, but it names `{other}` of version {} and no class of version {version}, so those MUs never match it: name version {version}'s class too, or use one version of `{library}`",
                        self.instances[*source].name,
                        other_version(other)
                    ),
                });
            }
            for (at, expectation) in self.expectations.iter().enumerate() {
                let Ok(check) = crate::expect::Check::parse(&expectation.text) else { continue };
                let line_names = |name: &str| check.renamed(name, "\u{0}", true).is_some() || check.renamed_mu_class(name, "\u{0}").is_some();
                let Some(other) = others.iter().find(|other| line_names(other)) else { continue };
                if own.iter().any(|mine| line_names(mine)) || !warned.insert((format!("/expectations/{at}"), in_model)) {
                    continue;
                }
                warnings.push(Problem {
                    pointer: format!("/expectations/{at}"),
                    name: None,
                    message: format!(
                        "it names `{other}` of `{library}` version {} and no class of version {version}, but `{}` makes MUs of `{class}`, built on version {version}, which it never counts",
                        other_version(other),
                        self.instances[*source].name
                    ),
                });
            }
        }
        warnings
    }
}
