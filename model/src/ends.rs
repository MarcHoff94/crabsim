//! How a conveyor's ends sit against the neighbours connected there (issue 242): what the
//! window's object window shows for a conveyor, and what `Model::warnings` warns of where an end
//! doesn't meet its neighbour. Nothing requires them to meet.

use crate::{Model, Problem, Side, ahead, conveyor_laid, path, side_heading, side_reach};

/// How one end of a conveyor sits against a neighbour connected there: where the neighbour is
/// against where attaching would put it.
#[derive(Debug, Clone, PartialEq)]
pub struct EndFit {
    /// Whether it is the conveyor's start, where its MUs enter, rather than its end.
    pub start: bool,
    pub neighbour: String,
    /// Whether the neighbour is a conveyor, met end to start, rather than an object without
    /// geometry, met centre half its length past the end.
    pub neighbour_is_conveyor: bool,
    /// How far apart, in metres on the floor.
    pub apart: f64,
    /// How far the neighbour is turned against the way MUs pass between them, in degrees, in
    /// (-180, 180].
    pub turned: f64,
    /// How much higher the neighbour is, in metres, negative lower.
    pub higher: f64,
    /// Where the neighbour is a cross conveyor, the side of it met.
    pub side: Option<Side>,
    /// The connection's place in the model's list of connections.
    pub connection: usize,
}

impl EndFit {
    /// Whether they meet, to the centimetre and the degree.
    pub fn meets(&self) -> bool {
        self.apart < 0.005 && self.turned.abs() < 0.5 && self.higher.abs() < 0.005
    }

    /// One line saying it, such as "Start: 0.30 m from Feed's end, turned 10°, 0.50 m higher", or
    /// for an object without geometry "End: Mill is 0.30 m from where it would meet this end".
    pub fn describe(&self) -> String {
        let end = if self.start { "Start" } else { "End" };
        if self.meets() {
            return format!("{end}: meets {}", self.neighbour);
        }
        format!("{end}: {}", self.gap())
    }

    /// How far off it is, such as "0.30 m from Feed's end, turned 10°, 0.50 m higher".
    fn gap(&self) -> String {
        let first = match (self.neighbour_is_conveyor, self.start) {
            _ if self.side.is_some() => format!("{:.2} m from the middle of {}'s {} side", self.apart, self.neighbour, self.side.expect("given").name()),
            (true, true) => format!("{:.2} m from {}'s end", self.apart, self.neighbour),
            (true, false) => format!("{:.2} m from {}'s start", self.apart, self.neighbour),
            (false, _) => format!("{} is {:.2} m from where it would meet this end", self.neighbour, self.apart),
        };
        let mut parts = vec![first];
        if self.turned.abs() >= 0.5 {
            parts.push(format!("turned {:.0}°", self.turned));
        }
        if self.higher.abs() >= 0.005 {
            parts.push(format!("{:.2} m {}", self.higher.abs(), if self.higher > 0.0 { "higher" } else { "lower" }));
        }
        parts.join(", ")
    }
}

/// Degrees in (-180, 180].
fn turn_between(from: f64, to: f64) -> f64 {
    let turned = (to - from).rem_euclid(360.0);
    if turned > 180.0 { turned - 360.0 } else { turned }
}

fn apart(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl Model {
    /// Where the placed conveyor at `index` lets its MUs in and out, heading the way they
    /// travel, none for anything else, one not placed or a path with a segment whose values are
    /// wrong.
    fn travel_ends(&self, index: usize) -> Option<(path::Pose, path::Pose)> {
        let at = self.instances.get(index)?.position?;
        let (path, laid) = conveyor_laid(&self.resolve(index)?, at)?;
        path.iter().all(|&segment| path::sound(segment)).then(|| path::travel_ends(&path, laid))
    }

    /// How each end of the conveyor at `index` sits against each neighbour connected there, its
    /// predecessors at its start and its successors at its end, as attaching would line them up
    /// (`attach_placement`): a conveyor end to start, a cross conveyor at the middle of the side
    /// the connection names, anything else with its centre half its length past the end, turned
    /// the way MUs go. The start's first. Empty for anything else, a conveyor not placed or one
    /// whose path has a segment with wrong values, and leaving out neighbours not placed.
    pub fn end_fits(&self, index: usize) -> Vec<EndFit> {
        let Some((start, end)) = self.travel_ends(index) else { return Vec::new() };
        let name = self.instances[index].name.as_str();
        let mut fits = Vec::new();
        for (place, connection) in self.connections.iter().enumerate() {
            let at_start = connection.to == name;
            if !(at_start || connection.from == name) || connection.from == connection.to {
                continue;
            }
            let other_name = if at_start { &connection.from } else { &connection.to };
            let Some(other) = self.instances.iter().position(|instance| &instance.name == other_name) else { continue };
            let (Some(there), Some(resolved)) = (self.instances[other].position, self.resolve(other)) else { continue };
            let here = if at_start { start } else { end };
            let rotation = resolved.attributes.dimensions.map_or(0.0, |size| size.rotation_degrees);
            let side = if at_start { connection.from_side } else { connection.to_side };
            let fit = |neighbour_is_conveyor: bool, apart: f64, turned: f64, higher: f64, side: Option<Side>| EndFit {
                start: at_start,
                neighbour: other_name.clone(),
                neighbour_is_conveyor,
                apart,
                turned,
                higher,
                side,
                connection: place,
            };
            fits.push(match self.travel_ends(other) {
                // A conveyor meets end to start, heading the same way.
                Some((other_start, other_end)) => {
                    let meet = if at_start { other_end } else { other_start };
                    fit(true, apart((meet.x, meet.y), (here.x, here.y)), turn_between(here.heading_degrees, meet.heading_degrees), meet.z - here.z, None)
                }
                // A cross conveyor meets at the middle of the side the connection names, MUs
                // heading out of it by an exit side and into it by an entry side.
                None if resolved.built_in == "CrossConveyor" && side.is_some() => {
                    let side = side.expect("given");
                    let out = rotation + side_heading(side);
                    let middle = ahead(there.x, there.y, out, side_reach(&resolved, side));
                    let turned = turn_between(here.heading_degrees, if at_start { out } else { out + 180.0 });
                    fit(false, apart(middle, (here.x, here.y)), turned, there.z - here.z, Some(side))
                }
                // A conveyor whose path has wrong values says nothing.
                None if resolved.built_in == "Conveyor" => continue,
                // Anything else meets with its centre half its length past the end, or before the
                // start, turned the way MUs go.
                None => {
                    let length = resolved.attributes.dimensions.map_or(1.0, |size| size.length);
                    let wanted = ahead(here.x, here.y, here.heading_degrees, if at_start { -length / 2.0 } else { length / 2.0 });
                    fit(false, apart((there.x, there.y), wanted), turn_between(here.heading_degrees, rotation), there.z - here.z, None)
                }
            });
        }
        fits.sort_by_key(|fit| !fit.start);
        fits
    }

    /// Warns of each connection at a conveyor whose ends don't meet (issue 242), by how far, on
    /// the connection: once for two conveyors, from the end of the one before. An object without
    /// geometry turned against the way MUs go there meets all the same.
    pub(crate) fn end_warnings(&self) -> Vec<Problem> {
        let mut warnings = Vec::new();
        for index in 0..self.instances.len() {
            let name = &self.instances[index].name;
            for fit in self.end_fits(index) {
                // An object without geometry turned another way takes its MUs all the same.
                let turns = fit.neighbour_is_conveyor || fit.side.is_some();
                let off = EndFit { turned: if turns { fit.turned } else { 0.0 }, ..fit.clone() };
                if off.meets() || (fit.start && fit.neighbour_is_conveyor) {
                    continue;
                }
                let end = if fit.start { "start" } else { "end" };
                let (from, to) = if fit.start { (&fit.neighbour, name) } else { (name, &fit.neighbour) };
                warnings.push(Problem {
                    pointer: format!("/connections/{}", fit.connection),
                    name: Some(name.clone()),
                    message: format!(
                        "its {end} doesn't meet `{}`, which it is connected to: {}. `attach {to} to {from}` or `attach {from} to {to}` lines them up, if they should meet",
                        fit.neighbour,
                        off.gap()
                    ),
                });
            }
        }
        warnings
    }
}

