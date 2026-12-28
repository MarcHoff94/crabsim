//! What can be wrong with a model whose shape is fine: names, classes and their chains, values
//! out of range, values set nowhere, connections, and a Source that would create MUs forever.

use crate::read::Broken;
use crate::{Attribute, Attributes, Capacity, Failures, Model, Problem, TimeDistribution, Segment, BUILT_IN_CLASSES};

/// More starting MUs than this in one Buffer is refused: each takes memory from Init on.
const MOST_STARTING_MUS: u64 = 1_000_000;
/// A Station with capacity looks through its places on each of its events, so a typo such as
/// 1000000 would slow every one of them.
const MOST_STATION_CAPACITY: u64 = 10_000;
use crabsim::{Dimensions, SimTime};
use std::collections::{HashMap, VecDeque};

pub(crate) fn check(model: &Model, broken: &Broken) -> Vec<Problem> {
    let mut checker = Checker { model, broken, problems: crate::types::enum_problems(&model.enums, &broken.enums), by_name: HashMap::new(), in_library: false };
    checker.problems.extend(model.layout_problems());
    checker.class_names();
    checker.folders();
    for index in 0..model.classes.len() {
        checker.class(index);
    }
    checker.instance_names();
    checker.instance_streams();
    for index in 0..model.instances.len() {
        checker.instance(index);
    }
    checker.connections();
    checker.sides();
    checker.places(Place::Exit);
    checker.places(Place::Entrance);
    checker.endless_sources();
    checker.routing_limits();
    checker.problems.extend(model.expectation_problems());
    checker.problems.extend(model.agreement_problems());
    // An older file's stages become scenarios once it is checked as written.
    if broken.stages.is_none() {
        checker.problems.extend(model.scenario_form_problems());
    }
    checker.problems.extend(model.table_problems(broken));
    let facts = crate::lookup::Facts::new(model);
    checker.problems.extend(model.rule_problems(&facts));
    checker.problems.extend(model.time_rule_problems(&facts, true));
    checker.problems.extend(model.carrying_problems());
    checker.problems.extend(model.observer_problems());
    checker.problems
}

/// What can be wrong with a library's classes and folders on their own (ADR 0040, spec issue 339,
/// PR M2), `model` holding them with the libraries it builds on as its `libraries`. A class
/// deriving from a class of one of those is left to where a model uses the library, which has it.
pub(crate) fn check_library_classes(model: &Model, broken: &Broken) -> Vec<Problem> {
    let mut checker = Checker { model, broken, problems: Vec::new(), by_name: HashMap::new(), in_library: true };
    checker.class_names();
    checker.folders();
    for index in 0..model.classes.len() {
        checker.class(index);
    }
    checker.problems.extend(model.table_problems(broken));
    checker.problems
}

struct Checker<'m> {
    /// Checking a library's classes, whose `libraries` are those it builds on.
    in_library: bool,
    model: &'m Model,
    broken: &'m Broken,
    problems: Vec<Problem>,
    /// Each instance's name and the first instance that has it.
    by_name: HashMap<&'m str, usize>,
}

/// Whose attributes are being checked, for pointers, names and what couldn't be read.
#[derive(Clone, Copy)]
enum Owner {
    Class(usize),
    Instance(usize),
    Connection(usize),
}

/// One of a connection's two places.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    Exit,
    Entrance,
}

impl<'m> Checker<'m> {
    fn problem(&mut self, owner: Owner, at: &str, message: impl Into<String>) {
        let (pointer, name) = match owner {
            Owner::Class(index) => (
                format!("/classes/{index}{at}"),
                (!self.broken.class_names.contains(&index)).then(|| self.model.classes[index].name.clone()),
            ),
            Owner::Instance(index) => (
                format!("/instances/{index}{at}"),
                (!self.broken.names.contains(&index)).then(|| self.model.instances[index].name.clone()),
            ),
            Owner::Connection(index) => {
                let connection = &self.model.connections[index];
                (
                    format!("/connections/{index}{at}"),
                    (!self.broken.connections.contains(&index)).then(|| format!("{} → {}", connection.from, connection.to)),
                )
            }
        };
        self.problems.push(Problem { pointer, name, message: message.into() });
    }

    /// Whether an attribute was there but couldn't be read.
    fn unreadable(&self, owner: Owner, attribute: Attribute) -> bool {
        match owner {
            Owner::Class(index) => self.broken.class_attributes.contains(&(index, attribute.name())),
            Owner::Instance(index) => self.broken.attributes.contains(&(index, attribute.name())),
            Owner::Connection(_) => false,
        }
    }

    /// The built-in class at the root of an instance's chain, if its class and chain are sound.
    fn built_in(&self, index: usize) -> Option<&'static str> {
        if self.broken.classes.contains(&index) {
            return None;
        }
        self.model.chain(&self.model.instances[index].class).map(|(_, built_in)| built_in)
    }

    fn name_problems(&mut self, owner: Owner, name: &str) {
        if name.is_empty() {
            self.problem(owner, "/name", "a name can't be empty");
        } else if name.trim() != name {
            self.problem(owner, "/name", "a name can't start or end with spaces");
        }
    }

    // ---------- Classes ----------

    fn class_names(&mut self) {
        let model = self.model;
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for (index, class) in model.classes.iter().enumerate() {
            if self.broken.class_names.contains(&index) {
                continue;
            }
            if class.library.is_some() {
                // A library's class, named by the library: its path was checked in the library.
            } else if class.name.is_empty() {
                self.name_problems(Owner::Class(index), &class.name);
            } else if let Some(message) = crate::path_problem(&class.name) {
                self.problem(Owner::Class(index), "/name", message);
            } else if let Some(library) = self.library_named_by(&class.name) {
                let message = self.library_clash(library);
                self.problem(Owner::Class(index), "/name", format!("{message}: put the class in a folder of another name"));
            } else if model.own_classes().any(|other| other.name.strip_prefix(class.name.as_str()).is_some_and(|rest| rest.starts_with(crate::PATH_SEPARATOR))) {
                self.problem(Owner::Class(index), "/name", format!("`{}` is a folder too, holding classes: a class and a folder can't share a path", class.name));
            }
            if let Some(&first) = seen.get(class.name.as_str()) {
                self.problem(Owner::Class(index), "/name", format!("class {first} already has this name"));
            } else {
                seen.insert(&class.name, index);
            }
        }
    }

    fn class(&mut self, index: usize) {
        let model = self.model;
        let class = &model.classes[index];
        let owner = Owner::Class(index);
        if !self.broken.class_parents.contains(&index) {
            if class.refines_built_in() {
                if class.parent != class.name {
                    self.problem(owner, "/parent", crate::read::refinement_with_parent(&class.name));
                }
            } else if class.parent == class.name {
                self.problem(owner, "/parent", "a class can't derive from itself");
            } else if self.in_library && model.class(&class.parent).is_none() && self.library_named_by(&class.parent).is_some() {
                // A class of a library it builds on: checked where a model uses both.
            } else if !BUILT_IN_CLASSES.contains(&class.parent.as_str()) && model.class(&class.parent).is_none() {
                let message = self.unknown_class(&class.parent);
                self.problem(owner, "/parent", message);
            } else if let Some(circle) = self.circle(index) {
                self.problem(owner, "/parent", format!("the classes derive from each other in a circle: {}", circle.join(" → ")));
            }
        }
        let chain = if self.broken.class_names.contains(&index) || self.broken.class_parents.contains(&index) { None } else { model.chain(&class.name) };
        self.own_values(owner, &class.attributes, chain.as_ref().map(|(chain, built_in)| (&chain[..], *built_in)));
        if let Some((_, built_in)) = chain {
            self.attributes(owner, &class.attributes, built_in);
        }
    }

    /// The values an instance or class gives attributes of the user's own, those of a class whose
    /// chain is broken only by names nothing declares. In a library, such a class may derive from
    /// another library's, which declares them.
    fn own_values(&mut self, owner: Owner, attributes: &Attributes, chain: Option<(&[&crate::Class], &str)>) {
        if chain.is_none() && self.in_library && !self.model.libraries.is_empty() {
            return;
        }
        let whose = match owner {
            Owner::Class(index) => (false, index),
            Owner::Instance(index) => (true, index),
            Owner::Connection(_) => return,
        };
        let unread: Vec<(String, serde_json::Value)> = self.broken.own_values.iter().filter(|(instance, index, ..)| (*instance, *index) == whose).map(|(_, _, name, value)| (name.clone(), value.clone())).collect();
        if attributes.own_values.is_empty() && unread.is_empty() {
            return;
        }
        for (at, message) in self.model.given_problems(attributes, chain.map(|(chain, _)| chain), chain.map(|(_, built_in)| built_in), &unread) {
            self.problem(owner, &format!("/attributes{at}"), message);
        }
    }

    /// What to say about a class that doesn't exist, which leaves what uses it unchecked.
    fn unknown_class(&self, name: &str) -> String {
        let known = BUILT_IN_CLASSES.iter().copied().chain(self.model.classes.iter().map(|class| class.name.as_str()));
        let guess = crate::suggest::closest(name, known).map_or(String::new(), |class| format!(" (did you mean `{class}`?)"));
        format!("unknown class `{name}`{guess}: its attributes weren't checked")
    }

    /// The circle a class is part of, starting and ending at it, if its chain comes back to it.
    fn circle(&self, index: usize) -> Option<Vec<String>> {
        let start = &self.model.classes[index].name;
        let mut names = vec![start.clone()];
        let mut at = &self.model.classes[index].parent;
        while names.len() <= self.model.classes.len() {
            names.push(at.clone());
            if at == start {
                return Some(names);
            }
            at = &self.model.class(at)?.parent;
        }
        None
    }

    /// The library the model uses that a path's first folder is named like, if any (ADR 0040): a
    /// model's top-level folder can't share a used library's name, since paths are resolved
    /// against libraries by their first part.
    fn library_named_by(&self, path: &str) -> Option<&'m str> {
        let (first, _) = path.split_once(crate::PATH_SEPARATOR)?;
        let linked = self.model.linked.iter().map(|linked| linked.name_in_model.as_str());
        self.model.libraries.iter().map(|(library, _)| library.as_str()).chain(linked).find(|library| *library == first)
    }

    /// Why a folder at the root can't be named like `library`.
    fn library_clash(&self, library: &str) -> String {
        let user = if self.in_library { "this library builds on" } else { "the model uses" };
        format!("{user} the library `{library}`, so none of its own folders at the root can be called that")
    }

    /// The folders a model keeps (ADR 0040): each a sound path, not a class's, and not at a used
    /// library's name.
    fn folders(&mut self) {
        let model = self.model;
        for (index, folder) in model.folders.iter().enumerate() {
            if self.broken.folders.contains(&index) {
                continue;
            }
            let pointer = format!("/folders/{index}");
            let message = if folder.is_empty() {
                Some("a folder's name can't be empty".to_string())
            } else if let Some(message) = crate::path_problem(folder) {
                Some(message)
            } else if let Some(library) = self.library_named_by(&format!("{folder}{}", crate::PATH_SEPARATOR)) {
                Some(self.library_clash(library))
            } else if model.class(folder).is_some() {
                Some(format!("`{folder}` is a class: a class and a folder can't share a path"))
            } else {
                None
            };
            if let Some(message) = message {
                self.problems.push(Problem { pointer, name: None, message });
            }
        }
    }

    // ---------- Instances ----------

    fn instance_names(&mut self) {
        let model = self.model;
        for (index, instance) in model.instances.iter().enumerate() {
            if self.broken.names.contains(&index) {
                continue;
            }
            let name = instance.name.as_str();
            self.name_problems(Owner::Instance(index), name);
            if let Some(reserved) = name.chars().find(|&c| c == crate::PATH_SEPARATOR || c == crate::VERSION_MARK) {
                let what = if reserved == crate::PATH_SEPARATOR { "joins folders and names in a class's path" } else { "is kept for naming a library's kept version" };
                let offered: String = name.chars().map(|c| if c == crate::PATH_SEPARATOR || c == crate::VERSION_MARK { '-' } else { c }).collect();
                self.problem(Owner::Instance(index), "/name", format!("`{reserved}` {what}, so an instance's name can't hold it: rename it, such as to `{offered}`"));
            }
            match self.by_name.get(name) {
                Some(&first) => self.problem(Owner::Instance(index), "/name", format!("instance {first} already has this name")),
                None => {
                    self.by_name.insert(name, index);
                }
            }
        }
    }

    /// Each stream is one instance's own, so no two draw the same random numbers.
    fn instance_streams(&mut self) {
        let model = self.model;
        let mut seen: HashMap<u64, usize> = HashMap::new();
        for (index, instance) in model.instances.iter().enumerate() {
            let Some(stream) = instance.stream.filter(|_| !self.broken.streams.contains(&index)) else { continue };
            match seen.get(&stream) {
                Some(&first) => self.problem(Owner::Instance(index), "/stream", format!("instance {first} already has stream {stream}: every instance needs its own")),
                None => {
                    seen.insert(stream, index);
                }
            }
        }
    }

    fn instance(&mut self, index: usize) {
        let model = self.model;
        let instance = &model.instances[index];
        let owner = Owner::Instance(index);
        if !self.broken.classes.contains(&index)
            && !BUILT_IN_CLASSES.contains(&instance.class.as_str())
            && model.class(&instance.class).is_none()
        {
            let message = self.unknown_class(&instance.class);
            self.problem(owner, "/class", message);
        }
        let chain = if self.broken.classes.contains(&index) { None } else { model.chain(&instance.class) };
        self.own_values(owner, &instance.attributes, chain.as_ref().map(|(chain, built_in)| (&chain[..], *built_in)));
        if instance.attributes.own_attributes.is_some() && self.built_in(index) != Some(crate::BUILT_IN_MU_CLASS) {
            self.problem(owner, "/attributes/own_attributes", "an instance declares no attributes of its own: its class does, in `own_attributes`, and the instance gives its own value by the attribute's name, such as \"tool_wear\": \"5%\"");
        }
        if self.built_in(index) == Some(crate::BUILT_IN_MU_CLASS) {
            self.problem(
                owner,
                "/class",
                format!("`{}` is an MU class: MUs of it are made by a Source whose `mu_class` names it, and it can't be placed itself", instance.class),
            );
        } else if let Some(built_in) = self.built_in(index) {
            self.attributes(owner, &instance.attributes, built_in);
            if built_in == "Buffer" || built_in == "Station" {
                self.starting_mus_fit(index);
            }
            if built_in == "Station" {
                self.handling_fits(index);
            }
            if built_in == "IndexingTable" {
                self.table_places_fit(index);
            }
            if built_in == "Conveyor" {
                self.path_limits(index);
            }
        }
    }

    /// A Buffer or Station can't start with more MUs than it holds, wherever the two values come
    /// from.
    fn starting_mus_fit(&mut self, index: usize) {
        let model = self.model;
        let Some(resolved) = model.resolve(index) else { return };
        let (Some(starting), Some(Capacity::Limited(capacity))) = (resolved.attributes.starting_mus, resolved.attributes.capacity) else { return };
        // One that was there but couldn't be read has been reported already, and a capacity of 0 too.
        if starting <= capacity || capacity == 0 || self.unreadable_in_chain(index, Attribute::StartingMus) || self.unreadable_in_chain(index, Attribute::Capacity) {
            return;
        }
        let own = &model.instances[index].attributes;
        let at = if own.starting_mus.is_some() {
            "/attributes/starting_mus"
        } else if own.capacity.is_some() {
            "/attributes/capacity"
        } else {
            ""
        };
        self.problem(Owner::Instance(index), at, format!("it starts with {starting} MUs but holds only {capacity}"));
    }

    /// Only a Station of capacity 1 has load and unload times (ADR 0034), wherever the values come
    /// from.
    fn handling_fits(&mut self, index: usize) {
        let model = self.model;
        let Some(resolved) = model.resolve(index) else { return };
        let Some(Capacity::Limited(capacity)) = resolved.attributes.capacity else { return };
        let handles = |time: Option<SimTime>| time.is_some_and(|time| time > SimTime::ZERO);
        if capacity <= 1 || !(handles(resolved.attributes.load_time) || handles(resolved.attributes.unload_time)) {
            return;
        }
        let own = &model.instances[index].attributes;
        let at = if handles(own.load_time) {
            "/attributes/load_time"
        } else if handles(own.unload_time) {
            "/attributes/unload_time"
        } else if own.capacity.is_some() {
            "/attributes/capacity"
        } else {
            ""
        };
        self.problem(Owner::Instance(index), at, format!("only a Station of capacity 1 has a load or unload time, and this one holds {capacity}"));
    }

    /// An Indexing table loads and unloads at places it has, wherever the values come from.
    fn table_places_fit(&mut self, index: usize) {
        let model = self.model;
        let Some(resolved) = model.resolve(index) else { return };
        let places = resolved.attributes.places.as_ref().map_or(0, Vec::len);
        let own = &model.instances[index].attributes;
        for (what, place, own_place) in [("load", resolved.attributes.load_place, own.load_place), ("unload", resolved.attributes.unload_place, own.unload_place)] {
            let Some(place) = place.filter(|&place| usize::from(place) > places) else { continue };
            let at = if own_place.is_some() {
                format!("/attributes/{what}_place")
            } else if own.places.is_some() {
                "/attributes/places".to_owned()
            } else {
                String::new()
            };
            self.problem(Owner::Instance(index), &at, format!("it {what}s at place {place}, but has only {places} places"));
        }
    }

    /// A conveyor's path within its limits, wherever its path, width and limits come from: no bend
    /// tighter than half its width or its `min_radius`, and no climb steeper than its
    /// `max_incline`. A segment whose own values are wrong has been reported already.
    fn path_limits(&mut self, index: usize) {
        let model = self.model;
        let Some(resolved) = model.resolve(index) else { return };
        let attributes = &resolved.attributes;
        let (Some(path), Some(width)) = (attributes.path.as_deref(), attributes.width) else { return };
        let limits = [Attribute::Path, Attribute::Width, Attribute::MinRadius, Attribute::MaxIncline];
        if limits.into_iter().any(|attribute| self.unreadable_in_chain(index, attribute)) {
            return;
        }
        let own = &model.instances[index].attributes;
        for problem in crate::path::limit_problems(path, width, attributes.min_radius, attributes.max_incline.unwrap_or(30.0)) {
            let own_limit = match problem.limit {
                Some("width") => own.width.is_some(),
                Some("min_radius") => own.min_radius.is_some(),
                Some("max_incline") => own.max_incline.is_some(),
                _ => false,
            };
            let pointer = match (own.path.is_some(), own_limit) {
                (true, _) => format!("/attributes/path/{}", problem.index),
                (false, true) => format!("/attributes/{}", problem.limit.unwrap_or_default()),
                (false, false) => String::new(),
            };
            self.problem(Owner::Instance(index), &pointer, problem.message);
        }
    }

    /// Whether the instance or a class in its chain has this attribute but it couldn't be read, so
    /// its value is unknown and anything that depends on it goes unchecked.
    fn unreadable_in_chain(&self, index: usize, attribute: Attribute) -> bool {
        let model = self.model;
        let Some((chain, _)) = model.chain(&model.instances[index].class) else { return false };
        self.unreadable(Owner::Instance(index), attribute)
            || chain.iter().any(|class| {
                // One not in the model is crabsim's own, of an `Order list`.
                let class_index = model.classes.iter().position(|c| std::ptr::eq(c, *class));
                class_index.is_some_and(|index| self.unreadable(Owner::Class(index), attribute))
            })
    }

    // ---------- Values, on classes and instances alike ----------

    fn attributes(&mut self, owner: Owner, attributes: &Attributes, built_in: &str) {
        for attribute in Attribute::ALL {
            if attributes.is_set(attribute) && !attribute.applies_to(built_in) {
                let name = attribute.name();
                self.problem(owner, &format!("/attributes/{name}"), format!("{} {built_in} has no attribute `{name}`", crate::article(built_in)));
            }
        }
        self.mu_values(owner, "/attributes", attributes.length, attributes.width, attributes.booking_point);
        if let Some(values) = &attributes.mu_values {
            self.mu_values(owner, "/attributes/mu_values", values.length, values.width, values.booking_point);
            if let Some(plan) = &values.work_plan {
                self.work_plan(owner, "/attributes/mu_values/work_plan", plan);
            }
        }
        if let Some(plan) = &attributes.work_plan {
            self.work_plan(owner, "/attributes/work_plan", plan);
        }
        if let Some(detour) = &attributes.detour {
            self.destination(owner, "/attributes/detour", detour);
        }
        for (side, names) in attributes.exits.iter().flatten() {
            for (place, name) in names.iter().enumerate() {
                self.destination(owner, &format!("/attributes/exits/{}/{place}", side.name()), name);
            }
        }
        if built_in == "Source"
            && let Some(class) = &attributes.mu_class
        {
            self.mu_class(owner, class);
        }
        if built_in == "Source" {
            self.orders(owner, attributes);
        }
        if let Some(path) = &attributes.path {
            self.path(owner, path);
        }
        if attributes.min_radius.is_some_and(|radius| !(radius > 0.0 && radius.is_finite())) {
            self.problem(owner, "/attributes/min_radius", "a min_radius must be above 0, in metres");
        }
        if attributes.max_incline.is_some_and(|degrees| !(degrees > 0.0 && degrees < 90.0)) {
            self.problem(owner, "/attributes/max_incline", "a max_incline must be above 0 and below 90, in degrees");
        }
        if attributes.speed.is_some_and(|speed| !(speed > 0.0 && speed.is_finite())) {
            self.problem(owner, "/attributes/speed", "a speed must be above 0, in metres per second");
        }
        if attributes.gap.is_some_and(|gap| !(gap >= 0.0 && gap.is_finite())) {
            self.problem(owner, "/attributes/gap", "a gap must be 0 or more, in metres");
        }
        if built_in == "Buffer" && attributes.capacity == Some(Capacity::Limited(0)) {
            self.problem(owner, "/attributes/capacity", "a capacity must be at least 1, or \"unlimited\"");
        }
        if built_in == "Buffer" && attributes.starting_mus.is_some_and(|count| count > MOST_STARTING_MUS) {
            self.problem(owner, "/attributes/starting_mus", "a Buffer can start with at most 1,000,000 MUs");
        }
        if built_in == "Buffer" && attributes.histogram_bar_width == Some(0) {
            self.problem(owner, "/attributes/histogram_bar_width", "a histogram's bars must each cover at least 1 MU: leave it out for automatic");
        }
        if built_in == "Station" && attributes.capacity == Some(Capacity::Limited(0)) {
            self.problem(owner, "/attributes/capacity", "a Station's capacity must be at least 1");
        }
        if built_in == "Station" && attributes.capacity == Some(Capacity::Unlimited) {
            self.problem(owner, "/attributes/capacity", "a Station's capacity is a whole number from 1: only a Buffer can be unlimited");
        }
        if built_in == "Station" && attributes.capacity.is_some_and(|capacity| capacity.limit() > MOST_STATION_CAPACITY) {
            self.problem(owner, "/attributes/capacity", "a Station's capacity can be at most 10,000");
        }
        if let Some(list) = &attributes.failures {
            if list.len() > 255 {
                self.problem(owner, "/attributes/failures", "an object can have at most 255 failure profiles");
            }
            for (index, failures) in list.iter().enumerate() {
                if failures.name.trim().is_empty() {
                    self.problem(owner, &format!("/attributes/failures/{index}/name"), "a failure profile's name can't be empty");
                } else if list[..index].iter().any(|earlier| earlier.name == failures.name) {
                    self.problem(owner, &format!("/attributes/failures/{index}/name"), format!("there is already a failure profile named \"{}\" here", failures.name));
                }
                let stream = |at: usize, failures: &Failures| failures.stream.unwrap_or(at as u64);
                if let Some(earlier) = list[..index].iter().enumerate().find(|(at, earlier)| stream(*at, earlier) == stream(index, failures)) {
                    self.problem(
                        owner,
                        &format!("/attributes/failures/{index}/stream"),
                        format!("\"{}\" already has stream {}: each failure profile of an object needs its own", earlier.1.name, stream(index, failures)),
                    );
                }
                if failures.time_basis == crate::TimeBasis::Processing && matches!(built_in, "Buffer" | "Drain") {
                    self.problem(
                        owner,
                        &format!("/attributes/failures/{index}/time_basis"),
                        format!("a {built_in} is never busy working on MUs, so it has no processing time: use \"simulation\" or \"working\""),
                    );
                }
                self.failures(owner, index, failures);
            }
        }
        if let Some(dimensions) = attributes.dimensions {
            self.dimensions(owner, dimensions);
        }
        if let Some(crate::DistributionStrategy::Weighted(weighted)) = &attributes.distribution
            && !crate::WEIGHABLE.contains(&weighted.by)
        {
            self.problem(owner, "/attributes/distribution/weighted/by", "weigh by process_time, interval, starting_mus or capacity");
        }
        if built_in == "CrossConveyor"
            && let Some(crate::DistributionStrategy::Code(code)) = &attributes.distribution
            && code.asked_on_entry.is_some()
        {
            self.problem(owner, "/attributes/distribution/asked_on_entry", "a cross conveyor's distribution always runs as it lets the MU in, so its moment can't move");
        }
        for (state, note) in attributes.state_notes.iter().flatten() {
            let at = format!("/attributes/state_notes/{}", state.name());
            if !crate::State::of(built_in).contains(state) {
                self.problem(owner, &at, format!("a {built_in} is never {}", state.never()));
            } else if note.trim().is_empty() {
                self.problem(owner, &at, "a note can't be empty: leave the state out instead");
            }
        }
    }

    /// A path's segments each with sound values of its own. Whether they fit the conveyor's width
    /// and limits is checked per instance (`path_limits`).
    fn path(&mut self, owner: Owner, path: &[Segment]) {
        if path.is_empty() {
            self.problem(owner, "/attributes/path", "a path needs at least one segment, such as [{\"straight\": 10}]");
        }
        for problem in crate::path::value_problems(path) {
            self.problem(owner, &format!("/attributes/path/{}/{}{}", problem.index, path[problem.index].kind(), problem.field), problem.message);
        }
    }

    fn failures(&mut self, owner: Owner, index: usize, failures: &Failures) {
        let at = format!("/attributes/failures/{index}");
        let at = at.as_str();
        if let Some(availability) = failures.availability
            && !fits_the_engine(availability)
        {
            self.problem(
                owner,
                &format!("{at}/availability"),
                format!("an availability must be above 0% and below 100%, not {}: leave out `failures` for one that never fails", crate::types::share_written(availability)),
            );
        }
        self.time_distribution(owner, &format!("{at}/repair_time"), &failures.repair_time, "a repair has to take some time");
        match &failures.time_between_failures {
            Some(crate::TimeBetweenFailures::Erlang { k: 0 }) => {
                self.problem(owner, &format!("{at}/time_between_failures/erlang/k"), "`k` must be at least 1");
            }
            Some(crate::TimeBetweenFailures::Given(given)) => {
                let before = self.problems.len();
                self.time_distribution(owner, &format!("{at}/time_between_failures"), given, "a time between failures has to be above 0");
                if self.problems.len() == before && failures.repair_time.mean() > SimTime::ZERO && !fits_the_engine(failures.availability_share()) {
                    self.problem(owner, &format!("{at}/time_between_failures"), "it is too long beside the repair time to tell from never failing: leave out the failure profile for that");
                }
            }
            _ => {}
        }
    }

    /// A repair time or a time between failures: its mean above 0, and its values in order.
    fn time_distribution(&mut self, owner: Owner, at: &str, distribution: &TimeDistribution, too_short: &str) {
        match *distribution {
            TimeDistribution::Constant(time) if time == SimTime::ZERO => {
                self.problem(owner, &format!("{at}/constant"), too_short);
            }
            TimeDistribution::Uniform { min, max } if min > max => {
                self.problem(owner, &format!("{at}/uniform"), "`min` can't be more than `max`");
            }
            TimeDistribution::Uniform { max, .. } if max == SimTime::ZERO => {
                self.problem(owner, &format!("{at}/uniform"), too_short);
            }
            TimeDistribution::Normal { mean, .. } if mean == SimTime::ZERO => {
                self.problem(owner, &format!("{at}/normal/mean"), too_short);
            }
            TimeDistribution::Erlang { mean, .. } if mean == SimTime::ZERO => {
                self.problem(owner, &format!("{at}/erlang/mean"), too_short);
            }
            TimeDistribution::Erlang { k: 0, .. } => {
                self.problem(owner, &format!("{at}/erlang/k"), "`k` must be at least 1");
            }
            TimeDistribution::Exponential(mean) if mean == SimTime::ZERO => {
                self.problem(owner, &format!("{at}/exponential/mean"), too_short);
            }
            _ => {}
        }
    }

    /// An MU's footprint is above 0 each way, and its booking point is on it.
    fn mu_values(&mut self, owner: Owner, at: &str, length: Option<f64>, width: Option<f64>, booking_point: Option<f64>) {
        for (key, value) in [("length", length), ("width", width)] {
            if value.is_some_and(|value| !(value > 0.0 && value.is_finite())) {
                self.problem(owner, &format!("{at}/{key}"), format!("a {key} must be above 0, in metres"));
            }
        }
        if booking_point.is_some_and(|share| !(0.0..=1.0).contains(&share)) {
            self.problem(owner, &format!("{at}/booking_point"), "a booking point is a share of the MU's length, from 0% (its front) to 100% (its rear)");
        }
    }

    /// Each step names a place in the model, and only one that can be a Station has a process
    /// time of its own (ADR 0026).
    ///
    /// Each place is looked up once, however many steps name it: a plan can have 65,535 steps, and
    /// a lookup goes through the model's instances.
    fn work_plan(&mut self, owner: Owner, at: &str, plan: &[crate::WorkStep]) {
        let mut places: HashMap<&str, (Option<String>, bool)> = HashMap::new();
        for (index, step) in plan.iter().enumerate() {
            let (problem, station) = places.entry(&step.at).or_insert_with(|| {
                let station = self.model.destination_built_in(&step.at).is_some_and(|built_in| built_in == "Station" || crate::joins(built_in));
                (self.destination_problem(&step.at), station)
            });
            if let Some(message) = problem {
                let message = message.clone();
                self.problem(owner, &format!("{at}/{index}/at"), message);
            } else if step.process_time.is_some() && !*station {
                self.problem(
                    owner,
                    &format!("{at}/{index}/process_time"),
                    format!("`{}` is no Station, so nothing works on the MU there: leave out the step's process time", step.at),
                );
            }
        }
    }

    /// A destination is an instance, or a class of material-flow objects standing for any of its
    /// instances (ADR 0025). Says so where it names neither.
    fn destination(&mut self, owner: Owner, at: &str, name: &str) {
        if let Some(message) = self.destination_problem(name) {
            self.problem(owner, at, message);
        }
    }

    /// Why `name` is no destination, or nothing when it is one.
    fn destination_problem(&self, name: &str) -> Option<String> {
        // A class of a library this one builds on is checked where a model uses both.
        if self.in_library && self.library_named_by(name).is_some() {
            return None;
        }
        self.model.destination_problem(name)
    }

    /// An MU counts its step and its detour in 16 bits each (ADR 0027), so a model can have at
    /// most 65,535 destinations and 65,535 work plan steps between its kinds of MU.
    fn routing_limits(&mut self) {
        let model = self.model;
        let destinations = model.destination_names().len();
        if destinations > usize::from(crabsim::NO_DESTINATION) {
            self.problems.push(Problem {
                pointer: String::new(),
                name: None,
                message: format!("the model names {destinations} destinations in its work plans and detours, and it can have at most 65,535"),
            });
        }
        // As a run counts them: once for each kind of MU, which a Source's MU class, its own
        // values and its plan make.
        let built_in = model.resolve_class(crate::BUILT_IN_MU_CLASS).map(|mu| (crate::mu_kind(&mu.attributes), mu.attributes.work_plan.unwrap_or_default()));
        let mut kinds: Vec<(crabsim::MuKind, Vec<crate::WorkStep>)> = built_in.into_iter().collect();
        for index in 0..model.instances.len() {
            if let (Some(kind), Some(plan)) = (model.mu_kind_of(index), model.work_plan_of(index))
                && !kinds.iter().any(|(known, known_plan)| *known == kind && *known_plan == plan)
            {
                kinds.push((kind, plan));
            }
        }
        // Every class an order can be of has one of its own.
        for class in model.order_products() {
            let Some(values) = model.resolve_class(class).map(|resolved| resolved.attributes) else { continue };
            let (kind, plan) = (crate::mu_kind(&values), values.work_plan.unwrap_or_default());
            if !kinds.iter().any(|(known, known_plan)| *known == kind && *known_plan == plan) {
                kinds.push((kind, plan));
            }
        }
        let steps: usize = kinds.iter().map(|(_, plan)| plan.len()).sum();
        if steps > usize::from(crabsim::flows::NO_STEP) {
            self.problems.push(Problem {
                pointer: String::new(),
                name: None,
                message: format!("the model's kinds of MU have {steps} work plan steps between them, and they can have at most 65,535"),
            });
        }
    }

    /// A Source's MU class is the built-in MU or a class derived from it.
    fn mu_class(&mut self, owner: Owner, class: &str) {
        let model = self.model;
        if model.is_mu_class(class) || (self.in_library && model.class(class).is_none() && self.library_named_by(class).is_some()) {
            return;
        }
        let message = if crate::BUILT_IN_CLASSES.contains(&class) || model.class(class).is_some() {
            format!("`{class}` is not an MU class: a Source makes MUs of `MU` or a class derived from it")
        } else {
            let guess = crate::suggest::closest(class, model.mu_classes()).map_or(String::new(), |known| format!(" (did you mean `{known}`?)"));
            format!("no MU class is called `{class}`{guess}")
        };
        self.problem(owner, "/attributes/mu_class", message);
    }

    /// A Source's `orders` name an order list, and take the place of its `mu_class` and `limit`.
    fn orders(&mut self, owner: Owner, attributes: &Attributes) {
        let model = self.model;
        if let Some(orders) = &attributes.orders {
            let kind = crate::Type::Object(Some(crate::ORDER_LIST.to_string()));
            if let Some(message) = model.unfit_value(&crate::OwnValue::Text(orders.clone()), &kind) {
                self.problem(owner, "/attributes/orders", message);
            } else if orders.is_empty() {
                self.problem(owner, "/attributes/orders", "`orders` names an order list: leave it out for a Source that makes MUs of its `mu_class`");
            }
            for (given, key, does) in [(attributes.mu_class.is_some(), "mu_class", "which MU classes it makes"), (attributes.limit.is_some(), "limit", "how many MUs it makes")] {
                if given {
                    self.problem(owner, &format!("/attributes/{key}"), format!("its `orders` say {does}: leave out `{key}`, or `orders`"));
                }
            }
        } else if attributes.limit.is_some() && attributes.mu_class.is_none() {
            let resolved = match owner {
                Owner::Class(index) => model.resolve_class(&model.classes[index].name),
                Owner::Instance(index) => model.resolve(index),
                Owner::Connection(_) => None,
            };
            if let Some(orders) = resolved.and_then(|resolved| resolved.attributes.orders) {
                self.problem(owner, "/attributes/limit", format!("it works off the order list `{orders}`, which its class gives it and says how many MUs it makes: leave out `limit`, or give it a `mu_class` to make instead"));
            }
        }
    }

    fn dimensions(&mut self, owner: Owner, dimensions: Dimensions) {
        for (field, value) in [("length", dimensions.length), ("width", dimensions.width), ("height", dimensions.height)] {
            if !(value > 0.0 && value.is_finite()) {
                self.problem(owner, &format!("/attributes/dimensions/{field}"), format!("`{field}` must be above 0"));
            }
        }
    }

    // ---------- Connections ----------

    fn connections(&mut self) {
        let model = self.model;
        let mut seen: HashMap<(&str, &str), usize> = HashMap::new();
        for (index, connection) in model.connections.iter().enumerate() {
            if self.broken.connections.contains(&index) {
                continue;
            }
            let owner = Owner::Connection(index);
            let mut ends = [None, None];
            for (end, field, name) in [(0, "from", &connection.from), (1, "to", &connection.to)] {
                match self.by_name.get(name.as_str()) {
                    Some(&found) => ends[end] = Some(found),
                    None => {
                        let guess = crate::suggest::did_you_mean(name, model.instances.iter().map(|instance| instance.name.as_str()));
                        self.problem(owner, &format!("/{field}"), format!("no instance is called `{name}`{guess}"));
                    }
                }
            }
            if let [Some(from), Some(to)] = ends {
                if from == to {
                    self.problem(owner, "/to", "an object can't be its own successor");
                } else if self.built_in(to) == Some("Source") {
                    self.problem(owner, "/to", format!("`{}` is a Source, which creates MUs and can't take any in", connection.to));
                } else if self.built_in(from) == Some("Drain") {
                    self.problem(owner, "/from", format!("`{}` is a Drain, which takes MUs out of the model, so no connection can leave it", connection.from));
                }
                for (end, field, name) in [(from, "from", &connection.from), (to, "to", &connection.to)] {
                    if self.built_in(end).is_some_and(crate::is_table) {
                        self.problem(owner, &format!("/{field}"), format!("`{name}` is a table, which no MU goes to, so it has no connections: a line reads it, such as `Cycle times[this, mu.class]`"));
                    }
                }
            }
            match seen.get(&(connection.from.as_str(), connection.to.as_str())) {
                Some(&first) => self.problem(owner, "", format!("connection {first} already connects `{}` to `{}`", connection.from, connection.to)),
                None => {
                    seen.insert((&connection.from, &connection.to), index);
                }
            }
        }
    }

    /// A connection names a side of each end that is a cross conveyor, and only of those, and a
    /// cross conveyor's side has one connection, in or out (spec issue 148).
    fn sides(&mut self) {
        let model = self.model;
        // By cross conveyor and side, the first connection there.
        let mut taken: HashMap<(usize, crate::Side), usize> = HashMap::new();
        for (index, connection) in model.connections.iter().enumerate() {
            if self.broken.connections.contains(&index) {
                continue;
            }
            let owner = Owner::Connection(index);
            for (field, name, side, way) in [("from_side", &connection.from, connection.from_side, "leaves"), ("to_side", &connection.to, connection.to_side, "comes in")] {
                let Some(&end) = self.by_name.get(name.as_str()) else { continue };
                let cross = self.built_in(end) == Some("CrossConveyor");
                match (cross, side) {
                    (true, None) => self.problem(
                        owner,
                        "",
                        format!("`{name}` is a cross conveyor: say which side the connection {way} by with `{field}`, \"front\", \"back\", \"left\" or \"right\""),
                    ),
                    (false, Some(_)) => self.problem(owner, &format!("/{field}"), format!("`{name}` isn't a cross conveyor, so the connection names no side of it")),
                    (true, Some(side)) => match taken.get(&(end, side)) {
                        Some(&first) => self.problem(
                            owner,
                            &format!("/{field}"),
                            format!("the {} side of `{name}` has connection {first} already: a side has one connection, in or out", side.name()),
                        ),
                        None => {
                            taken.insert((end, side), index);
                        }
                    },
                    (false, None) => {}
                }
            }
        }
    }

    /// Each object's exits, or entrances, run 1 to n with no gaps or repeats, n being how many
    /// connections leave it, or lead into it.
    fn places(&mut self, place: Place) {
        let model = self.model;
        let broken = match place {
            Place::Exit => &self.broken.exits,
            Place::Entrance => &self.broken.entrances,
        };
        let mut by_object: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, connection) in model.connections.iter().enumerate() {
            if self.broken.connections.contains(&index) {
                continue;
            }
            let object = if place == Place::Exit { &connection.from } else { &connection.to };
            by_object.entry(object).or_default().push(index);
        }
        let mut problems = Vec::new();
        for (object, connections) in by_object {
            let count = connections.len() as u64;
            let mut taken: HashMap<u64, usize> = HashMap::new();
            for index in connections {
                if broken.contains(&index) {
                    continue;
                }
                let connection = &model.connections[index];
                let (number, field, way) = match place {
                    Place::Exit => (connection.exit, "exit", "out of"),
                    Place::Entrance => (connection.entrance, "entrance", "into"),
                };
                if number > count {
                    let (plural, verb) = if count == 1 { ("", "leads") } else { ("s", "lead") };
                    let range = if count == 1 { "1".to_string() } else { format!("1 to {count}") };
                    problems.push((
                        index,
                        format!("/{field}"),
                        format!("{count} connection{plural} {verb} {way} `{object}`, so its {field}s are numbered {range}, not {number}"),
                    ));
                } else if let Some(&first) = taken.get(&number) {
                    problems.push((index, format!("/{field}"), format!("connection {first} {way} `{object}` already has {field} {number}")));
                } else {
                    taken.insert(number, index);
                }
            }
        }
        for (index, at, message) in problems {
            self.problem(Owner::Connection(index), &at, message);
        }
    }

    /// A Source with an interval of 0 creates the next MU as soon as one leaves. If it can reach a
    /// Drain or an unlimited Buffer through objects that take no time, nothing ever fills, so it
    /// would create MUs forever without time passing. A Station takes no time with a process time
    /// of 0, and a Buffer with a capacity when its dwelling time is 0.
    fn endless_sources(&mut self) {
        let model = self.model;
        for index in 0..model.instances.len() {
            if self.built_in(index) != Some("Source") {
                continue;
            }
            let Some(resolved) = model.resolve(index) else { continue };
            // Orders end, unless they are repeated.
            let ends = resolved.attributes.limit.is_some() || resolved.attributes.orders.is_some() && resolved.attributes.repeat_orders != Some(true);
            if resolved.attributes.interval != Some(SimTime::ZERO) || ends || self.unreadable_in_chain(index, Attribute::Interval) {
                continue;
            }
            if let Some(path) = self.zero_time_path_to_a_drain(index) {
                let through = if path.len() > 1 {
                    let between: Vec<&str> = path[..path.len() - 1].iter().map(|&i| model.instances[i].name.as_str()).collect();
                    format!(" through zero-time objects ({})", between.join(", "))
                } else {
                    String::new()
                };
                let end = *path.last().expect("a path ends at a Drain or an unlimited Buffer");
                let name = &model.instances[end].name;
                let reaches = if self.built_in(end) == Some("Drain") { format!("Drain `{name}`") } else { format!("`{name}`, a Buffer with no limit,") };
                let at = if model.instances[index].attributes.interval.is_some() { "/attributes/interval" } else { "" };
                self.problem(
                    Owner::Instance(index),
                    at,
                    format!(
                        "with an interval of 0 this Source reaches {reaches}{through}, so nothing ever blocks it \
                         and it would create MUs forever without time passing"
                    ),
                );
            }
        }
    }

    /// The objects from a Source's successor to a Drain or an unlimited Buffer, if every one
    /// before it takes no time.
    fn zero_time_path_to_a_drain(&self, source: usize) -> Option<Vec<usize>> {
        let mut came_from: HashMap<usize, usize> = HashMap::new();
        let mut queue = VecDeque::from([source]);
        while let Some(at) = queue.pop_front() {
            for successor in self.model.successors(&self.model.instances[at].name) {
                let Some(&next) = self.by_name.get(successor) else { continue };
                if next == source || came_from.contains_key(&next) {
                    continue;
                }
                let resolved = self.model.resolve(next);
                let unlimited = self.built_in(next) == Some("Buffer") && resolved.as_ref().is_some_and(|resolved| resolved.attributes.capacity == Some(Capacity::Unlimited));
                let passes = match self.built_in(next) {
                    Some("Drain" | "Buffer") if unlimited || self.built_in(next) == Some("Drain") => {
                        came_from.insert(next, at);
                        let mut path = vec![next];
                        while let Some(&before) = came_from.get(path.last().expect("not empty")) {
                            if before == source {
                                break;
                            }
                            path.push(before);
                        }
                        path.reverse();
                        return Some(path);
                    }
                    Some("Station" | "DisassemblyStation") => resolved.is_some_and(|resolved| resolved.attributes.process_time == Some(SimTime::ZERO)),
                    Some("Buffer") => resolved.is_some_and(|resolved| resolved.attributes.dwelling_time == Some(SimTime::ZERO)),
                    _ => false,
                };
                if passes {
                    came_from.insert(next, at);
                    queue.push_back(next);
                }
            }
        }
        None
    }
}

impl Model {
    /// Why `name` is no destination, or nothing when it is one.
    pub(crate) fn destination_problem(&self, name: &str) -> Option<String> {
        if self.destination_members(name).is_some() {
            return None;
        }
        let table = self.is_table_class(name) || self.instances.iter().any(|instance| instance.name == name && self.is_table_class(&instance.class));
        Some(if table {
            format!("`{name}` is a table, not a place MUs go to: a destination is an instance, or a class of Sources, Stations, Buffers, Drains or Conveyors")
        } else if self.is_mu_class(name) {
            format!("`{name}` is an MU class, not a place: a destination is an instance, or a class of Sources, Stations, Buffers, Drains or Conveyors")
        } else {
            let known = self.instances.iter().map(|instance| instance.name.as_str()).chain(self.classes.iter().map(|class| class.name.as_str()));
            let guess = crate::suggest::closest(name, known).map_or(String::new(), |known| format!(" (did you mean `{known}`?)"));
            format!("nothing is called `{name}`{guess}: a destination is an instance or a class")
        })
    }
}

/// Whether an availability is above 0 and below 1 in the engine's single precision too, which a
/// failure profile takes: 99.999999% rounds to 1 there.
fn fits_the_engine(availability: f64) -> bool {
    let availability = availability as f32;
    availability > 0.0 && availability < 1.0
}
