//! Findings: crabsim's own notes on a run, never verdicts (ADR 0030, amended 2026-12-08, spec
//! issue 253). The only one is gridlock: a cycle of objects at a run's end, each blocked by the
//! next, all full and none interrupted, so that nothing in it can ever move again.
//!
//! Gridlock is read from the end state alone, and when it began from running the observation again
//! recording only moves, so nothing runs per event for it.

use crate::report::{ObjectKind, ObjectState, OccurrenceKind, OccurrenceType, Recording, RunState};
use crate::{ModelDescription, ProcessState, SimTime};

/// A cycle of objects stuck for good at a run's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gridlock {
    /// The objects in the cycle, by id, starting from the lowest and following who waits for whom.
    pub objects: Vec<u32>,
    /// The MUs they hold, in the order of `objects`.
    pub mus: Vec<u32>,
    /// When the last MU moved into or out of the cycle's objects, or one of them finished its
    /// work, after which nothing in it moved: found by `when_began`, `None` until then.
    pub began: Option<SimTime>,
}

/// Every gridlock in a run's state: the cycles among the objects that are blocked, full, not
/// interrupted, and wait only for others like them. Objects blocked behind a cycle aren't in it.
pub fn gridlocks(state: &RunState) -> Vec<Gridlock> {
    let objects = &state.objects;
    let count = objects.len();
    // Who waits for whom: `waits[p]` are the objects whose line `p` is in.
    let mut waits: Vec<Vec<u32>> = vec![Vec::new(); count];
    for object in objects {
        for &predecessor in &object.blocked_predecessors {
            if let Some(list) = waits.get_mut(predecessor as usize) {
                list.push(object.id);
            }
        }
    }
    let mut stuck: Vec<bool> = objects.iter().map(stuck_alone).collect();
    // Keep only those that wait for some object, and only for objects that are stuck too.
    loop {
        let mut changed = false;
        for at in 0..count {
            if stuck[at] && (waits[at].is_empty() || waits[at].iter().any(|&next| !stuck[next as usize])) {
                stuck[at] = false;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // The cycles among them: strongly connected parts with an edge inside.
    let components = strongly_connected(count, |at| if stuck[at] { waits[at].as_slice() } else { &[] });
    let mut found = Vec::new();
    for component in components {
        let cyclic = component.len() > 1 || waits[component[0] as usize].contains(&component[0]);
        if !cyclic || !stuck[component[0] as usize] {
            continue;
        }
        let ordered = follow(&component, &waits);
        let mus = ordered.iter().flat_map(|&id| objects[id as usize].contents.iter().copied()).collect();
        found.push(Gridlock { objects: ordered, mus, began: None });
    }
    found.sort_by_key(|gridlock| gridlock.objects[0]);
    found
}

/// Whether an object on its own could be part of a gridlock: blocked, full, not interrupted, and
/// for a conveyor every MU on it standing.
fn stuck_alone(object: &ObjectState) -> bool {
    if object.process != ProcessState::Blocked || object.interrupted.is_some() || object.contents.is_empty() {
        return false;
    }
    match object.kind {
        ObjectKind::Conveyor | ObjectKind::CrossConveyor => object.positions.iter().all(|position| position.speed == 0.0),
        ObjectKind::Station | ObjectKind::Buffer => object.contents.len() as u64 >= object.capacity.limit(),
        _ => false,
    }
}

/// A component's objects in the order of waiting, from its lowest id, each one waiting for the next
/// where it can, then the rest in id order.
fn follow(component: &[u32], waits: &[Vec<u32>]) -> Vec<u32> {
    let mut left: Vec<u32> = component.to_vec();
    left.sort_unstable();
    let mut ordered = vec![left.remove(0)];
    while !left.is_empty() {
        let last = *ordered.last().expect("never empty");
        let next = waits[last as usize].iter().filter_map(|next| left.iter().position(|id| id == next)).min();
        ordered.push(left.remove(next.unwrap_or(0)));
    }
    ordered
}

/// Tarjan's strongly connected components, without recursion.
fn strongly_connected<'a>(count: usize, edges: impl Fn(usize) -> &'a [u32]) -> Vec<Vec<u32>> {
    const UNSEEN: usize = usize::MAX;
    let mut index = vec![UNSEEN; count];
    let mut low = vec![0; count];
    let mut on_stack = vec![false; count];
    let mut stack = Vec::new();
    let mut components = Vec::new();
    let mut next_index = 0;
    for root in 0..count {
        if index[root] != UNSEEN {
            continue;
        }
        let mut calls: Vec<(usize, usize)> = vec![(root, 0)];
        index[root] = next_index;
        low[root] = next_index;
        next_index += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(&mut (at, ref mut edge)) = calls.last_mut() {
            let out = edges(at);
            if *edge < out.len() {
                let to = out[*edge] as usize;
                *edge += 1;
                if to >= count {
                    continue;
                }
                if index[to] == UNSEEN {
                    index[to] = next_index;
                    low[to] = next_index;
                    next_index += 1;
                    stack.push(to);
                    on_stack[to] = true;
                    calls.push((to, 0));
                } else if on_stack[to] {
                    low[at] = low[at].min(index[to]);
                }
            } else {
                calls.pop();
                if let Some(&(parent, _)) = calls.last() {
                    low[parent] = low[parent].min(low[at]);
                }
                if low[at] == index[at] {
                    let mut component = Vec::new();
                    loop {
                        let id = stack.pop().expect("the root is on the stack");
                        on_stack[id] = false;
                        component.push(id as u32);
                        if id == at {
                            break;
                        }
                    }
                    components.push(component);
                }
            }
        }
    }
    components
}

/// Finds when each gridlock began, by running the observation again exactly as it ran (its seed,
/// deterministic or not, statistics cleared at the warm-up), recording only MUs coming, going and
/// finishing their work: the last time any of them touched a gridlock's objects. Runs only when a
/// gridlock was found, and leaves `began` as it was if the run fails.
pub fn when_began(description: &ModelDescription, seed: u64, deterministic: bool, warm_up: SimTime, end: SimTime, gridlocks: &mut [Gridlock]) {
    if gridlocks.is_empty() {
        return;
    }
    let mut run = if deterministic { description.build_deterministic(seed) } else { description.build(seed) };
    if run.init().is_err() {
        return;
    }
    let count = run.state().objects.len();
    // Which gridlock each object is in, if any.
    let mut member: Vec<Option<usize>> = vec![None; count];
    for (at, gridlock) in gridlocks.iter().enumerate() {
        for &id in &gridlock.objects {
            if let Some(slot) = member.get_mut(id as usize) {
                *slot = Some(at);
            }
        }
    }
    let mut latest: Vec<Option<SimTime>> = vec![None; gridlocks.len()];
    run.set_recording(Recording::only(&[OccurrenceType::MuCreated, OccurrenceType::MuMoved, OccurrenceType::MuLeft, OccurrenceType::WorkFinished]));
    // Statistics are cleared at the warm-up as the observation's were, since rules can read them.
    for (until, clear) in [(warm_up, warm_up > SimTime::ZERO), (end, false)] {
        loop {
            let Ok(advance) = run.advance_bounded(until, 100_000) else {
                return;
            };
            for occurrence in &advance.occurrences {
                let touched: [Option<u32>; 2] = match occurrence.kind {
                    OccurrenceKind::MuCreated { at, .. } | OccurrenceKind::MuLeft { at, .. } | OccurrenceKind::WorkFinished { at, .. } => [Some(at), None],
                    OccurrenceKind::MuMoved { from, to, .. } => [Some(from), Some(to)],
                    _ => continue,
                };
                for id in touched.into_iter().flatten() {
                    if let Some(Some(at)) = member.get(id as usize) {
                        latest[*at] = Some(occurrence.time);
                    }
                }
            }
            if advance.reached {
                break;
            }
        }
        if clear {
            run.clear_statistics();
        }
    }
    for (gridlock, latest) in gridlocks.iter_mut().zip(latest) {
        gridlock.began = Some(latest.unwrap_or(SimTime::ZERO));
    }
}
