//! Findings as the catalogue gives them (ADR 0030, amended 2026-12-08, spec issue 253): crabsim's
//! own notes on a run, never verdicts. A gridlock, which every observation looks for at its end
//! (`crabsim::findings`), is read from the results store's `findings` table; a timer that fires
//! often for the model's events, likely code polling for a change, from its `performance` table.

use crabsim::time::format_time_exact;
use crabsim::SimTime;
use rusqlite::{params, Connection};
use schemars::JsonSchema;
use serde::Serialize;

/// A note crabsim made on a run by itself. It is never a verdict, and changes no stage.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Finding {
    /// What was found: `gridlock`, objects each blocked by the next in a cycle, all full and none
    /// interrupted, so nothing in it can move again; or `timer`, a function of user code called
    /// back by its timer often for the model's events, as code that polls for a change is.
    pub kind: String,
    /// A gridlock's objects in the cycle, each waiting for the next and the last for the first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<String>,
    /// A timer's function, `<module>.<function>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function: Option<String>,
    /// A timer's calls in that observation, and the model's other events there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calls: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<u64>,
    /// The share, 0 to 1, of that observation's wall time a timer's calls took, which differs
    /// between machines.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share: Option<f64>,
    /// The run and observation it was first found in, for get_decisions.
    pub run: String,
    pub observation: u32,
    /// In how many of the runs' observations it was found, of how many ended.
    pub found_in: u32,
    pub of_observations: u32,
    /// The MUs a gridlock's objects held in that observation, by id, as get_decisions takes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mus: Vec<u64>,
    /// When it began in that observation, since Init: nothing in it moved after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub began: Option<String>,
    /// In a sentence.
    pub says: String,
}

/// A timer is noted once its function was called at least this many times in an observation...
const TIMER_CALLS: u64 = 1_000;
/// ...and more than once for every this many of the model's other events (Marcus, 2026-12-15).
/// The seat line's 1 s poll was once in 11, its 10 s poll once in 110; an hourly report in it once
/// in 40,000.
const TIMER_EVENTS_PER_CALL: u64 = 200;

/// The findings of `runs`, alike ones (a gridlock's same objects, a timer's same function)
/// together, gridlocks first, each kind in the order first found.
pub(crate) fn of_runs(connection: &Connection, runs: &[String]) -> rusqlite::Result<Vec<Finding>> {
    let mut found = gridlocks(connection, runs)?;
    found.extend(timers(connection, runs)?);
    let ended = ended(connection, runs)?;
    for finding in &mut found {
        finding.of_observations = ended;
        finding.says = words(finding);
    }
    Ok(found)
}

/// The timers of `runs` alone, as get_performance gives them.
pub(crate) fn timers_of_runs(connection: &Connection, runs: &[String]) -> rusqlite::Result<Vec<Finding>> {
    let mut found = timers(connection, runs)?;
    let ended = ended(connection, runs)?;
    for finding in &mut found {
        finding.of_observations = ended;
        finding.says = words(finding);
    }
    Ok(found)
}

/// How many of the runs' observations ended without an error.
fn ended(connection: &Connection, runs: &[String]) -> rusqlite::Result<u32> {
    let mut count = connection.prepare("SELECT count(*) FROM observations WHERE run = ?1 AND error IS NULL")?;
    let mut ended = 0;
    for run in runs {
        ended += count.query_row([run], |row| row.get::<_, u32>(0))?;
    }
    Ok(ended)
}

/// The functions called back by their timers often for the model's events, from the
/// `performance` table: a function's calls at no object are its timer's, and its calls as one of
/// the model's hooks around Init and Reset, a few at most, too few to matter.
fn timers(connection: &Connection, runs: &[String]) -> rusqlite::Result<Vec<Finding>> {
    let mut found: Vec<Finding> = Vec::new();
    let mut rows = connection.prepare(
        "SELECT code.observation, code.function, sum(code.calls), engine.events, sum(code.wall_time_s),
                (SELECT sum(wall_time_s) FROM performance AS every WHERE every.run = code.run AND every.observation = code.observation)
         FROM performance AS code JOIN performance AS engine ON engine.run = code.run AND engine.observation = code.observation AND engine.part = 'engine'
         JOIN observations ON observations.run = code.run AND observations.number = code.observation AND observations.error IS NULL
         WHERE code.run = ?1 AND code.part = 'code' AND code.object IS NULL
         GROUP BY code.observation, code.function ORDER BY code.observation, code.function",
    )?;
    for run in runs {
        let read = rows.query_map(params![run], |row| {
            Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)? as u64, row.get::<_, i64>(3)? as u64, row.get::<_, f64>(4)?, row.get::<_, Option<f64>>(5)?))
        })?;
        let read: Vec<_> = read.collect::<rusqlite::Result<_>>()?;
        for (observation, function, calls, events, wall, whole) in &read {
            // The model's other events: an observation's events count every timer's calls too.
            let timed: u64 = read.iter().filter(|other| other.0 == *observation).map(|other| other.2).sum();
            let others = events.saturating_sub(timed);
            if *calls < TIMER_CALLS || calls.saturating_mul(TIMER_EVENTS_PER_CALL) <= others {
                continue;
            }
            if let Some(known) = found.iter_mut().find(|known| known.function.as_ref() == Some(function)) {
                known.found_in += 1;
                continue;
            }
            found.push(Finding {
                kind: "timer".to_string(),
                objects: Vec::new(),
                function: Some(function.clone()),
                calls: Some(*calls),
                events: Some(others),
                share: whole.filter(|whole| *whole > 0.0).map(|whole| wall / whole),
                run: run.clone(),
                observation: *observation,
                found_in: 1,
                of_observations: 0,
                mus: Vec::new(),
                began: None,
                says: String::new(),
            });
        }
    }
    Ok(found)
}

/// The gridlocks of `runs`, alike ones (the same objects) together, in the order first found.
fn gridlocks(connection: &Connection, runs: &[String]) -> rusqlite::Result<Vec<Finding>> {
    let mut found: Vec<Finding> = Vec::new();
    let mut rows = connection.prepare("SELECT observation, kind, objects, mus, began_s FROM findings WHERE run = ?1 ORDER BY observation, rowid")?;
    for run in runs {
        let read = rows.query_map(params![run], |row| {
            Ok((row.get::<_, u32>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, Option<f64>>(4)?))
        })?;
        for row in read {
            let (observation, kind, objects, mus, began) = row?;
            let objects: Vec<String> = serde_json::from_str(&objects).unwrap_or_default();
            if let Some(known) = found.iter_mut().find(|known| known.kind == kind && same_cycle(&known.objects, &objects)) {
                known.found_in += 1;
                continue;
            }
            found.push(Finding {
                kind,
                objects,
                function: None,
                calls: None,
                events: None,
                share: None,
                run: run.clone(),
                observation,
                found_in: 1,
                of_observations: 0,
                mus: serde_json::from_str(&mus).unwrap_or_default(),
                began: began.map(|began| format_time_exact(SimTime::from_secs_f64(began))),
                says: String::new(),
            });
        }
    }
    Ok(found)
}

/// The same objects, whichever one the cycle was written from.
fn same_cycle(one: &[String], other: &[String]) -> bool {
    let mut one = one.to_vec();
    let mut other = other.to_vec();
    one.sort();
    other.sort();
    one == other
}

fn words(finding: &Finding) -> String {
    let observations = if finding.of_observations > 1 { format!(" in {} of {} observations", finding.found_in, finding.of_observations) } else { String::new() };
    if finding.kind == "timer" {
        let calls = finding.calls.unwrap_or_default();
        let every = finding.events.unwrap_or_default() as f64 / calls.max(1) as f64;
        let every = if every < 1.0 { "more often than the model's other events".to_string() } else { format!("once for every {} of the model's other events", every.round().max(1.0)) };
        let share = match finding.share {
            Some(share) if share >= 0.01 => format!(", and took {:.0}% of the run's time", share * 100.0),
            _ => String::new(),
        };
        return format!(
            "timer{observations}: {} was called back {calls} times ({} observation {}), {every}{share}. If it looks whether something changed, act in a hook where it changes instead (on entry, on exit, a distribution); get_performance shows its cost",
            finding.function.as_deref().unwrap_or_default(),
            finding.run,
            finding.observation,
        );
    }
    let cycle = format!("{} > {}", finding.objects.join(" > "), finding.objects[0]);
    let when = match &finding.began {
        Some(began) => format!(" from {began}"),
        None => String::new(),
    };
    format!(
        "gridlock{observations}: {cycle} each wait for the next for good{when} ({} observation {}), holding MUs {}; get_decisions tells where those MUs were sent and why",
        finding.run,
        finding.observation,
        finding.mus.iter().map(u64::to_string).collect::<Vec<_>>().join(", ")
    )
}
