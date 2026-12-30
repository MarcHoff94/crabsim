//! A library file, `library.json` (ADR 0040, spec issue 339, PR M2): a library's name and
//! version, the libraries it builds on, its folders, its classes and MU classes in exactly the
//! form a model file writes them, its code modules, and the classes it moved or renamed since the
//! version before. Read by hand, every problem reported with a JSON Pointer, as model files are,
//! and saved in one canonical form.
//!
//! A library's classes are named by their paths inside it, `Welding/Robot cell`; a model using
//! the library names them with the library's name in front, `robots/Welding/Robot cell`, and a
//! library names a class of one it builds on the same way, `conveyors/Pallet`. What a class of
//! another library is, and the lines naming one, are checked where a model uses both (PR M3).

use crate::{Class, Model, Problem, TreeFolder};
use std::collections::HashMap;

/// The library file format version this crabsim writes. Version 2 writes its classes' values as a
/// model file of version 5 does, and has `enums` (ADR 0044): version 1 is still read, and a
/// published version's file stays as it is.
pub const LIBRARY_FORMAT_VERSION: u64 = 2;

/// The older library file format version this crabsim reads.
pub const OLDER_LIBRARY_FORMAT_VERSION: u64 = 1;

/// A library's file in its folder.
pub const LIBRARY_FILE: &str = "library.json";

/// A library, as its `library.json` holds it: valid once `load_library` finds no problem.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Library {
    /// The `$schema` a file names, for editors. Kept and otherwise ignored.
    pub schema: Option<String>,
    /// Lowercase letters, digits and `_`, starting with a letter, as a code module is named.
    pub name: String,
    /// Its version, from 1, frozen once published.
    pub version: u32,
    /// What tells the library from another of the same name (ADR 0049), the same in every version
    /// of it: 32 lowercase hexadecimal digits ([`is_library_id`]). `None` for one published
    /// before libraries had ids.
    pub id: Option<String>,
    /// What the library is for.
    pub description: Option<String>,
    /// The crabsim version that published it, given when it is published.
    pub crabsim: Option<String>,
    /// The libraries it builds on, each at the version it uses, in the file's order.
    pub libraries: Vec<(String, u32)>,
    /// The enums it defines (ADR 0044), which a model using it names as its classes,
    /// `conveyors/Colour`.
    pub enums: Vec<crate::Enum>,
    /// Folders it keeps that no class's path names, as a model file's `folders`.
    pub folders: Vec<String>,
    /// Its classes and MU classes, in any order, each named by its path in the library.
    pub classes: Vec<Class>,
    /// Its code modules, whose sources and built `.wasm` sit beside the file.
    pub code: Vec<String>,
    /// The classes moved or renamed since the version before, so upgrading a model rewrites its
    /// references.
    pub moves: Vec<Move>,
}

/// Whether a text is a library's id: 32 lowercase hexadecimal digits.
pub fn is_library_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The hash of what the version of library `name` in `folder` is, however it was built, in
/// lowercase hexadecimal digits: every file by its path and content but its built module and the
/// `Cargo.toml` and `Cargo.lock` crabsim writes at a build, and what an operating system or a program
/// leaves in a folder someone looks into (`is_left_behind`). A module without sources is all there is
/// of its code, so it counts. Lines end as crabsim writes them, whatever Git made of a models folder on
/// Windows. Ids are worked out from it ([`library_id`]), so it never changes. `None` while a file can't
/// be read: a hash without it would be another version's.
pub fn version_hash(folder: &TreeFolder, name: &str) -> Option<String> {
    let mut but = vec![format!("{name}/Cargo.toml"), format!("{name}/Cargo.lock")];
    if folder.has_folder(&format!("{name}/src")) {
        but.push(format!("{name}.wasm"));
    }
    let files = folder.all_files().into_iter().filter(|file| !but.contains(file) && !is_left_behind(file));
    let read: std::io::Result<Vec<(String, Vec<u8>)>> = files
        .map(|file| {
            let bytes = folder.read(&file)?;
            let bytes = if file.ends_with(".wasm") { bytes } else { with_plain_line_ends(bytes) };
            Ok((file, bytes))
        })
        .collect();
    Some(hash_of(read.ok()?.into_iter()))
}

/// Whether `file` is none of the library's: hidden, as `.DS_Store` and Git's own, or `Thumbs.db` or
/// `desktop.ini`, which Windows and OneDrive make, or an editor's copy, `lib.rs~`.
fn is_left_behind(file: &str) -> bool {
    file.split('/').any(|part| part.starts_with('.') || part.starts_with("~$") || part.ends_with('~') || part.eq_ignore_ascii_case("thumbs.db") || part.eq_ignore_ascii_case("desktop.ini"))
}

/// `bytes` with each `\r\n` as `\n`.
fn with_plain_line_ends(bytes: Vec<u8>) -> Vec<u8> {
    let follows = |place: usize| bytes.get(place + 1) == Some(&b'\n');
    bytes.iter().enumerate().filter(|(place, byte)| !(**byte == b'\r' && follows(*place))).map(|(_, byte)| *byte).collect()
}

/// The hash of every file in `folder` but what a build left and those in `but`, by path and content.
pub fn hash_of_files(folder: &TreeFolder, but: &[String]) -> String {
    hash_of(folder.all_files().into_iter().filter(|name| !but.contains(name)).map(|name| {
        let bytes = folder.read(&name).unwrap_or_default();
        (name, bytes)
    }))
}

fn hash_of(files: impl Iterator<Item = (String, Vec<u8>)>) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for (name, bytes) in files {
        hasher.update(name.as_bytes());
        hasher.update([0]);
        hasher.update(bytes);
        hasher.update([0]);
    }
    hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The versions of a library in `versions`, a folder holding each as `v<N>/library.json`, in order.
pub fn versions_in(versions: &TreeFolder) -> Vec<u32> {
    let whole = versions.folders().into_iter().filter(|version| versions.has_file(&format!("{version}/{LIBRARY_FILE}")));
    let mut found: Vec<u32> = whole.filter_map(|version| version.strip_prefix('v')?.parse().ok()).collect();
    found.sort_unstable();
    found
}

/// The id of library `name` (ADR 0049), whose versions `versions` holds as `versions_in` reads them:
/// the one its newest version that has one states, or for a library from before ids the first half of
/// its version 1's hash, which every computer works out alike. `None` when neither is there, or can be
/// read.
pub fn library_id(versions: &TreeFolder, name: &str) -> Option<String> {
    let there = versions_in(versions);
    let stated = there.iter().rev().find_map(|version| stated_id(&versions.folder(&format!("v{version}"))));
    stated.or_else(|| Some(version_hash(&versions.folder("v1"), name).filter(|_| there.contains(&1))?[..32].to_string()))
}

/// The id the `library.json` in `folder` states, if it does.
pub fn stated_id(folder: &TreeFolder) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Stated {
        id: Option<String>,
    }
    let stated: Stated = serde_json::from_str(&folder.read_text(LIBRARY_FILE).ok()?).ok()?;
    stated.id.filter(|id| is_library_id(id))
}

/// A class moved to another folder or renamed since a library's version before.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Move {
    /// Its path in the version before.
    pub from: String,
    /// Its path in this version.
    pub to: String,
}

/// Reads a library file and returns the library, or every problem in it at once, each with a JSON
/// Pointer into the file. Never panics.
pub fn load_library(text: &str) -> Result<Library, Vec<Problem>> {
    let (mut library, mut problems, broken) = crate::read::read_library(text);
    let mut model = library.as_model();
    model.write_own_values_by_type();
    library.classes = model.classes;
    // A library never refines a built-in, so the reader's word on a refinement with a parent is
    // said the library's way below.
    problems.retain(|problem| !library.classes.iter().any(|class| problem.message == crate::read::refinement_with_parent(&class.name)));
    problems.extend(library.problems(&broken));
    for problem in &mut problems {
        problem.pointer = crate::as_in_file(&problem.pointer, &broken);
    }
    problems.sort_by_key(|problem| crate::order(&problem.pointer));
    if problems.is_empty() { Ok(library) } else { Err(problems) }
}

impl Library {
    /// Every problem in a library built in code, as `load_library` would report it saved.
    pub fn check(&self) -> Vec<Problem> {
        let mut problems = self.problems(&crate::read::Broken::default());
        problems.sort_by_key(|problem| crate::order(&problem.pointer));
        problems
    }

    /// The library in its one canonical form, as a file saves it.
    pub fn save(&self) -> String {
        crate::write::write_library(self)
    }

    /// Its classes as a model holds them, with the libraries it builds on as the model's
    /// `libraries`, for what checks a model's classes and folders.
    pub(crate) fn as_model(&self) -> Model {
        Model { enums: self.enums.clone(), classes: self.classes.clone(), folders: self.folders.clone(), libraries: self.libraries.clone(), ..Model::default() }
    }

    /// Every folder of the library, named by a class's path or kept, sorted.
    pub fn all_folders(&self) -> Vec<String> {
        self.as_model().folders()
    }

    /// The folders saving keeps: those nothing else names, once each, sorted.
    pub(crate) fn kept_folders(&self) -> Vec<String> {
        self.as_model().kept_folders().into_iter().map(str::to_owned).collect()
    }

    /// Where a library takes its class `path` when a model uses it: `robots/Welding/Robot cell`.
    pub fn path_in_model(&self, path: &str) -> String {
        format!("{}{}{path}", self.name, crate::PATH_SEPARATOR)
    }

    fn problems(&self, broken: &crate::read::Broken) -> Vec<Problem> {
        let mut problems = Vec::new();
        let mut problem = |pointer: String, name: Option<&str>, message: String| problems.push(Problem { pointer, name: name.map(str::to_owned), message });
        for (library, _) in &self.libraries {
            if *library == self.name {
                problem(format!("/libraries/{}", crate::escape(library)), None, format!("`{library}` is this library: a library can't build on itself"));
            }
        }
        let own_folder = format!("{}{}", self.name, crate::PATH_SEPARATOR);
        for (index, class) in self.classes.iter().enumerate() {
            if !self.name.is_empty() && class.name.starts_with(&own_folder) {
                problem(format!("/classes/{index}/name"), Some(&class.name), format!("a model names this class `{}{}`, so a folder at the library's root can't be called `{}` too", own_folder, class.name, self.name));
            }
        }
        for (index, folder) in self.folders.iter().enumerate() {
            if !self.name.is_empty() && (*folder == self.name || folder.starts_with(&own_folder)) {
                problem(format!("/folders/{index}"), None, format!("a folder at the library's root can't be called `{}`, the library's own name", self.name));
            }
        }
        for (index, class) in self.classes.iter().enumerate() {
            if !broken.class_names.contains(&index) && class.refines_built_in() {
                problem(
                    format!("/classes/{index}/name"),
                    Some(&class.name),
                    format!(
                        "a library never refines a built-in class (ADR 0040): only a model gives its own values for `{}`, so give the class another name and `\"parent\": \"{}\"`",
                        class.name, class.name
                    ),
                );
            }
        }
        // The types its classes' own attributes are of are its own, or named with a library it builds
        // on in front, whose words and classes a model using both checks.
        let model = self.as_model();
        for (index, class) in self.classes.iter().enumerate() {
            let built_in = model.chain(&class.name).map(|(_, built_in)| built_in);
            for attribute in class.attributes.own_attributes.iter().flatten() {
                let pointer = format!("/classes/{index}/attributes/own_attributes/{}", crate::escape(&attribute.name));
                if let Some(message) = crate::carrying::name_problem(&attribute.name, built_in) {
                    problem(pointer, Some(&class.name), message);
                    continue;
                }
                let named = match &attribute.kind {
                    crate::Type::Enum(name) => Some((name, "enum")),
                    // A folder of its own may be in front of its own class.
                    crate::Type::Object(Some(name)) if model.class(name).is_none() => Some((name, "class")),
                    _ => None,
                };
                if let Some((library, name, what)) = named.and_then(|(name, what)| name.split_once(crate::PATH_SEPARATOR).map(|(library, name)| (library, name, what))) {
                    if library == self.name {
                        let whose = if what == "enum" { "enums" } else { "classes" };
                        problem(format!("{pointer}/type"), Some(&class.name), format!("a library names its own {whose} without its name in front: `{name}`"));
                    } else if !self.libraries.iter().any(|(known, _)| known == library) {
                        problem(format!("{pointer}/type"), Some(&class.name), format!("this library doesn't build on a library `{library}`, whose {what} `{name}` this names: add it to `libraries`"));
                    }
                } else if let Some(message) = model.unknown_type(&attribute.kind) {
                    problem(format!("{pointer}/type"), Some(&class.name), message);
                } else if let Some(message) = attribute.default.as_ref().and_then(|value| model.unfit_value(value, &attribute.kind)) {
                    problem(format!("{pointer}/default"), Some(&class.name), message);
                }
            }
        }
        // One module per library for now, named like it and called `<library>.<function>`, as
        // phase 4's code libraries were (spec issue 156): the code host knows a module by one name.
        for (index, module) in self.code.iter().enumerate() {
            if broken.code.contains(&index) {
                continue;
            }
            if index > 0 {
                problem(format!("/code/{index}"), None, format!("a library holds one code module for now, `{}`: put this module's functions in it", self.name));
            } else if *module != self.name {
                problem(
                    format!("/code/{index}"),
                    None,
                    format!("a library's code module is named like the library, `{}`, which models and other libraries call as `{}.<function>`", self.name, self.name),
                );
            }
        }
        let mut froms: HashMap<&str, usize> = HashMap::new();
        for (index, step) in self.moves.iter().enumerate() {
            if broken.moves.contains(&index) {
                continue;
            }
            let pointer = format!("/moves/{index}");
            if self.version == 1 {
                problem(pointer, None, "version 1 has no version before it, so it records no moves".to_string());
                continue;
            }
            for (key, path) in [("from", &step.from), ("to", &step.to)] {
                let message = if path.is_empty() { Some("a class's path can't be empty".to_string()) } else { crate::path_problem(path) };
                if let Some(message) = message {
                    problem(format!("{pointer}/{key}"), None, message);
                }
            }
            if step.from == step.to {
                problem(pointer.clone(), None, format!("`{}` moves nowhere: a move's `from` and `to` differ", step.from));
            } else if !self.classes.iter().any(|class| class.name == step.to) {
                problem(format!("{pointer}/to"), None, format!("no class of this version is called `{}`: a move ends at one", step.to));
            } else if self.classes.iter().any(|class| class.name == step.from) {
                problem(format!("{pointer}/from"), None, format!("`{}` is still a class of this version, so it didn't move away", step.from));
            }
            if let Some(first) = froms.insert(&step.from, index) {
                problem(format!("{pointer}/from"), None, format!("move {first} already moves `{}`", step.from));
            }
        }
        problems.extend(crate::types::enum_problems(&self.enums, &broken.enums));
        problems.extend(crate::check::check_library_classes(&self.as_model(), broken));
        problems
    }
}
