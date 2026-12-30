//! The small file beside an open crabsim file, `~$Seat line.crabsim`, as Office makes one: it names
//! the computer and the user who have the file open (ADR 0049, spec issue 478 F4), so that someone
//! else who opens it from a shared folder only looks at it.
//!
//! Every crabsim program of that user on that computer, the window, an agent's and the CLI, shares
//! an OS lock on it, and the last to end removes it. Whoever finds it naming someone else, but held
//! by nobody, takes it over: it was left by a crash, or copied along by a program such as OneDrive.

use serde::{Deserialize, Serialize};
use std::fs::{File, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the name begins with.
const PREFIX: &str = "~$";

/// How often it is tried while others look at it at the same moment.
const TRIES: usize = 25;

/// Who has a file open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Holder {
    pub computer: String,
    pub user: String,
    /// The hash of the folder their crabsim keeps its own files in, claims and locks among them:
    /// only programs that share it can work on one file together.
    home: String,
}

impl Holder {
    /// This user on this computer, whose crabsim's home is `home`.
    pub(crate) fn me(home: &Path) -> Holder {
        let named = |names: [&str; 2], otherwise: &str| names.iter().find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty())).unwrap_or_else(|| otherwise.to_string());
        let computer = std::fs::read_to_string("/proc/sys/kernel/hostname").ok().map(|name| name.trim().to_string()).filter(|name| !name.is_empty());
        let computer = computer.unwrap_or_else(|| named(["COMPUTERNAME", "HOSTNAME"], "another computer"));
        let home = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
        Holder { computer, user: named(["USERNAME", "USER"], "someone"), home: crate::edit::hash(&home.to_string_lossy())[..16].to_string() }
    }
}

/// The file beside a crabsim file, held until this is dropped.
pub(crate) struct Beside {
    path: PathBuf,
    file: File,
}

impl Drop for Beside {
    fn drop(&mut self) {
        // The last one removes it.
        let _ = self.file.unlock();
        if self.file.try_lock().is_ok() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// What came of taking it.
pub(crate) enum Taking {
    /// The file is this user's to change, held unless the drive knows no locks.
    Ours(Option<Beside>),
    /// Someone else has it open.
    Theirs(Holder),
    /// Nothing can be made beside the file.
    Unwritable,
}

/// The file beside the crabsim file at `path`.
pub(crate) fn beside(path: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(PREFIX);
    name.push(path.file_name().unwrap_or_default());
    path.with_file_name(name)
}

fn open(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.read(true).write(true).create(true).truncate(false);
    // Hidden, as Office's are.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::attributes(&mut options, 2);
    options.open(path)
}

fn holder_in(mut file: &File) -> Option<Holder> {
    let mut text = String::new();
    file.seek(SeekFrom::Start(0)).ok()?;
    file.take(10_000).read_to_string(&mut text).ok()?;
    serde_json::from_str(&text).ok()
}

/// Takes the crabsim file at `path` for `me`.
pub(crate) fn take(path: &Path, me: &Holder) -> Taking {
    let beside = beside(path);
    let mut theirs = None;
    for _ in 0..TRIES {
        let Ok(file) = open(&beside) else { return Taking::Unwritable };
        match file.try_lock_shared() {
            Ok(()) => {}
            // Someone is just taking it.
            Err(TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            Err(TryLockError::Error(error)) => {
                log::warn!("{} can't be locked, so nobody else is told that the file is open here: {error}", beside.display());
                return Taking::Ours(None);
            }
        }
        let holder = holder_in(&file);
        if holder.as_ref() == Some(me) {
            // Unless whoever held it last removed it meanwhile.
            if File::open(&beside).is_ok_and(|now| holder_in(&now).as_ref() == Some(me)) {
                return Taking::Ours(Some(Beside { path: beside, file }));
            }
            continue;
        }
        let _ = file.unlock();
        match file.try_lock() {
            // Nobody has it: it is taken over, and held with the next try.
            Ok(()) => {
                let text = serde_json::to_string(me).expect("a holder is JSON");
                let mut written = &file;
                if file.set_len(0).and_then(|()| written.seek(SeekFrom::Start(0))).and_then(|_| written.write_all(text.as_bytes())).is_err() {
                    return Taking::Unwritable;
                }
            }
            // Someone else holds it, or just looks who does.
            Err(_) => {
                theirs = holder.or(theirs);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    Taking::Theirs(theirs.unwrap_or_else(|| Holder { computer: "another computer".to_string(), user: "someone".to_string(), home: String::new() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holder(user: &str) -> Holder {
        Holder { computer: "PC-1".to_string(), user: user.to_string(), home: "0".to_string() }
    }

    fn place(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("crabsim-file-lock-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder.join("Seat line.crabsim")
    }

    #[test]
    fn one_users_programs_share_a_file_and_another_user_is_told_who_has_it() {
        let file = place("shared");
        let (ana, ben) = (holder("Ana"), holder("Ben"));
        let Taking::Ours(Some(window)) = take(&file, &ana) else { panic!("nobody has it") };
        let Taking::Ours(Some(agent)) = take(&file, &ana) else { panic!("it is Ana's too") };
        assert!(matches!(take(&file, &ben), Taking::Theirs(holder) if holder == ana));
        drop(window);
        assert!(matches!(take(&file, &ben), Taking::Theirs(holder) if holder == ana));
        drop(agent);
        assert!(!beside(&file).exists());
        assert!(matches!(take(&file, &ben), Taking::Ours(Some(_))));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn one_left_by_a_crash_counts_for_nothing() {
        let file = place("crash");
        std::fs::write(beside(&file), serde_json::to_string(&holder("Ana")).unwrap()).unwrap();
        assert!(matches!(take(&file, &holder("Ben")), Taking::Ours(Some(_))));
        std::fs::write(beside(&file), "{\"compu").unwrap();
        assert!(matches!(take(&file, &holder("Ben")), Taking::Ours(Some(_))));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
