//! A scenario's rows with those of classes before those of their objects, which is how a table shows
//! them (ADR 0044, spec issue 403): a row for each class, its exceptions and objects under it. A
//! file's rows apply in the order they stand in, so one on a class after one on an object of it
//! changes that object again, which no such table can show.

use crate::scenario::{scaled_time, Held, REACHES_NOTHING};
use crate::{Attribute, ChangedValue, Changeable, Except, Failures, Model, NewValue, OwnValue};
use std::collections::{HashMap, HashSet};

/// Whom a row names: every object, a class, or an object.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Name {
    All,
    Class(String),
    Object(String),
}

/// A row about one name, a part of the row `from`.
#[derive(Debug, Clone, PartialEq)]
struct Part {
    from: usize,
    name: Name,
    /// What it leaves out, all of it inside `name`.
    except: Vec<Name>,
    attribute: Changeable,
    profile: Option<String>,
    value: NewValue,
}

/// How often the parts are gone through until all stand in order. Each time puts right what the time
/// before left, which is little.
const MOST_PASSES: usize = 20;

impl Part {
    fn relative(&self) -> bool {
        matches!(self.value, NewValue::Relative(_))
    }

    /// Whether it leaves nothing of what the earlier `before` gave an object both reach. `limits` says
    /// that a Source's limit may count again after its orders ([`Names::limits`]).
    fn covers(&self, before: &Part, limits: bool) -> bool {
        let profile = self.profile.is_none() || self.profile == before.profile;
        match (&self.attribute, &before.attribute) {
            // Orders take the place of a Source's limit, and they and its MU class each other's.
            (Changeable::Of(Attribute::Orders), Changeable::Of(Attribute::Limit)) => !limits,
            (Changeable::Of(Attribute::Orders), Changeable::Of(Attribute::MuClass)) | (Changeable::Of(Attribute::MuClass), Changeable::Of(Attribute::Orders)) => true,
            (Changeable::Breakdowns, before) => before.about_breakdowns() && profile,
            (after, before) => after == before && !self.relative() && profile,
        }
    }

    /// Whether an object both reach has another value when `before` comes after it instead. Two
    /// relative values don't mind their order.
    fn clashes(&self, before: &Part, limits: bool) -> bool {
        let profiles = self.profile.is_none() || before.profile.is_none() || self.profile == before.profile;
        self.covers(before, limits) || self.attribute == before.attribute && self.attribute != Changeable::Breakdowns && profiles && !(self.relative() && before.relative())
    }

    /// Whether both are about values that depend on one another, whose rows keep their order.
    fn related(&self, other: &Part, limits: bool) -> bool {
        // A limit that may count again stands for itself, before the orders or after.
        let about_making = |part: &Part| matches!(part.attribute, Changeable::Of(Attribute::MuClass | Attribute::Orders)) || !limits && part.attribute == Changeable::Of(Attribute::Limit);
        self.attribute == other.attribute || self.attribute.about_breakdowns() && other.attribute.about_breakdowns() || about_making(self) && about_making(other)
    }

    /// The fixed value it gives, changed by `percent`.
    fn scaled(self, percent: f64) -> Part {
        let value = match self.value {
            NewValue::Time(time) => NewValue::Time(scaled_time(time, percent)),
            NewValue::Number(number) => NewValue::Number(number * (100.0 + percent) / 100.0),
            NewValue::Own(OwnValue::Time(time)) => NewValue::Own(OwnValue::Time(scaled_time(time, percent))),
            NewValue::Own(OwnValue::Number(number)) => NewValue::Own(OwnValue::Number(number * (100.0 + percent) / 100.0)),
            value => value,
        };
        Part { value, ..self }
    }
}

impl Model {
    /// A scenario's `rows` with each class's before those of the classes and objects in it, giving
    /// every object and class the same values, a time to within the millisecond it is rounded to.
    /// Rows that stand so already are given back as they are.
    /// Where a row on a class came after one on an object of it, a fixed value makes the object's go,
    /// and a relative one becomes part of it: `M05` at 45s and then its class at `-10%` is the class
    /// at `-10%` and `M05` at 40.5s.
    ///
    /// Only values of one attribute mind their order, so rows on different ones may stand in any, and
    /// so may relative ones. A name can still have several rows on an attribute, such as a class at
    /// 45s and then at `-10%`.
    ///
    /// `None` for rows that have a problem in this model, or can't be written so: a class in percent
    /// after an object of it whose own time, from code or a table, takes no percent, or a Source's limit
    /// that would come after the orders its class gets, when a later row gives it an MU class instead.
    pub fn classes_first(&self, rows: &[ChangedValue]) -> Option<Vec<ChangedValue>> {
        let (mut model, mut held) = (self.clone(), Held::default());
        if !rows.iter().all(|row| model.change(row, &mut held).is_ok()) {
            return None;
        }
        let about = |attribute| rows.iter().any(|row| row.attribute == Changeable::Of(attribute));
        let limits = about(Attribute::MuClass) && about(Attribute::Orders) && about(Attribute::Limit);
        let names = Names { model: self, limits, classes: self.instances.iter().map(|instance| (instance.name.as_str(), instance.class.as_str())).collect() };
        let split: Vec<Vec<Part>> = rows.iter().enumerate().map(|(from, row)| names.parts(from, row)).collect();
        let mut parts: Vec<Part> = split.iter().flatten().cloned().collect();
        let mut passes = 0;
        while let Some(better) = names.put_in_order(&parts) {
            parts = better;
            passes += 1;
            if passes == MOST_PASSES {
                return None;
            }
        }
        if passes == 0 {
            return Some(rows.to_vec());
        }
        let taken = self.taken(names.joined(rows, &split, parts))?;
        if limits {
            let mut now = self.clone();
            let mut held = Held::default();
            taken.iter().try_for_each(|row| now.change(row, &mut held).map(drop)).ok()?;
            let makes = |model: &Model| -> Vec<_> {
                let objects = (0..model.instances.len()).map(|index| model.resolve(index));
                let classes = model.classes.iter().map(|class| model.resolve_class(&class.name));
                objects.chain(classes).map(|resolved| resolved.map(|resolved| (resolved.attributes.orders, resolved.attributes.mu_class, resolved.attributes.limit))).collect()
            };
            if makes(&now) != makes(&model) {
                return None;
            }
        }
        Some(taken)
    }

    /// The rows without what reaches nothing, applied one after another, or `None` when one can't be.
    /// What is left of a row may reach nothing, such as a class without breakdowns once the objects
    /// beside it are gone, and an object may be named whose breakdowns an earlier row turned off,
    /// which its class had passed over.
    fn taken(&self, rows: Vec<ChangedValue>) -> Option<Vec<ChangedValue>> {
        let (mut model, mut held) = (self.clone(), Held::default());
        let mut taken = Vec::new();
        let places: HashMap<&str, usize> = self.instances.iter().enumerate().map(|(index, instance)| (instance.name.as_str(), index)).collect();
        for mut row in rows {
            if row.attribute.about_breakdowns() && !row.objects.is_empty() && !row.only_turns_off_breakdowns() {
                let meant = |list: Vec<Failures>| list.iter().any(|failures| row.profile.as_ref().is_none_or(|profile| failures.name == *profile));
                row.objects.retain(|name| places.get(name.as_str()).and_then(|&index| model.breakdowns_of(index)).is_some_and(meant));
                if row.objects.is_empty() && row.classes.is_empty() {
                    continue;
                }
            }
            // Nor has a Source a limit once its orders say how many.
            if row.attribute == Changeable::Of(Attribute::Limit) && !row.objects.is_empty() {
                row.objects.retain(|name| places.get(name.as_str()).and_then(|&index| model.resolve(index)).is_some_and(|resolved| resolved.attributes.orders.is_none()));
                if row.objects.is_empty() && row.classes.is_empty() {
                    continue;
                }
            }
            match model.change(&row, &mut held) {
                Ok(_) => taken.push(row),
                Err(wrong) if wrong.iter().all(|(_, message)| message.starts_with(REACHES_NOTHING)) => {}
                Err(_) => return None,
            }
        }
        Some(taken)
    }
}

/// What a model's names stand for.
struct Names<'m> {
    model: &'m Model,
    /// Whether the rows change Sources' orders, MU class and limit, all three. A limit under orders
    /// then counts again where a later row gives an MU class.
    limits: bool,
    /// Each object's class.
    classes: HashMap<&'m str, &'m str>,
}

impl Names<'_> {
    /// Whether everything `inner` stands for is in `outer`, itself too.
    fn is_within(&self, inner: &Name, outer: &Name) -> bool {
        match (inner, outer) {
            (_, Name::All) => true,
            (Name::Class(inner), Name::Class(outer)) => inner == outer || self.model.is_of_class(inner, outer),
            (Name::Object(object), Name::Class(class)) => self.classes.get(object.as_str()).is_some_and(|own| self.model.is_of_class(own, class)),
            (Name::Object(inner), Name::Object(outer)) => inner == outer,
            _ => false,
        }
    }

    /// The row in parts, one for each name that isn't in another of its names already.
    fn parts(&self, from: usize, row: &ChangedValue) -> Vec<Part> {
        let named = |objects: &[String], classes: &[String]| classes.iter().cloned().map(Name::Class).chain(objects.iter().cloned().map(Name::Object)).collect::<Vec<_>>();
        let names = if row.all { vec![Name::All] } else { named(&row.objects, &row.classes) };
        let except = named(&row.except.objects, &row.except.classes);
        let mut parts: Vec<Part> = Vec::new();
        let mut seen = HashSet::new();
        for name in &names {
            // Classes come first, and only they hold others.
            let said = !seen.insert(name) || names.iter().take_while(|wider| !matches!(wider, Name::Object(_))).any(|wider| wider != name && self.is_within(name, wider));
            if said || except.iter().any(|out| self.is_within(name, out)) {
                continue;
            }
            let except = except.iter().filter(|out| self.is_within(out, name)).cloned().collect();
            parts.push(Part { from, name: name.clone(), except, attribute: row.attribute.clone(), profile: row.profile.clone(), value: row.value.clone() });
        }
        parts
    }

    /// The parts with those a wider one came after and changed put behind it, or `None` when they are
    /// in order.
    fn put_in_order(&self, parts: &[Part]) -> Option<Vec<Part>> {
        let mut moved = false;
        let mut done: Vec<Part> = Vec::new();
        for part in parts {
            let reaches = |before: &Part| !part.except.iter().any(|out| self.is_within(&before.name, out));
            let inside = |before: &Part| before.name != part.name && self.is_within(&before.name, &part.name);
            // Nothing is in an object but itself.
            let holds_others = !matches!(part.name, Name::Object(_));
            if !holds_others || !done.iter().any(|before| part.clashes(before, self.limits) && inside(before) && reaches(before)) {
                done.push(part.clone());
                continue;
            }
            moved = true;
            // All about the same go behind it together, keeping their order.
            let (behind, before): (Vec<Part>, Vec<Part>) = done.into_iter().partition(|before| part.related(before, self.limits) && inside(before));
            done = before;
            done.push(part.clone());
            for own in behind {
                if !reaches(&own) || !part.clashes(&own, self.limits) {
                    done.push(own);
                    continue;
                }
                let out: Vec<Name> = part.except.iter().filter(|out| self.is_within(out, &own.name)).cloned().collect();
                match part.value {
                    _ if out.is_empty() && part.covers(&own, self.limits) => {}
                    NewValue::Relative(percent) if out.is_empty() && (part.profile.is_none() || part.profile == own.profile) => done.push(own.scaled(percent)),
                    // It changes some of what the narrower one gave: that one, and then this one again
                    // on what both reach.
                    _ => {
                        let except = out.into_iter().chain(own.except.iter().cloned()).collect();
                        let profile = part.profile.clone().or(own.profile.clone());
                        let again = Part { name: own.name.clone(), except, profile, ..part.clone() };
                        done.extend([own, again]);
                    }
                }
            }
        }
        moved.then_some(done)
    }

    /// The parts as rows, those of one row that still stand together joined again.
    fn joined(&self, rows: &[ChangedValue], split: &[Vec<Part>], parts: Vec<Part>) -> Vec<ChangedValue> {
        let mut together: Vec<Vec<Part>> = Vec::new();
        for part in parts {
            let fits = |group: &Vec<Part>| {
                let first = &group[0];
                let alike = (first.from, &first.attribute, &first.profile, &first.value) == (part.from, &part.attribute, &part.profile, &part.value);
                // What one leaves out another may name, which one row can't say.
                alike && group.iter().all(|other| !self.is_within(&other.name, &part.name) && !self.is_within(&part.name, &other.name))
            };
            match together.last_mut().filter(|group| fits(group)) {
                Some(group) => group.push(part),
                None => together.push(vec![part]),
            }
        }
        let row = |group: Vec<Part>| {
            let was = &rows[group[0].from];
            // An object it names beside its class would have to have what it changes, as it did before
            // a wider row went ahead.
            if group == split[group[0].from] && (was.all || group.len() == was.objects.len() + was.classes.len()) {
                return was.clone();
            }
            let mut row = ChangedValue { all: false, objects: Vec::new(), classes: Vec::new(), except: Except::default(), attribute: group[0].attribute.clone(), profile: group[0].profile.clone(), value: group[0].value.clone() };
            for part in group {
                match part.name {
                    Name::All => row.all = true,
                    Name::Class(name) => row.classes.push(name),
                    Name::Object(name) => row.objects.push(name),
                }
                for out in part.except {
                    let (list, name) = match out {
                        Name::Class(name) => (&mut row.except.classes, name),
                        Name::Object(name) => (&mut row.except.objects, name),
                        Name::All => continue,
                    };
                    if !list.contains(&name) {
                        list.push(name);
                    }
                }
            }
            row
        };
        together.into_iter().map(row).collect()
    }
}
