//! Models using libraries (ADR 0040, spec issue 339, PR M3): finding each pinned version and the
//! versions it builds on, refusing a cycle, linking their classes into the model under the
//! library's name, `robots/Welding/Robot cell`, so a run, the checks and every analysis treat them
//! as the model's own while the file never holds them; upgrading by the moves each version
//! recorded; and copying a library class into the model.
//!
//! Where the library versions are is the caller's: the catalogue gives the models folder's
//! copies first and crabsim's home after them (`LibraryPlaces`). A version found nowhere but as
//! phase 4's code library, `code/lib/<name>/v<N>.wasm`, is read as a library holding only code.

use crate::library::{load_library, Library, Move, LIBRARY_FILE};
use crate::{escape, Model, Problem, PATH_SEPARATOR};
use std::path::{Path, PathBuf};

/// The models folder's folder holding a copy of each library version a model uses (#339,
/// question 2): `libraries/robots/v2/library.json`, beside `code/`, so a folder zipped or kept in
/// git carries them.
pub const LIBRARIES_FOLDER: &str = "libraries";

/// Where a library version is looked for, in this order: the models folder's copies, then each
/// installed root, such as crabsim's home, then phase 4's code libraries in the models folder.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryPlaces {
    /// The models folder.
    pub models_folder: PathBuf,
    /// Folders of installed libraries after the models folder's own, each holding
    /// `<name>/v<N>/library.json`.
    pub installed: Vec<PathBuf>,
}

impl LibraryPlaces {
    /// Looking in the models folder alone.
    pub fn new(models_folder: impl Into<PathBuf>) -> LibraryPlaces {
        LibraryPlaces { models_folder: models_folder.into(), installed: Vec::new() }
    }

    /// Also looking in `root` after the places before it.
    pub fn and_installed(mut self, root: impl Into<PathBuf>) -> LibraryPlaces {
        self.installed.push(root.into());
        self
    }

    /// A version's folder under a root holding libraries: `<root>/<name>/v<N>`.
    pub fn version_folder(root: &Path, name: &str, version: u32) -> PathBuf {
        root.join(name).join(format!("v{version}"))
    }

    /// The folder holding a version's `library.json`, the models folder's copy first.
    pub fn find(&self, name: &str, version: u32) -> Option<PathBuf> {
        std::iter::once(self.models_folder.join(LIBRARIES_FOLDER))
            .chain(self.installed.iter().cloned())
            .map(|root| LibraryPlaces::version_folder(&root, name, version))
            .find(|folder| folder.join(LIBRARY_FILE).is_file())
    }

    /// Reads a version: its `library.json`, or else phase 4's code library of that name and
    /// version, read as a library holding only its code module.
    fn read(&self, name: &str, version: u32) -> Result<(Library, PathBuf), String> {
        if let Some(folder) = self.find(name, version) {
            let text = std::fs::read_to_string(folder.join(LIBRARY_FILE)).map_err(|error| format!("library `{name}` version {version} can't be read: {error}"))?;
            let library = load_library(&text).map_err(|problems| {
                let first: Vec<String> = problems.iter().take(3).map(|problem| format!("{} at {}", problem.message, if problem.pointer.is_empty() { "/" } else { &problem.pointer })).collect();
                let more = if problems.len() > 3 { format!(" and {} more", problems.len() - 3) } else { String::new() };
                format!("library `{name}` version {version} has problems in its {LIBRARY_FILE}: {}{more}", first.join("; "))
            })?;
            if (library.name.as_str(), library.version) != (name, version) {
                return Err(format!("the {LIBRARY_FILE} in {} is library `{}` version {}, not `{name}` version {version}", folder.display(), library.name, library.version));
            }
            return Ok((library, folder));
        }
        let wasm = self.models_folder.join(crate::library_wasm(name, version));
        let sources = self.models_folder.join(crate::library_folder(name)).join(format!("v{version}"));
        if wasm.is_file() || sources.is_dir() {
            let library = Library { name: name.to_string(), version, code: vec![name.to_string()], ..Library::default() };
            return Ok((library, self.models_folder.join(crate::library_folder(name))));
        }
        Err(format!("library `{name}` version {version} isn't installed: crabsim looked in {}", self.looked_in()))
    }

    fn looked_in(&self) -> String {
        let mut places = vec![self.models_folder.join(LIBRARIES_FOLDER).display().to_string()];
        places.extend(self.installed.iter().map(|root| root.display().to_string()));
        places.push(self.models_folder.join(crate::CODE_FOLDER).join(crate::LIBRARIES).display().to_string());
        places.join(", ")
    }
}

/// A library version a model uses, as loaded with it.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkedLibrary {
    /// The library as its file holds it, its classes named by their paths in it.
    pub library: Library,
    /// The folder its version was read from, holding its code module.
    pub folder: PathBuf,
    /// Who uses it: `None` for the model naming it in `libraries`, otherwise the library that
    /// builds on it, the first found.
    pub needed_by: Option<String>,
}

impl LinkedLibrary {
    /// Its code module's built `.wasm`: `<module>.wasm` in its folder, or phase 4's
    /// `code/lib/<name>/v<N>.wasm`.
    pub fn wasm(&self) -> PathBuf {
        let name = &self.library.name;
        let in_folder = self.folder.join(format!("{name}.wasm"));
        if in_folder.is_file() { in_folder } else { self.folder.join(format!("v{}.wasm", self.library.version)) }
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
    let (mut model, mut problems, broken) = crate::read::read(text);
    model.assign_streams();
    let (linked, found) = model.read_libraries(places);
    problems.extend(found);
    model.link(linked);
    problems.extend(model.check_with_libraries(&broken));
    problems.sort_by_key(|problem| crate::order(&problem.pointer));
    (model, problems)
}

impl Model {
    /// The model's own classes, without those of the libraries it uses.
    pub fn own_classes(&self) -> impl Iterator<Item = &crate::Class> {
        self.classes.iter().filter(|class| class.library.is_none())
    }

    /// The library a class comes from, if it comes from one the model uses.
    pub fn library_of(&self, class: &str) -> Option<&LinkedLibrary> {
        let name = self.class(class)?.library.as_deref()?;
        self.linked.iter().find(|linked| linked.library.name == name)
    }

    /// Every library version the model uses and the versions they build on, found in `places`,
    /// each once, the model's first in the order it names them; with a problem at the model's
    /// `libraries` entry for each that can't be found or read, a cycle, or two versions of one
    /// library meeting, which crabsim can't keep yet (PR M4).
    pub fn read_libraries(&self, places: &LibraryPlaces) -> (Vec<LinkedLibrary>, Vec<Problem>) {
        let mut linked: Vec<LinkedLibrary> = Vec::new();
        let mut problems = Vec::new();
        for (name, version) in &self.libraries {
            let pointer = format!("/libraries/{}", escape(name));
            let mut path = Vec::new();
            if let Err(message) = visit(places, name, *version, None, &mut path, &mut linked) {
                problems.push(Problem { pointer, name: None, message });
            }
        }
        // A library the model names that another brings first is the model's own all the same.
        for linked in &mut linked {
            if self.libraries.iter().any(|(name, _)| *name == linked.library.name) {
                linked.needed_by = None;
            }
        }
        (linked, problems)
    }

    /// Links the libraries' classes into the model, each class's path and every name in it of
    /// its own library's classes given the library's name in front, replacing those linked
    /// before.
    pub fn link(&mut self, linked: Vec<LinkedLibrary>) {
        self.classes.retain(|class| class.library.is_none());
        for library in &linked {
            let mut classes = Model { classes: library.library.classes.clone(), ..Model::default() };
            for path in library.library.classes.iter().map(|class| class.name.clone()) {
                classes.rename_class(&path, &library.library.path_in_model(&path));
            }
            for mut class in classes.classes {
                class.library = Some(library.library.name.clone());
                self.classes.push(class);
            }
        }
        self.linked = linked;
    }

    /// The model's problems with its libraries linked, a library class's pointing at the
    /// `libraries` entry that brings it, naming the class and where in its file the problem is.
    fn check_with_libraries(&self, broken: &crate::read::Broken) -> Vec<Problem> {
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
                let path = class.name.strip_prefix(&format!("{}{PATH_SEPARATOR}", library.name)).unwrap_or(&class.name);
                let in_file = library.classes.iter().position(|found| found.name == path).unwrap_or_default();
                let rest = problem.pointer.trim_start_matches(&format!("/classes/{index}"));
                let at = format!("/classes/{in_file}{rest}");
                let brought_by = self.brought_by(&library.name);
                Problem {
                    pointer: format!("/libraries/{}", escape(&brought_by)),
                    name: problem.name,
                    message: format!("library `{}` version {}, its class `{path}` at {at}: {}", library.name, library.version, problem.message),
                }
            })
            .collect()
    }

    /// The library the model names that brings `library`, itself or one building on it.
    pub(crate) fn brought_by(&self, library: &str) -> String {
        let mut at = library.to_string();
        for _ in 0..=self.linked.len() {
            match self.linked.iter().find(|linked| linked.library.name == at).and_then(|linked| linked.needed_by.clone()) {
                Some(by) => at = by,
                None => break,
            }
        }
        at
    }

    /// Upgrades the library `name` the model uses to `version`, found in `places`: every name of
    /// its classes, and of classes of the libraries it builds on whose versions change with it,
    /// is rewritten by the moves the versions between recorded, the model names the new version,
    /// and the libraries are linked again. Refused, the model unchanged, if a version can't be
    /// read or the model doesn't use the library at an older version.
    pub fn upgrade(&mut self, name: &str, version: u32, places: &LibraryPlaces) -> Result<(), String> {
        let Some(from) = self.library_version(name) else { return Err(format!("the model doesn't use the library `{name}`")) };
        if version <= from {
            return Err(format!("the model uses `{name}` version {from}: an upgrade goes to a later version"));
        }
        let mut moves: Vec<(String, Move)> = Vec::new();
        collect_moves(places, name, from, version, &mut moves, 0)?;
        for (library, step) in &moves {
            self.rename_class(&format!("{library}{PATH_SEPARATOR}{}", step.from), &format!("{library}{PATH_SEPARATOR}{}", step.to));
        }
        if let Some(entry) = self.libraries.iter_mut().find(|(library, _)| library == name) {
            entry.1 = version;
        }
        let (linked, problems) = self.read_libraries(places);
        if let Some(problem) = problems.first() {
            return Err(problem.message.clone());
        }
        self.link(linked);
        Ok(())
    }

    /// Copies the library class `class`, as the model names it (`robots/Welding/Robot cell`),
    /// into the model as its own unlinked class at its path in the library (`Welding/Robot
    /// cell`), with the classes of the same library it derives from, which it needs; each copy
    /// names the others by their new paths. Returns the copies' paths, the class's first.
    /// Refused if it isn't a library class or a path the copies take is taken.
    pub fn copy_into_model(&mut self, class: &str) -> Result<Vec<String>, String> {
        let Some(library) = self.library_of(class).map(|linked| linked.library.name.clone()) else {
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
        for (from, to) in chain.iter().zip(&copies) {
            copied.rename_class(from, to);
        }
        for mut copy in copied.classes {
            copy.library = None;
            let own = self.own_classes().count();
            self.classes.insert(own, copy);
        }
        Ok(copies)
    }
}

/// The pointer's class index, for `/classes/<index>...`.
fn class_index(pointer: &str) -> Option<usize> {
    pointer.strip_prefix("/classes/")?.split('/').next()?.parse().ok()
}

/// Reads `name` at `version` and, depth first, the versions it builds on, adding each to
/// `linked` once; `path` is the chain of libraries leading here, for finding a cycle.
fn visit(places: &LibraryPlaces, name: &str, version: u32, needed_by: Option<&str>, path: &mut Vec<String>, linked: &mut Vec<LinkedLibrary>) -> Result<(), String> {
    if let Some(at) = path.iter().position(|library| library == name) {
        let mut circle: Vec<&str> = path[at..].iter().map(String::as_str).collect();
        circle.push(name);
        return Err(format!("the libraries build on each other in a circle: {}", circle.join(" → ")));
    }
    if let Some(found) = linked.iter().find(|linked| linked.library.name == name) {
        if found.library.version == version {
            return Ok(());
        }
        let by = |who: Option<&str>| who.map_or("the model".to_string(), |library| format!("library `{library}`"));
        return Err(format!(
            "two versions of library `{name}` meet: {} uses version {} and {} uses version {version}, and crabsim can't keep both yet",
            by(found.needed_by.as_deref()),
            found.library.version,
            by(needed_by)
        ));
    }
    let (library, folder) = places.read(name, version)?;
    let dependencies = library.libraries.clone();
    linked.push(LinkedLibrary { library, folder, needed_by: needed_by.map(str::to_owned) });
    path.push(name.to_string());
    for (dependency, dependency_version) in dependencies {
        visit(places, &dependency, dependency_version, Some(name), path, linked)?;
    }
    path.pop();
    Ok(())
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
