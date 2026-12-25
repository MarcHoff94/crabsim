//! What a model takes up, worked out from its file without a run (ADR 0046, spec issue 416, PR
//! L4): the figures `describe_model` gives and layout rules are about.

use crate::footprint::{bounds, corners};
use crate::{Layout, Model, path};
use serde::Serialize;

/// A model's layout figures. Those about where objects stand leave out the ones without a
/// position, which a view places.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct LayoutFigures {
    /// The rectangle along the model's axes around all objects, in square metres.
    pub floor_space_m2: f64,
    /// How far that rectangle reaches along x, in metres.
    pub floor_length_m: f64,
    /// How far it reaches along y.
    pub floor_width_m: f64,
    pub cross_conveyors: usize,
    /// The segments of conveyors' paths that bend: arcs, helices and transition curves.
    pub curves: usize,
    /// The pairs of objects that take the same floor, each of which `Model::warnings` warns of,
    /// also where one passes under the other.
    pub overlaps: usize,
    /// Those of them that would run into each other, with neither passing under the other.
    pub collisions: usize,
    /// The objects that don't fit in the hall, or `None` when the model stands in no layout or
    /// nothing is known of its hall.
    pub out_of_place: Option<usize>,
}

/// What of a model bends its flow, objects by their places in its instances, in file order.
pub(crate) struct Bending {
    pub cross_conveyors: Vec<usize>,
    /// The conveyors with curves, and how many segments of each bend.
    pub curves: Vec<(usize, usize)>,
}

impl Model {
    /// The model's layout figures, `layout` being the one it stands in, from
    /// [`Model::layout_in`]. For a model without problems.
    pub fn layout_figures(&self, layout: Option<&Layout>) -> LayoutFigures {
        let (length, width) = self.floor();
        let bending = self.bending();
        let overlaps = self.overlaps();
        LayoutFigures {
            floor_space_m2: length * width,
            floor_length_m: length,
            floor_width_m: width,
            cross_conveyors: bending.cross_conveyors.len(),
            curves: bending.curves.iter().map(|(_, count)| count).sum(),
            overlaps: overlaps.len(),
            collisions: overlaps.iter().filter(|overlap| !overlap.passes()).count(),
            out_of_place: self.out_of_place(layout).map(|objects| objects.len()),
        }
    }

    /// How far the rectangle around all objects reaches along x and along y.
    pub(crate) fn floor(&self) -> (f64, f64) {
        let taken: Vec<_> = (0..self.instances.len()).filter_map(|index| self.shape(index)).flat_map(|shape| shape.pieces).flat_map(corners).collect();
        if taken.is_empty() {
            return (0.0, 0.0);
        }
        let (low, high) = bounds(&taken);
        (high.x - low.x, high.y - low.y)
    }

    pub(crate) fn bending(&self) -> Bending {
        let mut found = Bending { cross_conveyors: Vec::new(), curves: Vec::new() };
        for index in 0..self.instances.len() {
            let Some(resolved) = self.resolve(index) else { continue };
            match resolved.built_in {
                "CrossConveyor" => found.cross_conveyors.push(index),
                "Conveyor" => {
                    let curves = path::tightest_radii(resolved.attributes.path.as_deref().unwrap_or_default()).iter().flatten().count();
                    if curves > 0 {
                        found.curves.push((index, curves));
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// The objects that don't fit in the hall of `layout`, by their places, or `None` when the
    /// model stands in no layout or nothing is known of its hall.
    pub(crate) fn out_of_place(&self, layout: Option<&Layout>) -> Option<Vec<usize>> {
        let (stands, layout) = self.layout.as_ref().zip(layout).filter(|(_, layout)| !layout.hall.is_empty())?;
        let mut objects: Vec<usize> = self.misfits(stands, &layout.hall).iter().map(|misfit| misfit.instance).collect();
        objects.dedup();
        Some(objects)
    }
}
