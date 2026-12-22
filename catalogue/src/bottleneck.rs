//! The likely bottleneck, by one rule for everyone: the window applies it to a live run's state,
//! and `find_bottleneck` to a run in the results store, so a person and an agent never disagree.
//!
//! The rule: among Stations, Conveyors and cross conveyors, the one busy and full, loading or
//! unloading, or interrupted (failed, stopped or paused) the largest share of the time. A Station with capacity working with free places isn't what limits the flow, and nor is a Conveyor moving MUs with room at its start, or accumulating behind a slow successor. The glossary's bottleneck is what limits the flow, with what is upstream of it mostly
//! blocked and what is downstream mostly starved, so its direct neighbours' shares come with it as
//! evidence. It is likely, not certain: changing it and comparing runs settles it.

use crate::error::OperationError;
use crate::jobs::run_number;
use crate::results::shown;
use crate::{entry, Catalogue, Effect, Entry, Operation};
use rusqlite::OptionalExtension;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub(crate) fn entries() -> Vec<Entry> {
    vec![entry::<FindBottleneck>()]
}

/// How many Stations and Conveyors the ranking lists.
const RANKING_LENGTH: usize = 5;

/// What the rule says, for anyone reading its answer.
pub const RULE: &str = "The likely bottleneck is the Station or Conveyor busy and full, loading or unloading, or interrupted (failed, stopped or paused) the largest share of the time: a Station with a capacity above 1 counts only the time every place was in work, not time working with free places or while a finished MU couldn't leave, and a Conveyor only the time it moved MUs with its start taken, so that no MU could enter, not time moving with room at its start or while the MU at its end waited for a successor, and a CrossConveyor all the time it moved or switched an MU, but not while one waited for what comes after it. It is likely, not certain: what is upstream of a bottleneck is mostly blocked and what is downstream mostly idle, waiting for MUs, so check its neighbours, and settle it by running the model with it faster and comparing the runs.";

/// One object's shares of the time measured, from 0 to 1, for judging the bottleneck.
#[derive(Debug, Clone, PartialEq)]
pub struct Shares {
    pub name: String,
    /// Source, Station, Buffer, Drain or Conveyor.
    pub built_in: String,
    pub working: f64,
    /// Working with every place in work: all of `working` for a Station of capacity 1. For a Conveyor, working with its start taken.
    pub working_full: f64,
    pub blocked: f64,
    pub idle: f64,
    pub failed: f64,
    pub paused: f64,
    /// A Station's loading and unloading together, which count as busy (ADR 0034).
    pub handling: f64,
}

impl Shares {
    /// Busy and full, loading or unloading, or interrupted: the share of time it worked at its
    /// limit or was kept from it. Blocked time never counts, a cross conveyor's no more than a
    /// Station's: what holds it up lies after it (#231).
    pub fn full_or_interrupted(&self) -> f64 {
        self.working_full + self.handling + self.failed + self.paused
    }
}

/// The rule's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct LikelyBottleneck {
    pub instance: String,
    /// Busy and full plus failed plus paused.
    pub full_or_interrupted_share: f64,
    pub working_share: f64,
    pub working_full_share: f64,
    pub failed_share: f64,
    pub paused_share: f64,
    /// Each direct predecessor with its blocked share, in the order the connections are listed.
    pub upstream: Vec<(String, f64)>,
    /// Each direct successor but a Drain with its idle share: waiting for MUs.
    pub downstream: Vec<(String, f64)>,
    /// The Stations and Conveyors most busy or interrupted, most first, at most five, with that share.
    pub ranking: Vec<(String, f64)>,
}

/// The likely bottleneck among `objects`, with `connections` from predecessor to successor by
/// name, or `None` without Stations or Conveyors. A tie goes to the one listed first.
pub fn likely_bottleneck(objects: &[Shares], connections: &[(String, String)]) -> Option<LikelyBottleneck> {
    let mut stations: Vec<&Shares> = objects.iter().filter(|object| matches!(object.built_in.as_str(), "Station" | "IndexingTable" | "AssemblyStation" | "DisassemblyStation" | "Conveyor" | "CrossConveyor")).collect();
    // Stable, so a tie keeps the order the objects were listed in.
    stations.sort_by(|a, b| b.full_or_interrupted().total_cmp(&a.full_or_interrupted()));
    let found = *stations.first()?;
    let shares_of = |name: &str| objects.iter().find(|object| object.name == name);
    let upstream = connections
        .iter()
        .filter(|(_, to)| *to == found.name)
        .filter_map(|(from, _)| shares_of(from).map(|shares| (from.clone(), shares.blocked)))
        .collect();
    // A Drain takes MUs at once, so it is always idle and says nothing about the flow.
    let downstream = connections
        .iter()
        .filter(|(from, _)| *from == found.name)
        .filter_map(|(_, to)| shares_of(to).filter(|shares| shares.built_in != "Drain").map(|shares| (to.clone(), shares.idle)))
        .collect();
    Some(LikelyBottleneck {
        instance: found.name.clone(),
        full_or_interrupted_share: found.full_or_interrupted(),
        working_share: found.working,
        working_full_share: found.working_full,
        failed_share: found.failed,
        paused_share: found.paused,
        upstream,
        downstream,
        ranking: stations.iter().take(RANKING_LENGTH).map(|station| (station.name.clone(), station.full_or_interrupted())).collect(),
    })
}

// --- find_bottleneck ---

pub struct FindBottleneck;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindBottleneckInput {
    /// The run's id, such as `run-3`.
    pub run: String,
}

/// A neighbour upstream, with how much of the time it was blocked, from 0 to 1.
#[derive(Serialize, JsonSchema)]
pub struct Upstream {
    pub instance: String,
    pub blocked_share: f64,
}

/// A neighbour downstream, with how much of the time it was idle, waiting for MUs, from 0 to 1.
#[derive(Serialize, JsonSchema)]
pub struct Downstream {
    pub instance: String,
    pub idle_share: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct Likely {
    pub instance: String,
    /// Busy and full plus failed plus paused, from 0 to 1.
    pub full_or_interrupted_share: f64,
    pub working_share: f64,
    /// Working with every place in work: the same as working_share for a Station of capacity 1. For a Conveyor, working with its start taken.
    pub working_full_share: f64,
    pub failed_share: f64,
    pub paused_share: f64,
    /// Its direct predecessors, each with its blocked share: high for a bottleneck.
    pub upstream: Vec<Upstream>,
    /// Its direct successors but Drains, each with its idle share: high for a bottleneck. A Drain
    /// is always idle, so it says nothing.
    pub downstream: Vec<Downstream>,
}

#[derive(Serialize, JsonSchema)]
pub struct Ranked {
    pub instance: String,
    pub full_or_interrupted_share: f64,
}

#[derive(Serialize, JsonSchema)]
pub struct FindBottleneckOutput {
    pub run: String,
    /// How the answer was found, and how to make sure of it.
    pub rule: String,
    /// None when the model has no Station or Conveyor, or no observation has ended yet.
    pub likely: Option<Likely>,
    /// The Stations and Conveyors most busy and full or interrupted, most first, at most five.
    pub ranking: Vec<Ranked>,
}

impl Operation for FindBottleneck {
    const NAME: &'static str = "find_bottleneck";
    const DESCRIPTION: &'static str = "Names a run's likely bottleneck: the Station or Conveyor busy and full, loading or unloading, or interrupted (failed, stopped or paused) the largest share of the time, from the means over its observations (a Station with a capacity above 1 counts only the time every place was in work, and a Conveyor only the time it moved MUs with its start taken so that no MU could enter), with its direct predecessors' blocked shares and direct successors' idle shares as evidence (a bottleneck's upstream is mostly blocked and its downstream mostly idle), and the five Stations and Conveyors most busy and full or interrupted. Shares are from 0 to 1, to 4 significant digits. It is likely, not certain: settle it by running the model with that Station or Conveyor faster and comparing the runs with compare_runs. The window's statistics window uses the same rule.";
    const EFFECT: Effect = Effect::ReadOnly;
    type Input = FindBottleneckInput;
    type Output = FindBottleneckOutput;

    fn run(catalogue: &Catalogue, input: FindBottleneckInput) -> Result<FindBottleneckOutput, OperationError> {
        let number = run_number(&input.run)?;
        let id = input.run;
        let store = catalogue.store()?;
        let connection = store.connection();
        let model_text: String = connection
            .query_row("SELECT model_text FROM runs WHERE number = ?1", [number], |row| row.get(0))
            .optional()?
            .ok_or_else(|| OperationError::not_found(format!("there is no run `{id}` in the results store")))?;
        let (likely, ranking) = likely_in(connection, &id, &model_text)?;
        Ok(FindBottleneckOutput { run: id, rule: RULE.to_string(), likely, ranking })
    }
}

/// A stored run's likely bottleneck by the rule, from its means, with the Stations and Conveyors
/// ranked, which find_bottleneck and run_results give.
pub(crate) fn likely_in(connection: &rusqlite::Connection, id: &str, model_text: &str) -> Result<(Option<Likely>, Vec<Ranked>), OperationError> {
    {

        // Each object's mean share of every state over the observations that have it, in the order
        // the figures were written: model order.
        let mut objects: Vec<Shares> = Vec::new();
        let mut statement = connection.prepare(
            "SELECT object, built_in_class, statistic, avg(value) FROM statistics
             WHERE run = ?1 AND statistic IN ('working_share', 'working_full_share', 'blocked_share', 'idle_share', 'failed_share', 'paused_share', 'loading_share', 'unloading_share') AND built_in_class != 'MU'
             GROUP BY object, statistic ORDER BY min(rowid)",
        )?;
        let rows = statement.query_map([id], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, f64>(3)?)))?;
        let mut index: HashMap<String, usize> = HashMap::new();
        // Only a Station with capacity or a Conveyor has its full share stored: for the rest it is all working.
        let mut full_stored: Vec<bool> = Vec::new();
        for row in rows {
            let (name, built_in, statistic, mean) = row?;
            let at = *index.entry(name.clone()).or_insert_with(|| {
                objects.push(Shares { name, built_in, working: 0.0, working_full: 0.0, blocked: 0.0, idle: 0.0, failed: 0.0, paused: 0.0, handling: 0.0 });
                full_stored.push(false);
                objects.len() - 1
            });
            let shares = &mut objects[at];
            match statistic.as_str() {
                "working_share" => shares.working = mean,
                "working_full_share" => {
                    shares.working_full = mean;
                    full_stored[at] = true;
                }
                "blocked_share" => shares.blocked = mean,
                "idle_share" => shares.idle = mean,
                "failed_share" => shares.failed = mean,
                "loading_share" | "unloading_share" => shares.handling += mean,
                _ => shares.paused = mean,
            }
        }
        for (shares, stored) in objects.iter_mut().zip(full_stored) {
            if !stored {
                shares.working_full = shares.working;
            }
        }
        let connections: Vec<(String, String)> = crate::libraries::load_ran(connection, id, model_text)
            .map(|model| {
                model.instances.iter().flat_map(|instance| model.successors(&instance.name).into_iter().map(|to| (instance.name.clone(), to.to_string()))).collect()
            })
            .unwrap_or_default();

        let found = likely_bottleneck(&objects, &connections);
        let ranking = found
            .as_ref()
            .map(|found| found.ranking.iter().map(|(instance, share)| Ranked { instance: instance.clone(), full_or_interrupted_share: shown(*share) }).collect())
            .unwrap_or_default();
        let likely = found.map(|found| Likely {
            instance: found.instance,
            full_or_interrupted_share: shown(found.full_or_interrupted_share),
            working_share: shown(found.working_share),
            working_full_share: shown(found.working_full_share),
            failed_share: shown(found.failed_share),
            paused_share: shown(found.paused_share),
            upstream: found.upstream.into_iter().map(|(instance, share)| Upstream { instance, blocked_share: shown(share) }).collect(),
            downstream: found.downstream.into_iter().map(|(instance, share)| Downstream { instance, idle_share: shown(share) }).collect(),
        });
        Ok((likely, ranking))
    }
}
