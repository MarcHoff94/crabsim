//! What a view can draw of a model with problems (ADR 0041): agents change a model in small steps
//! that may leave problems, and the window goes on showing it. A sketch holds an object for every
//! instance, whatever is wrong with it, and is never run.

use crate::{Attributes, Capacity, Model, Resolved, Side, BUILT_IN_CLASSES, BUILT_IN_MU_CLASS};
use crabsim::random_numbers::Distribution;
use crabsim::{Dimensions, FailureProfile, Indexing, ModelDescription, Position, SimTime};
use std::collections::{HashMap, HashSet};

/// The most a sketch takes of a capacity or of starting MUs, those a sound model can have.
const MOST: u64 = 1_000_000;

/// A model as a view can draw it, whatever its problems. See [`Model::sketch`].
#[derive(Clone)]
pub struct Sketch {
    /// One object per instance, its id the instance's place in the file, as in a run's
    /// description. For views only: values a run would refuse are left at their defaults, and
    /// what only a run needs, such as failures, rules and code, isn't there. Its connections are
    /// those of `connections` it can hold.
    pub description: ModelDescription,
    /// The instances whose kind of object can't be worked out, drawn as a Station of the default
    /// size, by id.
    pub placeholders: Vec<Placeholder>,
    /// Every connection whose two ends exist, in the order each object offers MUs on, objects in
    /// file order.
    pub connections: Vec<SketchedConnection>,
}

/// An instance drawn as a placeholder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    pub id: u32,
    pub why: NoKind,
}

/// Why the kind of object a class makes can't be worked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoKind {
    /// The instance names no class, or not as text.
    NoClass,
    /// The class of this name doesn't exist: the one the instance names, or one it derives from.
    Missing(String),
    /// The class of this name derives from itself through its parents.
    Circle(String),
    /// The class of this name is an MU class, which is never placed.
    MuClass(String),
}

/// A connection of a sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SketchedConnection {
    /// Its place in the file's list, as in a problem's `/connections/<place>`.
    pub place: usize,
    pub from: u32,
    pub to: u32,
    /// The side the file gives for an end that is a cross conveyor. `None` for any other end, and
    /// where the file lacks it, which is a problem.
    pub from_side: Option<Side>,
    pub to_side: Option<Side>,
}

impl Model {
    /// The model as a view can draw it, whatever its problems, as `load_what_can_be_read` gives it:
    /// an object for every instance, of its built-in kind with its place, size, path and
    /// weighted distribution where they can be worked out, a placeholder where its class can't be,
    /// and every connection whose two ends exist. Never panics. For a model without problems
    /// it draws the same as `to_description`. Of several instances with one name, connections are
    /// drawn at the first.
    pub fn sketch(&self) -> Sketch {
        let mut description = ModelDescription::new();
        let mut placeholders = Vec::new();
        let mut kinds: Vec<Option<&'static str>> = Vec::with_capacity(self.instances.len());
        let mut distributions = Vec::new();
        for (index, instance) in self.instances.iter().enumerate() {
            let resolved = self.resolve(index).filter(|resolved| resolved.built_in != BUILT_IN_MU_CLASS);
            let id = match &resolved {
                Some(resolved) => add(&mut description, resolved),
                None => {
                    placeholders.push(Placeholder { id: index as u32, why: self.no_kind(&instance.class).unwrap_or(NoKind::NoClass) });
                    description.add_station(SimTime::ZERO, never_fails())
                }
            };
            kinds.push(resolved.as_ref().map(|resolved| resolved.built_in));
            // One without a name is left for a view to call by its kind and id.
            if !instance.name.is_empty() {
                description.set_name(id, instance.name.clone());
            }
            description.set_stream(id, instance.stream.unwrap_or(index as u64));
            if let Some(position) = instance.position {
                let (dx, dy) = resolved.as_ref().map_or((0.0, 0.0), crate::start_to_centre);
                let drawn = Position { x: position.x + dx, y: position.y + dy, z: position.z };
                description.set_position(id, if drawn.x.is_finite() && drawn.y.is_finite() { drawn } else { position });
            }
            if let Some(size) = resolved.as_ref().and_then(size) {
                description.set_dimensions(id, size);
            }
            distributions.extend(resolved.and_then(|resolved| resolved.attributes.distribution).map(|distribution| (id, distribution)));
        }
        let mut ids: HashMap<&str, u32> = HashMap::with_capacity(self.instances.len());
        for (index, instance) in self.instances.iter().enumerate().filter(|(_, instance)| !instance.name.is_empty()) {
            ids.entry(&instance.name).or_insert(index as u32);
        }
        for (id, distribution) in distributions {
            description.set_distribution(id, crate::build::distribution_rule(&distribution, &ids));
        }
        let connections = self.sketch_connections(&ids, &kinds);
        connect(&mut description, &connections, &kinds);
        Sketch { description, placeholders, connections }
    }

    /// Why the kind of object `class` makes can't be worked out, `None` if it can.
    pub fn no_kind(&self, class: &str) -> Option<NoKind> {
        let mut seen = HashSet::new();
        let mut at = class;
        while !BUILT_IN_CLASSES.contains(&at) {
            if at.is_empty() {
                return Some(NoKind::NoClass);
            }
            if !seen.insert(at) {
                return Some(NoKind::Circle(at.to_owned()));
            }
            match self.class(at) {
                Some(found) => at = &found.parent,
                None => return Some(NoKind::Missing(at.to_owned())),
            }
        }
        (at == BUILT_IN_MU_CLASS).then(|| NoKind::MuClass(class.to_owned()))
    }

    fn sketch_connections(&self, ids: &HashMap<&str, u32>, kinds: &[Option<&str>]) -> Vec<SketchedConnection> {
        let side_at = |id: u32, side: Option<Side>| side.filter(|_| kinds[id as usize] == Some("CrossConveyor"));
        let mut connections: Vec<SketchedConnection> = self
            .connections
            .iter()
            .enumerate()
            .filter_map(|(place, connection)| {
                let (from, to) = (*ids.get(connection.from.as_str())?, *ids.get(connection.to.as_str())?);
                Some(SketchedConnection { place, from, to, from_side: side_at(from, connection.from_side), to_side: side_at(to, connection.to_side) })
            })
            .collect();
        connections.sort_by_key(|connection| (connection.from, self.connections[connection.place].exit));
        connections
    }
}

/// Connects what the engine's description can hold: it panics at a connection a run can't have.
fn connect(description: &mut ModelDescription, connections: &[SketchedConnection], kinds: &[Option<&str>]) {
    let mut joined: HashSet<(u32, u32)> = HashSet::new();
    let mut taken: HashSet<(u32, Side)> = HashSet::new();
    for &SketchedConnection { from, to, from_side, to_side, .. } in connections {
        let kind = |id: u32| kinds[id as usize];
        // A side is given for a cross conveyor and only then, and has one connection.
        let sided = |id: u32, side: Option<Side>| match side {
            Some(side) => !taken.contains(&(id, side)),
            None => kind(id) != Some("CrossConveyor"),
        };
        let table = |id: u32| kind(id).is_some_and(crate::is_table);
        let fits = from != to && !table(from) && !table(to) && kind(from) != Some("Drain") && kind(to) != Some("Source") && sided(from, from_side) && sided(to, to_side);
        if fits && joined.insert((from, to)) {
            taken.extend(from_side.map(|side| (from, side)));
            taken.extend(to_side.map(|side| (to, side)));
            description.connect_at(from, from_side, to, to_side);
        }
    }
}

fn never_fails() -> FailureProfile {
    FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0)
}

/// Adds an object of this kind, with the values a view draws it or ranks successors by.
fn add(description: &mut ModelDescription, resolved: &Resolved) -> u32 {
    let attributes = &resolved.attributes;
    let starting = |most: u64| (1..=attributes.starting_mus.unwrap_or(0).min(most).min(MOST) as u32).collect::<Vec<u32>>();
    let measure = |value: Option<f64>, default: f64| value.filter(|&value| sound(value)).unwrap_or(default);
    match resolved.built_in {
        "Source" => description.add_source(attributes.interval.unwrap_or(SimTime::ZERO)),
        "Station" => {
            let station = description.add_station(attributes.process_time.unwrap_or(SimTime::ZERO), never_fails());
            let capacity = attributes.capacity.map_or(1, Capacity::limit).clamp(1, MOST);
            if capacity > 1 {
                description.set_station_capacity(station, capacity, attributes.start.unwrap_or_default());
            }
            description.set_starting_mus(station, &starting(capacity));
            station
        }
        "Buffer" => {
            let capacity = attributes.capacity.unwrap_or(Capacity::Unlimited);
            let buffer = description.add_buffer(capacity);
            description.set_starting_mus(buffer, &starting(capacity.limit()));
            buffer
        }
        "Drain" => description.add_drain(),
        "Table" | "List" => description.add_table(crate::tables::no_rows("")).0,
        "IndexingTable" => description.add_indexing_table(indexing(attributes), never_fails()),
        "Conveyor" => description.add_conveyor(measure(attributes.path.as_deref().map(crate::path_length), 5.0), measure(attributes.width, 0.6), measure(attributes.speed, 0.5)),
        "CrossConveyor" => description.add_cross_conveyor(measure(attributes.length, 0.6), measure(attributes.width, 0.6), measure(attributes.speed, 0.5)),
        // An Assembly or Disassembly station.
        _ => description.add_station(attributes.process_time.unwrap_or(SimTime::ZERO), never_fails()),
    }
}

/// An Indexing table's places, loading and unloading at places it has.
fn indexing(attributes: &Attributes) -> Indexing {
    let places = attributes.places.as_deref().filter(|places| !places.is_empty()).unwrap_or(&crate::DEFAULT_PLACES);
    let last = places.len() as u16;
    let place = |place: Option<u16>, default: u16| place.unwrap_or(default).clamp(1, last) - 1;
    Indexing::new(
        places.iter().map(|place| place.process_time).collect(),
        place(attributes.load_place, 1),
        place(attributes.unload_place, last),
        attributes.index_time.unwrap_or(SimTime::from_secs(2)),
    )
}

/// The size a view draws an object at, a conveyor's its path's bounds, unturned, as building the
/// model gives it. `None` where a value of it isn't sound, for its kind's own.
fn size(resolved: &Resolved) -> Option<Dimensions> {
    let mut size = resolved.attributes.dimensions?;
    if let Some(bounds) = crate::conveyor_bounds(resolved, Position { x: 0.0, y: 0.0, z: 0.0 }) {
        (size.length, size.width, size.rotation_degrees) = (bounds.max_x - bounds.min_x, bounds.max_y - bounds.min_y, 0.0);
    }
    let whole = [size.length, size.width, size.height].into_iter().all(sound) && size.rotation_degrees.is_finite();
    whole.then_some(size)
}

fn sound(metres: f64) -> bool {
    metres.is_finite() && metres > 0.0
}
