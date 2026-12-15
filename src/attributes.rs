//! MU attributes (ADR 0036, spec issue 235 PR 2, issue 198): values an MU class declares, each
//! MU of it carrying its own, kept in a side table of the run so an MU stays 16 bytes and a model
//! without attributes carries nothing of them.
//!
//! Every value is an `f64`, whatever its type: an int or a bool (0 or 1) exactly, a time in
//! milliseconds, a text as the index of its name in the model's names, which the model file keeps.
//! Rules compare them as numbers, which is all they need.

use crate::flows::MuKindId;
use std::collections::HashMap;
use std::sync::Arc;

/// An attribute, by its place in the model's list of attribute names.
pub type AttributeId = u16;

/// What kind of value an attribute holds. The engine keeps every value as an `f64`; the type says
/// how to read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttributeType {
    Int,
    Float,
    Bool,
    /// Milliseconds.
    Time,
    /// The index of a name in the model's names.
    Text,
}

/// What a Source gives an attribute of each MU it makes, instead of its class's default.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SourceValue {
    /// The same value for every MU.
    Value(f64),
    /// 1, 2, 3 and on, counted by the Source from Init.
    Sequence,
}

/// What a model says about attributes, the same for every run: each MU kind's attributes with
/// their defaults, and each Source's values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Declared {
    /// By `MuKindId`: the attributes its MUs have, with their defaults, in declaring order.
    pub by_kind: Vec<Vec<(AttributeId, f64)>>,
    /// By Source id: the values it gives.
    pub by_source: HashMap<u32, Vec<(AttributeId, SourceValue)>>,
}

impl Declared {
    /// The attributes MUs of `kind` have, with their defaults.
    pub fn of_kind(&self, kind: MuKindId) -> &[(AttributeId, f64)] {
        self.by_kind.get(usize::from(kind)).map_or(&[], Vec::as_slice)
    }
}

/// The values of every MU in the run that has any.
#[derive(Debug, Clone, PartialEq)]
pub struct MuValues {
    declared: Arc<Declared>,
    /// By MU id: its attributes and their values, in its class's declaring order.
    values: HashMap<u32, Vec<(AttributeId, f64)>>,
    /// By Source id and attribute: the last number of a sequence.
    sequences: HashMap<(u32, AttributeId), u64>,
}

/// An MU's attribute, as the run's state reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct MuAttributes {
    pub mu: u32,
    /// Its attributes and their values, in its class's declaring order.
    pub values: Vec<(AttributeId, f64)>,
}

impl MuValues {
    pub fn new(declared: Arc<Declared>) -> MuValues {
        MuValues { declared, values: HashMap::new(), sequences: HashMap::new() }
    }

    /// The same declarations, no MU having a value yet: a run's start.
    pub fn fresh(&self) -> MuValues {
        MuValues::new(self.declared.clone())
    }

    /// What the model declares.
    pub fn declared(&self) -> &Declared {
        &self.declared
    }

    /// Gives the MU `mu` of `kind`, made by the Source `source`, its class's defaults and the
    /// Source's values. Nothing for a class without attributes.
    pub fn made(&mut self, mu: u32, kind: MuKindId, source: u32) {
        let of_kind = self.declared.of_kind(kind);
        if of_kind.is_empty() {
            return;
        }
        let mut values = of_kind.to_vec();
        if let Some(given) = self.declared.by_source.get(&source) {
            for &(attribute, value) in given {
                let Some(slot) = values.iter_mut().find(|(id, _)| *id == attribute) else { continue };
                slot.1 = match value {
                    SourceValue::Value(value) => value,
                    SourceValue::Sequence => {
                        let last = self.sequences.entry((source, attribute)).or_insert(0);
                        *last += 1;
                        *last as f64
                    }
                };
            }
        }
        self.values.insert(mu, values);
    }

    /// The MU's value of `attribute`, if its class has it.
    pub fn get(&self, mu: u32, attribute: AttributeId) -> Option<f64> {
        self.values.get(&mu)?.iter().find(|(id, _)| *id == attribute).map(|&(_, value)| value)
    }

    /// Every attribute the MU has, with its value, in its class's declaring order.
    pub fn of(&self, mu: u32) -> &[(AttributeId, f64)] {
        self.values.get(&mu).map_or(&[], Vec::as_slice)
    }

    /// Sets the MU's value of `attribute`, false if it has no such attribute.
    pub fn set(&mut self, mu: u32, attribute: AttributeId, value: f64) -> bool {
        let Some(slot) = self.values.get_mut(&mu).and_then(|values| values.iter_mut().find(|(id, _)| *id == attribute)) else { return false };
        slot.1 = value;
        true
    }

    /// The MU left the run: its values go.
    pub fn gone(&mut self, mu: u32) {
        self.values.remove(&mu);
    }

    /// Every MU with values, by id.
    pub fn report(&self) -> Vec<MuAttributes> {
        let mut report: Vec<MuAttributes> = self.values.iter().map(|(&mu, values)| MuAttributes { mu, values: values.clone() }).collect();
        report.sort_by_key(|attributes| attributes.mu);
        report
    }

    /// About how many bytes it holds, for a checkpoint's size.
    pub fn bytes(&self) -> usize {
        self.values.values().map(|values| 32 + values.len() * std::mem::size_of::<(AttributeId, f64)>()).sum::<usize>() + self.sequences.len() * 24
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared() -> Arc<Declared> {
        let mut by_source = HashMap::new();
        by_source.insert(7, vec![(1, SourceValue::Sequence), (2, SourceValue::Value(5.0))]);
        Arc::new(Declared { by_kind: vec![Vec::new(), vec![(1, 0.0), (2, 1.0)]], by_source })
    }

    #[test]
    fn an_mu_gets_its_classs_defaults_and_its_sources_values() {
        let mut values = MuValues::new(declared());
        values.made(1, 0, 7);
        assert_eq!(values.of(1), &[], "a class without attributes keeps nothing");
        values.made(2, 1, 3);
        assert_eq!(values.of(2), &[(1, 0.0), (2, 1.0)]);
        values.made(3, 1, 7);
        values.made(4, 1, 7);
        assert_eq!(values.of(3), &[(1, 1.0), (2, 5.0)]);
        assert_eq!(values.get(4, 1), Some(2.0), "a sequence counts per Source");
        assert!(values.set(4, 2, 9.0));
        assert_eq!(values.get(4, 2), Some(9.0));
        assert!(!values.set(4, 3, 1.0));
        values.gone(4);
        assert_eq!(values.get(4, 2), None);
        let fresh = values.fresh();
        assert!(fresh.report().is_empty());
    }
}
