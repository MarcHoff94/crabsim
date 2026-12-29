//! Whole folders of a project as what they hold: read from wherever they lie, a models folder or
//! crabsim's home (`TreeFolder`), and made somewhere else. A version of a library, a draft of one
//! and a model's own code are copied, hashed and packed so, never knowing what lies behind
//! (ADR 0049, spec issue 478).

use crabsim_model::TreeFolder;
use std::path::Path;

/// The files of a folder and those in it, each by its path from there, with `/`, and what it holds.
pub(crate) type Contents = Vec<(String, Vec<u8>)>;

/// The folder a build leaves in a crate's folder, which is never read or copied.
const BUILD_OUTPUT: &str = "target";

/// How many folders lie in one another at most: a link that leads round in a circle ends there.
const DEEPEST: usize = 32;

/// The paths of every file in `folder` and the folders in it, but what a build left, sorted.
pub(crate) fn files_of(folder: &TreeFolder) -> Vec<String> {
    let mut found = Vec::new();
    let mut waiting = vec![(String::new(), 0)];
    while let Some((at, depth)) = waiting.pop() {
        let inside = |name: String| if at.is_empty() { name } else { format!("{at}/{name}") };
        let here = folder.folder(&at);
        found.extend(here.files().into_iter().map(inside));
        if depth < DEEPEST {
            waiting.extend(here.folders().into_iter().filter(|name| name != BUILD_OUTPUT).map(|name| (inside(name), depth + 1)));
        }
    }
    found.sort();
    found
}

/// What `folder` holds, but what a build left.
pub(crate) fn contents_of(folder: &TreeFolder) -> std::io::Result<Contents> {
    files_of(folder).into_iter().map(|file| folder.read(&file).map(|bytes| (file, bytes))).collect()
}

/// `contents` in the folder called `name`.
pub(crate) fn within(name: &str, contents: Contents) -> impl Iterator<Item = (String, Vec<u8>)> {
    contents.into_iter().map(move |(file, bytes)| (format!("{name}/{file}"), bytes))
}

/// Writes `contents` into `folder` on the disk, made if it isn't there. A built module comes after
/// everything else, so it is never older than the sources beside it. A script, such as one of the
/// user's skills, can be run where systems ask for that, since `contents` say nothing of it.
pub(crate) fn write_into(folder: &Path, contents: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let is_module = |file: &str| file.ends_with(".wasm");
    let sources = contents.iter().filter(|(file, _)| !is_module(file));
    for (file, bytes) in sources.chain(contents.iter().filter(|(file, _)| is_module(file))) {
        let to = folder.join(file);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&to, bytes)?;
        #[cfg(unix)]
        if bytes.starts_with(b"#!") {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(())
}

/// Makes `folder` on the disk hold `contents`, written beside it and moved in place, so it is never
/// half there.
pub(crate) fn make_folder(folder: &Path, contents: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    let partial = folder.with_file_name(format!(".{}.partial", folder.file_name().and_then(|name| name.to_str()).unwrap_or("folder")));
    let _ = std::fs::remove_dir_all(&partial);
    let made = write_into(&partial, contents).and_then(|()| std::fs::rename(&partial, folder));
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&partial);
    }
    made
}

/// Writes `file` on the disk beside its place and moves it there, so nobody reads half of it.
pub(crate) fn write_file(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(".partial");
    let partial = file.with_file_name(name);
    let written = std::fs::write(&partial, bytes).and_then(|()| std::fs::rename(&partial, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}
