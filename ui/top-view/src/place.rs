//! Where a view puts what a model leaves unplaced, and what of a model file it draws: conveyors'
//! paths, cross conveyors' exits, and the hall of its layout.

use crate::{Point, Shape, ShapePoint};
use crabsim::{Dimensions, ModelDescription, ObjectKind, Position, Side};
use crabsim_model::layout::Point as LayoutPoint;
use crabsim_model::{Hall, LayoutUse};
use std::collections::VecDeque;

/// Space left between objects the window places itself, in metres.
const GAP: f64 = 2.0;

/// Each conveyor's path in `model` as the view draws it (spec issue 141), relative to its centre,
/// by id. A conveyor whose path has a segment with wrong values is left out, and drawn straight.
pub fn shapes_of(model: &crabsim_model::Model) -> Vec<(u32, Shape)> {
    (0..model.instances.len())
        .filter_map(|index| {
            let drawing = model.drawing(index)?;
            let point = |&(along, pose): &(f64, crabsim_model::path::Pose)| ShapePoint { along, at: Point { x: pose.x, y: pose.y }, heading_degrees: pose.heading_degrees, z: pose.z };
            let labels = drawing.labels.into_iter().map(|label| (Point { x: label.x, y: label.y }, label.text)).collect();
            Some((index as u32, Shape { width: drawing.width, points: drawing.points.iter().map(point).collect(), labels }))
        })
        .collect()
}

/// Each cross conveyor's exits as the view labels them (spec issue 148): by id, each side's
/// destinations as the model names them, inherited ones included.
pub fn exit_lists_of(model: &crabsim_model::Model) -> Vec<(u32, Vec<(Side, Vec<String>)>)> {
    (0..model.instances.len())
        .filter_map(|index| {
            let resolved = model.resolve(index).filter(|resolved| resolved.built_in == "CrossConveyor")?;
            let exits = resolved.attributes.exits.unwrap_or_default();
            Some((index as u32, exits.into_iter().collect()))
        })
        .collect()
}

/// A layout's hall as a model stands in it (ADR 0046), in the model's coordinates. A closing
/// corner isn't repeated.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlacedHall {
    pub outline: Vec<Point>,
    pub pillars: Vec<[Point; 4]>,
    /// Each area kept clear, by name.
    pub keep_clear: Vec<(String, Vec<Point>)>,
}

impl PlacedHall {
    pub fn of(hall: &Hall, stands: &LayoutUse) -> PlacedHall {
        let placed = |point: LayoutPoint| {
            let at = stands.in_model(point);
            Point { x: at.x, y: at.y }
        };
        let pillars = hall.pillars.iter().flat_map(|pillars| {
            let (x, y) = (pillars.size.x / 2.0, pillars.size.y / 2.0);
            pillars.middles().map(move |at| [(-x, -y), (x, -y), (x, y), (-x, y)].map(|(x, y)| placed(LayoutPoint { x: at.x + x, y: at.y + y })))
        });
        PlacedHall {
            outline: hall.outline.iter().map(|&corner| placed(corner)).collect(),
            pillars: pillars.collect(),
            keep_clear: hall.keep_clear.iter().map(|area| (area.name.clone(), area.area.iter().map(|&corner| placed(corner)).collect())).collect(),
        }
    }
}

/// How far an object reaches from its centre along x and y, with its rotation.
fn extent(size: Dimensions) -> (f64, f64) {
    let (sin, cos) = size.rotation_degrees.to_radians().sin_cos();
    let (sin, cos) = (sin.abs(), cos.abs());
    ((cos * size.length + sin * size.width) / 2.0, (sin * size.length + cos * size.width) / 2.0)
}

/// Places every object the model leaves unplaced. If none is placed, in columns from left to right
/// by the fewest connections from a Source, each stacked from the top in file order, with what
/// nothing reaches in a column after the rest. If some are placed, the rest go in a row below
/// them, in file order. Visual only, and saved to the file only when the user moves an object.
pub fn lay_out(model: &mut ModelDescription) {
    let count = model.object_count();
    let unplaced: Vec<u32> = (0..count).filter(|&id| model.position(id).is_none()).collect();
    if unplaced.is_empty() {
        return;
    }
    let at = |x: f64, y: f64| Position { x, y, z: 0.0 };
    if unplaced.len() == count as usize {
        let column = columns(model);
        let last = column.iter().copied().max().unwrap_or(0);
        let mut x = 0.0;
        let mut previous_half: Option<f64> = None;
        for c in 0..=last {
            let members: Vec<u32> = (0..count).filter(|&id| column[id as usize] == c).collect();
            if members.is_empty() {
                continue;
            }
            let extents: Vec<(f64, f64)> = members.iter().map(|&id| extent(model.dimensions(id))).collect();
            let half = extents.iter().map(|e| e.0).fold(0.0, f64::max);
            if let Some(previous) = previous_half {
                x += previous + GAP + half;
            }
            previous_half = Some(half);
            // Stacked down from the top, then centred on y = 0.
            let height: f64 = extents.iter().map(|e| 2.0 * e.1).sum::<f64>() + GAP * (members.len() - 1) as f64;
            let mut top = height / 2.0;
            for (&id, &(_, half_y)) in members.iter().zip(&extents) {
                model.set_position(id, at(x, top - half_y));
                top -= 2.0 * half_y + GAP;
            }
        }
        return;
    }
    // A row below everything placed.
    let (mut min_x, mut min_y) = (f64::MAX, f64::MAX);
    for id in (0..count).filter(|id| !unplaced.contains(id)) {
        let position = model.position(id).expect("placed");
        let (half_x, half_y) = extent(model.dimensions(id));
        min_x = min_x.min(position.x - half_x);
        min_y = min_y.min(position.y - half_y);
    }
    let extents: Vec<(f64, f64)> = unplaced.iter().map(|&id| extent(model.dimensions(id))).collect();
    let row_half = extents.iter().map(|e| e.1).fold(0.0, f64::max);
    let y = min_y - GAP - row_half;
    let mut left = min_x;
    for (&id, &(half_x, _)) in unplaced.iter().zip(&extents) {
        model.set_position(id, at(left + half_x, y));
        left += 2.0 * half_x + GAP;
    }
}

/// Each object's column: its fewest connections from a Source, and one past the last for what
/// nothing reaches.
fn columns(model: &ModelDescription) -> Vec<usize> {
    let count = model.object_count() as usize;
    let mut distance = vec![None; count];
    let mut queue = VecDeque::new();
    for id in 0..count as u32 {
        if model.kind(id) == ObjectKind::Source {
            distance[id as usize] = Some(0);
            queue.push_back(id);
        }
    }
    while let Some(at) = queue.pop_front() {
        let next = distance[at as usize].expect("queued, so reached") + 1;
        for &successor in model.successors(at) {
            if distance[successor as usize].is_none() {
                distance[successor as usize] = Some(next);
                queue.push_back(successor);
            }
        }
    }
    let beyond = distance.iter().flatten().max().map_or(0, |&furthest| furthest + 1);
    distance.into_iter().map(|d| d.unwrap_or(beyond)).collect()
}
