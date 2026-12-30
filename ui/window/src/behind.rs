//! What the window asks the catalogue away from its drawing thread: where the open model stands,
//! running its scenarios, and the requests the chat shows as cards. On a very large model the
//! first of these after a change takes seconds, since what crabsim works out without a run is
//! worked out for each scenario (ADR 0043), and the window goes on drawing meanwhile. Each answer
//! waits in an inbox until a frame takes it, for which the window is woken. Plain Rust with no
//! egui types.

use crabsim_catalogue::Catalogue;
use crabsim_chat::Waker;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// An answer that came, as the catalogue gave it.
pub(crate) enum Answer {
    /// Where the model of question `asked` stands.
    Status { asked: u64, read: Result<Value, String> },
    /// What `run_scenarios` gave for the model at `path`.
    Ran { path: String, ran: Result<Value, String> },
    /// What `validate_model` found in question `asked`.
    Validated { asked: u64, found: Result<Value, String> },
    /// The code a run on the canvas needs is built, with the model read again, or isn't.
    Built { asked: u64, built: Result<Box<crate::workspace::ReadAgain>, crate::code_window::BuildRefused> },
    /// What `Workspace::read_behind` read.
    Read(crate::saving::Answer),
    /// What came of something asked about the MCP servers in Settings.
    Servers(crate::mcp_servers::Answered),
    /// `get_status` of each file the chat's agent works on.
    Requests(Vec<(String, Value)>),
}

/// The question where a model stands, while it is worked out.
#[derive(Debug)]
struct Reading {
    asked: u64,
    path: String,
    since: Instant,
    /// Asked again since, as after a change: worked out once more after this.
    again: bool,
}

/// The questions being worked out and their answers.
#[derive(Default)]
pub(crate) struct Behind {
    inbox: Arc<Mutex<Vec<Answer>>>,
    /// The threads working, for tests to wait for.
    threads: Mutex<Vec<JoinHandle<()>>>,
    /// Those that can take minutes, trying an MCP server, each with what stops it.
    trials: Mutex<Vec<(JoinHandle<()>, Arc<AtomicBool>)>>,
    /// Wakes the window for a frame, once it has one.
    pub(crate) waker: Option<Waker>,
    questions: u64,
    reading: Option<Reading>,
    /// The last question what is wrong with the model, whose answer alone counts.
    pub(crate) validating: Option<u64>,
    /// The chat's requests are being read.
    pub(crate) requests: bool,
}

impl Behind {
    /// Does `work` on a thread of its own, its answer going into the inbox.
    pub(crate) fn ask(&mut self, catalogue: &Arc<Catalogue>, work: impl FnOnce(&Catalogue) -> Answer + Send + 'static) {
        let started = self.start(catalogue, work);
        let threads = self.threads.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        threads.retain(|thread| !thread.is_finished());
        // Without a thread there is no answer: `nothing_comes` says so.
        threads.extend(started);
    }

    /// As `ask`, for work that can take minutes and ends once `cancel` is set, as it is when the
    /// window closes.
    pub(crate) fn ask_long(&mut self, catalogue: &Arc<Catalogue>, cancel: Arc<AtomicBool>, work: impl FnOnce(&Catalogue) -> Answer + Send + 'static) {
        let started = self.start(catalogue, work);
        let trials = self.trials.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        trials.retain(|(thread, _)| !thread.is_finished());
        trials.extend(started.map(|thread| (thread, cancel)));
    }

    fn start(&self, catalogue: &Arc<Catalogue>, work: impl FnOnce(&Catalogue) -> Answer + Send + 'static) -> Option<JoinHandle<()>> {
        let (catalogue, inbox, waker) = (catalogue.clone(), self.inbox.clone(), self.waker.clone());
        let started = std::thread::Builder::new().name("asked behind the window".into()).spawn(move || {
            let answer = work(&catalogue);
            // A folder is free for another window once its catalogue goes.
            drop(catalogue);
            inbox.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(answer);
            if let Some(waker) = waker {
                waker();
            }
        });
        started.ok()
    }

    /// Asks where the model at `path` stands by `work`, or once more after the answer that is on
    /// its way.
    pub(crate) fn ask_status(&mut self, catalogue: &Arc<Catalogue>, path: &str, work: impl FnOnce(&Catalogue) -> Result<Value, String> + Send + 'static) {
        if self.nothing_comes() {
            self.reading = None;
        }
        if let Some(reading) = self.reading.as_mut().filter(|reading| reading.path == path) {
            reading.again = true;
            return;
        }
        self.questions += 1;
        let asked = self.questions;
        self.reading = Some(Reading { asked, path: path.to_string(), since: Instant::now(), again: false });
        self.ask(catalogue, move |catalogue| Answer::Status { asked, read: work(catalogue) });
    }

    /// Asks what is wrong with a model by `work`, in place of any question asked before.
    pub(crate) fn ask_validation(&mut self, catalogue: &Arc<Catalogue>, work: impl FnOnce(&Catalogue) -> Result<Value, String> + Send + 'static) {
        self.questions += 1;
        let asked = self.questions;
        self.validating = Some(asked);
        self.ask(catalogue, move |catalogue| Answer::Validated { asked, found: work(catalogue) });
    }

    /// Whether no thread is working and no answer waits, so a question still open lost its answer
    /// with its thread and may be asked again.
    pub(crate) fn nothing_comes(&self) -> bool {
        let threads = self.threads.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        threads.iter().all(|thread| thread.is_finished()) && self.inbox.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).is_empty()
    }

    /// How long where the model at `path` stands has been worked out for, if it is.
    pub(crate) fn reading_for(&self, path: &str) -> Option<Duration> {
        self.reading.as_ref().filter(|reading| reading.path == path).map(|reading| reading.since.elapsed())
    }

    /// The answers that came since the last call.
    pub(crate) fn take(&mut self) -> Vec<Answer> {
        std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    /// Whether the status that came is of the question asked last, and whether that was asked
    /// again since. One of another model, opened before, isn't.
    pub(crate) fn answered(&mut self, asked: u64) -> Option<bool> {
        let reading = self.reading.take_if(|reading| reading.asked == asked)?;
        Some(reading.again)
    }

    /// Waits for every answer.
    pub(crate) fn wait(&self) {
        let threads = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        let trials = std::mem::take(&mut *self.trials.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        for thread in threads.into_iter().chain(trials.into_iter().map(|(thread, _)| thread)) {
            let _ = thread.join();
        }
    }
}

impl Drop for Behind {
    /// Ends every trial as the window closes, waiting the moment it takes, since a server being
    /// tried would outlive crabsim otherwise.
    fn drop(&mut self) {
        let trials = std::mem::take(self.trials.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner()));
        trials.iter().for_each(|(_, cancel)| cancel.store(true, Ordering::Relaxed));
        for (thread, _) in trials {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crabsim_catalogue::{for_tests, Source};

    fn catalogue(name: &str) -> (std::path::PathBuf, Arc<Catalogue>) {
        let folder = std::env::temp_dir().join(format!("crabsim-ui-behind-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let catalogue = Arc::new(Catalogue::open(for_tests::settings(&folder, Source::Ui)).unwrap());
        (folder, catalogue)
    }

    #[test]
    fn a_question_asked_while_it_is_worked_out_is_worked_out_once_more_after() {
        let (folder, catalogue) = catalogue("again");
        let mut behind = Behind::default();
        for n in 0..3 {
            behind.ask_status(&catalogue, "line.json", move |_| Ok(n.into()));
        }
        assert!(behind.reading_for("line.json").is_some() && behind.reading_for("other.json").is_none());
        behind.wait();
        let answers = behind.take();
        let [Answer::Status { asked, read: Ok(read) }] = answers.as_slice() else { panic!("one answer, not {}", answers.len()) };
        assert_eq!(read, 0, "the later questions wait for this one's answer");
        assert_eq!(behind.answered(*asked), Some(true), "and are asked again as one");
        assert_eq!(behind.answered(*asked), None);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn the_answer_of_a_model_opened_before_is_let_go() {
        let (folder, catalogue) = catalogue("before");
        let mut behind = Behind::default();
        behind.ask_status(&catalogue, "line.json", |_| Ok("line".into()));
        behind.ask_status(&catalogue, "other.json", |_| Ok("other".into()));
        behind.wait();
        let of_use: Vec<Value> = behind.take().into_iter().filter_map(|answer| match answer {
            Answer::Status { asked, read } => behind.answered(asked).and(read.ok()),
            _ => None,
        }).collect();
        assert_eq!(of_use, ["other"]);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_question_whose_thread_died_can_be_asked_again() {
        let (folder, catalogue) = catalogue("died");
        let mut behind = Behind::default();
        behind.ask_status(&catalogue, "line.json", |_| panic!("on purpose, in a test"));
        behind.wait();
        assert!(behind.nothing_comes());
        behind.ask_status(&catalogue, "line.json", |_| Ok("line".into()));
        behind.wait();
        assert_eq!(behind.take().len(), 1);
        let _ = std::fs::remove_dir_all(folder);
    }
}
