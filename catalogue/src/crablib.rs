//! Exporting and importing libraries (ADR 0040, spec issue 339, PR A3): a `.crablib` is one zip
//! file holding a library version and every version it builds on, each a library of its own laid
//! out as crabsim's home keeps them, `<name>/v<N>/`, with its `library.json`, its code module's
//! sources and its built `.wasm`, and `crablib.json` saying what made it: the crabsim version and
//! the versions of the library file format, the model file format and the code interface.
//! Another crabsim version warns; a newer format or interface is refused, saying why.
//!
//! Importing takes a `.crablib`, or a folder: an unzipped one, or one library version's folder
//! whose dependencies are installed already. It installs into crabsim's home. A version installed
//! already with the same files is passed over, however each was built, its module taken only where
//! it was built with later additions to the code interface; one with other files is a clash, answered per
//! version: keep both (the imported one becomes the library's next free version, and what the
//! import brings that builds on it names that version), replace, or use the existing one. The
//! project's own copies are never changed: a model keeps the version it was copied.
//! `export_library` and `import_library` are the user's; an agent proposes an import with a
//! request's `import_library`, its clashes answered, and the user's accepting it imports.

use crate::error::{ErrorKind, OperationError};
use crate::libraries::{installed_root, Held, Kin, known_versions, places, BUILT_IN_LIBRARY};
use crate::{entry, Audience, Catalogue, Effect, Entry, Operation};
use crate::contents::{contents_of, files_of};
use crabsim_model::{version_hash, ClashAnswer, ClashChoice, Library, LibraryPlaces, TreeFolder, LIBRARY_FILE, LIBRARY_FORMAT_VERSION};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<ExportLibrary>(), entry::<ImportLibrary>()]
}

/// A `.crablib`'s file extension.
pub const CRABLIB_EXTENSION: &str = "crablib";
/// What made a `.crablib`, at its root.
pub const MANIFEST_FILE: &str = "crablib.json";
/// The version of the `.crablib` layout this crabsim writes and reads.
const CRABLIB_FORMAT: u64 = 1;

/// What made a `.crablib`, and what it holds.
#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    crablib: u64,
    /// The library exported, and the version.
    library: String,
    version: u32,
    /// The crabsim version that exported it.
    crabsim: String,
    library_format: u64,
    model_format: u64,
    /// The code interface its modules were built against, `<version>.<addition>`.
    code_interface: String,
    /// Every library version it holds: the one exported first, then those it builds on.
    libraries: Vec<Versioned>,
    /// By what the library exported is told from another of its name (ADR 0049): its id, and the
    /// hash of each of its versions whoever exported it had. An older crabsim gives neither, and
    /// passes over them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    hashes: std::collections::BTreeMap<u32, String>,
}

/// A library at a version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Versioned {
    pub library: String,
    pub version: u32,
}

fn code_interface() -> String {
    format!("{}.{}", crabsim_code::INTERFACE_VERSION, crabsim_code::INTERFACE_ADDITION)
}

// --- exporting ---

/// Writes `library` at `version`, and every version it builds on, as a `.crablib` at `file`,
/// found where models find them: the project's copies, then crabsim's home. Returns the
/// versions written, the one exported first.
pub(crate) fn export(places: &LibraryPlaces, library: &str, version: u32, file: &Path) -> Result<Vec<Versioned>, OperationError> {
    let partial = file.with_extension(format!("{CRABLIB_EXTENSION}.partial"));
    let libraries = write(places, library, version, &partial)?;
    if let Err(error) = std::fs::rename(&partial, file) {
        let _ = std::fs::remove_file(&partial);
        return Err(OperationError::run_error(format!("{} can't be written: {error}", file.display())));
    }
    Ok(libraries)
}

/// `export`, straight into `file`, which is gone again if it can't be written whole.
pub(crate) fn write(places: &LibraryPlaces, library: &str, version: u32, file: &Path) -> Result<Vec<Versioned>, OperationError> {
    let mut found: Vec<(Versioned, TreeFolder)> = Vec::new();
    let mut waiting = vec![Versioned { library: library.to_string(), version }];
    while let Some(next) = waiting.pop() {
        if next.library == BUILT_IN_LIBRARY || found.iter().any(|(versioned, _)| *versioned == next) {
            continue;
        }
        let Some(folder) = places.find(&next.library, next.version) else {
            let needed = if next.library == library { String::new() } else { ", which the export builds on".to_string() };
            return Err(OperationError::invalid_input(format!("library `{}` version {} isn't installed{needed}", next.library, next.version)));
        };
        let text = folder.read_text(LIBRARY_FILE).map_err(|error| OperationError::run_error(format!("library `{}` version {} can't be read: {error}", next.library, next.version)))?;
        let read = crabsim_model::load_library(&text).map_err(|problems| OperationError::invalid_model(&format!("library `{}` version {}", next.library, next.version), &problems))?;
        waiting.extend(read.libraries.iter().map(|(dependency, at)| Versioned { library: dependency.clone(), version: *at }));
        found.push((next, folder));
    }
    let held = Held::by(places, library);
    let manifest = Manifest {
        crablib: CRABLIB_FORMAT,
        library: library.to_string(),
        version,
        crabsim: env!("CARGO_PKG_VERSION").to_string(),
        library_format: LIBRARY_FORMAT_VERSION,
        model_format: crabsim_model::FORMAT_VERSION,
        code_interface: code_interface(),
        libraries: found.iter().map(|(versioned, _)| versioned.clone()).collect(),
        id: held.id,
        hashes: held.hashes,
    };
    if let Err(error) = write_zip(file, &manifest, &found) {
        let _ = std::fs::remove_file(file);
        return Err(OperationError::run_error(format!("{} can't be written: {error}", file.display())));
    }
    Ok(manifest.libraries)
}

fn write_zip(file: &Path, manifest: &Manifest, found: &[(Versioned, TreeFolder)]) -> Result<(), String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut zip = zip::ZipWriter::new(std::fs::File::create(file).map_err(|error| error.to_string())?);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    zip.start_file(MANIFEST_FILE, options).map_err(|error| error.to_string())?;
    zip.write_all(serde_json::to_string_pretty(manifest).expect("a manifest is JSON").as_bytes()).map_err(|error| error.to_string())?;
    for (versioned, folder) in found {
        for relative in files_of(folder) {
            zip.start_file(format!("{}/v{}/{relative}", versioned.library, versioned.version), options).map_err(|error| error.to_string())?;
            zip.write_all(&folder.read(&relative).map_err(|error| format!("{}: {error}", folder.place_of(&relative).display()))?).map_err(|error| error.to_string())?;
        }
    }
    zip.finish().and_then(|file| Ok(file.sync_all()?)).map_err(|error| error.to_string())
}

/// What a `.crablib` says of the library exported into it, without unpacking it.
#[derive(Debug, Clone)]
pub(crate) struct Peek {
    pub library: String,
    pub version: u32,
    pub held: Held,
    pub description: Option<String>,
}

/// Looks into the `.crablib` at `file`. One an older crabsim exported says nothing of the library's
/// id, so its version is unpacked to work it out.
pub(crate) fn peek(file: &Path) -> Result<Peek, String> {
    #[derive(Deserialize)]
    struct Said {
        id: Option<String>,
        description: Option<String>,
    }
    let mut archive = zip::ZipArchive::new(std::fs::File::open(file).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    let mut text_of = |name: &str| -> Result<String, String> {
        let mut text = String::new();
        archive.by_name(name).map_err(|error| format!("its {name}: {error}"))?.read_to_string(&mut text).map_err(|error| format!("its {name}: {error}"))?;
        Ok(text)
    };
    let manifest: Manifest = serde_json::from_str(&text_of(MANIFEST_FILE)?).map_err(|error| format!("its {MANIFEST_FILE}: {error}"))?;
    let (library, version) = (manifest.library, manifest.version);
    let said: Said = serde_json::from_str(&text_of(&format!("{library}/v{version}/{LIBRARY_FILE}"))?).map_err(|error| format!("its {LIBRARY_FILE}: {error}"))?;
    let mut held = Held { id: manifest.id.or(said.id).filter(|id| crabsim_model::is_library_id(id)), hashes: manifest.hashes };
    if held.hashes.is_empty() {
        let scratch = Scratch::new(&std::env::temp_dir());
        unpack(file, &scratch.0)?;
        let unpacked = Held::in_folder(&scratch.0.join(&library).into(), &library);
        held = Held { id: held.id.or(unpacked.id), hashes: unpacked.hashes };
    }
    Ok(Peek { library, version, held, description: said.description })
}

/// A folder of its own to unpack into, gone with this.
struct Scratch(PathBuf);

impl Scratch {
    fn new(inside: &Path) -> Scratch {
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_nanos());
        Scratch(inside.join(format!("importing-{}-{since}-{}", std::process::id(), COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// --- reading what an import brings ---

/// The library versions an import brings, read and checked.
pub(crate) struct Bundle {
    /// Each version, in the order the `.crablib` lists them.
    items: Vec<Item>,
    /// What the import warns of, such as another crabsim version.
    pub warnings: Vec<String>,
    /// The folder a `.crablib` was unpacked into, removed with the bundle.
    _unpacked: Option<Scratch>,
}

struct Item {
    versioned: Versioned,
    folder: TreeFolder,
    library: Library,
}

/// Reads what `source` brings: a `.crablib`, unpacked into `scratch` first, an unpacked one, or a
/// library version's folder. Refused, saying why, for a newer format or code interface, a
/// library file with problems, or a version it builds on that neither it nor `places` has.
pub(crate) fn open(source: &Path, scratch: &Path, places: &LibraryPlaces) -> Result<Bundle, OperationError> {
    let shown = source.display();
    let (root, unpacked) = if source.is_file() {
        let folder = Scratch::new(scratch);
        unpack(source, &folder.0).map_err(|why| OperationError::invalid_input(format!("{shown} can't be read as a .{CRABLIB_EXTENSION}: {why}")))?;
        (folder.0.clone(), Some(folder))
    } else if source.is_dir() {
        (source.to_path_buf(), None)
    } else {
        return Err(OperationError::invalid_input(format!("there is no file or folder {shown}")));
    };
    let mut bundle = Bundle { items: Vec::new(), warnings: Vec::new(), _unpacked: unpacked };
    let listed: Vec<(Versioned, TreeFolder)> = if root.join(MANIFEST_FILE).is_file() {
        let text = std::fs::read_to_string(root.join(MANIFEST_FILE)).map_err(|error| OperationError::run_error(format!("{shown}'s {MANIFEST_FILE} can't be read: {error}")))?;
        let manifest: Manifest = serde_json::from_str(&text).map_err(|error| OperationError::invalid_input(format!("{shown}'s {MANIFEST_FILE} isn't one crabsim reads: {error}")))?;
        bundle.warnings = checked(&manifest, &shown.to_string())?;
        manifest.libraries.into_iter().map(|versioned| {
            let folder = LibraryPlaces::version_folder(&root, &versioned.library, versioned.version);
            (versioned, folder.into())
        }).collect()
    } else if root.join(LIBRARY_FILE).is_file() {
        let text = std::fs::read_to_string(root.join(LIBRARY_FILE)).map_err(|error| OperationError::run_error(format!("{shown}'s {LIBRARY_FILE} can't be read: {error}")))?;
        let read = crabsim_model::load_library(&text).map_err(|problems| OperationError::invalid_model(&format!("{shown}'s {LIBRARY_FILE}"), &problems))?;
        vec![(Versioned { library: read.name, version: read.version }, root.into())]
    } else {
        return Err(OperationError::invalid_input(format!("{shown} is neither a .{CRABLIB_EXTENSION} nor a folder holding {MANIFEST_FILE} or a library's {LIBRARY_FILE}")));
    };
    for (versioned, folder) in listed {
        let what = format!("library `{}` version {}", versioned.library, versioned.version);
        let text = folder.read_text(LIBRARY_FILE).map_err(|error| OperationError::invalid_input(format!("{shown} lists {what}, whose {LIBRARY_FILE} can't be read: {error}")))?;
        let library = crabsim_model::load_library(&text).map_err(|problems| OperationError::invalid_model(&format!("{what} in {shown}"), &problems))?;
        if library.name != versioned.library || library.version != versioned.version {
            return Err(OperationError::invalid_input(format!("{shown} lists {what}, but its {LIBRARY_FILE} is `{}` version {}", library.name, library.version)));
        }
        bundle.items.push(Item { versioned, folder, library });
    }
    let missing: Vec<String> = bundle
        .items
        .iter()
        .flat_map(|item| item.library.libraries.iter())
        .filter(|(name, at)| name != BUILT_IN_LIBRARY && !bundle.items.iter().any(|item| item.versioned.library == *name && item.versioned.version == *at) && places.find(name, *at).is_none())
        .map(|(name, at)| format!("`{name}` version {at}"))
        .collect();
    if !missing.is_empty() {
        return Err(OperationError::invalid_input(format!("{shown} builds on {}, which it doesn't hold and isn't installed: import that first, or export the library again with what it builds on", missing.join(", "))));
    }
    Ok(bundle)
}

/// Unpacks a zip into `folder`, refusing a name that would land outside it.
fn unpack(file: &Path, folder: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(file).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
        let Some(relative) = entry.enclosed_name() else {
            return Err(format!("it holds `{}`, a name outside the library", entry.name().map(|name| name.into_owned()).unwrap_or_default()));
        };
        let target = folder.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).map_err(|error| error.to_string())?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(|error| error.to_string())?;
        std::fs::write(&target, bytes).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Whether crabsim `theirs` came after `ours`. One whose version can't be read counts as newer.
fn is_newer(theirs: &str, ours: &str) -> bool {
    let numbers = |version: &str| version.split('.').map(|part| part.parse::<u64>().ok()).collect::<Option<Vec<u64>>>();
    numbers(theirs).is_none_or(|theirs| Some(theirs) > numbers(ours))
}

/// Refuses a `.crablib` of a newer format or code interface, and warns of a newer crabsim, which may
/// do what this one doesn't yet. What an older one made is read as any older library is.
fn checked(manifest: &Manifest, shown: &str) -> Result<Vec<String>, OperationError> {
    let newer = |what: &str, theirs: String, ours: String| OperationError::invalid_input(format!("{shown} was exported by crabsim {} with {what} {theirs}, and this crabsim reads {ours}: update crabsim to import it", manifest.crabsim));
    if manifest.crablib > CRABLIB_FORMAT {
        return Err(newer(".crablib version", manifest.crablib.to_string(), CRABLIB_FORMAT.to_string()));
    }
    if manifest.library_format > LIBRARY_FORMAT_VERSION {
        return Err(newer("library file format version", manifest.library_format.to_string(), LIBRARY_FORMAT_VERSION.to_string()));
    }
    if manifest.model_format > crabsim_model::FORMAT_VERSION {
        return Err(newer("model file format version", manifest.model_format.to_string(), crabsim_model::FORMAT_VERSION.to_string()));
    }
    let (major, addition) = manifest.code_interface.split_once('.').unwrap_or((manifest.code_interface.as_str(), "0"));
    let ours = code_interface();
    if major != crabsim_code::INTERFACE_VERSION.to_string() || addition.parse::<u32>().map_or(true, |addition| addition > crabsim_code::INTERFACE_ADDITION) {
        return Err(newer("code interface version", manifest.code_interface.clone(), ours));
    }
    let mut warnings = Vec::new();
    if is_newer(&manifest.crabsim, env!("CARGO_PKG_VERSION")) {
        warnings.push(format!("{shown} was exported by crabsim {}, and this is crabsim {}: its classes and code may work differently here", manifest.crabsim, env!("CARGO_PKG_VERSION")));
    }
    Ok(warnings)
}

// --- planning and importing ---

/// What importing does with a version the import brings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It wasn't installed: it is now.
    Added,
    /// Installed already with the same files, however its code was built.
    Same,
    /// Installed already with other files, and not answered: choose `keep_both`, `replace` or
    /// `use_existing`.
    Clash,
    /// Installed in place of the one there.
    Replaced,
    /// Installed beside the one there, as `installed_as`.
    KeptBoth,
    /// The one installed is kept, and what the import brings uses it.
    UsedExisting,
}

/// A version an import brings, and what importing does with it.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Imported {
    pub library: String,
    pub version: u32,
    pub outcome: Outcome,
    /// The version it is installed as, kept beside the one there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_as: Option<u32>,
}

/// What importing `bundle` into `installed` (crabsim's home's libraries) would do, given the
/// choices for clashes in `clashes`. Refused for a choice naming no clash.
pub(crate) fn plan(bundle: &Bundle, installed: &Path, places: &LibraryPlaces, clashes: &[ClashChoice]) -> Result<Vec<Imported>, OperationError> {
    let clashing = |item: &Item| {
        let there = TreeFolder::from(LibraryPlaces::version_folder(installed, &item.versioned.library, item.versioned.version));
        match there.has_file(LIBRARY_FILE) {
            false => None,
            true => Some(!crate::libraries::same_version(&there, &item.folder, &item.versioned.library)),
        }
    };
    for choice in clashes {
        let item = bundle.items.iter().find(|item| item.versioned.library == choice.library && item.versioned.version == choice.version);
        if !item.is_some_and(|item| clashing(item) == Some(true)) {
            return Err(OperationError::invalid_input(format!(
                "`{}` version {} isn't a clash of this import: the clashes are {}",
                choice.library,
                choice.version,
                listed_clashes(bundle.items.iter().filter(|item| clashing(item) == Some(true)).map(|item| &item.versioned))
            )));
        }
    }
    // One stating another id than the library installed under its name shares nothing but the name:
    // their versions are never mixed (ADR 0049).
    for item in &bundle.items {
        let name = &item.versioned.library;
        if let (Some(theirs), Some(ours)) = (&item.library.id, crabsim_model::library_id(&installed.join(name).into(), name))
            && *theirs != ours
        {
            return Err(OperationError::new(ErrorKind::AlreadyExists, format!("the import's library `{name}` is another one than the `{name}` installed here: they share only the name, so crabsim can't have both. Whoever made one of them can publish it as a library of its own under another name")));
        }
    }
    let mut taken: Vec<Versioned> = Vec::new();
    let mut planned = Vec::new();
    for item in &bundle.items {
        let Versioned { library, version } = item.versioned.clone();
        let (outcome, installed_as) = match clashing(item) {
            None => (Outcome::Added, None),
            Some(false) => (Outcome::Same, None),
            Some(true) => match clashes.iter().find(|choice| choice.library == library && choice.version == version).map(|choice| choice.choice) {
                None => (Outcome::Clash, None),
                Some(ClashAnswer::Replace) => (Outcome::Replaced, None),
                Some(ClashAnswer::UseExisting) => (Outcome::UsedExisting, None),
                Some(ClashAnswer::KeepBoth) => {
                    let mut known = known_versions(places, &library);
                    known.extend(bundle.items.iter().filter(|other| other.versioned.library == library).map(|other| other.versioned.version));
                    known.extend(taken.iter().filter(|other| other.library == library).map(|other| other.version));
                    let free = known.into_iter().max().unwrap_or(0) + 1;
                    taken.push(Versioned { library: library.clone(), version: free });
                    (Outcome::KeptBoth, Some(free))
                }
            },
        };
        planned.push(Imported { library, version, outcome, installed_as });
    }
    Ok(planned)
}

fn listed_clashes<'a>(clashes: impl Iterator<Item = &'a Versioned>) -> String {
    let said: Vec<String> = clashes.map(|versioned| format!("`{}` version {}", versioned.library, versioned.version)).collect();
    if said.is_empty() { "none".to_string() } else { said.join(", ") }
}

/// The clashes a plan leaves unanswered, in words, with how to answer them, if any.
pub(crate) fn unanswered(planned: &[Imported], how: &str) -> Option<String> {
    let clashes: Vec<Versioned> = planned.iter().filter(|imported| imported.outcome == Outcome::Clash).map(|imported| Versioned { library: imported.library.clone(), version: imported.version }).collect();
    (!clashes.is_empty()).then(|| {
        format!(
            "{} {} installed already with other files: {how}, each `keep_both` (the imported one installed as the next free version), `replace` or `use_existing`",
            listed_clashes(clashes.iter()),
            if clashes.len() == 1 { "is" } else { "are" }
        )
    })
}

/// Installs what `planned` adds, replaces or keeps beside into `installed`, each version written
/// beside its place first and moved in, what the import brings that builds on a version kept
/// beside naming the version it is installed as.
pub(crate) fn install(bundle: &Bundle, planned: &[Imported], installed: &Path) -> Result<(), OperationError> {
    let renamed: Vec<(&str, u32, u32)> = planned.iter().filter_map(|imported| Some((imported.library.as_str(), imported.version, imported.installed_as?))).collect();
    for (item, imported) in bundle.items.iter().zip(planned) {
        if !matches!(imported.outcome, Outcome::Added | Outcome::Replaced | Outcome::KeptBoth) {
            continue;
        }
        let version = imported.installed_as.unwrap_or(imported.version);
        let what = format!("library `{}` version {version}", imported.library);
        let failed = |error: std::io::Error| OperationError::run_error(format!("{what} can't be installed in crabsim's home: {error}"));
        let target = LibraryPlaces::version_folder(installed, &imported.library, version);
        let mut contents = contents_of(&item.folder).map_err(failed)?;
        let renames = |name: &str, at: u32| renamed.iter().find(|(library, from, _)| *library == name && *from == at).map(|(_, _, to)| *to);
        if imported.installed_as.is_some() || item.library.libraries.iter().any(|(name, at)| renames(name, *at).is_some()) {
            let mut library = item.library.clone();
            library.version = version;
            for (name, at) in &mut library.libraries {
                if let Some(to) = renames(name, *at) {
                    *at = to;
                }
            }
            contents.retain(|(file, _)| file != LIBRARY_FILE);
            contents.push((LIBRARY_FILE.to_string(), library.save().into_bytes()));
        }
        // Written before the one there goes, so a full disk takes nothing away.
        let staging = target.with_file_name(format!(".v{version}.importing"));
        let _ = std::fs::remove_dir_all(&staging);
        crate::contents::write_into(&staging, &contents).map_err(failed)?;
        if imported.outcome == Outcome::Replaced {
            std::fs::remove_dir_all(&target).map_err(failed)?;
        }
        std::fs::rename(&staging, &target).map_err(failed)?;
    }
    Ok(())
}

/// What the user's or an accepted request's import did, or would do.
#[derive(Serialize, JsonSchema)]
pub struct ImportOutput {
    /// Each version the import brings, the one exported first, and what importing did with it.
    pub libraries: Vec<Imported>,
    /// Whether anything was imported: not while a clash is unanswered.
    pub imported: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Takes the built module of each version `planned` finds the same from `bundle` where the one
/// `installed` has none or one built with fewer additions to the code interface, so what needs a
/// newer build runs without Rust. Returns what it took, in words.
fn take_newer_builds(bundle: &Bundle, planned: &[Imported], installed: &Path) -> Result<Vec<String>, OperationError> {
    let mut taken = Vec::new();
    for (item, _) in bundle.items.iter().zip(planned).filter(|(_, imported)| imported.outcome == Outcome::Same) {
        let Versioned { library, version } = &item.versioned;
        let module = format!("{library}.wasm");
        let ours = LibraryPlaces::version_folder(installed, library, *version).join(&module);
        let (theirs, there) = (item.folder.read(&module).ok(), std::fs::read(&ours).ok());
        let built = |wasm: &Option<Vec<u8>>| wasm.as_ref().and_then(|bytes| crabsim_code::Library::addition_of(bytes));
        if let Some(bytes) = &theirs
            && built(&theirs) > built(&there)
            && built(&theirs) <= Some(crabsim_code::INTERFACE_ADDITION)
        {
            crate::contents::write_file(&ours, bytes).map_err(|error| OperationError::run_error(format!("library `{library}` version {version}'s code module can't be installed in crabsim's home: {error}")))?;
            taken.push(format!("library `{library}` version {version} was installed already, and its code as built by a newer crabsim was taken from the import"));
        }
    }
    Ok(taken)
}

/// Imports `source` into crabsim's home, as the user or an accepted request does: refused, saying
/// why, as `open` and `plan` are; with a clash unanswered, imports nothing and says which.
pub(crate) fn import_from(catalogue: &Catalogue, source: &Path, clashes: &[ClashChoice]) -> Result<ImportOutput, OperationError> {
    let places = places(catalogue);
    let installed = installed_root(catalogue.home());
    let bundle = open(source, &catalogue.project().work_folder(), &places)?;
    let _lock = lock(catalogue.home()).map_err(|error| OperationError::run_error(format!("nothing can be installed in crabsim's home: {error}")))?;
    let planned = plan(&bundle, &installed, &places, clashes)?;
    let imported = !planned.iter().any(|imported| imported.outcome == Outcome::Clash);
    let mut warnings = bundle.warnings.clone();
    if imported {
        install(&bundle, &planned, &installed)?;
        warnings.extend(take_newer_builds(&bundle, &planned, &installed)?);
    }
    Ok(ImportOutput { libraries: planned, imported, warnings })
}

/// Held while something is installed in crabsim's `home`, one import at a time over every crabsim.
fn lock(home: &Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(home)?;
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(home.join("libraries.lock"))?;
    lock.lock()?;
    Ok(lock)
}

/// Installs `library` version `version` from the `.crablib` at `file` in crabsim's `home`, with what it
/// builds on, for `places` having `ours` of it already. Refused, saying why, if the file holds
/// something else, or a version that is there with other files.
pub(crate) fn bring(places: &LibraryPlaces, home: &Path, file: &Path, library: &str, version: u32, ours: &Held) -> Result<(), String> {
    let bundle = open(file, &std::env::temp_dir(), places).map_err(|error| error.to_string())?;
    let shown = file.display();
    let Some(item) = bundle.items.iter().find(|item| item.versioned.library == library && item.versioned.version == version) else {
        return Err(format!("{shown} doesn't hold `{library}` version {version}"));
    };
    let hash = version_hash(&item.folder, library).ok_or_else(|| format!("{shown} can't be read whole"))?;
    let theirs = Held { id: item.library.id.clone().or_else(|| (version == 1).then(|| hash[..32].to_string())), hashes: [(version, hash)].into() };
    if ours.is_here() && ours.kin(&theirs) == Kin::Another {
        return Err(format!("{shown} holds another library called `{library}`"));
    }
    let _lock = lock(home).map_err(|error| format!("nothing can be installed in crabsim's home: {error}"))?;
    let installed = installed_root(home);
    let planned = plan(&bundle, &installed, places, &[]).map_err(|error| error.to_string())?;
    if let Some(clashes) = unanswered(&planned, "import the file and answer for each") {
        return Err(format!("{shown}: {clashes}"));
    }
    install(&bundle, &planned, &installed).map_err(|error| error.to_string())
}

/// Imports what an accepted request's `import_library` names, refused, the request waiting, if
/// it can't be: the file is gone, or a clash came about since that it doesn't answer.
pub(crate) fn accept_import(catalogue: &Catalogue, import: &crabsim_model::ImportLibrary) -> Result<ImportOutput, OperationError> {
    let waiting = crate::libraries::STAYS_WAITING;
    let source = beside_the_file(catalogue.project().root(), &import.file).map_err(|why| OperationError::invalid_input(format!("{why}{waiting}")))?;
    let output = import_from(catalogue, &source, &import.clashes).map_err(|mut error| {
        error.message += waiting;
        error
    })?;
    if let Some(said) = unanswered(&output.libraries, "accept it with your own `clashes`, or ask for changes, and the agent answers them") {
        return Err(OperationError::invalid_input(format!("importing `{}`: {said}{waiting}", import.file)));
    }
    Ok(output)
}

/// The file or folder `file` names: absolute, or beside the crabsim file.
fn located(catalogue: &Catalogue, file: &str) -> PathBuf {
    let path = Path::new(file);
    if path.is_absolute() { path.to_path_buf() } else { catalogue.project().root().join(path) }
}

/// Where a request finds the `.crablib` it names, beside the crabsim file
/// `project` is in, and a folder on the disk to unpack it in.
pub(crate) fn around(project: &TreeFolder) -> (PathBuf, PathBuf) {
    let place = project.place();
    match place.parent().filter(|_| place.is_file()) {
        Some(folder) => (folder.to_path_buf(), std::env::temp_dir()),
        None => (place, project.place_of(crate::project::CRABSIM_FOLDER)),
    }
}

/// The `.crablib` or folder an agent's request names, which lies beside the crabsim file.
pub(crate) fn beside_the_file(folder: &Path, file: &str) -> Result<PathBuf, String> {
    let path = Path::new(file);
    let inside = !path.is_absolute() && path.components().all(|part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir));
    let located = folder.join(path);
    if !inside || !located.exists() {
        return Err(format!("`{file}` isn't a .{CRABLIB_EXTENSION} or folder beside the crabsim file: name one by its path there, such as `robots-v2.{CRABLIB_EXTENSION}`"));
    }
    Ok(located)
}

// --- export_library ---

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportLibraryInput {
    /// The library's name.
    pub library: String,
    /// The version, the latest installed if left out.
    pub version: Option<u32>,
    /// Where to write the `.crablib`: absolute, or beside the crabsim file; `<library>-v<version>.crablib`
    /// beside the crabsim file if left out.
    pub file: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ExportLibraryOutput {
    /// The `.crablib` written.
    pub file: String,
    /// Each library version it holds: the one exported first, then those it builds on.
    pub libraries: Vec<Versioned>,
}

pub struct ExportLibrary;

impl Operation for ExportLibrary {
    const NAME: &'static str = "export_library";
    const DESCRIPTION: &'static str = "For the user: writes an installed library version as one `.crablib` file (ADR 0040), with every version it builds on as a library of its own, their sources and built modules, and the crabsim version and formats that made it, for another crabsim's import_library.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    type Input = ExportLibraryInput;
    type Output = ExportLibraryOutput;

    fn run(catalogue: &Catalogue, input: ExportLibraryInput) -> Result<ExportLibraryOutput, OperationError> {
        if input.library == BUILT_IN_LIBRARY {
            return Err(OperationError::invalid_input(format!("`{BUILT_IN_LIBRARY}` is crabsim's built-in classes, which every crabsim has")));
        }
        let places = places(catalogue);
        let installed = crate::libraries::installed_versions(&places, &input.library);
        let Some(version) = input.version.or_else(|| installed.last().copied()) else {
            return Err(OperationError::invalid_input(format!("no version of library `{}` is installed", input.library)));
        };
        let file = located(catalogue, &input.file.unwrap_or_else(|| format!("{}-v{version}.{CRABLIB_EXTENSION}", input.library)));
        let libraries = export(&places, &input.library, version, &file)?;
        Ok(ExportLibraryOutput { file: file.display().to_string(), libraries })
    }
}

// --- import_library ---

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportLibraryInput {
    /// A `.crablib`, an unpacked one, or a library version's folder: absolute, or beside
    /// the crabsim file.
    pub file: String,
    /// For each version installed already with other files: `keep_both`, `replace` or
    /// `use_existing`.
    #[serde(default)]
    pub clashes: Vec<ClashChoice>,
}

pub struct ImportLibrary;

impl Operation for ImportLibrary {
    const NAME: &'static str = "import_library";
    const DESCRIPTION: &'static str = "For the user: installs the libraries of a `.crablib`, or of a folder, into crabsim (ADR 0040): each version not installed is added, one installed with the same files, however built, passed over. One installed with other files is a clash: answer each in `clashes`, `keep_both` (the imported one becomes the library's next free version), `replace` or `use_existing`; while one is unanswered, nothing is imported and `libraries` says which. Another crabsim version warns; a newer format is refused. Models keep their copies. An agent asks for it with a request's `import_library`.";
    const EFFECT: Effect = Effect::Destructive;
    const AUDIENCE: Audience = Audience::User;
    type Input = ImportLibraryInput;
    type Output = ImportOutput;

    fn run(catalogue: &Catalogue, input: ImportLibraryInput) -> Result<ImportOutput, OperationError> {
        import_from(catalogue, &located(catalogue, &input.file), &input.clashes)
    }
}
