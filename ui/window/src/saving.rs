//! The window's changes to the open model, saved away from its drawing thread: on a very large
//! model a change is a few hundred milliseconds of reading, checking and writing its file, and the
//! window goes on drawing meanwhile. One is saved at a time, in the order they were asked for, on
//! a workspace of its own (`Workspace::desk`) that has the model as the change before it left it.
//! What came of each waits until the window takes it, for which it is woken. Plain Rust with no
//! egui types.

use crate::workspace::{ModelChange, Workspace};
use std::any::Any;
use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// What came of a change, as whoever asked for it made it, or the words for what was asked when
/// saving it broke off, so that nothing is known of it.
pub type Saved = Result<Answer, String>;

pub type Answer = Box<dyn Any + Send>;

type Work = Box<dyn FnOnce(&mut Workspace) -> Answer + Send>;

enum Step {
    /// A change, called `what` where it has to be named.
    Change { what: String, work: Work },
    /// Nothing to save: an answer that comes once everything asked for before it is saved.
    After(Answer),
}

/// A change made on the desk: what came of it, and the desk with the file as it is after it.
struct Made {
    saved: Saved,
    desk: Option<Box<Workspace>>,
    change: Option<ModelChange>,
}

struct UnderWay {
    made: Arc<Mutex<Option<Made>>>,
    thread: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub(crate) struct Saving {
    /// Behind a lock only since the window's state is shared between threads, which work and
    /// answers can't be.
    waiting: Mutex<VecDeque<Step>>,
    under_way: Option<UnderWay>,
    /// What came of changes `finish_saving` waited for, until the window takes it.
    came: Mutex<VecDeque<Saved>>,
    /// What the last change taken in did to the model file, until `Workspace::check` says so.
    change: Option<ModelChange>,
    /// When the window began to wait for what is being saved now.
    since: Option<Instant>,
}

impl Drop for Saving {
    /// What is being written is written to its end, however the window ends. The window itself
    /// waits for everything before it closes (`finish_saving`).
    fn drop(&mut self) {
        if let Some(thread) = self.under_way.take().and_then(|under_way| under_way.thread) {
            let _ = thread.join();
        }
    }
}

impl Saving {
    fn waiting(&mut self) -> &mut VecDeque<Step> {
        self.waiting.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn came(&mut self) -> &mut VecDeque<Saved> {
        self.came.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn is_idle(&self) -> bool {
        self.under_way.is_none() && locked(&self.waiting).is_empty() && locked(&self.came).is_empty()
    }
}

fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Workspace {
    /// Makes a change by `work` away from the drawing thread, after those asked for before it.
    /// `work` is given a workspace of its own with the model as they left it, and changes the
    /// model file through it as through this one. Its answer comes by `saved`. `what` names it
    /// for the user, such as "Moving Station 3".
    pub fn save_behind(&mut self, what: &str, work: impl FnOnce(&mut Workspace) -> Answer + Send + 'static) {
        self.queue(Step::Change { what: what.to_string(), work: Box::new(work) }, false);
    }

    /// As `save_behind`, but before the changes that still wait: for a change refused and then
    /// confirmed, which was asked for before them.
    pub fn save_first(&mut self, what: &str, work: impl FnOnce(&mut Workspace) -> Answer + Send + 'static) {
        self.queue(Step::Change { what: what.to_string(), work: Box::new(work) }, true);
    }

    /// Gives `answer` by `saved` once everything asked for until now is saved or refused.
    pub fn after_saving(&mut self, answer: Answer) {
        self.queue(Step::After(answer), false);
    }

    fn queue(&mut self, step: Step, first: bool) {
        self.saving.since.get_or_insert_with(Instant::now);
        if first {
            self.saving.waiting().push_front(step);
        } else {
            self.saving.waiting().push_back(step);
        }
    }

    /// Whether anything asked for isn't saved yet, or what came of it wasn't taken.
    pub fn saving(&self) -> bool {
        !self.saving.is_idle()
    }

    /// How long the window has been waiting for something to be saved, if it is.
    pub fn saving_for(&self) -> Option<Duration> {
        self.saving.since.filter(|_| self.saving()).map(|since| since.elapsed())
    }

    /// Begins to save the next change that waits, unless one is being saved. The window calls it
    /// once it has taken in the last one, and not while it asks the user about one.
    pub fn save_next(&mut self) {
        if self.saving.under_way.is_some() || !self.saving.came().is_empty() {
            return;
        }
        match self.saving.waiting().pop_front() {
            Some(Step::After(answer)) => self.saving.came().push_back(Ok(answer)),
            Some(Step::Change { what, work }) => {
                let made = Arc::new(Mutex::new(None));
                let (inbox, mut desk, waker) = (made.clone(), Box::new(self.desk()), self.waker());
                let work = move || {
                    let done = std::panic::catch_unwind(AssertUnwindSafe(|| {
                        let answer = work(&mut desk);
                        let change = desk.check();
                        Made { saved: Ok(answer), desk: Some(desk), change }
                    }));
                    // What was asked is lost with it, but not whether it reached the file: the
                    // window looks at that itself.
                    let made = done.unwrap_or_else(|_| Made { saved: Err(what), desk: None, change: None });
                    *locked(&inbox) = Some(made);
                    if let Some(waker) = waker {
                        waker();
                    }
                };
                // Work given to a thread that can't start is gone, so it is kept where both can
                // reach it, and done here then: late beats never.
                let work = Arc::new(Mutex::new(Some(work)));
                let given = work.clone();
                let take = |work: &Mutex<Option<_>>| locked(work).take();
                let thread = std::thread::Builder::new().name("saving behind the window".into()).spawn(move || {
                    if let Some(work) = take(&given) {
                        work();
                    }
                });
                if thread.is_err() && let Some(work) = take(&work) {
                    work();
                }
                self.saving.under_way = Some(UnderWay { made, thread: thread.ok() });
            }
            None => self.saving.since = None,
        }
    }

    /// What came of the oldest change that is saved or refused by now, if any, whose model this
    /// workspace has from now on: `check` says what it did to the file.
    pub fn saved(&mut self) -> Option<Saved> {
        if let Some(saved) = self.saving.came().pop_front() {
            return Some(saved);
        }
        let made = locked(&self.saving.under_way.as_ref()?.made).take()?;
        self.saving.under_way = None;
        Some(self.take_in(made))
    }

    fn take_in(&mut self, made: Made) -> Saved {
        if let Some(desk) = made.desk {
            self.take_from(*desk);
        }
        self.saving.change = made.change.or(self.saving.change);
        made.saved
    }

    /// Waits until everything asked for is saved or refused: before what can't be done beside it,
    /// such as opening another model or closing the window. What came of it all still comes by
    /// `saved`.
    pub fn finish_saving(&mut self) {
        let mut came = std::mem::take(self.saving.came());
        loop {
            self.save_next();
            came.append(self.saving.came());
            let Some(under_way) = self.saving.under_way.as_mut() else {
                if self.saving.waiting().is_empty() {
                    break;
                }
                continue;
            };
            if let Some(thread) = under_way.thread.take() {
                let _ = thread.join();
            }
            let made = locked(&under_way.made).take();
            self.saving.under_way = None;
            came.extend(made.map(|made| self.take_in(made)));
        }
        *self.saving.came() = came;
    }

    /// Whether the model file is being changed now, so that reading it would find it half
    /// written, and wait for its lock.
    pub fn being_saved(&self) -> bool {
        self.saving.under_way.is_some()
    }

    /// What the change taken in last did to the file, once.
    pub(crate) fn change_taken_in(&mut self) -> Option<ModelChange> {
        self.saving.change.take()
    }
}
