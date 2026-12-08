//! Findings as the catalogue gives them (ADR 0030, amended 2026-12-08, spec issue 253): crabsim's
//! own notes on a run, never verdicts, read from the results store's `findings` table. The only
//! kind is gridlock, which every observation looks for at its end (`crabsim::findings`).

use crabsim::time::format_time_exact;
use crabsim::SimTime;
use rusqlite::{params, Connection};
use schemars::JsonSchema;
use serde::Serialize;

/// A note crabsim made on a run by itself. It is never a verdict, and changes no stage.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Finding {
    /// What was found: `gridlock`, objects each blocked by the next in a cycle, all full and none
    /// interrupted, so nothing in it can move again.
    pub kind: String,
    /// The objects in the cycle, each waiting for the next and the last for the first.
    pub objects: Vec<String>,
    /// The run and observation it was first found in, for get_decisions.
    pub run: String,
    pub observation: u32,
    /// In how many of the runs' observations it was found, of how many ended.
    pub found_in: u32,
    pub of_observations: u32,
    /// The MUs the objects held in that observation, by id, as get_decisions takes them.
    pub mus: Vec<u64>,
    /// When it began in that observation, since Init: nothing in it moved after.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub began: Option<String>,
    /// In a sentence.
    pub says: String,
}

/// The findings of `runs`, alike ones (the same objects) together, in the order first found.
pub(crate) fn of_runs(connection: &Connection, runs: &[String]) -> rusqlite::Result<Vec<Finding>> {
    let mut found: Vec<Finding> = Vec::new();
    let mut ended = 0;
    let mut count = connection.prepare("SELECT count(*) FROM observations WHERE run = ?1 AND error IS NULL")?;
    let mut rows = connection.prepare("SELECT observation, kind, objects, mus, began_s FROM findings WHERE run = ?1 ORDER BY observation, rowid")?;
    for run in runs {
        ended += count.query_row([run], |row| row.get::<_, u32>(0))?;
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
    for finding in &mut found {
        finding.of_observations = ended;
        finding.says = words(finding);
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
    let cycle = format!("{} > {}", finding.objects.join(" > "), finding.objects[0]);
    let when = match &finding.began {
        Some(began) => format!(" from {began}"),
        None => String::new(),
    };
    let observations = if finding.of_observations > 1 { format!(" in {} of {} observations", finding.found_in, finding.of_observations) } else { String::new() };
    format!(
        "gridlock{observations}: {cycle} each wait for the next for good{when} ({} observation {}), holding MUs {}; get_decisions tells where those MUs were sent and why",
        finding.run,
        finding.observation,
        finding.mus.iter().map(u64::to_string).collect::<Vec<_>>().join(", ")
    )
}
