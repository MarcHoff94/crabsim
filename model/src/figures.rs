//! What a model takes up, worked out from its file without a run (ADR 0046, spec issue 416, PR
//! L4): the figures `describe_model` gives and layout rules are about.

use crate::footprint::{bounds, corners};
use crate::{Layout, Model, path};
use serde::Serialize;
use std::collections::HashSet;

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
    /// The objects that don't fit in the hall, or `None` when the model stands in no layout or
    /// nothing is known of its hall.
    pub out_of_place: Option<usize>,
}

impl Model {
    /// The model's layout figures, `layout` being the one it stands in, from
    /// [`Model::layout_in`]. For a model without problems.
    pub fn layout_figures(&self, layout: Option<&Layout>) -> LayoutFigures {
        let taken: Vec<_> = (0..self.instances.len()).filter_map(|index| self.shape(index)).flat_map(|shape| shape.pieces).flat_map(corners).collect();
        let (length, width) = if taken.is_empty() {
            (0.0, 0.0)
        } else {
            let (low, high) = bounds(&taken);
            (high.x - low.x, high.y - low.y)
        };
        let (mut cross_conveyors, mut curves) = (0, 0);
        for resolved in (0..self.instances.len()).filter_map(|index| self.resolve(index)) {
            match resolved.built_in {
                "CrossConveyor" => cross_conveyors += 1,
                "Conveyor" => curves += path::tightest_radii(resolved.attributes.path.as_deref().unwrap_or_default()).iter().flatten().count(),
                _ => {}
            }
        }
        let hall = self.layout.as_ref().zip(layout).filter(|(_, layout)| !layout.hall.is_empty());
        LayoutFigures {
            floor_space_m2: length * width,
            floor_length_m: length,
            floor_width_m: width,
            cross_conveyors,
            curves,
            overlaps: self.overlap_warnings().len(),
            out_of_place: hall.map(|(stands, layout)| self.misfits(stands, &layout.hall).iter().map(|misfit| misfit.instance).collect::<HashSet<_>>().len()),
        }
    }
}
