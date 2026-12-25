//! A table on the canvas (ADR 0044, spec issue 403 T9): an object that keeps its place in the
//! model's list, so every object's id stays its place in the file, and does nothing else. It takes
//! no MUs, has no connections, events or random numbers and is never interrupted. Its rows are the
//! run's (`crate::tables`), so a line reading a cell never comes here.

use super::flows::{BaseObject, EventInterface, Glance, MaterialFlow, MoveableUnit, ProcessState};
use super::OtherObjects;
use crate::error::{InitError, MaterialflowError, RunTimeError};
use crate::event::{EventContext, EventTemplate, EventType};
use crate::report::{Capacity, ObjectKind, ObjectState};
use crate::routing::Arrival;
use crate::statistics::StatisticsKeeper;
use crate::time::SimTime;

#[derive(Clone)]
pub struct TableObject {
    pub base: BaseObject,
    /// Those of an object that never does anything: every object has some.
    pub statistics: StatisticsKeeper,
}

impl TableObject {
    pub fn new(object_id: u32) -> TableObject {
        TableObject { base: BaseObject { object_id, random_seed: 0 }, statistics: StatisticsKeeper::new(0) }
    }
}

impl EventInterface for TableObject {
    fn init(&mut self, _context: &mut EventContext) -> Result<Vec<EventTemplate>, InitError> {
        Ok(Vec::new())
    }
    /// The only events are pauses and stops from outside, which change nothing here.
    fn execute_event(&mut self, _context: &mut EventContext, _eventtype: &EventType, _others: &mut OtherObjects<'_>) -> Result<(), RunTimeError> {
        Ok(())
    }
    fn reset(&mut self) {
        self.statistics.reset();
    }
    fn report(&self, now: SimTime) -> ObjectState {
        ObjectState {
            id: self.base.object_id,
            kind: ObjectKind::Table,
            contents: Vec::new(),
            content_kinds: Vec::new(),
            process: ProcessState::Idle,
            interrupted: None,
            interruptions: Vec::new(),
            failure_profiles: Vec::new(),
            remaining: None,
            work: Vec::new(),
            blocked_predecessors: Vec::new(),
            successors: Vec::new(),
            capacity: Capacity::Limited(0),
            process_time: None,
            configured_process_time: None,
            statistics: self.statistics.read(now),
            plan: None,
            fill: None,
            belt: None,
            positions: Vec::new(),
            cross: None,
            table: None,
            joining: None,
            made: None,
        }
    }
    fn glance(&self) -> Glance {
        Glance { held: 0, process: ProcessState::Idle, interrupted: None }
    }
    fn held_mu(&self, _index: usize) -> Option<&MoveableUnit> {
        None
    }
    fn statistics_now(&self, now: SimTime) -> crate::statistics::ObjectStatistics {
        self.statistics.read(now)
    }
    fn clear_statistics(&mut self, now: SimTime) {
        self.statistics.clear(now);
    }
    fn get_object_id(&self) -> &u32 {
        &self.base.object_id
    }
    fn set_object_id(&mut self, id: u32) {
        self.base.object_id = id;
    }
    fn set_random_seed(&mut self, seed: u64) {
        self.base.random_seed = seed;
    }
}

impl MaterialFlow for TableObject {
    fn is_entrance_allowed(&self) -> bool {
        false
    }
    fn is_exit_allowed(&self) -> bool {
        false
    }
    fn process_mu_entrance(&mut self, _mu: MoveableUnit, _arrival: Arrival, _context: &mut EventContext) -> Result<Option<EventTemplate>, MaterialflowError> {
        Err(MaterialflowError::EntranceDenied)
    }
    fn add_blocked(&mut self, _id_blocked: u32, _since: SimTime, _answering_retry: bool) {}
    fn relist_blocked(&mut self, _id_blocked: u32, _next: Option<SimTime>) {}
    fn notify_blocked_predecessors(&mut self, _context: &mut EventContext) -> Result<(), MaterialflowError> {
        Ok(())
    }
}
