//! Runs as jobs: the observations of one experiment, run in the background on a pool with one
//! thread per core, each thread running one observation from start to end. Jobs take turns for
//! free threads, and every observation's results go into the results store when it ends.

use crate::error::OperationError;
use crate::model_files::read_file;
use crate::results::figures;
use crate::run_files::{Noted, Put, SharedFiles};
use crate::store::{Store, StoreAt};
use crate::{entry, Catalogue, Effect, Entry, Operation};
use crabsim::time::{format_time_exact, parse_time};
use crabsim::{ModelDescription, SimTime, SimulationRun};
use rusqlite::{params, OptionalExtension};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<StartRun>(), entry::<RunStatus>(), entry::<CancelRun>()]
}

/// How many events an observation runs between looking at its cancel flag and reporting how far
/// it has got. Small enough to cancel within milliseconds, large enough to cost nothing.
const CHUNK_EVENTS: usize = 100_000;

/// The most observations one run may have.
pub const MAX_OBSERVATIONS: u32 = 10_000;

/// The most log lines of its code an observation keeps for `start_run`'s `code_log`.
pub const LOG_LINES_KEPT: usize = 10_000;

/// The seed of observation `k`, counting from 1, of an experiment with seed `seed`:
/// `splitmix64(seed + k)`, with the sum wrapping. Fixed and documented, so the experiment's seed
/// alone reproduces every observation.
pub fn observation_seed(seed: u64, k: u32) -> u64 {
    let mut z = seed.wrapping_add(u64::from(k)).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A run's state, as the store keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Waiting for a free thread.
    Queued,
    /// At least one observation has started.
    Running,
    /// Every observation ended, and at least one ran to its end.
    Done,
    /// Every observation failed with a run error.
    Failed,
    /// Cancelled before every observation ended.
    Cancelled,
    /// Its process ended before the run did, such as in a crash. The observations that ended
    /// keep their results.
    Interrupted,
}

impl RunState {
    pub fn name(self) -> &'static str {
        match self {
            RunState::Queued => "queued",
            RunState::Running => "running",
            RunState::Done => "done",
            RunState::Failed => "failed",
            RunState::Cancelled => "cancelled",
            RunState::Interrupted => "interrupted",
        }
    }

    pub fn from_name(name: &str) -> RunState {
        match name {
            "queued" => RunState::Queued,
            "running" => RunState::Running,
            "done" => RunState::Done,
            "failed" => RunState::Failed,
            "cancelled" => RunState::Cancelled,
            _ => RunState::Interrupted,
        }
    }

    fn is_finished(self) -> bool {
        matches!(self, RunState::Done | RunState::Failed | RunState::Cancelled | RunState::Interrupted)
    }
}

/// One instance, as the results store names it.
pub(crate) struct ObjectInfo {
    pub name: String,
    pub class: String,
    pub built_in: &'static str,
}

/// Everything an observation needs, shared by all of a job's observations.
struct Plan {
    id: String,
    model: ModelDescription,
    objects: Vec<ObjectInfo>,
    seed: u64,
    length: SimTime,
    warm_up: SimTime,
    observations: u32,
    /// Without randomness: no object fails (ADR 0030).
    deterministic: bool,
    /// Whether its code's log lines go into the store.
    code_log: bool,
    /// The model's expectations, which every observation reads its values for.
    expectations: Vec<crabsim_model::expect::Bound>,
    /// Every expectation's id, by its place in the model.
    expectation_ids: Vec<String>,
    /// What every observation watches for the expectations' limits on which MUs an object takes.
    watches: crabsim_model::expect::EntryWatches,
    /// The files its code reads and writes, its experiment's.
    files: Arc<SharedFiles>,
    /// Those read that the store has as this run's, each noted once whichever observation read it.
    files_noted: Mutex<Vec<Arc<str>>>,
    /// Whether its first observation may write a file itself: not a variant's.
    is_base: bool,
}

/// A hook function's figures in one observation, for the `performance` table.
pub(crate) struct CodeFigures {
    pub function: String,
    pub object: Option<u32>,
    pub figures: crabsim_model::crabsim_code::CallFigures,
}

/// What the run's code kept: how its calls went, by function and object, and its log lines.
fn code_kept(run: &mut SimulationRun) -> (Vec<CodeFigures>, crabsim_model::crabsim_code::KeptLog) {
    let Some(code) = run.hooks_mut().and_then(|hooks| hooks.as_any_mut()).and_then(|any| any.downcast_mut::<crabsim_model::crabsim_code::Code>()) else {
        return (Vec::new(), Default::default());
    };
    let figures = code.performance().into_iter().map(|found| CodeFigures { function: found.function, object: found.object, figures: found.figures }).collect();
    (figures, code.take_log())
}

/// A job as this process knows it.
struct Job {
    plan: Arc<Plan>,
    /// The next observation to start, from 1.
    next: u32,
    /// The observations running now, with the simulated time each has reached.
    running: BTreeMap<u32, SimTime>,
    /// Observations that ended, failed or not.
    ended: u32,
    failed: u32,
    cancelled: bool,
    state: RunState,
}

impl Job {
    fn waiting(&self) -> bool {
        !self.cancelled && self.next <= self.plan.observations
    }
}

#[derive(Default)]
struct Pool {
    jobs: HashMap<String, Job>,
    /// Jobs with observations waiting, in the order they take turns.
    turns: Vec<String>,
    /// Whose turn is next.
    cursor: usize,
    shutdown: bool,
}

impl Pool {
    /// The next observation to run: from the next job in turn that has one waiting.
    fn take(&mut self) -> Option<(Arc<Plan>, u32)> {
        self.turns.retain(|id| self.jobs.get(id).is_some_and(Job::waiting));
        if self.turns.is_empty() {
            return None;
        }
        let at = self.cursor % self.turns.len();
        let job = self.jobs.get_mut(&self.turns[at]).expect("a job in turn exists");
        let k = job.next;
        job.next += 1;
        job.running.insert(k, SimTime::ZERO);
        job.state = RunState::Running;
        let plan = Arc::clone(&job.plan);
        // The next turn goes to the job after this one, or, if this one has nothing left
        // waiting, to the job that moves into its place.
        self.cursor = if job.waiting() { at + 1 } else { at };
        Some((plan, k))
    }
}

struct Shared {
    pool: Mutex<Pool>,
    /// Wakes threads when observations are waiting or the pool shuts down.
    work: Condvar,
    /// Wakes anyone waiting for a job to change, such as `cancel_run`.
    changed: Condvar,
    store: StoreAt,
    /// Whose turn it is to store an observation. One at a time, or another thread's piece would
    /// fill the time a piece leaves for a save ([`BETWEEN`]).
    storing: Mutex<()>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Pool> {
        self.pool.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The pool of threads running jobs' observations, started on the first run.
pub(crate) struct Jobs {
    shared: Arc<Shared>,
    threads: usize,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

impl Jobs {
    pub fn new(store: StoreAt, threads: usize) -> Jobs {
        let shared = Shared { pool: Mutex::default(), work: Condvar::new(), changed: Condvar::new(), store, storing: Mutex::default() };
        Jobs { shared: Arc::new(shared), threads: threads.max(1), workers: Mutex::new(Vec::new()) }
    }

    fn submit(&self, plan: Plan) {
        {
            let mut workers = self.workers.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            while workers.len() < self.threads {
                let shared = Arc::clone(&self.shared);
                workers.push(std::thread::Builder::new().name("crabsim-job".into()).spawn(move || work(&shared)).expect("a thread starts"));
            }
        }
        let mut pool = self.shared.lock();
        let id = plan.id.clone();
        let job = Job { plan: Arc::new(plan), next: 1, running: BTreeMap::new(), ended: 0, failed: 0, cancelled: false, state: RunState::Queued };
        pool.jobs.insert(id.clone(), job);
        pool.turns.push(id);
        drop(pool);
        self.shared.work.notify_all();
    }

    /// Waits until every job of this process has finished.
    pub fn wait_all(&self) {
        let mut pool = self.shared.lock();
        while pool.jobs.values().any(|job| !job.state.is_finished()) {
            pool = self.shared.changed.wait_timeout(pool, Duration::from_millis(100)).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
    }

    /// Whether any job of this process is still queued or running.
    pub fn any_going(&self) -> bool {
        self.shared.lock().jobs.values().any(|job| !job.state.is_finished())
    }

    /// The state of a job of this process.
    pub fn state(&self, id: &str) -> Option<RunState> {
        self.shared.lock().jobs.get(id).map(|job| job.state)
    }

    /// How a job of this process stands, or `None` if this process didn't run it.
    fn status(&self, id: &str) -> Option<Progress> {
        let pool = self.shared.lock();
        pool.jobs.get(id).map(Progress::of)
    }

    /// Cancels a job of this process, and waits until nothing of it runs.
    pub(crate) fn stop(&self, id: &str) {
        self.cancel(id);
    }

    /// Cancels a job of this process and waits until none of its observations runs. `None` if
    /// this process didn't run it.
    fn cancel(&self, id: &str) -> Option<Progress> {
        let mut pool = self.shared.lock();
        let job = pool.jobs.get_mut(id)?;
        if !job.state.is_finished() {
            job.cancelled = true;
            if job.running.is_empty() {
                job.state = RunState::Cancelled;
                drop(pool);
                finish_in_store(&self.shared, id, RunState::Cancelled);
                pool = self.shared.lock();
            }
        }
        // The last observation still running sees the flag within one chunk of events, then
        // marks the job cancelled.
        let deadline = Instant::now() + Duration::from_secs(60);
        while pool.jobs.get(id).is_some_and(|job| !job.state.is_finished()) && Instant::now() < deadline {
            pool = self.shared.changed.wait_timeout(pool, Duration::from_millis(100)).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
        pool.jobs.get(id).map(Progress::of)
    }
}

impl Drop for Jobs {
    /// Cancels every job and waits for the threads, so nothing runs on after the catalogue.
    fn drop(&mut self) {
        {
            let mut pool = self.shared.lock();
            pool.shutdown = true;
            for job in pool.jobs.values_mut() {
                job.cancelled = true;
            }
        }
        self.shared.work.notify_all();
        let workers = std::mem::take(self.workers.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner()));
        for worker in workers {
            let _ = worker.join();
        }
    }
}

/// A job's progress, as `run_status` reports it.
struct Progress {
    state: RunState,
    ended: u32,
    failed: u32,
    running: Vec<(u32, SimTime)>,
}

impl Progress {
    fn of(job: &Job) -> Progress {
        Progress { state: job.state, ended: job.ended, failed: job.failed, running: job.running.iter().map(|(&k, &t)| (k, t)).collect() }
    }
}

/// A pool thread: takes the next observation in turn and runs it, until the pool shuts down.
fn work(shared: &Shared) {
    let mut store: Option<Store> = None;
    loop {
        let (plan, k) = {
            let mut pool = shared.lock();
            loop {
                if pool.shutdown {
                    // Jobs cancelled by the shutdown, with nothing of them running now.
                    let ended: Vec<String> = pool
                        .jobs
                        .iter_mut()
                        .filter(|(_, job)| !job.state.is_finished() && job.running.is_empty())
                        .map(|(id, job)| {
                            job.state = RunState::Cancelled;
                            id.clone()
                        })
                        .collect();
                    drop(pool);
                    for id in ended {
                        finish_in_store(shared, &id, RunState::Cancelled);
                    }
                    return;
                }
                if let Some(next) = pool.take() {
                    break next;
                }
                pool = shared.work.wait(pool).unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };
        if k == 1 {
            with_store(shared, &mut store, |store| {
                store.connection().execute("UPDATE runs SET state = 'running' WHERE id = ?1 AND state = 'queued'", [&plan.id])?;
                Ok(())
            });
        }
        let outcome = observe(shared, &plan, k);
        if let Some(outcome) = &outcome {
            let _turn = shared.storing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            with_store(shared, &mut store, |store| record(store, &plan, k, outcome));
        }
        let mut pool = shared.lock();
        let job = pool.jobs.get_mut(&plan.id).expect("a running job exists");
        job.running.remove(&k);
        if let Some(outcome) = &outcome {
            job.ended += 1;
            if outcome.error.is_some() {
                job.failed += 1;
            }
        }
        let last = job.running.is_empty() && !job.waiting();
        let state = if job.cancelled {
            RunState::Cancelled
        } else if job.failed == job.plan.observations {
            RunState::Failed
        } else {
            RunState::Done
        };
        if last {
            drop(pool);
            finish_in_store(shared, &plan.id, state);
            pool = shared.lock();
            pool.jobs.get_mut(&plan.id).expect("a running job exists").state = state;
        }
        drop(pool);
        shared.changed.notify_all();
    }
}

/// How an observation ended. `None` from `observe` means it was cancelled.
pub(crate) struct Outcome {
    pub seed: u64,
    pub events: u64,
    pub wall: Duration,
    /// The run error and the simulated time it happened.
    pub error: Option<(String, SimTime)>,
    pub state: crabsim::RunState,
    /// Each expectation's values, in the order of the plan's.
    pub observed: Vec<crabsim_model::expect::Observed>,
    /// The simulated time it reached, warm-up included.
    pub simulated: SimTime,
    /// How its code's calls went, by function and object.
    pub code: Vec<CodeFigures>,
    /// The lines its code logged, if the run keeps them.
    pub log: crabsim_model::crabsim_code::KeptLog,
    /// The gridlocks at its end, each with when it began (spec issue 253).
    pub gridlocks: Vec<crabsim::findings::Gridlock>,
    /// The files its code read that the run hasn't noted yet, and where those it wrote went.
    pub files_read: Vec<Noted>,
    pub files_written: Vec<Put>,
}

/// Runs observation `k` of `plan` from Init to its end, in chunks, reporting progress and
/// stopping early if the job is cancelled.
fn observe(shared: &Shared, plan: &Plan, k: u32) -> Option<Outcome> {
    let seed = observation_seed(plan.seed, k);
    let started = Instant::now();
    let mut run = if plan.deterministic { plan.model.build_deterministic(seed) } else { plan.model.build(seed) };
    if !plan.watches.list.is_empty() {
        run.watch(plan.watches.list.clone());
    }
    // A model that carries, or has a line about an MU class, counts its MU classes (ADR 0036).
    if !plan.watches.mu_classes.is_empty() {
        run.count_mu_classes(plan.watches.mu_class_kinds.clone());
    }
    // The states a `last` stretch starts from, taken on the way: stopping changes nothing.
    let mut snapshots = std::collections::BTreeMap::new();
    let error = match run.init() {
        Err(error) => Some((error.to_string(), run.time())),
        Ok(_) => {
            let mut reached = |run: &SimulationRun| {
                let mut pool = shared.lock();
                let job = pool.jobs.get_mut(&plan.id).expect("a running job exists");
                job.running.insert(k, run.time());
                !job.cancelled
            };
            match advance(&mut run, plan.warm_up, &mut reached) {
                Ok(true) => {
                    if plan.warm_up > SimTime::ZERO {
                        run.clear_statistics();
                    }
                    let end = plan.warm_up + plan.length;
                    let mut stops = crabsim_model::expect::snapshot_times(&plan.expectations, plan.warm_up, plan.length);
                    stops.push(end);
                    let mut ended = None;
                    for stop in stops {
                        match advance(&mut run, stop, &mut reached) {
                            Ok(true) if stop < end => {
                                snapshots.insert(stop, run.state());
                            }
                            Ok(true) => {}
                            Ok(false) => return None,
                            Err(error) => {
                                ended = Some(error);
                                break;
                            }
                        }
                    }
                    ended
                }
                Ok(false) => return None,
                Err(error) => Some(error),
            }
        }
    };
    let wall = started.elapsed();
    let state = run.state();
    let (code, log) = code_kept(&mut run);
    let mut observed = Vec::new();
    if error.is_none() && !plan.expectations.is_empty() {
        observed = crabsim_model::expect::observe(&plan.expectations, &state, &snapshots, plan.warm_up, plan.length, &plan.watches);
        // Only an observation that broke a limit runs again, to find where.
        let broken = crabsim_model::expect::broken_limits(&plan.expectations, &observed);
        let limits: Vec<&crabsim_model::expect::Bound> = broken.iter().map(|&at| &plan.expectations[at]).collect();
        let found = crabsim_model::expect::first_violations(&plan.model, seed, plan.deterministic, plan.warm_up, plan.length, &limits);
        for (&at, violation) in broken.iter().zip(found) {
            observed[at].violation = violation;
        }
    }
    // A gridlock is read from the end state, and only one found runs again, to find when it began.
    let mut gridlocks = Vec::new();
    if error.is_none() {
        gridlocks = crabsim::findings::gridlocks(&state);
        crabsim::findings::when_began(&plan.model, seed, plan.deterministic, plan.warm_up, plan.warm_up + plan.length, &mut gridlocks);
    }
    // An observation that ended in an error read and wrote until then.
    let files_written = plan.files.write(&plan.id, k, plan.is_base && k == 1, run.take_written_files());
    let files_read = crate::run_files::to_note(&plan.files, run.files_read(), &plan.files_noted);
    Some(Outcome { seed, events: run.events_processed(), wall, error, state, observed, simulated: run.time(), code, log, gridlocks, files_read, files_written })
}

/// Advances `run` to `until` in chunks, asking `reached` after each whether to go on. `Ok(false)`
/// if told to stop, and the run error with its time if there was one.
fn advance(run: &mut SimulationRun, until: SimTime, reached: &mut impl FnMut(&SimulationRun) -> bool) -> Result<bool, (String, SimTime)> {
    loop {
        let advanced = run.advance_bounded(until, CHUNK_EVENTS).map_err(|failure| (failure.error.to_string(), run.time()))?;
        if !reached(run) {
            return Ok(false);
        }
        if advanced.reached {
            return Ok(true);
        }
    }
}

/// How many rows of an observation's figures are written at once. A crabsim file takes one writer at
/// a time, so a change to a model waits for no more than this (ADR 0049, spec issue 478 F1).
const PIECE: usize = 2_000;

/// How long the store is free between two pieces: whoever waits asks for it every millisecond.
const BETWEEN: std::time::Duration = std::time::Duration::from_millis(3);

/// The figures of an observation on their way into the store, a piece at a time.
struct Pieces<'c> {
    connection: &'c rusqlite::Connection,
    rows: usize,
}

impl Pieces<'_> {
    fn begin(connection: &rusqlite::Connection) -> rusqlite::Result<Pieces<'_>> {
        connection.execute_batch("BEGIN IMMEDIATE")?;
        Ok(Pieces { connection, rows: 0 })
    }

    /// Another row was written.
    fn row(&mut self) -> rusqlite::Result<()> {
        self.rows += 1;
        if self.rows == PIECE {
            self.connection.execute_batch("COMMIT")?;
            std::thread::sleep(BETWEEN);
            self.connection.execute_batch("BEGIN IMMEDIATE")?;
            self.rows = 0;
        }
        Ok(())
    }

    fn end(self) -> rusqlite::Result<()> {
        self.connection.execute_batch("COMMIT")
    }
}

impl Drop for Pieces<'_> {
    fn drop(&mut self) {
        if !self.connection.is_autocommit() {
            let _ = self.connection.execute_batch("ROLLBACK");
        }
    }
}

/// Writes an observation and its figures to the store, its figures a piece at a time and its row
/// among the `observations` last, which says that all of them are there.
fn record(store: &mut Store, plan: &Plan, k: u32, outcome: &Outcome) -> rusqlite::Result<()> {
    let written = write_down(store.connection(), plan, k, outcome);
    if written.is_err()
        && let Err(error) = crate::store::forget_figures(store.connection(), &plan.id, Some(k))
    {
        log::error!("what was written of an observation of {} couldn't be removed: {error}", plan.id);
    }
    written
}

fn write_down(connection: &rusqlite::Connection, plan: &Plan, k: u32, outcome: &Outcome) -> rusqlite::Result<()> {
    let mut pieces = Pieces::begin(connection)?;
    let (error, error_time) = match &outcome.error {
        Some((error, time)) => (Some(error.as_str()), Some(time.as_secs_f64())),
        None => (None, None),
    };
    // How long the engine and the code took, apart (spec issue 156): the engine's own part is the
    // run's wall time less its code's calls.
    let code_wall: f64 = outcome.code.iter().map(|code| code.figures.wall.as_secs_f64()).sum();
    let mut insert_performance = connection.prepare(
        "INSERT INTO performance (run, observation, part, function, object, events, simulated_s, calls, fuel, wall_time_s) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    insert_performance.execute(params![
        plan.id,
        k,
        "engine",
        None::<String>,
        None::<String>,
        outcome.events as i64,
        outcome.simulated.as_secs_f64(),
        None::<i64>,
        None::<i64>,
        (outcome.wall.as_secs_f64() - code_wall).max(0.0)
    ])?;
    for code in &outcome.code {
        insert_performance.execute(params![
            plan.id,
            k,
            "code",
            code.function,
            code.object.map(|object| plan.objects[object as usize].name.as_str()),
            None::<i64>,
            None::<f64>,
            code.figures.calls as i64,
            code.figures.fuel as i64,
            code.figures.wall.as_secs_f64()
        ])?;
    }
    drop(insert_performance);
    crate::run_files::record(connection, &plan.id, k, &outcome.files_read, &outcome.files_written)?;
    if plan.code_log {
        let mut insert_line = connection.prepare("INSERT INTO log_lines (run, observation, time_s, object, function, module_hash, message) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)")?;
        for line in &outcome.log.lines {
            insert_line.execute(params![plan.id, k, line.time.as_secs_f64(), line.object, line.function, line.module_hash, line.message])?;
            pieces.row()?;
        }
        if outcome.log.dropped > 0 {
            let last = outcome.log.lines.last().expect("lines were dropped only once the cap was reached");
            let message = format!("{} more lines weren't kept: an observation keeps its first {LOG_LINES_KEPT}", outcome.log.dropped);
            insert_line.execute(params![plan.id, k, outcome.simulated.as_secs_f64(), None::<String>, "crabsim", last.module_hash, message])?;
        }
    }
    if outcome.error.is_none() {
        let mut insert = connection.prepare(
            "INSERT INTO statistics (run, observation, object, class, built_in_class, statistic, value) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        let mut insert_bar = connection.prepare("INSERT INTO histograms (run, observation, object, from_mus, to_mus, time_s) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
        let mut insert_profile = connection.prepare("INSERT INTO failure_profiles (run, observation, object, profile, failures, failed_s, time_basis, availability) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)")?;
        // A table has no figures (ADR 0044).
        for (object, info) in outcome.state.objects.iter().zip(&plan.objects).filter(|(object, _)| object.kind != crabsim::ObjectKind::Table) {
            for profile in &object.failure_profiles {
                insert_profile.execute(params![
                    plan.id,
                    k,
                    info.name,
                    profile.name,
                    profile.failures as i64,
                    profile.time_failed.as_secs_f64(),
                    crabsim_model::time_basis_name(profile.time_basis),
                    profile.availability()
                ])?;
                pieces.row()?;
            }
            for (statistic, value) in figures(object) {
                insert.execute(params![plan.id, k, info.name, info.class, info.built_in, statistic, value])?;
                pieces.row()?;
            }
            if let Some(fill) = &object.fill {
                for (_, (from, to), time) in fill.histogram.used() {
                    insert_bar.execute(params![plan.id, k, info.name, from as i64, to.map(|to| to as i64), time.as_secs_f64()])?;
                    pieces.row()?;
                }
            }
        }
        // Each MU class's figures (ADR 0036): the class's name stands as the object, its built-in
        // class MU.
        for (class, counted) in plan.watches.mu_classes.iter().zip(&outcome.state.mu_classes) {
            let figures = [("mus", Some(f64::from(counted.mus))), ("mean_mus", Some(counted.mean_mus)), ("max_mus", Some(f64::from(counted.max_mus))), ("empty_share", counted.empty_share)];
            for (statistic, value) in figures.into_iter().filter_map(|(statistic, value)| Some((statistic, value?))) {
                insert.execute(params![plan.id, k, class, class, crabsim_model::BUILT_IN_MU_CLASS, statistic, value])?;
            }
        }
        let mut insert_finding = connection.prepare("INSERT INTO findings (run, observation, kind, objects, mus, began_s) VALUES (?1, ?2, 'gridlock', ?3, ?4, ?5)")?;
        for gridlock in &outcome.gridlocks {
            let objects: Vec<&str> = gridlock.objects.iter().map(|&id| plan.objects[id as usize].name.as_str()).collect();
            let objects = serde_json::to_string(&objects).expect("names are text");
            let mus = serde_json::to_string(&gridlock.mus).expect("ids are numbers");
            insert_finding.execute(params![plan.id, k, objects, mus, gridlock.began.map(SimTime::as_secs_f64)])?;
        }
        let mut insert_value = connection.prepare("INSERT INTO expectation_values (run, observation, expectation, object, value) VALUES (?1, ?2, ?3, ?4, ?5)")?;
        let mut insert_violation = connection
            .prepare("INSERT INTO violations (run, observation, expectation, time_s, object, mu, value, class, step) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?;
        for (bound, observed) in plan.expectations.iter().zip(&outcome.observed) {
            let id = &plan.expectation_ids[bound.index];
            for (subject, value) in &observed.values {
                insert_value.execute(params![plan.id, k, id, subject.map(|subject| plan.objects[subject as usize].name.as_str()), value])?;
            }
            if let Some(violation) = &observed.violation {
                insert_violation.execute(params![
                    plan.id,
                    k,
                    id,
                    violation.time.as_secs_f64(),
                    plan.objects[violation.object as usize].name,
                    violation.mu,
                    violation.value,
                    violation.class,
                    violation.step
                ])?;
            }
        }
    }
    connection.execute(
        "INSERT INTO observations (run, number, seed, events, wall_time_s, error, error_time_s) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![plan.id, k, outcome.seed.to_string(), outcome.events as i64, outcome.wall.as_secs_f64(), error, error_time],
    )?;
    pieces.end()?;
    plan.files_noted.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).extend(outcome.files_read.iter().map(Noted::file));
    Ok(())
}

fn finish_in_store(shared: &Shared, id: &str, state: RunState) {
    let mut store = None;
    with_store(shared, &mut store, |store| {
        store.connection().execute(
            "UPDATE runs SET state = ?2, finished = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE id = ?1",
            params![id, state.name()],
        )?;
        Ok(())
    });
}

/// Runs `write` on this thread's connection to the store, opening it if needed. A store that
/// can't be written loses the write and says so, rather than stopping the pool.
fn with_store(shared: &Shared, store: &mut Option<Store>, write: impl FnOnce(&mut Store) -> rusqlite::Result<()>) {
    if store.is_none() {
        match shared.store.open() {
            Ok(opened) => *store = Some(opened),
            Err(error) => {
                log::error!("the results store can't be opened: {error}");
                return;
            }
        }
    }
    if let Err(error) = write(store.as_mut().expect("opened above")) {
        log::error!("the results store can't be written: {error}");
    }
}

/// A time as an operation takes it, or why not.
fn time_input(name: &str, typed: &str) -> Result<SimTime, OperationError> {
    parse_time(typed).ok_or_else(|| OperationError::invalid_input(format!("`{name}` isn't a time: write it as 300s, 5min, 2h, 30d, 1:30, 8:00:00, 30d 12:00:00 or 300 for seconds, not `{typed}`")))
}

/// The run `id` names, as `run-<n>`.
pub(crate) fn run_number(id: &str) -> Result<i64, OperationError> {
    id.strip_prefix("run-")
        .and_then(|number| number.parse::<i64>().ok())
        .ok_or_else(|| OperationError::not_found(format!("there is no run `{id}`: runs are called run-1, run-2 and so on")))
}

// --- start_run ---

pub struct StartRun;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartRunInput {
    /// The model file to run, in the models folder, such as `line.json`.
    pub model: String,
    /// It alone reproduces every observation.
    #[serde(default)]
    pub seed: u64,
    /// How long each observation runs after the warm-up, in simulated time, such as "8h",
    /// "8:00:00", "30d", "365d" or "3600s". Needed without a `scenario`.
    pub length: Option<String>,
    /// Simulated time at the start of each observation that its statistics leave out, such as
    /// "1d". None if left out.
    pub warm_up: Option<String>,
    /// Left out, 10, or 1 for a deterministic run, whose observations would all be the same.
    #[schemars(range(min = 1, max = 10_000), extend("default" = 10))]
    pub observations: Option<u32>,
    /// A run without randomness: no object fails, and every random time is its mean.
    #[serde(default)]
    pub deterministic: bool,
    /// The model's scenario to run it in (ADR 0043), instead of `length`, `warm_up`,
    /// `observations` and `deterministic`: its changed values hold for every variant, after the
    /// variant's commands, and its expectations judge each. Without one nothing is judged.
    pub scenario: Option<String>,
    /// A name for the run, such as "baseline" or "two more mills".
    pub label: Option<String>,
    /// Keeps the lines the model's code logs in the results store's `log_lines` table, the first
    /// 10,000 of each observation.
    #[serde(default)]
    pub code_log: bool,
    /// Seconds to wait, from 1 to 60, for the run to end before answering, as run_status would.
    /// Left out, the answer comes at once.
    pub wait: Option<u32>,
    #[serde(default)]
    pub variants: Vec<VariantInput>,
    /// Attributes swept over values, each `<name>.<attribute> <values>`: a list, such as
    /// `Mill.process_time 50s, 55s, 60s`, or whole numbers `from..to`, with `step n` after if not
    /// 1, such as `Buffer 1.capacity 1..10`. Every combination is a variant, labelled by its values.
    #[serde(default)]
    pub sweep: Vec<String>,
    /// A quick try of a model changed since validate_model last found it valid: still refused
    /// with its problems, 1 observation unless told otherwise, and never a scenario's check.
    /// Its variants are quick too.
    #[serde(default)]
    pub quick: bool,
    /// Every problem, rather than alike ones grouped.
    #[serde(default)]
    #[allow(dead_code, reason = "read by Catalogue::call, which groups problems")]
    pub full: bool,
}

/// One swept attribute: its address and its values, as a command writes them.
struct Swept {
    address: String,
    values: Vec<String>,
}

/// Reads a sweep's line, `<name>.<attribute> <values>`, or `<table>[<column>, <row>] <values>`.
fn swept(line: &str, place: usize) -> Result<Swept, OperationError> {
    let refused = |why: &str| OperationError::invalid_input(format!("sweep/{place} (`{line}`): {why}"));
    let line = line.trim();
    let no_values = || refused("give the values after the attribute, such as `1..10` or `50s, 55s, 60s`");
    let space = match crate::commands::cell_address(line) {
        Some(cell) if cell.end < line.len() => cell.end,
        Some(_) => return Err(no_values()),
        // The address ends at the first space after its first dot, since names may hold spaces.
        None => {
            let dot = line.find('.').ok_or_else(|| refused("write it `<name>.<attribute> <values>`, such as `Buffer 1.capacity 1..10`, or `<table>[<column>, <row>] <values>`"))?;
            line[dot..].find(' ').map(|at| dot + at).ok_or_else(no_values)?
        }
    };
    let (address, written) = (line[..space].to_string(), line[space..].trim());
    let values: Vec<String> = if let Some((from, rest)) = written.split_once("..") {
        let (to, step) = match rest.split_once("step") {
            Some((to, step)) => (to.trim(), step.trim()),
            None => (rest.trim(), "1"),
        };
        let number = |text: &str| text.trim().parse::<i64>().map_err(|_| refused("a range is of whole numbers, `from..to`, with `step n` after if not 1"));
        let (from, to, step) = (number(from)?, number(to)?, number(step)?);
        if step <= 0 || to < from {
            return Err(refused("a range runs up, `from..to` with from no more than to and a step above 0"));
        }
        if (to - from) / step >= MAX_EXPERIMENT as i64 {
            return Err(refused(&format!("that range has more than {MAX_EXPERIMENT} values")));
        }
        (0..).map(|k| from + k * step).take_while(|value| *value <= to).map(|value| value.to_string()).collect()
    } else {
        written.split(',').map(|value| value.trim().to_string()).filter(|value| !value.is_empty()).collect()
    };
    if values.is_empty() {
        return Err(refused("give at least one value"));
    }
    Ok(Swept { address, values })
}

/// Every combination of the sweep's values as a variant, after checking it makes at most
/// `allowed` of them.
fn sweep_variants(lines: &[String], allowed: u64, observations: u32) -> Result<Vec<VariantInput>, OperationError> {
    let swept: Vec<Swept> = lines.iter().enumerate().map(|(place, line)| swept(line, place)).collect::<Result<_, _>>()?;
    let count = swept.iter().try_fold(1u64, |count, swept| count.checked_mul(swept.values.len() as u64)).unwrap_or(u64::MAX);
    if count > allowed {
        return Err(OperationError::invalid_input(format!(
            "the sweep asks for {count} variants, each of {observations} observations: at most {MAX_EXPERIMENT} observations in one experiment, the base and any other variants included"
        )));
    }
    let mut variants = Vec::new();
    let mut at = vec![0usize; swept.len()];
    for _ in 0..count {
        let values: Vec<String> = swept.iter().zip(&at).map(|(swept, &k)| format!("{} {}", swept.address, swept.values[k])).collect();
        variants.push(VariantInput { label: values.join(", "), changes: Vec::new(), commands: Some(values.iter().map(|value| format!("set {value}")).collect::<Vec<_>>().join("; ")) });
        // The last attribute changes fastest.
        for place in (0..at.len()).rev() {
            at[place] += 1;
            if at[place] < swept[place].values.len() {
                break;
            }
            at[place] = 0;
        }
    }
    Ok(variants)
}

/// A variant of an experiment's model: changes applied to a copy of it, never saved.
#[derive(Deserialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct VariantInput {
    /// Its name in the experiment's table, such as "two more mills".
    pub label: String,
    /// No longer read: refused, naming `commands`, which say the same (spec issue 353, PR E5).
    #[serde(default)]
    #[schemars(skip)]
    pub changes: Vec<serde_json::Value>,
    /// Commands as run_commands reads them, such as `set Buffer 1.capacity 5; set Mill.process_time 50s`,
    /// applied after `changes`.
    pub commands: Option<String>,
}

/// A variant's run.
#[derive(Serialize, JsonSchema)]
pub struct VariantRun {
    pub label: String,
    pub run: String,
}


#[derive(Serialize, JsonSchema)]
pub struct StartRunOutput {
    /// The run's id, such as `run-3`, for run_status, run_results and cancel_run.
    pub run: String,
    pub state: RunState,
    /// The model file was changed outside crabsim, or crabsim never saved it. It runs all the
    /// same, as it is now.
    pub changed_outside: bool,
    /// With `wait`, how the run stands when it ended or the wait was up, as run_status says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<RunStatusOutput>,
    /// The checks of the scenarios that run by themselves, started first since they weren't
    /// checked as they are now: get_status gives their verdicts once they end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<crate::scenarios::ScenarioRun>,
    /// Each variant's run, in the order given: experiment_table gives them as a table.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<VariantRun>,
    /// For an agent, while nothing is agreed about the model and no request waits: what to do
    /// next, which is to read get_status and propose a request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// The model a variant makes of `base`, the model at `path`, refused naming the change or command that can't apply,
/// or a change to what was agreed: variants are compared on the same lines.
pub(crate) fn variant_model(base: &crabsim_model::Model, place: usize, variant: &VariantInput, (places, path): (&crabsim_model::LibraryPlaces, &str)) -> Result<crabsim_model::Model, OperationError> {
    let named = |why: String| OperationError::invalid_input(format!("variants/{place} ({}): {why}", variant.label));
    if !variant.changes.is_empty() {
        return Err(named("a variant takes `commands` as run_commands reads them, such as `set Mill.process_time 50s; add Buffer 2`, not `changes`".to_string()));
    }
    let mut model = base.clone();
    if let Some(commands) = &variant.commands {
        let changes = crate::commands::changes_of(commands, &model).map_err(|why| named(format!("commands: {why}")))?;
        model = crate::edit::apply(&model, changes, true, None, (places, path.to_string())).map_err(|mut error| {
            error.message = format!("variants/{place} ({}), its commands: {}", variant.label, error.message);
            error
        })?.0;
    }
    if model.expectations != base.expectations || model.requests != base.requests || model.scenarios != base.scenarios {
        return Err(named("a variant changes the model, not its expectations, requests or scenarios, so that every variant is judged on the same lines".to_string()));
    }
    Ok(model)
}

/// The longest an experiment may be: variants, the base included, times observations.
pub const MAX_EXPERIMENT: u64 = 10_000;

/// A model file read and checked for running.
pub(crate) struct Prepared {
    pub model: crabsim_model::Model,
    pub description: ModelDescription,
    /// Its canonical text and that text's hash, as runs record them.
    pub canonical: String,
    pub hash: String,
    pub changed_outside: bool,
    /// The code modules it runs, each with its SHA-256, as runs record them.
    pub modules: Vec<(String, String)>,
}

/// Reads and checks the model file at `path`, whose text is `text`, with its code.
pub(crate) fn prepare(catalogue: &Catalogue, path: &str, text: &str) -> Result<Prepared, OperationError> {
    let changed_outside = crate::editing::changed_outside(catalogue, path, text)?;
    let model = crate::libraries::load(catalogue, Some(path), text).map_err(|problems| OperationError::invalid_model(&format!("`{path}`"), &problems))?;
    // Its own code modules changed since they were built are built first (spec issue 156, PR 3b-2).
    crate::code_files::build_stale(catalogue, path)?;
    prepare_model(catalogue, path, &format!("`{path}`"), model, changed_outside)
}

/// Checks `model`, the model file `path`'s or a variant of it, called `what` in a refusal, for
/// running, with its code.
pub(crate) fn prepare_model(catalogue: &Catalogue, path: &str, what: &str, model: crabsim_model::Model, changed_outside: bool) -> Result<Prepared, OperationError> {
    // Each library version it uses is kept in the models folder, so the run can be read back
    // and run again after the version leaves crabsim's home (ADR 0040).
    crate::libraries::keep_in_folder(catalogue, &model)?;
    // A variant or a scenario may call a library's code where the model file doesn't.
    crate::code_files::build_older(catalogue, path, &model)?;
    // Its code, from the folder's `code/`, is loaded and checked now too (ADR 0029).
    let invalid = |problems: Vec<crabsim_model::Problem>| OperationError::invalid_model(what, &problems);
    let (library, problems) = model.load_code(catalogue.folder().tree(), Some(path));
    if !problems.is_empty() {
        return Err(invalid(problems));
    }
    let modules = library.modules().iter().map(|module| (module.name().to_string(), module.hash().to_string())).collect();
    // Every run keeps its code's first log lines, which `code_log` writes to the store.
    let options = crabsim_model::crabsim_code::Options { keep_log: LOG_LINES_KEPT, ..Default::default() };
    let description = model.to_description_with_code(std::sync::Arc::new(library), options).map_err(invalid)?;
    let canonical = model.save();
    let hash = crate::edit::hash(&canonical);
    Ok(Prepared { model, description, canonical, hash, changed_outside, modules })
}

/// The scenario a run is of (ADR 0043), its model already the scenario's.
#[derive(Clone)]
pub(crate) struct RanScenario {
    pub name: String,
    /// The scenario as the model file wrote it, as JSON.
    pub text: String,
    /// The hash of the model it was made from, as the file held it.
    pub base_hash: String,
}

/// How to run a prepared model.
pub(crate) struct Launch {
    pub seed: u64,
    pub length: SimTime,
    pub warm_up: SimTime,
    pub observations: u32,
    pub deterministic: bool,
    pub label: Option<String>,
    /// The scenario it runs, whose lines it judges: without one it judges nothing.
    pub scenario: Option<RanScenario>,
    /// For the scenario's check, rather than an experiment, the newest change in the file's
    /// history it checks, if any.
    pub check: Option<Option<i64>>,
    /// Whether its code's log lines go into the store.
    pub code_log: bool,
    /// The experiment it is part of, by its base run's id, and for a variant its changes as
    /// JSON.
    pub experiment: Option<String>,
    pub variant: Option<String>,
    /// A quick run, started without the mark that validate_model found the model valid (spec
    /// issue 353, PR E5): never a scenario's check.
    pub quick: bool,
    /// The files its code reads and writes, one for every run of an experiment.
    pub files: Arc<SharedFiles>,
}

/// Records a run of a prepared model in the store and queues its observations, giving its id.
pub(crate) fn launch_run(catalogue: &Catalogue, path: &str, prepared: &Prepared, launch: Launch) -> Result<String, OperationError> {
    let model = &prepared.model;
    let objects = (0..model.instances.len())
        .map(|index| ObjectInfo {
            name: model.instances[index].name.clone(),
            class: model.instances[index].class.clone(),
            built_in: model.resolve(index).expect("a valid model resolves").built_in,
        })
        .collect();
    let who = catalogue.who()?;
    let store = catalogue.store()?;
    let judged: Vec<&str> = if launch.scenario.is_some() { model.lines().iter().map(|line| line.expectation.id.as_str()).collect() } else { Vec::new() };
    let judged = serde_json::to_string(&judged).expect("ids serialise");
    let number = store.change(|connection| {
        connection.execute(
            "INSERT INTO runs (model_path, model_text, model_hash, seed, length_s, warm_up_s, observations, label, source, crabsim_version, started, state, process, crabsim_build, agent, deterministic, checked_change, expectations, experiment, variant, quick, scenario, scenario_text, base_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), 'queued', ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
            params![
                path,
                prepared.canonical,
                prepared.hash,
                launch.seed.to_string(),
                launch.length.as_secs_f64(),
                launch.warm_up.as_secs_f64(),
                launch.observations,
                launch.label,
                catalogue.source().name(),
                env!("CARGO_PKG_VERSION"),
                catalogue.process_id(),
                env!("CRABSIM_BUILD"),
                who,
                launch.deterministic,
                launch.check.flatten(),
                judged,
                launch.experiment,
                launch.variant,
                launch.quick,
                launch.scenario.as_ref().map(|scenario| &scenario.name),
                launch.scenario.as_ref().map(|scenario| &scenario.text),
                launch.scenario.as_ref().map(|scenario| &scenario.base_hash),
            ],
        )?;
        let number = connection.last_insert_rowid();
        // Which code ran, exactly, as `crabsim_build` says which crabsim (spec issue 156).
        for (module, hash) in &prepared.modules {
            connection.execute("INSERT INTO code_modules (run, module, hash) VALUES (?1, ?2, ?3)", params![format!("run-{number}"), module, hash])?;
        }
        // And which library versions it used (ADR 0040), whose copies the models folder then keeps.
        for linked in &model.linked {
            // A draft keeps its library.json and a hash of its files, so the run isn't read again
            // once the draft changed (ADR 0040).
            let draft = crate::libraries::is_draft(catalogue, &linked.files).then(|| (linked.library.save(), crate::libraries::draft_hash(&linked.files)));
            connection.execute(
                "INSERT INTO run_libraries (run, library, version, needed_by, draft_file, draft_hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![format!("run-{number}"), linked.library.name, linked.library.version, linked.needed_by, draft.as_ref().map(|draft| &draft.0), draft.as_ref().map(|draft| &draft.1)],
            )?;
        }
        // A check has a number, its run's, which an experiment hasn't.
        if launch.check.is_some() {
            connection.execute("UPDATE runs SET check_number = ?1 WHERE number = ?1", [number])?;
        }
        Ok(number)
    })?;
    drop(store);
    let id = format!("run-{number}");
    let expectations = if launch.scenario.is_some() { model.bound_expectations() } else { Vec::new() };
    let mut description = prepared.description.clone();
    description.set_files(launch.files.files.clone());
    let plan = Plan {
        id: id.clone(),
        model: description,
        files: launch.files,
        files_noted: Mutex::default(),
        is_base: launch.variant.is_none(),
        objects,
        seed: launch.seed,
        length: launch.length,
        warm_up: launch.warm_up,
        observations: launch.observations,
        deterministic: launch.deterministic,
        code_log: launch.code_log,
        watches: model.entry_watches(&expectations),
        expectations,
        expectation_ids: model.lines().iter().map(|line| line.expectation.id.clone()).collect(),
    };
    catalogue.jobs().submit(plan);
    Ok(id)
}

impl Operation for StartRun {
    const NAME: &'static str = "start_run";
    const DESCRIPTION: &'static str = "Starts an experiment on a model file in the models folder: its observations run in the background, in parallel, one per CPU core, and their results go into the results store. Returns the run's id at once, or with `wait` once it ended: poll run_status until it's done, then read run_results. The model is read and checked now, and an invalid one is refused with every problem. Later changes to the file don't reach the run. Observation k (from 1) gets the seed splitmix64(seed + k), reported with its results. Runs with the same seed and number of observations are paired, even of different models: each instance's random numbers come from the seed and its stream, which it keeps through every edit, so the difference between a variant and its original has a far narrower interval than either alone. 10 observations is a start: run more if an interval is too wide to decide. `variants` runs variants beside it, needing no file or claim: each a label with `commands` as run_commands reads them on a copy never saved, not touching expectations, requests or scenarios, its own run with the same seeds; `sweep` makes a variant of every combination of attributes' values, such as `Buffer 1.capacity 1..10`; at most 10,000 observations in all. experiment_table compares them. To check the model as agreed, use run_scenarios.";
    const EFFECT: Effect = Effect::Additive;
    type Input = StartRunInput;
    type Output = StartRunOutput;

    fn run(catalogue: &Catalogue, input: StartRunInput) -> Result<StartRunOutput, OperationError> {
        if input.scenario.is_some() && (input.length.is_some() || input.warm_up.is_some() || input.observations.is_some() || input.deterministic) {
            return Err(OperationError::invalid_input("a `scenario` has its own `length`, `warm_up`, `observations` and whether anything is random: leave them out, or run without a scenario"));
        }
        let mut length = match &input.length {
            Some(length) => time_input("length", length)?,
            None if input.scenario.is_some() => SimTime::ZERO,
            None => return Err(OperationError::invalid_input("give the `length` to run, such as \"30d\", or a `scenario` of the model to run it in")),
        };
        if length == SimTime::ZERO && input.scenario.is_none() {
            return Err(OperationError::invalid_input("`length` must be longer than 0"));
        }
        let mut warm_up = input.warm_up.as_deref().map(|typed| time_input("warm_up", typed)).transpose()?.unwrap_or(SimTime::ZERO);
        let mut observations = input.observations.unwrap_or(if input.deterministic || input.quick { 1 } else { 10 });
        if !(1..=MAX_OBSERVATIONS).contains(&observations) {
            return Err(OperationError::invalid_input(format!("`observations` must be from 1 to {MAX_OBSERVATIONS}")));
        }
        if input.wait.is_some_and(|wait| !(1..=60).contains(&wait)) {
            return Err(OperationError::invalid_input("`wait` must be from 1 to 60 seconds"));
        }
        let (_, text) = read_file(catalogue, &input.model)?;
        let prepared = prepare(catalogue, &input.model, &text)?;
        // An agent runs a model validate_model found valid since its last change, or runs it quick
        // (spec issue 353, PR E5).
        if !input.quick {
            crate::validated::needed(catalogue, &input.model, &text, "running it")?;
        }
        // In a scenario, the model with its values is what runs, a variant's too: its commands
        // apply to the model first.
        let mut base = (prepared.changed_outside, None, input.deterministic, None);
        if let Some(name) = &input.scenario {
            let (ready, run, scenario) = crate::scenarios::prepare_scenario(catalogue, &input.model, &format!("`{}`", input.model), &prepared, name)?;
            (length, warm_up, observations) = (run.settings.length, run.settings.warm_up, run.settings.observations);
            base = (prepared.changed_outside, Some(ready), crate::scenarios::decided_by_one(&run), Some(scenario));
        }
        let (changed_outside, inside, deterministic, scenario) = base;
        let mut input = input;
        if !input.sweep.is_empty() {
            // What is left for the sweep's variants beside the base and those given.
            let allowed = (MAX_EXPERIMENT / u64::from(observations)).saturating_sub(input.variants.len() as u64 + 1);
            let swept = sweep_variants(&input.sweep, allowed, observations)?;
            input.variants.extend(swept);
        }
        let runs = (input.variants.len() as u64 + 1) * u64::from(observations);
        if !input.variants.is_empty() && runs > MAX_EXPERIMENT {
            return Err(OperationError::invalid_input(format!(
                "{} variants and the base of {observations} observations each make {runs} observations: at most {MAX_EXPERIMENT} in one experiment",
                input.variants.len()
            )));
        }
        let mut labels = std::collections::HashSet::new();
        let mut variants = Vec::new();
        for (place, variant) in input.variants.iter().enumerate() {
            if !labels.insert(variant.label.as_str()) {
                return Err(OperationError::invalid_input(format!("variants/{place}: another variant is labelled `{}` too: give each its own label", variant.label)));
            }
            let model = variant_model(&prepared.model, place, variant, (&crate::libraries::places_for(catalogue, Some(&input.model)), &input.model))?;
            let what = format!("variant `{}` of `{}`", variant.label, input.model);
            let ready = prepare_model(catalogue, &input.model, &what, model, changed_outside)?;
            variants.push(match &input.scenario {
                None => (ready, None, deterministic),
                Some(name) => {
                    let (ready, run, scenario) = crate::scenarios::prepare_scenario(catalogue, &input.model, &what, &ready, name)?;
                    if run.settings.observations != observations {
                        return Err(OperationError::invalid_input(format!(
                            "{what} runs `{name}` {} times and the base {observations} times, since only one of them has breakdowns there and the scenario gives no number of runs: set its `observations`, so they can be compared",
                            run.settings.observations
                        )));
                    }
                    (ready, Some(scenario), crate::scenarios::decided_by_one(&run))
                }
            });
        }
        // The scenarios that run by themselves are checked first, unless they were as they are now
        // (ADR 0043). A quick run starts none.
        let checks = if input.deterministic || input.quick { Vec::new() } else { crate::scenarios::run_by_themselves(catalogue, &input.model, &prepared)? };
        let ready = inside.as_ref().unwrap_or(&prepared);
        let files = SharedFiles::new(catalogue.folder());
        let launch = Launch {
            seed: input.seed,
            length,
            warm_up,
            observations,
            deterministic,
            label: input.label.clone(),
            scenario,
            check: None,
            code_log: input.code_log,
            experiment: None,
            variant: None,
            quick: input.quick,
            files: files.clone(),
        };
        let id = launch_run(catalogue, &input.model, ready, launch)?;
        let mut runs = Vec::new();
        if !variants.is_empty() {
            let store = catalogue.store()?;
            store.connection().execute("UPDATE runs SET experiment = ?1 WHERE number = ?2", params![id, run_number(&id)?])?;
            drop(store);
            for (variant, (ready, scenario, deterministic)) in input.variants.iter().zip(&variants) {
                let changes = serde_json::json!({ "commands": variant.commands });
                let launch = Launch {
                    seed: input.seed,
                    length,
                    warm_up,
                    observations,
                    deterministic: *deterministic,
                    label: Some(variant.label.clone()),
                    scenario: scenario.clone(),
                    check: None,
                    code_log: input.code_log,
                    experiment: Some(id.clone()),
                    variant: Some(changes.to_string()),
                    quick: input.quick,
                    files: files.clone(),
                };
                runs.push(VariantRun { label: variant.label.clone(), run: launch_run(catalogue, &input.model, ready, launch)? });
            }
        }
        let next = crate::agreeing::next_step(catalogue, &prepared.model);
        let Some(wait) = input.wait else {
            return Ok(StartRunOutput { run: id, state: RunState::Queued, changed_outside, status: None, checks, variants: runs, next });
        };
        // Waits for a short run, saving the agent a call to run_status.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(u64::from(wait));
        loop {
            let status = RunStatus::run(catalogue, RunInput { run: id.clone() })?;
            let mut ended = !matches!(status.state, RunState::Queued | RunState::Running);
            for variant in &runs {
                ended &= !matches!(RunStatus::run(catalogue, RunInput { run: variant.run.clone() })?.state, RunState::Queued | RunState::Running);
            }
            if ended || std::time::Instant::now() >= deadline {
                return Ok(StartRunOutput { run: id, state: status.state, changed_outside, status: Some(status), checks, variants: runs, next });
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

// --- run_status ---

pub struct RunStatus;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunInput {
    /// The run's id, such as `run-3`.
    pub run: String,
}

/// An observation running now.
#[derive(Serialize, JsonSchema)]
pub struct RunningObservation {
    /// From 1.
    pub observation: u32,
    /// The simulated time it has reached, warm-up included, as the UI shows time.
    pub reached: String,
}

#[derive(Serialize, JsonSchema)]
pub struct RunStatusOutput {
    pub run: String,
    pub state: RunState,
    /// How many observations the run has.
    pub observations: u32,
    /// How many have ended, including failed ones.
    pub ended: u32,
    /// How many ended with a run error.
    pub failed: u32,
    /// The observations running now, and how far each has got.
    pub running: Vec<RunningObservation>,
    /// Whether this process is running it. A run started by another crabsim process shows only
    /// what the store holds.
    pub here: bool,
    /// For a model with user code, the share of the ended observations' wall time its code took,
    /// 0 to 1: get_performance says which function where.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_share: Option<f64>,
    /// A quick run, of a model not validated since its last change (start_run's `quick`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quick: bool,
}

impl Operation for RunStatus {
    const NAME: &'static str = "run_status";
    const DESCRIPTION: &'static str = "Tells how a run stands: queued, running, done, failed, cancelled, or interrupted when the process running it ended first, how many of its observations have ended, and the simulated time each running observation has reached, so a slow run can be told from a stuck one. A run is done once every observation ended and at least one ran to its end, and failed only if every observation failed. `here` says whether this server is running it: a run started by another crabsim process, such as the CLI, shows only what the results store holds, and can't be cancelled from here.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = RunInput;
    type Output = RunStatusOutput;

    fn run(catalogue: &Catalogue, input: RunInput) -> Result<RunStatusOutput, OperationError> {
        status(catalogue, &input.run, catalogue.jobs().status(&input.run))
    }
}

/// A run's status, from this process's job if there is one, and otherwise from the store.
fn status(catalogue: &Catalogue, id: &str, progress: Option<Progress>) -> Result<RunStatusOutput, OperationError> {
    let number = run_number(id)?;
    let store = catalogue.swept_store()?;
    let stored = store
        .connection()
        .query_row(
            "SELECT state, observations, (SELECT count(*) FROM observations WHERE run = ?2), (SELECT count(*) FROM observations WHERE run = ?2 AND error IS NOT NULL), quick
             FROM runs WHERE number = ?1",
            params![number, id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?, row.get::<_, u32>(2)?, row.get::<_, u32>(3)?, row.get::<_, bool>(4)?)),
        )
        .optional()?;
    let Some((state, observations, ended, failed, quick)) = stored else {
        return Err(OperationError::not_found(format!("there is no run `{id}` in the results store")));
    };
    let code_share = store
        .connection()
        .query_row(
            "SELECT sum(CASE WHEN part = 'code' THEN wall_time_s END), sum(wall_time_s) FROM performance WHERE run = ?1",
            [id],
            |row| Ok((row.get::<_, Option<f64>>(0)?, row.get::<_, Option<f64>>(1)?)),
        )?;
    let code_share = match code_share {
        (Some(code), Some(all)) if all > 0.0 => Some(code / all),
        (Some(_), _) => Some(0.0),
        _ => None,
    };
    Ok(match progress {
        Some(progress) => RunStatusOutput {
            run: id.to_string(),
            state: progress.state,
            observations,
            ended: progress.ended,
            failed: progress.failed,
            running: progress.running.iter().map(|&(k, time)| RunningObservation { observation: k, reached: format_time_exact(time) }).collect(),
            here: true,
            code_share,
            quick,
        },
        None => RunStatusOutput { run: id.to_string(), state: RunState::from_name(&state), observations, ended, failed, running: Vec::new(), here: false, code_share, quick },
    })
}

// --- cancel_run ---

pub struct CancelRun;

impl Operation for CancelRun {
    const NAME: &'static str = "cancel_run";
    const DESCRIPTION: &'static str = "Cancels a run: observations not started yet never start, and running ones stop within moments. Returns once nothing of the run is running. Observations that already ended keep their results. Cancelling a run that has finished changes nothing.";
    const EFFECT: Effect = Effect::Additive;
    type Input = RunInput;
    type Output = RunStatusOutput;

    fn run(catalogue: &Catalogue, input: RunInput) -> Result<RunStatusOutput, OperationError> {
        run_number(&input.run)?;
        let progress = catalogue.jobs().cancel(&input.run);
        let status = status(catalogue, &input.run, progress)?;
        if !status.here && !status.state.is_finished() {
            return Err(OperationError::invalid_input(format!(
                "`{}` was started by another crabsim process, which is the only one that can cancel it",
                input.run
            )));
        }
        Ok(status)
    }
}
