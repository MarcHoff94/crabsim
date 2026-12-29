//! What the Selected objects window keeps about the objects selected together, in plain Rust with
//! no Bevy or egui types: the values they share, a field for each, and what was typed there. The
//! values are read away from the drawing thread, since every object's are read for them, and
//! [`Several`] says what is to be read and which answer still counts.

use crate::attributes::Form;
use crate::groups::Folds;
use crate::inspector::Unapplied;
use crate::workspace::{AttributeView, Workspace};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The values several objects share, as read from the model file, and a form for each.
#[derive(Debug, Default)]
pub struct SharedValues {
    /// The built-in class they all come from, which names the groups.
    built_in: String,
    /// Each with a value only where all of them have the same one. None when their built-in
    /// classes differ.
    values: Vec<AttributeView>,
    forms: HashMap<String, Form>,
}

impl SharedValues {
    /// Reads them, or nothing once they aren't `wanted` any more, which is looked at before each
    /// object.
    pub fn of(workspace: &Workspace, names: &[String], wanted: impl Fn() -> bool) -> Option<SharedValues> {
        let Some(values) = shared_values(workspace, names, wanted)? else { return Some(SharedValues::default()) };
        let first = &names[0];
        let offered = workspace.names_of_instance(first);
        let form = |view: &AttributeView| {
            let form = Form::for_attribute(&view.attribute, view.value.as_ref(), &[], &offered);
            (view.attribute.clone(), if view.value.is_none() { form.differing() } else { form })
        };
        let built_in = workspace.class_of(first).and_then(|class| workspace.built_in_of(class)).unwrap_or("Station").to_string();
        Some(SharedValues { built_in, forms: values.iter().map(form).collect(), values })
    }
}

/// The attributes several instances share, which they have when they come from one built-in class,
/// and those of one's own that each of them has. `Some(None)` when their built-in classes differ,
/// `None` once not `wanted`. One object's values are held at a time beside the first's.
fn shared_values(workspace: &Workspace, names: &[String], wanted: impl Fn() -> bool) -> Option<Option<Vec<AttributeView>>> {
    let built_in = |view: &&AttributeView| crate::groups::is_built_in(&view.attribute);
    let mut shared: Option<Vec<(AttributeView, bool)>> = None;
    let mut kind: Vec<String> = Vec::new();
    for name in names {
        if !wanted() {
            return None;
        }
        let Ok(views) = workspace.attributes(name) else { return Some(None) };
        let Some(shared) = shared.as_mut() else {
            kind = views.iter().filter(built_in).map(|view| view.attribute.clone()).collect();
            shared = Some(views.into_iter().map(|view| (view, true)).collect());
            continue;
        };
        if !views.iter().filter(built_in).map(|view| &view.attribute).eq(kind.iter()) {
            return Some(None);
        }
        let mut place = 0;
        shared.retain_mut(|(view, alike)| {
            // At the same place in most, and only those of one's own can be elsewhere or missing.
            let same = views.get(place).filter(|other| other.attribute == view.attribute).or_else(|| views.iter().find(|other| other.attribute == view.attribute));
            place += 1;
            let Some(same) = same else { return false };
            *alike = *alike && same.value == view.value;
            true
        });
    }
    let alike = |(view, alike): (AttributeView, bool)| AttributeView { value: view.value.filter(|_| alike), ..view };
    Some(shared.map(|shared| shared.into_iter().map(alike).collect()))
}

/// The values of these objects are to be read away from the drawing thread, answered by
/// [`Several::came`].
#[derive(Debug)]
pub struct Question {
    pub names: Vec<String>,
    /// Which question it is: only the last one's answer counts.
    pub number: u64,
    /// Set once another question took its place.
    given_up: Arc<AtomicBool>,
}

impl Question {
    pub fn read(&self, workspace: &Workspace) -> Option<SharedValues> {
        SharedValues::of(workspace, &self.names, || !self.given_up.load(Ordering::Relaxed))
    }
}

/// A question asked, until its answer came.
#[derive(Debug)]
struct Asked {
    number: u64,
    names: Vec<String>,
    given_up: Arc<AtomicBool>,
    since: Instant,
}

/// What the Selected objects window keeps.
#[derive(Debug, Default)]
pub struct Several {
    /// The objects selected as last looked at, by id.
    selected: Vec<u32>,
    /// The values are to be read again though the objects are the same.
    outdated: bool,
    questions: u64,
    asked: Option<Asked>,
    /// The names of the objects whose values it has. Empty before any came.
    names: Vec<String>,
    built_in: String,
    values: Vec<AttributeView>,
    /// The fields for the values.
    pub forms: HashMap<String, Form>,
    /// Which groups of them are open.
    pub folds: Folds,
    /// What was typed and not applied, held while the values are read again.
    pub unapplied: Unapplied,
}

/// What the window draws of a [`Several`], apart so that its fields can be typed in meanwhile.
pub struct Drawn<'a> {
    pub built_in: &'a str,
    /// `None` until values were read for the first time.
    pub values: Option<&'a [AttributeView]>,
    /// Whether they are those of the objects selected now. Others only keep their place, taking
    /// nothing, until those selected now are read.
    pub current: bool,
    pub forms: &'a mut HashMap<String, Form>,
    pub folds: &'a mut Folds,
    pub unapplied: &'a mut Unapplied,
}

impl Several {
    /// Follows what is selected, `name_of` naming an object: what is to be read when that is
    /// others than before, or the model changed. One object alone, or none, asks nothing and
    /// changes nothing.
    pub fn follow(&mut self, selection: &[u32], name_of: impl Fn(u32) -> String) -> Option<Question> {
        if selection.len() < 2 || (self.selected == selection && !self.outdated) {
            return None;
        }
        self.selected = selection.to_vec();
        self.outdated = false;
        self.give_up();
        self.questions += 1;
        let names: Vec<String> = selection.iter().map(|&id| name_of(id)).collect();
        let given_up = Arc::new(AtomicBool::new(false));
        self.asked = Some(Asked { number: self.questions, names: names.clone(), given_up: given_up.clone(), since: Instant::now() });
        Some(Question { names, number: self.questions, given_up })
    }

    /// Takes in what question `number` read, unless another was asked since. The same objects
    /// read again, as after a value was applied to all of them, keep what was typed.
    pub fn came(&mut self, number: u64, read: Option<SharedValues>) {
        let Some(asked) = self.asked.take_if(|asked| asked.number == number) else { return };
        let Some(read) = read else { return };
        let typed = std::mem::replace(&mut self.forms, read.forms);
        let before = std::mem::replace(&mut self.values, read.values);
        self.built_in = read.built_in;
        if self.names == asked.names {
            self.unapplied.hold(before, typed);
            self.unapplied.give_back(&self.values, &mut self.forms);
        } else {
            self.folds = self.folds.for_others();
            self.unapplied = Unapplied::default();
            self.names = asked.names;
        }
    }

    /// The model changed: the values are to be read again, those shown staying until then.
    pub fn outdate(&mut self) {
        self.outdated = true;
    }

    /// Another model opened, whose objects can have the same ids and names.
    pub fn another_model(&mut self) {
        self.give_up();
        *self = Several { questions: self.questions, folds: self.folds.for_others(), outdated: true, ..Several::default() };
    }

    /// How long the values of the objects selected now have been read for, while others' show or
    /// none.
    pub fn waited(&self) -> Option<Duration> {
        self.asked.as_ref().filter(|asked| asked.names != self.names).map(|asked| asked.since.elapsed())
    }

    pub fn drawn(&mut self) -> Drawn<'_> {
        let current = self.asked.as_ref().is_none_or(|asked| asked.names == self.names);
        let values = (!self.names.is_empty()).then_some(self.values.as_slice());
        Drawn { built_in: &self.built_in, values, current, forms: &mut self.forms, folds: &mut self.folds, unapplied: &mut self.unapplied }
    }

    fn give_up(&mut self) {
        if let Some(asked) = self.asked.take() {
            asked.given_up.store(true, Ordering::Relaxed);
        }
    }
}
