//! What each carrier carries (ADR 0036): a side table of the run, from a carrier's MU id to the MUs
//! on it in place order, and back from each carried MU to its carrier. An MU stays 16 bytes, and a
//! run whose model can't carry has no table at all, so it pays nothing.
//!
//! Only the objects that load and unload, a Drain deleting a carrier, rules reading a load, user
//! code and the state read or change it, none of them on the per-event path of a model without
//! carrying.

use std::collections::HashMap;
use std::sync::Arc;

use crate::flows::{MoveableUnit, MuKindId};

/// An MU on a carrier, at one of its places, counted from 0: x first, then y, then z (ADR 0036).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carried {
    pub place: u32,
    pub mu: MoveableUnit,
}

/// Every load in a run. Cloned with the run for a checkpoint.
#[derive(Debug, Clone, Default)]
pub struct Loads {
    /// How many MUs a carrier of each MU kind can carry, by `MuKindId`: 0 for a kind that carries
    /// nothing, as for any kind past the table's end. A model setting, shared by every run.
    capacities: Arc<Vec<u32>>,
    /// Each carrier's load, in place order. A carrier carrying nothing has no entry.
    carrying: HashMap<u32, Vec<Carried>>,
    /// The carrier of each carried MU, and the carrier's kind.
    carrier_of: HashMap<u32, (u32, MuKindId)>,
}

impl Loads {
    /// No loads, with these capacities by MU kind.
    pub fn new(capacities: Arc<Vec<u32>>) -> Loads {
        Loads {
            capacities,
            carrying: HashMap::new(),
            carrier_of: HashMap::new(),
        }
    }

    /// The same capacities, carrying nothing: a run's default state.
    pub fn fresh(&self) -> Loads {
        Loads::new(Arc::clone(&self.capacities))
    }

    /// How many MUs a carrier of this kind can carry.
    pub fn capacity(&self, kind: MuKindId) -> u32 {
        self.capacities.get(usize::from(kind)).copied().unwrap_or(0)
    }

    /// What the carrier carries directly, in place order. Empty if it carries nothing.
    pub fn load_of(&self, carrier: u32) -> &[Carried] {
        self.carrying.get(&carrier).map_or(&[], Vec::as_slice)
    }

    /// The carrier the MU is on, if it is carried.
    pub fn carrier_of(&self, mu: u32) -> Option<u32> {
        self.carrier_of.get(&mu).map(|&(carrier, _)| carrier)
    }

    /// The kind of the carrier the MU is on, if it is carried.
    pub fn carrier_kind(&self, mu: u32) -> Option<MuKindId> {
        self.carrier_of.get(&mu).map(|&(_, kind)| kind)
    }

    /// Whether the MU carries anything.
    pub fn carries(&self, carrier: u32) -> bool {
        self.carrying.contains_key(&carrier)
    }

    /// How many places of the carrier are free.
    pub fn free_places(&self, carrier: &MoveableUnit) -> u32 {
        self.capacity(carrier.kind())
            .saturating_sub(self.load_of(carrier.id).len() as u32)
    }

    /// The carrier's first free place, if it has one: places fill x first, then y, then z.
    pub fn first_free_place(&self, carrier: &MoveableUnit) -> Option<u32> {
        let capacity = self.capacity(carrier.kind());
        let load = self.load_of(carrier.id);
        // The load is in place order, so the first place whose number isn't its position is free.
        let first = load
            .iter()
            .enumerate()
            .find(|(at, carried)| carried.place != *at as u32)
            .map_or(load.len() as u32, |(at, _)| at as u32);
        (first < capacity).then_some(first)
    }

    /// Puts the MU on the carrier at `place`, or its first free place. Gives it back if the place
    /// is taken or past the carrier's capacity.
    pub fn load(
        &mut self,
        carrier: &MoveableUnit,
        mu: MoveableUnit,
        place: Option<u32>,
    ) -> Result<u32, MoveableUnit> {
        let place = match place {
            Some(place)
                if place < self.capacity(carrier.kind())
                    && self
                        .load_of(carrier.id)
                        .iter()
                        .all(|carried| carried.place != place) =>
            {
                place
            }
            Some(_) => return Err(mu),
            None => match self.first_free_place(carrier) {
                Some(place) => place,
                None => return Err(mu),
            },
        };
        self.carrier_of.insert(mu.id, (carrier.id, carrier.kind()));
        let load = self.carrying.entry(carrier.id).or_default();
        let at = load.partition_point(|carried| carried.place < place);
        load.insert(at, Carried { place, mu });
        Ok(place)
    }

    /// Takes the MU off its carrier, with what it carries still on it. Gives its carrier and the
    /// MU, or `None` if it isn't carried.
    pub fn unload(&mut self, mu: u32) -> Option<(u32, MoveableUnit)> {
        let (carrier, _) = self.carrier_of.remove(&mu)?;
        let load = self.carrying.get_mut(&carrier)?;
        let at = load.iter().position(|carried| carried.mu.id == mu)?;
        let carried = load.remove(at);
        if load.is_empty() {
            self.carrying.remove(&carrier);
        }
        Some((carrier, carried.mu))
    }

    /// Deletes everything the carrier carries, at any depth, as a Drain deletes it: gives every MU
    /// deleted, each with whether it carried nothing itself, in no particular order.
    pub fn delete_load(&mut self, carrier: u32) -> Vec<(MoveableUnit, bool)> {
        let mut deleted = Vec::new();
        let mut carriers = vec![carrier];
        while let Some(carrier) = carriers.pop() {
            for carried in self.carrying.remove(&carrier).unwrap_or_default() {
                self.carrier_of.remove(&carried.mu.id);
                let empty = !self.carrying.contains_key(&carried.mu.id);
                carriers.push(carried.mu.id);
                deleted.push((carried.mu, empty));
            }
        }
        deleted
    }

    /// The MU carried at any depth of the carrier's load, if it is there.
    pub fn find(&self, carrier: u32, mu: u32) -> Option<&Carried> {
        let mut on = self.carrier_of(mu)?;
        // Walk up from the MU: it is in this load if one of its carriers is this one.
        let direct = on;
        while on != carrier {
            on = self.carrier_of(on)?;
        }
        self.load_of(direct)
            .iter()
            .find(|carried| carried.mu.id == mu)
    }

    /// The carrier at the top of the MU's carriers: the MU itself if it isn't carried.
    pub fn outermost(&self, mu: u32) -> u32 {
        let mut at = mu;
        while let Some(carrier) = self.carrier_of(at) {
            at = carrier;
        }
        at
    }

    /// Every load, carriers in order of their ids, for a run's state.
    pub fn report(&self) -> Vec<crate::report::LoadState> {
        let mut carriers: Vec<u32> = self.carrying.keys().copied().collect();
        carriers.sort_unstable();
        carriers
            .into_iter()
            .map(|carrier| crate::report::LoadState {
                carrier,
                carried: self
                    .load_of(carrier)
                    .iter()
                    .map(|carried| crate::report::CarriedState {
                        place: carried.place,
                        mu_id: carried.mu.id,
                        kind: carried.mu.kind(),
                    })
                    .collect(),
            })
            .collect()
    }

    /// The memory the table holds, for a checkpoint's size.
    pub fn bytes(&self) -> usize {
        self.carrier_of.len() * (std::mem::size_of::<Carried>() + 16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::SimTime;

    fn loads() -> Loads {
        // Kind 1 carries 3, kind 2 carries 1.
        Loads::new(Arc::new(vec![0, 3, 1]))
    }

    fn mu(id: u32, kind: MuKindId) -> MoveableUnit {
        MoveableUnit::new(id, SimTime::ZERO, kind)
    }

    #[test]
    fn places_fill_in_order_and_a_freed_place_is_filled_first() {
        let mut loads = loads();
        let pallet = mu(1, 1);
        assert_eq!(loads.load(&pallet, mu(2, 0), None), Ok(0));
        assert_eq!(loads.load(&pallet, mu(3, 0), None), Ok(1));
        assert_eq!(loads.load(&pallet, mu(4, 0), None), Ok(2));
        assert_eq!(loads.load(&pallet, mu(5, 0), None), Err(mu(5, 0)));
        assert_eq!(loads.unload(3), Some((1, mu(3, 0))));
        assert_eq!(loads.first_free_place(&pallet), Some(1));
        assert_eq!(loads.load(&pallet, mu(5, 0), None), Ok(1));
        assert_eq!(
            loads
                .load_of(1)
                .iter()
                .map(|carried| carried.mu.id)
                .collect::<Vec<_>>(),
            vec![2, 5, 4]
        );
    }

    #[test]
    fn a_kind_without_capacity_carries_nothing_and_a_place_given_must_be_free() {
        let mut loads = loads();
        assert_eq!(loads.load(&mu(1, 0), mu(2, 0), None), Err(mu(2, 0)));
        assert_eq!(loads.load(&mu(1, 1), mu(2, 0), Some(2)), Ok(2));
        assert_eq!(loads.load(&mu(1, 1), mu(3, 0), Some(2)), Err(mu(3, 0)));
        assert_eq!(loads.load(&mu(1, 1), mu(3, 0), Some(3)), Err(mu(3, 0)));
        assert_eq!(loads.first_free_place(&mu(1, 1)), Some(0));
    }

    #[test]
    fn deleting_a_carrier_deletes_its_whole_load_at_any_depth() {
        let mut loads = loads();
        loads.load(&mu(1, 1), mu(2, 2), None).unwrap();
        loads.load(&mu(2, 2), mu(3, 0), None).unwrap();
        loads.load(&mu(1, 1), mu(4, 0), None).unwrap();
        assert_eq!(loads.outermost(3), 1);
        assert!(loads.find(1, 3).is_some());
        let mut deleted: Vec<(u32, bool)> = loads.delete_load(1).into_iter().map(|(mu, empty)| (mu.id, empty)).collect();
        deleted.sort_unstable();
        assert_eq!(deleted, vec![(2, false), (3, true), (4, true)]);
        assert!(loads.report().is_empty());
        assert_eq!(loads.carrier_of(3), None);
    }
}
