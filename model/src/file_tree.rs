//! Where a project's files are read from (ADR 0049, spec issue 478, F2): the caller gives a
//! [`TreeFolder`], and the model crate reads library versions, code modules and layouts from it by
//! their paths inside, never knowing whether they lie in a models folder on the disk or in a
//! crabsim file. A path on the disk is a `TreeFolder` too, so a caller with a folder gives its path.
//!
//! Paths inside a tree are written with `/` between their parts, `libraries/robots/v2/library.json`,
//! on every system, and `""` is the tree itself.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// The folder a build leaves in a crate's folder, which is never read or copied.
const BUILD_OUTPUT: &str = "target";

/// How many folders lie in one another at most: a link that leads round in a circle ends there.
const DEEPEST: usize = 32;

/// How big a file is and when it was last changed, by which whoever remembers something of a file
/// knows whether to read it again. Every write gives another stamp, so a time is as fine as the
/// disk's, never whole seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    /// None where the disk keeps no times, which leaves open whether the file changed: a built module
    /// without one counts as older than its sources.
    pub modified: Option<SystemTime>,
}

/// A tree of files, read by their paths inside it. What the model crate needs of a models folder or
/// a crabsim file, and nothing for writing: files with a history are saved in one place (ADR 0048).
///
/// A loaded [`Model`](crate::Model) keeps the trees its libraries came from, to read their code
/// modules later, so an implementation is shared between threads and may outlive the call.
pub trait FileTree: Send + Sync {
    /// A file's bytes. [`io::ErrorKind::NotFound`] when there is none.
    fn read(&self, path: &str) -> io::Result<Vec<u8>>;

    /// Whether there is a file at `path`.
    fn has_file(&self, path: &str) -> bool;

    /// Whether there is a folder at `path`.
    fn has_folder(&self, path: &str) -> bool;

    /// The names of the files lying directly in `folder`, in any order. None when it isn't there.
    fn files(&self, folder: &str) -> Vec<String>;

    /// The names of the folders lying directly in `folder`, in any order. None when it isn't there.
    fn folders(&self, folder: &str) -> Vec<String>;

    /// The size and time of the file at `path`, if there is one.
    fn stamp(&self, path: &str) -> Option<Stamp>;

    /// Where `path` is, to say it to a person and to tell two places apart: on the disk its whole
    /// path. It needn't be one the disk can open.
    fn place(&self, path: &str) -> PathBuf;
}

/// A folder on the disk.
struct OnDisk(PathBuf);

impl OnDisk {
    /// The names of what lies directly in `folder` and is as `kind` says, any link followed.
    fn names(&self, folder: &str, kind: impl Fn(&Path) -> bool) -> Vec<String> {
        let entries = std::fs::read_dir(self.place(folder)).into_iter().flatten().flatten();
        entries.filter(|entry| kind(&entry.path())).map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
    }
}

impl FileTree for OnDisk {
    fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        std::fs::read(self.place(path))
    }

    fn has_file(&self, path: &str) -> bool {
        self.place(path).is_file()
    }

    fn has_folder(&self, path: &str) -> bool {
        self.place(path).is_dir()
    }

    fn files(&self, folder: &str) -> Vec<String> {
        self.names(folder, Path::is_file)
    }

    fn folders(&self, folder: &str) -> Vec<String> {
        self.names(folder, Path::is_dir)
    }

    fn stamp(&self, path: &str) -> Option<Stamp> {
        let about = std::fs::metadata(self.place(path)).ok().filter(std::fs::Metadata::is_file)?;
        Some(Stamp { size: about.len(), modified: about.modified().ok() })
    }

    fn place(&self, path: &str) -> PathBuf {
        let mut place = self.0.clone();
        place.extend(path.split('/').filter(|part| !part.is_empty()));
        place
    }
}

/// A folder in a [`FileTree`], which paths are read from. Two are equal when they are the same place.
#[derive(Clone)]
pub struct TreeFolder {
    tree: Arc<dyn FileTree>,
    /// Its path in the tree, `""` for the tree itself.
    path: String,
}

impl TreeFolder {
    /// The whole of `tree`.
    pub fn new(tree: Arc<dyn FileTree>) -> TreeFolder {
        TreeFolder { tree, path: String::new() }
    }

    /// The folder at `path` inside this one, there or not.
    pub fn folder(&self, path: &str) -> TreeFolder {
        TreeFolder { tree: self.tree.clone(), path: self.inside(path) }
    }

    /// A file's bytes. [`io::ErrorKind::NotFound`] when there is none.
    pub fn read(&self, path: &str) -> io::Result<Vec<u8>> {
        self.tree.read(&self.inside(path))
    }

    /// A file's text. [`io::ErrorKind::InvalidData`] when it isn't UTF-8.
    pub fn read_text(&self, path: &str) -> io::Result<String> {
        String::from_utf8(self.read(path)?).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "stream did not contain valid UTF-8"))
    }

    pub fn has_file(&self, path: &str) -> bool {
        self.tree.has_file(&self.inside(path))
    }

    pub fn has_folder(&self, path: &str) -> bool {
        self.tree.has_folder(&self.inside(path))
    }

    /// The names of the files lying directly in it, sorted. None when it isn't there.
    pub fn files(&self) -> Vec<String> {
        let mut files = self.tree.files(&self.path);
        files.sort();
        files
    }

    /// The names of the folders lying directly in it, sorted. None when it isn't there.
    pub fn folders(&self) -> Vec<String> {
        let mut folders = self.tree.folders(&self.path);
        folders.sort();
        folders
    }

    /// The names of the files lying directly in it with this extension, in any capitals, sorted.
    pub fn files_ending(&self, extension: &str) -> Vec<String> {
        let mut files = self.files();
        files.retain(|file| Path::new(file).extension().is_some_and(|end| end.eq_ignore_ascii_case(extension)));
        files
    }

    /// The paths of every file in it and in the folders in it, but what a build left, sorted.
    pub fn all_files(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut waiting = vec![(String::new(), 0)];
        while let Some((at, depth)) = waiting.pop() {
            let inside = |name: String| if at.is_empty() { name } else { format!("{at}/{name}") };
            let here = self.folder(&at);
            found.extend(here.files().into_iter().map(inside));
            if depth < DEEPEST {
                waiting.extend(here.folders().into_iter().filter(|name| name != BUILD_OUTPUT).map(|name| (inside(name), depth + 1)));
            }
        }
        found.sort();
        found
    }

    /// The size and time of the file at `path`, if there is one.
    pub fn stamp(&self, path: &str) -> Option<Stamp> {
        self.tree.stamp(&self.inside(path))
    }

    /// Where it is, as [`FileTree::place`] says.
    pub fn place(&self) -> PathBuf {
        self.tree.place(&self.path)
    }

    /// Where `path` in it is, as [`FileTree::place`] says.
    pub fn place_of(&self, path: &str) -> PathBuf {
        self.tree.place(&self.inside(path))
    }

    fn inside(&self, path: &str) -> String {
        match (self.path.is_empty(), path.is_empty()) {
            (true, _) => path.to_string(),
            (_, true) => self.path.clone(),
            _ => format!("{}/{path}", self.path),
        }
    }
}

impl PartialEq for TreeFolder {
    fn eq(&self, other: &TreeFolder) -> bool {
        self.place() == other.place()
    }
}

impl std::fmt::Debug for TreeFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("TreeFolder").field(&self.place()).finish()
    }
}

impl From<PathBuf> for TreeFolder {
    fn from(folder: PathBuf) -> TreeFolder {
        TreeFolder::new(Arc::new(OnDisk(folder)))
    }
}

impl From<&PathBuf> for TreeFolder {
    fn from(folder: &PathBuf) -> TreeFolder {
        folder.clone().into()
    }
}

impl From<&Path> for TreeFolder {
    fn from(folder: &Path) -> TreeFolder {
        folder.to_path_buf().into()
    }
}

impl From<&TreeFolder> for TreeFolder {
    fn from(folder: &TreeFolder) -> TreeFolder {
        folder.clone()
    }
}
