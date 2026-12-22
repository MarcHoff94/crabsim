//! Which crabsim processes are still alive, so a run whose process ended before it did can be
//! found. Every catalogue that uses the results store holds an exclusive lock on a file of its own,
//! `.crabsim/processes/<id>.lock`, for as long as it lives, and each run records that id. The
//! operating system releases the lock however the process ends, even when it crashes or is
//! killed, so if another process can take the lock, the run's process is gone.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The folder of lock files inside `.crabsim`.
pub const PROCESSES_FOLDER: &str = "processes";

/// This process's lock, held until dropped.
pub(crate) struct ProcessLock {
    id: String,
    path: PathBuf,
    file: Option<File>,
}

impl ProcessLock {
    /// Takes a lock of this process's own in `crabsim_folder`.
    pub fn acquire(crabsim_folder: &Path) -> std::io::Result<ProcessLock> {
        let folder = crabsim_folder.join(PROCESSES_FOLDER);
        std::fs::create_dir_all(&folder)?;
        let started = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_nanos());
        let id = format!("{}-{started}", std::process::id());
        let path = folder.join(format!("{id}.lock"));
        let file = File::create_new(&path)?;
        file.try_lock().map_err(|error| match error {
            TryLockError::Error(error) => error,
            TryLockError::WouldBlock => std::io::Error::other("a new lock file is already locked"),
        })?;
        Ok(ProcessLock { id, path, file: Some(file) })
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

impl Drop for ProcessLock {
    fn drop(&mut self) {
        // Closing the file releases the lock, and on Windows a file can only go once it's closed.
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension(AGENT_EXTENSION));
    }
}

/// Whether the process with lock id `id` is still alive. A process whose lock file is gone, or
/// whose lock can be taken, has ended, and its lock file is removed. If the lock can't be tested,
/// the process counts as alive, so a run is never marked interrupted by mistake.
pub(crate) fn is_alive(crabsim_folder: &Path, id: &str) -> bool {
    // An agent through the CLI is no one process: the edit state keeps how long it lasts.
    if id.starts_with(crate::CLI_AGENT_PREFIX) {
        return true;
    }
    let path = crabsim_folder.join(PROCESSES_FOLDER).join(format!("{id}.lock"));
    let Ok(file) = File::options().read(true).write(true).open(&path) else {
        return path.exists();
    };
    match file.try_lock() {
        Ok(()) => {
            drop(file);
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(path.with_extension(AGENT_EXTENSION));
            let _ = std::fs::remove_file(path.with_extension(GIVEN_EXTENSION));
            false
        }
        Err(_) => true,
    }
}

/// Removes the lock files of processes that have ended, such as ones whose runs were forgotten.
pub(crate) fn tidy(crabsim_folder: &Path, own: &str) {
    let Ok(entries) = std::fs::read_dir(crabsim_folder.join(PROCESSES_FOLDER)) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(".lock").filter(|id| *id != own) {
            is_alive(crabsim_folder, id);
        }
    }
}

/// The extension of the file beside an agent's process lock naming the agent (ADR 0033).
const AGENT_EXTENSION: &str = "agent";

/// Notes beside the lock of the process `id` that it is the agent called `name`, as its harness
/// named it, so the CLI in that agent's shell finds it and acts as the same agent (ADR 0033).
pub(crate) fn note_agent(crabsim_folder: &Path, id: &str, name: &str) {
    let _ = std::fs::write(crabsim_folder.join(PROCESSES_FOLDER).join(format!("{id}.{AGENT_EXTENSION}")), name);
}

/// The extension of the file beside an agent's process lock naming the operations its profile
/// gives it beside everyone's (spec issue 353, PR E4), one a line.
const GIVEN_EXTENSION: &str = "given";

/// Notes beside the lock of the process `id` the operations its profile gives it, so the CLI in
/// that agent's shell, acting as the same agent, has them too.
pub(crate) fn note_given(crabsim_folder: &Path, id: &str, names: &[String]) {
    let _ = std::fs::write(crabsim_folder.join(PROCESSES_FOLDER).join(format!("{id}.{GIVEN_EXTENSION}")), names.join("\n"));
}

/// The operations the process `id`'s profile gives it, as `note_given` noted them.
pub(crate) fn given_to(crabsim_folder: &Path, id: &str) -> Vec<String> {
    std::fs::read_to_string(crabsim_folder.join(PROCESSES_FOLDER).join(format!("{id}.{GIVEN_EXTENSION}"))).map(|text| text.lines().map(str::trim).filter(|name| !name.is_empty()).map(str::to_string).collect()).unwrap_or_default()
}

/// The lock ids of the processes still alive that are the agent called `name`.
pub(crate) fn agents_named(crabsim_folder: &Path, name: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(crabsim_folder.join(PROCESSES_FOLDER)) else { return Vec::new() };
    let mut ids: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            let id = file.strip_suffix(&format!(".{AGENT_EXTENSION}"))?.to_string();
            let named = std::fs::read_to_string(entry.path()).ok()?;
            (named.trim() == name).then_some(id)
        })
        .filter(|id| is_alive(crabsim_folder, id))
        .collect();
    ids.sort();
    ids
}
