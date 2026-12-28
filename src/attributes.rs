//! MU attributes (ADR 0036, spec issue 235 PR 2, issue 198): values an MU class declares, each MU
//! of it carrying its own, kept in a side table of the run so an MU stays 16 bytes and a model
//! without attributes carries nothing of them. And objects' own attributes (ADR 0044,
//! `ObjectValues`), kept the same way.
//!
//! Every value is an `f64`, whatever its `Type`, which only the model file knows: an `Int` or a
//! `Bool` (0 or 1) exactly, a `Float` as it is, a `Time` in milliseconds, a `String` as the index
//! of its text in the run's texts (`Texts`), an `Object` as its id. Rules compare them as numbers,
//! which is all they need.

use crate::flows::MuKindId;
use std::collections::HashMap;
use std::sync::Arc;

/// An attribute, by its place in the model's list of attribute names.
pub type AttributeId = u16;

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

/// An object's own attributes (ADR 0044), as the run's state reports them.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectAttributes {
    pub object: u32,
    /// Its attributes and their values, in its class's declaring order.
    pub values: Vec<(AttributeId, f64)>,
}

/// The values of every object's own attributes (ADR 0044): beside the objects, as MUs' are beside
/// MUs, so no object grows and a model without any carries nothing of them. A value is found
/// through its object's place, without a search over the objects.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectValues {
    declared: Arc<ObjectDeclarations>,
    now: Vec<f64>,
    /// What Reset puts back.
    configured: Vec<f64>,
}

/// Which attributes each object has: the same for every run.
#[derive(Debug, PartialEq)]
struct ObjectDeclarations {
    /// By object id, where its attributes begin, and one more where the last's end.
    starts: Vec<u32>,
    attributes: Vec<AttributeId>,
}

impl ObjectValues {
    /// For a model of `objects` objects, those in `declared` having attributes, each with the value
    /// it starts with.
    pub fn new(objects: usize, declared: &HashMap<u32, Vec<(AttributeId, f64)>>) -> ObjectValues {
        let (mut starts, mut attributes, mut configured) = (Vec::with_capacity(objects + 1), Vec::new(), Vec::new());
        starts.push(0);
        for object in 0..objects as u32 {
            for &(attribute, value) in declared.get(&object).into_iter().flatten() {
                attributes.push(attribute);
                configured.push(value);
            }
            starts.push(attributes.len() as u32);
        }
        ObjectValues { declared: Arc::new(ObjectDeclarations { starts, attributes }), now: configured.clone(), configured }
    }

    /// Every value as Reset puts it back.
    pub fn fresh(&self) -> ObjectValues {
        ObjectValues { now: self.configured.clone(), ..self.clone() }
    }

    /// The values now are what Reset puts back from now on.
    pub fn keep(&mut self) {
        self.configured.clone_from(&self.now);
    }

    fn range(&self, object: u32) -> std::ops::Range<usize> {
        let at = object as usize;
        match (self.declared.starts.get(at), self.declared.starts.get(at + 1)) {
            (Some(&start), Some(&end)) => start as usize..end as usize,
            _ => 0..0,
        }
    }

    fn place(&self, object: u32, attribute: AttributeId) -> Option<usize> {
        self.range(object).find(|&at| self.declared.attributes[at] == attribute)
    }

    /// The object's value of its attribute, if it has it.
    pub fn get(&self, object: u32, attribute: AttributeId) -> Option<f64> {
        self.place(object, attribute).map(|at| self.now[at])
    }

    /// Sets it, giving the value it had, or `None` if the object has no such attribute.
    pub fn set(&mut self, object: u32, attribute: AttributeId, value: f64) -> Option<f64> {
        self.place(object, attribute).map(|at| std::mem::replace(&mut self.now[at], value))
    }

    /// Every object with attributes, by id.
    pub fn report(&self) -> Vec<ObjectAttributes> {
        (0..self.declared.starts.len() as u32 - 1)
            .map(|object| ObjectAttributes { object, values: self.range(object).map(|at| (self.declared.attributes[at], self.now[at])).collect() })
            .filter(|reported| !reported.values.is_empty())
            .collect()
    }

    /// About how many bytes a checkpoint holds of them.
    pub fn bytes(&self) -> usize {
        (self.now.len() + self.configured.len()) * std::mem::size_of::<f64>()
    }
}

/// How many texts a run may add to its model's, so one that makes a new text for every MU ends in a
/// refusal rather than out of memory.
pub const ADDED_TEXTS_LIMIT: usize = 100_000;

/// The texts that `String` attributes' values, and the words of enums, are the places of: the
/// model's, and after them those the run added, as code or a user set a text the model doesn't
/// have. A checkpoint shares them until one of the two adds more.
#[derive(Debug, Clone, Default)]
pub struct Texts {
    texts: Arc<(Vec<Arc<str>>, HashMap<Arc<str>, u32>)>,
    /// How many are the model's.
    model: usize,
}

impl Texts {
    pub fn new(model: &[String]) -> Texts {
        let mut texts = Texts { model: model.len(), ..Texts::default() };
        for text in model {
            texts.push(text);
        }
        texts
    }

    fn push(&mut self, text: &str) -> u32 {
        let text: Arc<str> = Arc::from(text);
        let (list, places) = Arc::make_mut(&mut self.texts);
        let place = list.len() as u32;
        // The first of two alike, as a model's texts are looked up.
        places.entry(text.clone()).or_insert(place);
        list.push(text);
        place
    }

    pub fn is_empty(&self) -> bool {
        self.texts.0.is_empty()
    }

    /// How many there are, the model's and those added.
    pub fn len(&self) -> usize {
        self.texts.0.len()
    }

    /// The text a value is the place of.
    pub fn text(&self, value: f64) -> Option<&str> {
        if value < 0.0 { None } else { self.texts.0.get(value as usize).map(|text| &**text) }
    }

    /// The value a text has, added if it is new. `None` once the run has added too many.
    pub fn value(&mut self, text: &str) -> Option<f64> {
        if let Some(&place) = self.texts.1.get(text) {
            return Some(f64::from(place));
        }
        (self.texts.0.len() - self.model < ADDED_TEXTS_LIMIT).then(|| f64::from(self.push(text)))
    }

    /// The value a text has, if the run has the text.
    pub fn find(&self, text: &str) -> Option<f64> {
        self.texts.1.get(text).map(|&place| f64::from(place))
    }

    /// Whether `value` gives this text one.
    pub fn has_room_for(&self, text: &str) -> bool {
        self.texts.1.contains_key(text) || self.texts.0.len() - self.model < ADDED_TEXTS_LIMIT
    }

    /// Those the run added, numbered after the model's.
    pub fn added(&self) -> Vec<String> {
        self.texts.0[self.model..].iter().map(|text| text.to_string()).collect()
    }
}

/// What an attribute is set to from outside a run: a number, as a run holds every value, or a text,
/// whose number only the run knows.
#[derive(Debug, Clone, PartialEq)]
pub enum SetTo {
    Number(f64),
    Text(Arc<str>),
}

impl From<f64> for SetTo {
    fn from(value: f64) -> SetTo {
        SetTo::Number(value)
    }
}

impl From<&str> for SetTo {
    fn from(text: &str) -> SetTo {
        SetTo::Text(Arc::from(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_objects_values_are_found_by_its_id_and_put_back() {
        let declared = HashMap::from([(1, vec![(4, 2.0), (2, 0.5)]), (3, vec![(4, 9.0)])]);
        let mut values = ObjectValues::new(4, &declared);
        assert_eq!([values.get(1, 4), values.get(1, 2), values.get(3, 4)], [Some(2.0), Some(0.5), Some(9.0)]);
        assert_eq!([values.get(0, 4), values.get(3, 2), values.get(4, 4), values.get(u32::MAX, 4)], [None; 4]);
        assert_eq!(values.set(1, 2, 0.7), Some(0.5));
        assert_eq!(values.set(2, 2, 0.7), None);
        assert_eq!(values.fresh().get(1, 2), Some(0.5));
        values.keep();
        assert_eq!(values.fresh().get(1, 2), Some(0.7));
        assert_eq!(values.report(), vec![ObjectAttributes { object: 1, values: vec![(4, 2.0), (2, 0.7)] }, ObjectAttributes { object: 3, values: vec![(4, 9.0)] }]);
    }

    #[test]
    fn a_run_adds_texts_after_the_models_and_a_copy_keeps_its_own() {
        let mut texts = Texts::new(&[String::new(), "blue".into()]);
        assert_eq!(texts.value("blue"), Some(1.0));
        let before = texts.clone();
        assert_eq!((texts.value("red"), texts.value("red")), (Some(2.0), Some(2.0)));
        assert_eq!((texts.text(2.0), before.text(2.0)), (Some("red"), None));
        assert_eq!((texts.added(), before.added()), (vec!["red".to_string()], Vec::new()));
        assert_eq!(texts.text(-1.0), None);
        let mut full = Texts::new(&[]);
        assert!((0..ADDED_TEXTS_LIMIT).all(|n| full.value(&n.to_string()).is_some()));
        assert_eq!((full.value("one more"), full.value("7")), (None, Some(7.0)));
    }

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
