//! What an object window keeps about its instance, in plain Rust with no Bevy or egui types so it
//! can be tested without a window (spec issue 116). The docked panel's summary of the selection
//! uses the same module, as the window with the fewest sections.
//!
//! An [`Inspector`] belongs to one instance, named by its stream, which a model file keeps
//! through every edit (ADR 0012): so it follows renames, moves and the ids shifting when another
//! instance is removed, and goes when its own instance does. It owns the instance's forms, typed
//! texts, last refusal and which sections the user opened or closed. [`Inspectors`] is the set of
//! open windows.

use crate::attributes::Form;
use crate::view::ViewState;
use crate::workspace::{AttributeView, Refusal, Workspace};
use std::collections::HashMap;

/// A change to one attribute of an instance, asked for in its inspector.
#[derive(Clone, Debug, PartialEq)]
pub enum AttributeChange {
    Set(String, serde_json::Value),
    Restore(String),
    /// No change: opens the table or list that an attribute of the user's own is, in its window.
    OpenTable(String),
    /// No change: opens the window of the order list a Source works off.
    OpenOrders(String),
    /// A new order list beside the Source, which it works off from then on.
    AddOrders,
}

impl AttributeChange {
    pub fn attribute(&self) -> &str {
        match self {
            AttributeChange::Set(attribute, _) | AttributeChange::Restore(attribute) | AttributeChange::OpenTable(attribute) => attribute,
            AttributeChange::OpenOrders(_) | AttributeChange::AddOrders => "orders",
        }
    }
}

/// The last change refused for an attribute: which, why, and the change to make anyway when an
/// agent holds the file.
#[derive(Debug, Clone)]
pub struct Refused {
    pub attribute: String,
    pub why: Refusal,
    pub again: Option<AttributeChange>,
    /// Whether it has been brought into view, which it is once, since it is drawn under its
    /// attribute's Apply and that can be the last thing in sight (issue 394).
    pub shown: bool,
}

impl Refused {
    pub fn new(change: &AttributeChange, why: Refusal) -> Refused {
        let again = matches!(why, Refusal::NotEditor(_)).then(|| change.clone());
        Refused { attribute: change.attribute().to_string(), why, again, shown: false }
    }
}

/// What was typed into a window's fields and not applied yet, held while its values are read
/// again, as after another of its attributes was applied (issue 390), and what a change in the
/// model file replaced of it.
#[derive(Debug, Default)]
pub struct Unapplied {
    /// The forms as they were, with the values they were made for.
    held: Option<(Vec<AttributeView>, HashMap<String, Form>)>,
    /// The attribute this window changed itself, whose value replaces what was typed as asked.
    applied: Option<String>,
    /// What was typed for an attribute and replaced, in a few words, to say so at its fields.
    replaced: HashMap<String, String>,
}

impl Unapplied {
    /// Holds the `forms` as they are, with the `values` they were made for.
    pub fn hold(&mut self, values: Vec<AttributeView>, forms: HashMap<String, Form>) {
        self.held = Some((values, forms));
    }

    /// Notes that this window changed an attribute in the model file, or one row of its observer
    /// as `on_change.<attribute>`, so its new value is no surprise.
    pub fn applied(&mut self, attribute: &str) {
        self.applied = Some(attribute.to_string());
    }

    /// Puts what waited to be applied back into `forms`, made afresh for `values`, where the
    /// model file still has the value it was typed over. A value that changed since shows as it
    /// is now, and what was typed over it is noted unless this window changed it. An observer's
    /// rows are each kept on their own.
    pub fn give_back(&mut self, values: &[AttributeView], forms: &mut HashMap<String, Form>) {
        let Some((before, mut typed)) = self.held.take() else { return };
        let applied = self.applied.take();
        for view in values {
            let (Some(form), Some(mut typed)) = (forms.get_mut(&view.attribute), typed.remove(&view.attribute)) else { continue };
            let Some(before) = before.iter().find(|before| before.attribute == view.attribute) else { continue };
            if let (Some(table), Some(typed)) = (form.observer.as_mut(), typed.observer.take()) {
                let row = applied.as_deref().and_then(|applied| applied.strip_prefix("on_change."));
                let lost = table.keep_typed(typed, row);
                if !lost.is_empty() {
                    self.replaced.insert(view.attribute.clone(), lost.join("; "));
                }
            } else if before.value == view.value {
                form.keep_typed(typed, view.value.as_ref());
            } else if applied.as_deref() == Some(view.attribute.as_str()) {
                self.replaced.remove(&view.attribute);
            } else if !typed.matches(before.value.as_ref()) && !typed.matches(view.value.as_ref()) {
                self.replaced.insert(view.attribute.clone(), typed.typed_words());
            }
        }
    }

    /// What was typed for `attribute` and replaced by a change in the model file, in a few words,
    /// until something is typed there again.
    pub fn replaced(&self, attribute: &str) -> Option<&str> {
        self.replaced.get(attribute).map(String::as_str)
    }

    /// Lets go of what was replaced for `attribute`, as when something is typed there again.
    pub fn typed_again(&mut self, attribute: &str) {
        self.replaced.remove(attribute);
    }
}

/// The parts of an object window, in the order they are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Section {
    /// What each state its type can be in means, with the model's own notes.
    States,
    /// The MUs held, work left and waiting predecessors.
    Now,
    /// Pause, Stop and process time, during a run.
    Interventions,
    Statistics,
    Attributes,
    /// Rename, Remove and Make a class.
    Actions,
}

impl Section {
    pub const ALL: [Section; 6] =
        [Section::States, Section::Now, Section::Interventions, Section::Statistics, Section::Attributes, Section::Actions];

    pub fn title(self) -> &'static str {
        match self {
            Section::States => "States",
            Section::Now => "Now",
            Section::Interventions => "Interventions",
            Section::Statistics => "Statistics",
            Section::Attributes => "Attributes",
            Section::Actions => "Actions",
        }
    }

    /// The section a field is in, by the name the keyboard reaches it by: `name`, the
    /// interventions, or an attribute. The process time is an intervention during a run and an
    /// attribute otherwise.
    pub fn of_field(field: &str, running: bool) -> Section {
        match field {
            "name" => Section::Actions,
            "pause" | "stop" => Section::Interventions,
            "process_time" if running => Section::Interventions,
            _ => Section::Attributes,
        }
    }

    /// The name a window's field is marked by when the keyboard is sent there, so a field in one
    /// window isn't taken for the same field in another.
    pub fn focus_key(stream: u64, field: &str) -> String {
        format!("{stream}:{field}")
    }

    /// Whether the section is open when the user hasn't chosen: Attributes before Init and after
    /// Reset, Statistics and Interventions during a run, what is happening now always, and the
    /// help on states only when asked for.
    pub fn open_by_default(self, running: bool) -> bool {
        match self {
            Section::States => false,
            Section::Now => true,
            Section::Interventions | Section::Statistics => running,
            Section::Attributes | Section::Actions => !running,
        }
    }
}

/// Makes a window wider when its section with columns opens, for the few frames egui takes to do
/// so, and leaves its width to the user after that.
#[derive(Debug, Clone, Copy, Default)]
pub struct Widening(u8);

impl Widening {
    const FRAMES: u8 = 3;

    /// Whether the section, `open` in this frame, asks for its width now.
    pub fn widens(&mut self, open: bool) -> bool {
        self.0 = if open { self.0.saturating_add(1) } else { 0 };
        (1..=Widening::FRAMES).contains(&self.0)
    }
}

/// What a window shows of one instance.
#[derive(Debug)]
pub struct Inspector {
    pub statistics: Widening,
    stream: u64,
    /// What has been typed into the process time field.
    pub process_time_text: String,
    /// What stands in the field that sets each of its own attributes during a run (ADR 0044).
    pub own_texts: HashMap<String, String>,
    /// What has been typed into the name field, and the name it was made for, so a rename from
    /// anywhere else replaces it.
    pub name_text: (String, String),
    /// The instance's attributes as last read from the model file. `None` reads them again.
    pub attributes: Option<Result<Vec<AttributeView>, String>>,
    /// The model changed since they were read, which they are shown until they are read again.
    outdated: bool,
    /// The fields for each attribute, by attribute.
    pub forms: HashMap<String, Form>,
    /// Failure profiles not applied when the values were last forgotten.
    pub unapplied: Unapplied,
    /// The last change this window asked for that was refused.
    pub refused: Option<Refused>,
    /// Sections the user opened or closed, which stay so.
    chosen: HashMap<Section, bool>,
    /// Whether the window has been given its place since it opened.
    pub placed: bool,
    /// The MU held whose decisions the Now section shows, clicked in its list (ADR 0030).
    pub mu_shown: Option<u32>,
    /// Filling the canvas's area, until its Restore puts it back where it was and at its size.
    pub maximized: bool,
    /// Its ? clicked: what the object is, under its title.
    pub explained: bool,
    /// Which groups of its attributes are open: none when it opens.
    pub folds: crate::groups::Folds,
}

/// An instance's attributes as read from the model file, and a form for each: apart from the
/// window they are for, so they can be read away from the drawing thread.
#[derive(Debug)]
pub struct ReadValues {
    attributes: Result<Vec<AttributeView>, String>,
    forms: HashMap<String, Form>,
}

impl ReadValues {
    pub fn of(workspace: &Workspace, name: &str, built_in: &str) -> ReadValues {
        let attributes = if workspace.opened().is_some() { workspace.attributes(name) } else { Err("No model file is open".to_string()) };
        let mut forms = HashMap::new();
        if let Ok(attributes) = &attributes {
            let states = crabsim_model::State::of(built_in);
            let names = workspace.names_of_instance(name);
            forms = attributes
                .iter()
                .map(|view| (view.attribute.clone(), Form::for_attribute(&view.attribute, view.value.as_ref(), states, &names)))
                .collect();
            if let Some(class) = workspace.class_of(name) {
                workspace.observe(&mut forms, serde_json::json!({ "instance": name }), class);
            }
        }
        ReadValues { attributes, forms }
    }
}

impl Inspector {
    pub fn new(stream: u64) -> Inspector {
        Inspector {
            statistics: Widening::default(),
            stream,
            process_time_text: String::new(),
            own_texts: HashMap::new(),
            name_text: (String::new(), String::new()),
            attributes: None,
            outdated: false,
            forms: HashMap::new(),
            unapplied: Unapplied::default(),
            refused: None,
            chosen: HashMap::new(),
            placed: false,
            mu_shown: None,
            maximized: false,
            explained: false,
            folds: crate::groups::Folds::default(),
        }
    }

    /// Shows the decisions of the MU clicked in the list of those held, or folds them away if
    /// they were shown.
    pub fn toggle_mu(&mut self, mu: u32) {
        self.mu_shown = if self.mu_shown == Some(mu) { None } else { Some(mu) };
    }

    /// The MU whose decisions to show, while the object still holds it.
    pub fn mu_shown_in(&self, contents: &[u32]) -> Option<u32> {
        self.mu_shown.filter(|mu| contents.contains(mu))
    }

    /// The instance's stream: what names it.
    pub fn stream(&self) -> u64 {
        self.stream
    }

    /// Whether `section` is shown open: as the user left it, else by the situation.
    pub fn is_open(&self, section: Section, running: bool) -> bool {
        self.chosen.get(&section).copied().unwrap_or_else(|| section.open_by_default(running))
    }

    /// Opens or closes a section, and keeps it so.
    pub fn set_open(&mut self, section: Section, open: bool) {
        self.chosen.insert(section, open);
    }

    /// Makes a section open for now, such as when a field in it is asked for, without it
    /// counting as chosen by the user.
    pub fn show(&mut self, section: Section) {
        self.chosen.insert(section, true);
    }

    /// Reads the instance's attributes and makes a form for each, when not read yet, keeping
    /// failure profiles not applied. `None` for `attributes` after anything changed the model makes
    /// this read them again.
    pub fn read(&mut self, workspace: &Workspace, name: &str, built_in: &str) {
        if self.attributes.is_some() {
            return;
        }
        self.take(ReadValues::of(workspace, name, built_in));
        self.refused = None;
    }

    /// Has the values read from now on, with what was typed over those before and not applied.
    pub fn take(&mut self, read: ReadValues) {
        let typed = std::mem::replace(&mut self.forms, read.forms);
        if let Some(Ok(before)) = self.attributes.take() {
            self.unapplied.hold(before, typed);
        }
        if let Ok(attributes) = &read.attributes {
            self.unapplied.give_back(attributes, &mut self.forms);
        }
        self.attributes = Some(read.attributes);
        self.outdated = false;
    }

    /// The model changed, so the values are to be read again, those shown staying until then.
    pub fn outdate(&mut self) {
        self.outdated = self.attributes.is_some();
        self.refused = None;
    }

    /// Makes the window read its values again, such as after the model changed. What was typed
    /// and not applied is held until then.
    pub fn forget_values(&mut self) {
        let forms = std::mem::take(&mut self.forms);
        if let Some(Ok(attributes)) = self.attributes.take() {
            self.unapplied.hold(attributes, forms);
        }
        self.refused = None;
    }

    /// Keeps the name field in step with the instance's name: what was typed stays while the
    /// name is the one it was typed for, and is replaced when the name changed.
    pub fn sync_name(&mut self, name: &str) {
        if self.name_text.0 != name {
            self.name_text = (name.to_string(), name.to_string());
        }
    }

    /// Notes a change refused, to show at its field.
    pub fn refuse(&mut self, change: &AttributeChange, refusal: Refusal) {
        self.refused = Some(Refused::new(change, refusal));
    }

    /// Notes a change made, which nothing is refused about any more.
    pub fn applied(&mut self, change: &AttributeChange) {
        self.refused = None;
        self.unapplied.applied(change.attribute());
    }
}

/// The object windows that are open, the last opened or brought forward last.
#[derive(Debug, Default)]
pub struct Inspectors {
    windows: Vec<Inspector>,
    /// The stream to bring to the front, when it was asked for.
    raise: Option<u64>,
}

impl Inspectors {
    /// Opens a window on the instance with this stream, or brings forward the one already open.
    /// Returns whether it was newly opened.
    pub fn open(&mut self, stream: u64) -> bool {
        self.raise = Some(stream);
        if self.windows.iter().any(|window| window.stream == stream) {
            return false;
        }
        self.windows.push(Inspector::new(stream));
        true
    }

    pub fn close(&mut self, stream: u64) {
        self.windows.retain(|window| window.stream != stream);
    }

    pub fn close_all(&mut self) {
        self.windows.clear();
        self.raise = None;
    }

    pub fn is_open(&self, stream: u64) -> bool {
        self.windows.iter().any(|window| window.stream == stream)
    }

    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn get(&self, stream: u64) -> Option<&Inspector> {
        self.windows.iter().find(|window| window.stream == stream)
    }

    pub fn get_mut(&mut self, stream: u64) -> Option<&mut Inspector> {
        self.windows.iter_mut().find(|window| window.stream == stream)
    }

    /// The streams of the open windows, in the order they were opened.
    pub fn streams(&self) -> Vec<u64> {
        self.windows.iter().map(|window| window.stream).collect()
    }

    /// Takes the stream asked to come forward, once.
    pub fn take_raise(&mut self) -> Option<u64> {
        self.raise.take()
    }

    /// Closes the windows whose instance the view's model doesn't have any more, and returns the
    /// ids of the others, for the view to watch.
    pub fn follow(&mut self, view: &ViewState) -> Vec<u32> {
        self.windows.retain(|window| view.id_of_stream(window.stream).is_some());
        self.windows.iter().filter_map(|window| view.id_of_stream(window.stream)).collect()
    }

    /// Every window's values are to be read again, as after the model changed (`take_outdated`).
    pub fn outdate(&mut self) {
        for window in &mut self.windows {
            window.outdate();
        }
    }

    /// The streams of the windows whose values are to be read again, once.
    pub fn take_outdated(&mut self) -> Vec<u64> {
        self.windows.iter_mut().filter_map(|window| std::mem::take(&mut window.outdated).then_some(window.stream)).collect()
    }

    /// Every window reads its values afresh, letting go of what was typed, as when another model
    /// opens, whose objects can have the same streams.
    pub fn forget_everything_typed(&mut self) {
        for window in &mut self.windows {
            window.forget_values();
            window.unapplied = Unapplied::default();
        }
    }
}

/// How far each place a window opens at lies down and to the left of the one before, in logical
/// pixels.
pub const STAGGER: (f32, f32) = (-24.0, 28.0);

/// How many places windows open at before they start over at the first.
pub const PLACES: usize = 8;

/// Where a window opens: the first place, stepping down and to the left from the canvas's top
/// right, that no other open window's top left is at, so it never opens exactly over one,
/// whichever order windows were opened and closed in. `taken` holds the other open windows' top
/// lefts and the result is the new one's, both as offsets from the first place.
pub fn free_place(taken: &[(f32, f32)]) -> (f32, f32) {
    let place = |step: usize| (STAGGER.0 * step as f32, STAGGER.1 * step as f32);
    (0..PLACES)
        .map(place)
        .find(|candidate| !taken.iter().any(|other| near(*other, *candidate)))
        .unwrap_or_else(|| place(taken.len() % PLACES))
}

/// Whether two windows' top lefts are close enough for one to hide the other.
pub fn near(a: (f32, f32), b: (f32, f32)) -> bool {
    (a.0 - b.0).abs() < 4.0 && (a.1 - b.1).abs() < 4.0
}
