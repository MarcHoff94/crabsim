//! The folder a crabsim file lies in, or a single model file run on its own: CSV files that code and
//! tables read and write lie there (ADR 0047, ADR 0049), and `export_model` writes into its `exports`.
//! Nothing an operation or code names reaches outside it, through `..`, an absolute path or a link.

use crate::error::OperationError;
use crate::project::{in_libraries, is_work_folder, is_libraries_folder, outside, relative_path};
use std::path::{Path, PathBuf};

/// The folder beside a crabsim file where `export_model` writes. Nothing else is written there.
pub const EXPORTS_FOLDER: &str = "exports";

/// The only kinds of file written in `exports`.
const EXPORT_EXTENSIONS: [&str; 3] = ["cypher", "csv", "graphml"];

#[derive(Debug, Clone)]
pub(crate) struct Beside {
    /// Canonical, so every path inside it can be compared with it after following links.
    folder: PathBuf,
}

impl Beside {
    /// `folder` is canonical, as a crabsim file's own path is.
    pub(crate) fn at(folder: PathBuf) -> Beside {
        Beside { folder }
    }

    /// The folder a single model file is in, for a run of it alone.
    pub(crate) fn open(folder: &Path) -> std::io::Result<Beside> {
        std::fs::canonicalize(folder).map(Beside::at)
    }

    pub(crate) fn folder(&self) -> &Path {
        &self.folder
    }

    /// The CSV file at `path` inside the folder, to read a table's rows from or write them to (ADR 0044): relative,
    /// staying inside the folder after following links and out of `.crabsim`.
    pub(crate) fn csv_file(&self, path: &str) -> Result<PathBuf, OperationError> {
        let relative = relative_path(path)?;
        self.inside(path, &relative)
    }

    /// The one name of the CSV file that user code calls `name` (ADR 0047), relative and with links
    /// followed, whichever way it is written and whether it is there or not, or why code may not use it.
    pub(crate) fn code_file(&self, name: &str) -> Result<String, String> {
        let is_csv = |path: &Path| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("csv"));
        let not_csv = || format!("`{name}` isn't a CSV file: code reads and writes files ending in .csv, such as `orders.csv`");
        let outside = |_| format!("`{name}` isn't a file code may use: it reads and writes those beside the crabsim file, or in folders there, such as `orders.csv` or `data/orders.csv`, and none of crabsim's own there");
        let relative = relative_path(name).map_err(outside)?;
        if !is_csv(&relative) {
            return Err(not_csv());
        }
        let full = self.inside(name, &relative).map_err(outside)?;
        let (existing, real) = self.nearest(name, &full).map_err(outside)?;
        let real = real.join(full.strip_prefix(&existing).unwrap_or(Path::new("")));
        let inside = real.strip_prefix(&self.folder).unwrap_or(&relative);
        // Nothing beside a file belongs to these names of a project's tree.
        if inside.components().next().is_some_and(|first| is_libraries_folder(first.as_os_str())) {
            return Err(outside(in_libraries(name)));
        }
        if !is_csv(inside) {
            return Err(not_csv());
        }
        Ok(relative_name(inside))
    }

    /// The export file at `path` inside `exports`, which may not exist yet. `path` must be
    /// relative, end in `.cypher`, `.csv` or `.graphml`, and stay inside `exports` after following
    /// links.
    pub(crate) fn export_file(&self, path: &str) -> Result<PathBuf, OperationError> {
        let relative = relative_path(path)?;
        if !relative.extension().is_some_and(|extension| EXPORT_EXTENSIONS.iter().any(|allowed| extension.eq_ignore_ascii_case(allowed))) {
            return Err(OperationError::invalid_input(format!("`{path}` isn't an export: exports end in .cypher, .csv or .graphml")));
        }
        let full = self.folder.join(EXPORTS_FOLDER).join(&relative);
        let named = format!("{EXPORTS_FOLDER}/{path}");
        let real = self.nearest_real(&named, &full)?;
        // Before the first export there is no `exports` yet, so the nearest real folder is the one the
        // file lies in. Otherwise it must be `exports` or inside it, not a folder a link
        // in `exports` leads to.
        let Ok(inside) = real.strip_prefix(&self.folder) else { return Err(outside(&named)) };
        let first = inside.components().next();
        if first.is_some_and(|first| !is_exports_folder(first.as_os_str())) {
            return Err(outside(&named));
        }
        Ok(full)
    }

    /// The nearest part of `full` that exists, followed through any links.
    fn nearest_real(&self, path: &str, full: &Path) -> Result<PathBuf, OperationError> {
        self.nearest(path, full).map(|(_, real)| real)
    }

    /// The nearest part of `full` that exists, as given and followed through any links.
    fn nearest(&self, path: &str, full: &Path) -> Result<(PathBuf, PathBuf), OperationError> {
        let mut existing = full;
        loop {
            match std::fs::canonicalize(existing) {
                Ok(real) => return Ok((existing.to_path_buf(), real)),
                // A link to nothing may lead anywhere, and writing to it would make what it names.
                Err(_) if std::fs::symlink_metadata(existing).is_ok() => return Err(outside(path)),
                Err(_) => match existing.parent() {
                    Some(parent) => existing = parent,
                    None => return Err(outside(path)),
                },
            }
        }
    }

    /// `relative` joined to the folder, checked to stay inside it once links are followed.
    fn inside(&self, path: &str, relative: &Path) -> Result<PathBuf, OperationError> {
        // As given, so a path into `exports` is refused before it exists too, and after
        // following links.
        if relative.components().next().is_some_and(|first| is_exports_folder(first.as_os_str())) {
            return Err(outside(path));
        }
        let full = self.folder.join(relative);
        let real = self.nearest_real(path, &full)?;
        let Ok(inside) = real.strip_prefix(&self.folder) else { return Err(outside(path)) };
        if inside.components().next().is_some_and(|first| is_work_folder(first.as_os_str()) || is_exports_folder(first.as_os_str())) {
            return Err(outside(path));
        }
        Ok(full)
    }
}

/// A relative path as an operation names it, with `/` between parts.
fn relative_name(path: &Path) -> String {
    path.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

pub(crate) fn is_exports_folder(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().eq_ignore_ascii_case(EXPORTS_FOLDER)
}
