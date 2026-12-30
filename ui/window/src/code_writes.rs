//! The CSV files that code writes while a run goes on in the window (ADR 0047, spec issue 447, F5).
//! A session gives each out when shown time gets to its write; here they are written away from the
//! drawing thread, one after the other, and what came of each is kept for the Log tab, since code
//! can't be told any more. Plain Rust with no egui types.

use crabsim::{SimTime, WrittenFile};
use crabsim_catalogue::Project;
use crabsim_chat::Waker;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;

/// A file the code of the last run wrote, as its last write left it.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub file: Arc<str>,
    /// When in the run it was last written.
    pub time: SimTime,
    /// Why it couldn't be, if so.
    pub why_not: Option<String>,
}

struct Waiting {
    project: Project,
    run: u64,
    written: WrittenFile,
}

#[derive(Default)]
struct Queue {
    waiting: VecDeque<Waiting>,
    /// Whether a thread writes what waits.
    at_work: bool,
    came: Vec<(u64, Written)>,
}

/// Writes files one after the other, and keeps what came of them.
#[derive(Default)]
pub struct CodeWrites {
    queue: Arc<Mutex<Queue>>,
    thread: Option<JoinHandle<()>>,
    /// Counts the runs, for what is given next.
    run: u64,
    /// The run `files` are of.
    files_of: u64,
    files: Vec<Written>,
}

fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl CodeWrites {
    /// Writes `written` beside the `project`'s crabsim file, after what was given before it. Of a file written
    /// again before its turn came only the newest is, so that a run that writes faster than the disk
    /// doesn't pile them up.
    pub fn give(&mut self, project: &Project, written: Vec<WrittenFile>, waker: Option<Waker>) {
        if written.is_empty() {
            return;
        }
        let mut queue = locked(&self.queue);
        for written in written {
            queue.waiting.retain(|other| other.written.file != written.file || other.project.path() != project.path());
            queue.waiting.push_back(Waiting { project: project.clone(), run: self.run, written });
        }
        if std::mem::replace(&mut queue.at_work, true) {
            return;
        }
        drop(queue);
        let given = self.queue.clone();
        let work = move || write_all(&given, waker.as_ref());
        // Without a thread they are written here: late beats never.
        self.thread = match std::thread::Builder::new().name("writing code's files".into()).spawn(work) {
            Ok(thread) => Some(thread),
            Err(_) => {
                write_all(&self.queue, None);
                None
            }
        };
    }

    /// A run begins: it may read what the one before wrote, so that is written first, and its own
    /// files are listed in place of that one's from its first on.
    pub fn another_run(&mut self) {
        self.finish();
        self.run += 1;
    }

    /// Waits until everything given is written, as before the window closes.
    pub fn finish(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Takes in what was written since the last call. Gives the files that couldn't be, each once a
    /// run, to say so: the next try is likely to fail as well.
    pub fn take_in(&mut self) -> Vec<Written> {
        let came = std::mem::take(&mut locked(&self.queue).came);
        let mut failed = Vec::new();
        for (run, written) in came {
            if run > self.files_of {
                (self.files_of, self.files) = (run, Vec::new());
            }
            // Another model's, which are said but not listed.
            if run < self.files_of {
                failed.extend(written.why_not.is_some().then_some(written));
                continue;
            }
            let known = self.files.iter().position(|known| known.file == written.file);
            let failed_before = known.is_some_and(|at| self.files[at].why_not.is_some());
            if written.why_not.is_some() && !failed_before {
                failed.push(written.clone());
            }
            match known {
                Some(at) => self.files[at] = written,
                None => self.files.push(written),
            }
        }
        failed
    }

    /// The files the last run that wrote any wrote, in the order it first did.
    pub fn files(&self) -> &[Written] {
        &self.files
    }

    /// Another model's files say nothing of this one's.
    pub fn another_model(&mut self) {
        self.run += 1;
        (self.files_of, self.files) = (self.run, Vec::new());
    }
}

fn write_all(queue: &Mutex<Queue>, waker: Option<&Waker>) {
    loop {
        let next = {
            let mut queue = locked(queue);
            let next = queue.waiting.pop_front();
            queue.at_work = next.is_some();
            next
        };
        let Some(Waiting { project, run, written }) = next else { return };
        let why_not = project.write_code_file(&written).err();
        locked(queue).came.push((run, Written { file: written.file, time: written.time, why_not }));
        if let Some(waker) = waker {
            waker();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsim::CsvWrites;
    use crabsim_catalogue::{for_tests, Catalogue, Source};
    use std::path::PathBuf;

    fn project(folder: &std::path::Path) -> Project {
        Catalogue::open(for_tests::settings(folder, Source::Ui)).unwrap().project().clone()
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-code-writes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn write(number: u64, file: &str, text: &str) -> WrittenFile {
        WrittenFile { number, time: SimTime::from_secs(number), table: 0, file: file.into(), text: text.into(), writes: CsvWrites::PerRun }
    }

    #[test]
    fn the_newest_of_each_file_is_what_stays() {
        let folder = folder("newest");
        let mut writes = CodeWrites::default();
        let project = project(&folder);
        for number in 0..200 {
            writes.give(&project, vec![write(number, "left.csv", &format!("{number}\n")), write(number, "data/done.csv", "x\n")], None);
        }
        writes.finish();
        assert_eq!(writes.take_in(), []);
        assert_eq!(std::fs::read_to_string(folder.join("left.csv")).unwrap(), "199\n");
        assert_eq!(std::fs::read_to_string(folder.join("data/done.csv")).unwrap(), "x\n");
        let files: Vec<(&str, u64)> = writes.files().iter().map(|written| (&*written.file, written.time.as_secs())).collect();
        assert_eq!(files, [("left.csv", 199), ("data/done.csv", 199)]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_file_that_cant_be_written_is_said_once_a_run_and_the_others_go_on() {
        let folder = folder("failing");
        // A folder of its name stands where the file would.
        std::fs::create_dir_all(folder.join("left.csv/in the way")).unwrap();
        let mut writes = CodeWrites::default();
        let mut said = 0;
        let project = project(&folder);
        for number in 0..3 {
            writes.give(&project, vec![write(number, "left.csv", "1\n"), write(number, "done.csv", "2\n")], None);
            writes.finish();
            said += writes.take_in().len();
        }
        assert_eq!(said, 1);
        assert!(writes.files()[0].why_not.is_some() && writes.files()[1].why_not.is_none());
        assert!(folder.join("done.csv").is_file());
        // The next run says it again, of its own files alone.
        writes.another_run();
        writes.give(&project, vec![write(0, "left.csv", "1\n")], None);
        writes.finish();
        assert_eq!((writes.take_in().len(), writes.files().len()), (1, 1));
        let _ = std::fs::remove_dir_all(folder);
    }
}
