//! The "needed" line (spec issue 255, ADR 0030 amended): `Weld.count = needed for 60/h, 30% Frame
//! ± 2%`, met when the model has exactly as many Stations of class Weld as the line's rate and mix
//! need, and the mix reaching them in a run is the line's, each class's share within the tolerance
//! (5 percentage points by default).
//!
//! Needed is the rate times the mix's mean process time, divided by a Station's capacity, rounded
//! up. Failures don't count: a line about them says so. The model settles it without a run, from
//! the class's process time and its time lines on the MU's class, a work plan step's own time
//! winning. The mix the model sends to the Stations is worked out on demand (`Model::mix_reaching`),
//! where its Sources and rules on class settle it.

use crate::rules::{Cond, TimeLine};
use crate::Model;
use std::collections::VecDeque;

/// How far a class's share of the MUs entering may drift from the line's by default: 5 percentage
/// points.
pub const DEFAULT_DRIFT: f64 = 0.05;

/// One class's share of the line's mix.
#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    /// The MU class.
    pub class: String,
    /// From 0 to 1.
    pub share: f64,
    /// As the line writes it, such as `30%`.
    written: String,
}

impl Share {
    pub(crate) fn new(class: String, share: f64, written: String) -> Share {
        Share { class, share, written }
    }
}

/// What a "needed" line sizes its Stations for: a rate and a mix.
#[derive(Debug, Clone, PartialEq)]
pub struct Needed {
    /// MUs an hour through the Stations together.
    pub rate: f64,
    rate_written: String,
    /// The classes given a share, in the line's order. The rest of the MUs are of the other
    /// classes reaching the Stations.
    pub mix: Vec<Share>,
}

impl Needed {
    pub(crate) fn new(rate: f64, rate_written: String, mix: Vec<Share>) -> Needed {
        Needed { rate, rate_written, mix }
    }

    /// As the line writes it after `=`: `needed for 60/h, 30% Frame`.
    pub fn text(&self) -> String {
        let mut text = format!("needed for {}", self.rate_written);
        for share in &self.mix {
            text.push_str(&format!(", {} {}", share.written, share.class));
        }
        text
    }

    /// The share the line leaves to the classes it doesn't name.
    pub fn rest(&self) -> f64 {
        (1.0 - self.mix.iter().map(|share| share.share).sum::<f64>()).max(0.0)
    }
}

/// What the model settles about a "needed" line, without a run.
#[derive(Debug, Clone, PartialEq)]
pub struct NeededFigures {
    /// The Stations the class has.
    pub count: usize,
    /// How many the rate and mix need.
    pub needed: u64,
    /// The mix's mean process time, in seconds.
    pub mean_time: f64,
    /// How many MUs one Station works on at once.
    pub capacity: u64,
    /// Each class's time at the Stations, in seconds, the line's first, then the rest's, if any.
    pub times: Vec<(String, f64)>,
    /// What the line's rest stands for in words: the one other class reaching the Stations, or
    /// "other classes".
    pub rest_name: String,
}

impl NeededFigures {
    /// How needed was worked out, such as "60/h × 48s mean ÷ capacity 1 = 0.8, so 1".
    pub fn working(&self, needed: &Needed) -> String {
        let load = needed.rate / 3600.0 * self.mean_time / self.capacity as f64;
        format!("{} × {}s mean ÷ capacity {} = {}, so {}", needed.rate_written, crate::expect::plain_rounded(self.mean_time), self.capacity, crate::expect::plain_rounded(load), self.needed)
    }

    /// A mix in words, such as "30% Frame, 70% Door", from each listed class's share and then
    /// the rest's.
    pub fn mix_words(&self, needed: &Needed, shares: &[f64]) -> String {
        let mut words: Vec<String> = needed.mix.iter().zip(shares).map(|(share, value)| format!("{}% {}", crate::expect::plain_rounded(value * 100.0), share.class)).collect();
        if let Some(rest) = shares.get(needed.mix.len()).filter(|rest| **rest > 1e-9 || needed.rest() > 1e-9) {
            words.push(format!("{}% {}", crate::expect::plain_rounded(rest * 100.0), self.rest_name));
        }
        words.join(", ")
    }

    /// The line's mix as shares, the listed classes' then the rest's.
    pub fn line_shares(needed: &Needed) -> Vec<f64> {
        needed.mix.iter().map(|share| share.share).chain(std::iter::once(needed.rest())).collect()
    }
}

/// Whether a Source's MUs reach the Stations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// Every MU passes them.
    Always,
    /// Some MUs can go elsewhere: how many reach them only the run tells.
    Sometimes,
    Never,
}

/// A Source, or one of the MU classes of its order list, and how those MUs reach the Stations.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceReach {
    pub source: String,
    pub mu_class: String,
    /// MUs of the class an hour it makes, by its orders' counts for one that works off an order list.
    /// `None` for an interval of 0 and for orders that wait for their starts.
    pub per_hour: Option<f64>,
    pub reach: Reach,
}

/// The mix the model sends to a class's Stations, as far as it settles it without a run.
#[derive(Debug, Clone, PartialEq)]
pub struct MixReaching {
    pub sources: Vec<SourceReach>,
    /// Each class's MUs an hour reaching them, from the Sources whose every MU does, in the
    /// order first found.
    pub mix: Vec<(String, f64)>,
    /// Whether the Sources settle it: none reaches the Stations only sometimes, makes MUs as fast as
    /// they leave, or works off an order list that has no orders yet or whose orders wait for a start.
    pub settled: bool,
    /// The Sources whose order list leaves the mix open: it has no orders yet, or orders that reach
    /// the Stations wait for a start.
    pub open_orders: Vec<String>,
}

impl MixReaching {
    /// MUs an hour reaching the Stations.
    pub fn rate(&self) -> f64 {
        self.mix.iter().map(|(_, rate)| rate).sum()
    }

    /// The share of `class`, or of the classes not in `listed` with `None`.
    pub fn share(&self, class: Option<&str>, listed: &[&str]) -> f64 {
        let rate = self.rate();
        if rate <= 0.0 {
            return 0.0;
        }
        let of: f64 = self.mix.iter().filter(|(name, _)| match class {
            Some(class) => name == class,
            None => !listed.contains(&name.as_str()),
        }).map(|(_, rate)| rate).sum();
        of / rate
    }
}

impl Model {
    /// The mix the model sends to the Stations of `class` (or one instance), without a run: each
    /// Source's MU class and rate, and whether every one of its MUs passes them, following only
    /// the exits its class can take (`exits_for_class`).
    pub fn mix_reaching(&self, class: &str) -> MixReaching {
        let mut targets = vec![false; self.instances.len()];
        match self.instances.iter().position(|instance| instance.name == class) {
            Some(index) => targets[index] = true,
            None => self.instances_of(class).into_iter().for_each(|id| targets[id as usize] = true),
        }
        let nowhere = vec![false; self.instances.len()];
        let ways = self.ways();
        let mut sources = Vec::new();
        let mut mix: Vec<(String, f64)> = Vec::new();
        let mut settled = true;
        let mut open_orders = Vec::new();
        for index in 0..self.instances.len() {
            let Some(resolved) = self.resolve(index).filter(|resolved| resolved.built_in == "Source") else { continue };
            let interval = resolved.attributes.interval.unwrap_or_default().as_secs_f64();
            let waits = self.waits_for_starts(&resolved);
            // Code may add an order of any class, and nothing is known of its way.
            let made = self.makes(index);
            let mut open = made.is_empty() && resolved.attributes.orders.is_some();
            for crate::orders::Made { class: mu_class, plan, share, .. } in made {
                let per_hour = (interval > 0.0 && !waits).then(|| 3600.0 / interval * share);
                let exits = self.exits_along(&ways, &mu_class, index, Some(&plan));
                let reachable = |avoiding: &[bool]| -> Vec<bool> {
                    let mut seen = vec![false; self.instances.len()];
                    seen[index] = true;
                    let mut queue = VecDeque::from([index]);
                    while let Some(at) = queue.pop_front() {
                        if avoiding[at] {
                            continue;
                        }
                        for exit in &exits[at] {
                            if !seen[exit.to] {
                                seen[exit.to] = true;
                                queue.push_back(exit.to);
                            }
                        }
                    }
                    seen
                };
                let reached = reachable(&nowhere);
                let reach = if !targets.iter().zip(&reached).any(|(target, reached)| *target && *reached) {
                    Reach::Never
                } else {
                    // Every MU passes them when none can end anywhere without passing them first.
                    let around = reachable(&targets);
                    let ends_elsewhere = (0..self.instances.len()).any(|at| around[at] && !targets[at] && exits[at].is_empty());
                    if ends_elsewhere { Reach::Sometimes } else { Reach::Always }
                };
                if reach == Reach::Sometimes || (reach == Reach::Always && per_hour.is_none()) {
                    settled = false;
                }
                open |= waits && reach != Reach::Never;
                if let (Reach::Always, Some(rate)) = (reach, per_hour) {
                    match mix.iter_mut().find(|(name, _)| *name == mu_class) {
                        Some((_, sum)) => *sum += rate,
                        None => mix.push((mu_class.clone(), rate)),
                    }
                }
                sources.push(SourceReach { source: self.instances[index].name.clone(), mu_class, per_hour, reach });
            }
            if open {
                settled = false;
                open_orders.push(self.instances[index].name.clone());
            }
        }
        MixReaching { sources, mix, settled, open_orders }
    }

    /// What the model settles about a "needed" line about `class`: how many Stations it has and
    /// how many the rate and mix need. Refused, saying why, where the model can't settle it.
    pub fn needed_figures(&self, class: &str, needed: &Needed) -> Result<NeededFigures, String> {
        let resolved = self.resolve_class(class).ok_or_else(|| format!("there is no class `{class}`"))?;
        if resolved.built_in != "Station" {
            return Err(format!("`{class}` isn't a class of Stations: a needed line counts Stations"));
        }
        let capacity = match resolved.attributes.capacity {
            Some(crabsim::Capacity::Limited(capacity)) => capacity.max(1),
            Some(crabsim::Capacity::Unlimited) => return Err(format!("`{class}` has no limit on its capacity: one is always enough")),
            None => 1,
        };
        let count = self.instances_of(class).len();
        let mut times: Vec<(String, f64)> = Vec::new();
        for share in &needed.mix {
            times.push((share.class.clone(), self.time_for(class, Some(&share.class))?));
        }
        let listed: Vec<&str> = needed.mix.iter().map(|share| share.class.as_str()).collect();
        let reaching = self.mix_reaching(class);
        let mut others: Vec<String> = Vec::new();
        for source in reaching.sources.iter().filter(|source| source.reach != Reach::Never) {
            if !listed.contains(&source.mu_class.as_str()) && !others.contains(&source.mu_class) {
                others.push(source.mu_class.clone());
            }
        }
        let rest = needed.rest();
        let mut rest_name = "other classes".to_string();
        let mut mean = needed.mix.iter().zip(&times).map(|(share, (_, time))| share.share * time).sum::<f64>();
        if rest > 1e-9 {
            let rest_time = if others.is_empty() {
                // No other class reaches them: an MU of none of the line's classes.
                self.time_for(class, None)?
            } else {
                let mut rest_times = Vec::new();
                for other in &others {
                    rest_times.push(self.time_for(class, Some(other))?);
                }
                if rest_times.iter().any(|time| (time - rest_times[0]).abs() > 1e-9) {
                    return Err(format!(
                        "the line leaves {}% to {}, whose times at {class} differ: give each its share",
                        plain(rest * 100.0),
                        others.join(" and ")
                    ));
                }
                if others.len() == 1 {
                    rest_name = others[0].clone();
                }
                for (other, time) in others.iter().zip(&rest_times) {
                    times.push((other.clone(), *time));
                }
                rest_times[0]
            };
            mean += rest * rest_time;
        }
        let load = needed.rate / 3600.0 * mean / capacity as f64;
        let needed_count = ((load - 1e-9).ceil().max(1.0)) as u64;
        Ok(NeededFigures { count, needed: needed_count, mean_time: mean, capacity, times, rest_name })
    }

    /// A Station of `class`'s process time in seconds for an MU of `mu_class`, or of no class the
    /// lines name with `None`: a work plan step's own time, else the first time line that holds,
    /// else its own. Refused when a line that could hold depends on the run.
    fn time_for(&self, class: &str, mu_class: Option<&str>) -> Result<f64, String> {
        let resolved = self.resolve_class(class).ok_or_else(|| format!("there is no class `{class}`"))?;
        let own = resolved.attributes.process_time.unwrap_or_default().as_secs_f64();
        let stations: Vec<usize> = self.instances_of(class).into_iter().map(|id| id as usize).collect();
        if let Some(mu_class) = mu_class {
            for source in 0..self.instances.len() {
                let Some(made) = self.makes(source).into_iter().find(|made| made.class == mu_class) else { continue };
                for step in made.plan {
                    let at_station = step.at == class || self.is_of_class(class, &step.at) || self.destination_members(&step.at).is_some_and(|members| members.iter().any(|member| stations.contains(member)));
                    if let (true, Some(time)) = (at_station, step.process_time) {
                        return Ok(time.as_secs_f64());
                    }
                }
            }
        }
        if let Some(code) = &resolved.attributes.process_time_code {
            return Err(format!("{class}'s process time comes from the code function `{}`, which only a run asks", code.function));
        }
        for text in resolved.attributes.process_time_rules.iter().flatten() {
            let Ok(line) = TimeLine::parse(text) else { continue };
            let holds = if line.when.is_empty() {
                Some(true)
            } else {
                // Groups joined by `or`, conditions by `and`: `None` where only the run tells.
                let mut any: Option<bool> = Some(false);
                for group in &line.when {
                    let mut all = Some(true);
                    for condition in group {
                        let truth = match condition {
                            Cond::Class { names, equal } => Some(mu_class.is_some_and(|mu_class| names.iter().any(|name| name == mu_class || self.is_of_class(mu_class, name))) == *equal),
                            _ => None,
                        };
                        all = match (all, truth) {
                            (Some(false), _) | (_, Some(false)) => Some(false),
                            (Some(true), Some(true)) => Some(true),
                            _ => None,
                        };
                    }
                    any = match (any, all) {
                        (Some(true), _) | (_, Some(true)) => Some(true),
                        (Some(false), Some(false)) => Some(false),
                        _ => None,
                    };
                }
                any
            };
            match holds {
                Some(true) => {
                    let Some(lookup) = line.cell() else { return Ok(line.time().map_or(own, |time| time.as_secs_f64())) };
                    // The same cell for each of its Stations, whose names may find a column.
                    let facts = crate::lookup::Facts::new(self);
                    let mut times: Vec<_> = stations.iter().map(|&station| facts.time_for(lookup, station, mu_class)).collect();
                    times.dedup();
                    return match times[..] {
                        [Some(time)] => Ok(time.as_secs_f64()),
                        [] => Ok(own),
                        [None] => Err(format!("{class}'s time from `{}` depends on the run", lookup.text())),
                        _ => Err(format!("{class}'s Stations have different times in `{}`", lookup.text())),
                    };
                }
                Some(false) => {}
                None => {
                    let of = mu_class.map_or_else(|| "other classes".to_string(), str::to_owned);
                    return Err(format!("{class}'s time for {of} depends on the run: `{text}`"));
                }
            }
        }
        Ok(own)
    }
}

fn plain(value: f64) -> String {
    crate::expect::plain_rounded(value)
}
