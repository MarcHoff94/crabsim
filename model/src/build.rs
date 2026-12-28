//! Building a valid model into the engine's `ModelDescription`, with every instance's values
//! worked out from its chain of classes, so a run never sees classes or files.

use crate::tables::{Building, TableSpot};
use crate::{Attribute, Failures, Model, Origin, TimeDistribution};
use crabsim::distribution::{DistributionRule, WeighBy, WeightedRule};
use crabsim::random_numbers::Distribution;
use crabsim::attributes::SourceValue;
use crabsim::{Assembly, Disassembly, PartCount, PartEntry, Select, UnloadEntry, UnloadSelect};
use crabsim::{DestinationId, FailureProfile, ModelDescription, MuKindId, PlanStep, SimTime, TimeBetweenFailures};
use std::collections::HashMap;

pub(crate) fn build(model: &Model) -> ModelDescription {
    build_naming_mu_kinds(model).0
}

/// The description, and the MU class each MU kind stands for, by its id, for code to read.
pub(crate) fn build_naming_mu_kinds(model: &Model) -> (ModelDescription, Vec<String>) {
    let (description, ids) = build_with_ids(model);
    (description, ids.mu_classes)
}

/// What building a model gave its names as ids, for what a run is told about it afterwards, such
/// as the watches of its expectations (ADR 0030).
pub(crate) struct Ids {
    /// The MU class each MU kind stands for, by its id.
    pub mu_classes: Vec<String>,
    /// The MU kinds each MU class stands for: its own and those of every MU class derived from it.
    pub kinds: HashMap<String, Vec<crabsim::MuKindId>>,
    /// Every name given as a destination, with its id. Names standing for the same objects share
    /// one.
    pub destinations: HashMap<String, DestinationId>,
    /// The names given as destinations, in the order first given.
    order: Vec<String>,
    /// The classes tables' cells name, by their ids.
    pub classes: Vec<String>,
}

impl Ids {
    /// A name for each destination, by id: the first given that has it.
    pub fn destination_names(&self) -> Vec<String> {
        let mut names = vec![String::new(); self.destinations.values().map(|&id| usize::from(id) + 1).max().unwrap_or(0)];
        let mut given: Vec<(&String, DestinationId)> = self.destinations.iter().map(|(name, &id)| (name, id)).collect();
        given.sort_by_key(|(name, id)| (*id, self.order.iter().position(|known| known == *name)));
        for (name, id) in given {
            if names[usize::from(id)].is_empty() {
                names[usize::from(id)] = name.clone();
            }
        }
        names
    }
}

/// The ids building the model gives its names.
pub(crate) fn ids(model: &Model) -> Ids {
    build_with_ids(model).1
}

pub(crate) fn build_with_ids(model: &Model) -> (ModelDescription, Ids) {
    let mut mu_classes = vec![crate::BUILT_IN_MU_CLASS.to_string()];
    let mut description = ModelDescription::new();
    // The model's own values for the built-in MU are those of starting MUs and default Sources.
    let built_in_mu = model.resolve_class(crate::BUILT_IN_MU_CLASS).expect("the built-in MU class always resolves");
    description.set_built_in_mu_kind(crate::mu_kind(&built_in_mu.attributes));
    let mut tables: HashMap<TableSpot, crabsim::TableId> = HashMap::new();
    // Starting MUs are numbered in file order, from 1. The run hands out later ids above them.
    let mut next_mu = 1;
    for (index, instance) in model.instances.iter().enumerate() {
        let resolved = model.resolve(index).expect("checked: every instance's chain of classes is sound");
        let attributes = &resolved.attributes;
        let id = match resolved.built_in {
            // Its MU kind comes once every instance is there, since a work plan names them.
            "Source" => description.add_source(attributes.interval.unwrap_or(SimTime::ZERO)),
            "Station" => {
                let process_time = attributes.process_time.unwrap_or(SimTime::ZERO);
                let failures = failure_profile(attributes.failures.as_deref().and_then(<[_]>::first));
                let starting = attributes.starting_mus.unwrap_or(0) as u32;
                let capacity = attributes.capacity.map_or(1, crabsim::Capacity::limit);
                let (load, unload) = (attributes.load_time.unwrap_or(SimTime::ZERO), attributes.unload_time.unwrap_or(SimTime::ZERO));
                if starting == 1 && capacity == 1 {
                    next_mu += 1;
                    let station = description.add_station_holding(process_time, failures, next_mu - 1);
                    description.set_handling_times(station, load, unload);
                    station
                } else if capacity == 1 {
                    let station = description.add_station(process_time, failures);
                    description.set_handling_times(station, load, unload);
                    station
                } else {
                    let station = description.add_station(process_time, failures);
                    if capacity > 1 {
                        description.set_station_capacity(station, capacity, attributes.start.unwrap_or_default());
                        description.set_starting_mus(station, &(next_mu..next_mu + starting).collect::<Vec<u32>>());
                        next_mu += starting;
                    }
                    station
                }
            }
            "Buffer" => {
                let buffer = description.add_buffer(attributes.capacity.unwrap_or(crabsim::Capacity::Unlimited));
                description.set_dwelling_time(buffer, attributes.dwelling_time.unwrap_or(SimTime::ZERO));
                description.set_exit_strategy(buffer, attributes.exit_strategy.unwrap_or_default());
                description.set_histogram_bar_width(buffer, attributes.histogram_bar_width);
                description.set_stop_freezes_dwelling(buffer, attributes.stop_freezes_dwelling.unwrap_or(false));
                let starting = attributes.starting_mus.unwrap_or(0) as u32;
                description.set_starting_mus(buffer, &(next_mu..next_mu + starting).collect::<Vec<u32>>());
                next_mu += starting;
                buffer
            }
            // Its entries come once every Source's MU kinds are known.
            "AssemblyStation" | "DisassemblyStation" => {
                let station = description.add_station(attributes.process_time.unwrap_or(SimTime::ZERO), failure_profile(attributes.failures.as_deref().and_then(<[_]>::first)));
                description.set_handling_times(station, attributes.load_time.unwrap_or(SimTime::ZERO), attributes.unload_time.unwrap_or(SimTime::ZERO));
                station
            }
            "Drain" => description.add_drain(),
            "IndexingTable" => {
                let places = attributes.places.as_deref().unwrap_or(&crate::DEFAULT_PLACES);
                let last = places.len() as u16;
                // Checked: both places are on the table.
                let load = attributes.load_place.unwrap_or(1).clamp(1, last) - 1;
                let unload = attributes.unload_place.unwrap_or(last).clamp(1, last) - 1;
                let indexing = crabsim::Indexing::new(places.iter().map(|place| place.process_time).collect(), load, unload, attributes.index_time.unwrap_or(SimTime::from_secs(2)));
                description.add_indexing_table(indexing, failure_profile(attributes.failures.as_deref().and_then(<[_]>::first)))
            }
            "CrossConveyor" => {
                let cross = description.add_cross_conveyor(attributes.length.unwrap_or(0.6), attributes.width.unwrap_or(0.6), attributes.speed.unwrap_or(0.5));
                description.set_switch_time(cross, attributes.switch_time.unwrap_or(SimTime::from_secs(2)));
                description.set_release_time(cross, attributes.release_time.unwrap_or(SimTime::ZERO));
                description.set_turns(cross, attributes.turns.as_deref().unwrap_or_default(), attributes.turn_time.unwrap_or(SimTime::from_secs(2)));
                cross
            }
            "Conveyor" => {
                let path = attributes.path.as_deref().unwrap_or(&crate::DEFAULT_PATH);
                let conveyor = description.add_conveyor(crate::path_length(path), attributes.width.unwrap_or(0.6), attributes.speed.unwrap_or(0.5));
                description.set_conveyor_gap(conveyor, attributes.gap.unwrap_or(0.0));
                description.set_conveyor_accumulating(conveyor, attributes.accumulating.unwrap_or(true));
                conveyor
            }
            // Its columns and rows come once every MU kind is known.
            "Table" | "List" => {
                let (object, table) = description.add_table(crate::tables::no_rows(&instance.name));
                tables.insert(TableSpot::Object(index), table);
                object
            }
            other => unreachable!("checked: `{other}` is a built-in class"),
        };
        // A Station gets a placeholder profile when it is added, which this list replaces.
        if let Some(list) = attributes.failures.as_ref().filter(|list| !list.is_empty()) {
            description.set_failure_profiles(id, list.iter().map(|failures| failure_profile(Some(failures))).collect());
        }
        description.set_name(id, instance.name.clone());
        description.set_stream(id, instance.stream.unwrap_or(index as u64));
        if let Some(position) = instance.position {
            description.set_position(id, model.drawn_position(index, position));
        }
        // A built-in default size is what the description gives an object without one anyway. A
        // view draws a conveyor along its path (`Model::drawing`), so its size there is its path's
        // bounds, unturned, for what needs a centre and a footprint, such as laying out.
        if let Some(mut dimensions) = attributes.dimensions.filter(|_| resolved.origin(Attribute::Dimensions) != &Origin::BuiltIn || resolved.built_in == "Conveyor") {
            if let Some(bounds) = crate::conveyor_bounds(&resolved, crabsim::Position { x: 0.0, y: 0.0, z: 0.0 }) {
                (dimensions.length, dimensions.width, dimensions.rotation_degrees) = (bounds.max_x - bounds.min_x, bounds.max_y - bounds.min_y, 0.0);
            }
            description.set_dimensions(id, dimensions);
        }
    }
    let ids: HashMap<&str, u32> = model.instances.iter().enumerate().map(|(id, instance)| (instance.name.as_str(), id as u32)).collect();
    // Every name a work plan or a detour gives, as the instances it stands for (ADR 0025). Ids
    // follow file order, so an instance's id is its index.
    let mut destinations: HashMap<&str, DestinationId> = HashMap::new();
    for name in model.destination_names() {
        let members: Vec<u32> = model.destination_members(name).expect("checked: a destination is an instance or a class").into_iter().map(|index| index as u32).collect();
        destinations.insert(name, description.add_destination(&members));
    }
    let plan = |steps: &[crate::WorkStep]| -> Vec<PlanStep> { steps.iter().map(|step| PlanStep { at: destinations[step.at.as_str()], process_time: step.process_time }).collect() };
    if let Some(steps) = built_in_mu.attributes.work_plan.as_deref() {
        description.set_built_in_work_plan(plan(steps));
    }
    // A kind of its class for MUs made so. An MU class alike another in every value still has MUs of
    // its own, which rules and expectations tell apart by their class: a kind of its own, or one of
    // its class's alike.
    let mut kind_of = |description: &mut ModelDescription, class: String, kind: crabsim::MuKind, steps: &[crate::WorkStep]| -> MuKindId {
        let found = description.add_mu_kind_with_plan(kind, plan(steps));
        let id = match mu_classes.get(found as usize) {
            Some(named) if !named.is_empty() && *named != class => {
                let alike = |known: usize| mu_classes[known] == class && description.mu_kinds()[known] == kind && description.plan(known as MuKindId) == plan(steps).as_slice();
                match (0..mu_classes.len()).find(|&known| alike(known)) {
                    Some(known) => known as MuKindId,
                    None => description.add_separate_mu_kind(kind, plan(steps)),
                }
            }
            _ => found,
        };
        if mu_classes.len() <= id as usize {
            mu_classes.resize(id as usize + 1, String::new());
        }
        if mu_classes[id as usize].is_empty() {
            mu_classes[id as usize] = class;
        }
        id
    };
    // Every class an order can be of, before the Sources' own, since a run makes an order's MUs of the
    // first kind its class has.
    for class in model.order_products() {
        let values = model.resolve_class(class).expect("checked: an MU class's chain is sound").attributes;
        kind_of(&mut description, class.to_string(), crate::mu_kind(&values), values.work_plan.as_deref().unwrap_or_default());
    }
    for (index, _) in model.instances.iter().enumerate() {
        let resolved = model.resolve(index).expect("checked: every instance's chain of classes is sound");
        let id = index as u32;
        match resolved.built_in {
            // It works off its orders, which come once the tables have.
            "Source" if resolved.attributes.orders.is_some() => {}
            "Source" => {
                let kind = model.mu_kind_of(index).expect("checked: a Source's MU class is an MU class");
                let steps = model.work_plan_of(index).expect("checked: a Source's MU class is an MU class");
                let class = resolved.attributes.mu_class.clone().unwrap_or_else(|| crate::BUILT_IN_MU_CLASS.to_string());
                let kind = kind_of(&mut description, class, kind, &steps);
                description.set_mu_kind(id, kind);
                description.set_source_limit(id, resolved.attributes.limit.map(|limit| u32::try_from(limit).unwrap_or(u32::MAX)));
            }
            "Station" | "IndexingTable" => {
                if let Some(detour) = &resolved.attributes.detour {
                    description.set_detour(id, destinations[detour.as_str()]);
                }
            }
            "CrossConveyor" => {
                for (side, names) in resolved.attributes.exits.iter().flatten() {
                    let listed: Vec<DestinationId> = names.iter().map(|name| destinations[name.as_str()]).collect();
                    description.set_exit_destinations(id, *side, &listed);
                }
            }
            _ => {}
        }
        // Its distribution strategy, its Drains by id. A name that isn't an instance is left out,
        // and the engine ignores ids that aren't Drains.
        if let Some(strategy) = &resolved.attributes.distribution {
            let rule = distribution_rule(strategy, &ids);
            if rule != DistributionRule::RoundRobin {
                description.set_distribution(id, rule);
            }
        }
    }
    // Each object offers MUs to its successors in the order of its exits, a cross conveyor's at
    // their sides.
    for (from, instance) in model.instances.iter().enumerate() {
        for connection in model.connections_out(&instance.name) {
            description.connect_at(from as u32, connection.from_side, ids[connection.to.as_str()], connection.to_side);
        }
    }
    // Rules (ADR 0030), once every Source's MU kinds are known: a class stands for its own kinds
    // and those of every MU class derived from it.
    let mut kinds: HashMap<String, Vec<crabsim::MuKindId>> = HashMap::new();
    for (kind, class) in mu_classes.iter().enumerate().filter(|(_, class)| !class.is_empty()) {
        let mut names = vec![class.clone()];
        if let Some((chain, built_in)) = model.chain(class) {
            names.extend(chain.iter().map(|link| link.name.clone()));
            names.push(built_in.to_string());
        }
        names.dedup();
        for name in names {
            kinds.entry(name).or_default().push(kind as crabsim::MuKindId);
        }
    }
    let facts = crate::lookup::Facts::new(model);
    let table = facts.attributes();
    // Tables (ADR 0044), before the attributes holding one and the lines reading them.
    let classes = if model.has_tables() {
        let mut building = Building::new(model, &mu_classes, &ids, &table.texts, tables);
        building.objects(&mut description);
        tables = building.tables;
        description.set_classes(building.classes.clone());
        building.classes
    } else {
        tables = HashMap::new();
        Default::default()
    };
    carrying(model, table, &mut description, &mu_classes, &kinds, &ids, &tables);
    let lookups = std::cell::RefCell::default();
    let built = crate::lookup::Built { tables: &tables, classes: &classes, lookups: &lookups };
    let rule_ids = crate::rules::Ids { kinds: &kinds, destinations: &destinations };
    for index in 0..model.instances.len() {
        let resolved = model.resolve(index).expect("checked: every instance's chain of classes is sound");
        if let Some(crate::DistributionStrategy::Rules(rules)) = &resolved.attributes.distribution {
            description.set_rules(index as u32, model.rules_of(index, rules, &rule_ids, &facts, &built));
        }
        // A Station's process time by MU, the same way.
        if let Some(lines) = resolved.attributes.process_time_rules.as_deref().filter(|_| resolved.built_in == "Station" || crate::joins(resolved.built_in)) {
            description.set_time_rules(index as u32, model.time_rules_of(index, lines, &rule_ids, &facts, &built));
        }
    }
    for (id, lookup) in lookups.into_inner().into_iter().enumerate() {
        let added = description.add_lookup(lookup);
        debug_assert_eq!(added as usize, id, "each lookup is added once, in order");
    }
    let order = model.destination_names().into_iter().map(str::to_string).collect();
    let destinations = destinations.into_iter().map(|(name, id)| (name.to_string(), id)).collect();
    (description, Ids { mu_classes, kinds, destinations, order, classes: classes.names.clone() })
}

/// Attributes of the user's own (ADR 0044), carriers and joining (ADR 0036), once every Source's MU
/// kinds are known: each object's own attributes with the texts their values name, each
/// kind's attributes and capacity from its class, each Source's values for its MUs, and each
/// Assembly and Disassembly station's entries, a class standing for its kinds and an entrance for
/// the object it comes from.
fn carrying(
    model: &Model,
    table: &crate::AttributeTable,
    description: &mut ModelDescription,
    mu_classes: &[String],
    kinds: &HashMap<String, Vec<MuKindId>>,
    ids: &HashMap<&str, u32>,
    tables: &HashMap<TableSpot, crabsim::TableId>,
) {
    if !table.names.is_empty() || !tables.is_empty() {
        description.set_texts(table.texts.clone());
    }
    for (kind, class) in mu_classes.iter().enumerate().filter(|(_, class)| !class.is_empty()) {
        let Some(resolved) = model.resolve_class(class) else { continue };
        for attribute in resolved.attributes.own_attributes.iter().flatten() {
            let Some(id) = table.id(&attribute.name) else { continue };
            description.declare_attribute(kind as MuKindId, id, table.engine_value(&model.default_of(attribute), &attribute.kind));
        }
        if let Some(carrier) = resolved.attributes.carrier {
            description.set_carrier_places(kind as MuKindId, carrier.x, carrier.y, carrier.z);
        }
    }
    // A class without MUs in this model stands for no kind at all.
    let of_class = |class: &str| kinds.get(class).cloned().unwrap_or_else(|| vec![MuKindId::MAX]);
    for (index, instance) in model.instances.iter().enumerate() {
        let resolved = model.resolve(index).expect("checked: every instance's chain of classes is sound");
        let id = index as u32;
        let attributes = &resolved.attributes;
        // The object's own attributes (ADR 0044), each with the value it starts a run with.
        let value = |own: &crate::OwnResolved| match own.kind {
            crate::Type::Table | crate::Type::List(_) => f64::from(tables[&TableSpot::Own { object: index, attribute: own.name.clone() }]),
            _ => table.engine_value(&own.value, &own.kind),
        };
        description.set_object_attributes(id, resolved.own.iter().filter_map(|own| Some((table.id(&own.name)?, value(own)))).collect());
        let select = |choose: &crate::Choose| match choose {
            crate::Choose::Entrance(entrance) => {
                let from = model.connections_in(&instance.name).get(*entrance as usize - 1).map(|connection| ids[connection.from.as_str()]);
                Select::From(from.expect("checked: the station has the entrance"))
            }
            crate::Choose::Class(class) => Select::Kinds(of_class(class)),
        };
        match resolved.built_in {
            "Source" => {
                let declared = match &attributes.orders {
                    Some(orders) => model.attributes_of_orders(orders),
                    None => model.mu_attributes_of(attributes.mu_class.as_deref().unwrap_or(crate::BUILT_IN_MU_CLASS)),
                };
                let values = attributes.mu_values.iter().flat_map(|values| &values.attributes).filter_map(|(name, value)| {
                    let kind = declared.iter().find(|attribute| &attribute.name == name).map(|attribute| &attribute.kind)?;
                    let value = match value {
                        crate::SourceMuValue::Sequence => SourceValue::Sequence,
                        crate::SourceMuValue::Value(value) => SourceValue::Value(table.engine_value(&crate::coerce(value, kind)?, kind)),
                    };
                    Some((table.id(name)?, value))
                });
                description.set_source_values(id, values.collect());
                if let Some(orders) = &attributes.orders {
                    let list = tables[&TableSpot::Object(ids[orders.as_str()] as usize)];
                    description.set_source_orders(id, Some(model.source_orders(orders, list, attributes.repeat_orders.unwrap_or(false), table)));
                }
            }
            "AssemblyStation" => {
                let main = attributes.main.as_ref().expect("checked: an Assembly station has its main");
                let parts = attributes.parts.iter().flatten().map(|part| PartEntry {
                    select: select(&part.choose),
                    count: match &part.count {
                        crate::PartsCount::Fixed(count) => PartCount::Fixed(*count),
                        crate::PartsCount::Attribute(attribute) => PartCount::Attribute(table.id(attribute).expect("checked: an MU class has the attribute")),
                    },
                    matching: part.matching.as_deref().and_then(|attribute| table.id(attribute)),
                    process_time: part.process_time,
                });
                let assembly = Assembly { main: select(main), parts: parts.collect(), start: attributes.join_start.unwrap_or_default(), time: attributes.parts_time.unwrap_or_default() };
                description.set_assembly(id, assembly);
            }
            "DisassemblyStation" => {
                let unload = attributes.unload.iter().flatten().map(|line| UnloadEntry {
                    select: match &line.choose {
                        crate::UnloadChoose::Class(class) => UnloadSelect::Kinds(of_class(class)),
                        crate::UnloadChoose::Where { attribute, equals } => {
                            let kind = table.kind(attribute).expect("checked: an MU class has the attribute");
                            let equals = crate::coerce(equals, kind).expect("checked: a value of the attribute's type");
                            UnloadSelect::Where { attribute: table.id(attribute).expect("checked"), equals: table.engine_value(&equals, kind) }
                        }
                    },
                    count: line.count,
                    exit: u16::try_from(line.exit - 1).unwrap_or(u16::MAX),
                });
                description.set_disassembly(id, Disassembly { unload: unload.collect() });
            }
            _ => {}
        }
    }
}

/// A distribution strategy as the engine takes it.
pub(crate) fn distribution_rule(strategy: &crate::DistributionStrategy, ids: &HashMap<&str, u32>) -> DistributionRule {
    match strategy {
        crate::DistributionStrategy::RoundRobin => DistributionRule::RoundRobin,
        crate::DistributionStrategy::Weighted(weighted) => {
            let by = match weighted.by {
                Attribute::Interval => WeighBy::Interval,
                Attribute::StartingMus => WeighBy::StartingMus,
                Attribute::Capacity => WeighBy::Capacity,
                _ => WeighBy::ProcessTime,
            };
            let drains = weighted.drains.as_ref().map(|names| names.iter().filter_map(|name| ids.get(name.as_str()).copied()).collect());
            DistributionRule::Weighted(WeightedRule { by, order: weighted.order, rank: weighted.rank, drains })
        }
        crate::DistributionStrategy::ByDestination(then) => DistributionRule::ByDestination(Box::new(distribution_rule(then, ids))),
        // Code chooses on top of its default, which the hooks give it when built with code.
        crate::DistributionStrategy::Code(code) => distribution_rule(&code.default, ids),
        crate::DistributionStrategy::Rules(rules) => distribution_rule(&rules.default, ids),
    }
}

fn failure_profile(failures: Option<&Failures>) -> FailureProfile {
    let millis = |time: SimTime| time.as_millis() as f64;
    match failures {
        // Availability 1 never fails, whatever the repair time.
        None => FailureProfile::new(1.0, Distribution::CONSTANT { value: 0.0 }, 0),
        Some(failures) => {
            let distribution = |given: &TimeDistribution| match *given {
                TimeDistribution::Constant(time) => Distribution::CONSTANT { value: millis(time) },
                TimeDistribution::Uniform { min, max } => Distribution::UNIFORM { min: millis(min), max: millis(max) },
                TimeDistribution::Normal { mean, std } => Distribution::NORMAL { mean: millis(mean), std: millis(std) },
                TimeDistribution::Erlang { mean, k } => Distribution::ERLANG { mean: millis(mean), k: k as usize },
                TimeDistribution::Exponential(mean) => Distribution::EXPONENTIAL { mean: millis(mean) },
            };
            let between = match &failures.time_between_failures {
                None | Some(crate::TimeBetweenFailures::Exponential) => TimeBetweenFailures::Exponential,
                Some(crate::TimeBetweenFailures::Constant) => TimeBetweenFailures::Constant,
                Some(crate::TimeBetweenFailures::Erlang { k }) => TimeBetweenFailures::Erlang { k: *k as usize },
                Some(crate::TimeBetweenFailures::Given(given)) => TimeBetweenFailures::Given(distribution(given)),
            };
            let profile = FailureProfile::new(failures.availability.unwrap_or(1.0) as f32, distribution(&failures.repair_time), 0)
                .named(failures.name.clone())
                .with_time_basis(failures.time_basis)
                .with_time_between_failures(between);
            match failures.stream {
                Some(stream) => profile.with_stream(stream),
                None => profile,
            }
        }
    }
}
